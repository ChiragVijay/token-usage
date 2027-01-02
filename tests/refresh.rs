//! What a refresh keeps, drops and marks as old, run the way the app runs it.
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;
use token_usage::{
    config::Config,
    model::{LimitWindow, Provider, Snapshot, Tokens, UsageRecord},
    store::Store,
};

/// Runs a refresh in an empty home that cannot reach the network.
fn refresh(home: &Path, online: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_usage"));
    for provider in Provider::ALL {
        command.env(
            format!("TOKEN_USAGE_{}_HOME", provider.key().to_ascii_uppercase()),
            home.join(provider.key()),
        );
    }
    let output = command
        .args(["--refresh", "--json", "--days", "90"])
        .arg(if online { "--online" } else { "--offline" })
        .env("TOKEN_USAGE_DATA_DIR", home.join("data"))
        .env("HOME", home)
        .env("PATH", "")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env_remove("CURSOR_AUTH_TOKEN")
        .env_remove("CURSOR_ACCESS_TOKEN")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn save(home: &Path, snapshot: &Snapshot) {
    fs::create_dir_all(home.join("data")).unwrap();
    let store = Store::at(&home.join("data/usage.db")).unwrap();
    store.save(snapshot).unwrap();
}
fn cursor(id: &str, source: &str, input: u64) -> UsageRecord {
    UsageRecord {
        id: id.into(),
        provider: Provider::Cursor,
        timestamp: Utc::now() - Duration::hours(1),
        model: "composer-2.5".into(),
        session: String::new(),
        project: String::new(),
        tokens: Tokens {
            input,
            ..Default::default()
        },
        speed: None,
        reported_cost: Some(1.),
        source: source.into(),
    }
}

#[test]
fn usage_from_a_csv_goes_with_the_csv() {
    for online in [true, false] {
        let home = TempDir::new().unwrap();
        save(
            home.path(),
            &Snapshot {
                records: vec![
                    cursor("csv", "/home/me/usage.csv", 700),
                    cursor("account", "Cursor account API", 30),
                ],
                ..Default::default()
            },
        );
        // Account history stays until the next check can replace it.
        assert_eq!(refresh(home.path(), online)["tokens"]["input"], 30);
    }
}

#[test]
fn limits_read_before_checks_were_turned_off_are_not_live() {
    let home = TempDir::new().unwrap();
    let mut snapshot = Snapshot::default();
    let status = &mut snapshot.providers[Provider::Claude.index()];
    status.connected = true;
    status.stale = false;
    status.checked_at = Some(Utc::now() - Duration::hours(9));
    status.limits = vec![LimitWindow {
        label: "Weekly".into(),
        used_percent: 40.,
        resets_at: Some(Utc::now() + Duration::days(3)),
        duration_minutes: Some(10080),
        credits: None,
    }];
    save(home.path(), &snapshot);
    let status = refresh(home.path(), false)["accounts"][0]["status"].clone();
    assert_eq!(status["stale"], json!(true));
    assert_ne!(status["detail"], json!("Live account limits"));
    // The reading itself is kept.
    assert_eq!(status["limits"][0]["used_percent"], json!(40.));
}

#[test]
fn a_damaged_cache_is_replaced_instead_of_failing_every_refresh() {
    let home = TempDir::new().unwrap();
    let session = home.path().join("claude/projects/atlas/one.jsonl");
    fs::create_dir_all(session.parent().unwrap()).unwrap();
    let line = json!({"type":"assistant","sessionId":"one","requestId":"req",
        "timestamp":Utc::now().to_rfc3339(),
        "message":{"id":"message","model":"claude","usage":{"input_tokens":100,"output_tokens":20}}});
    fs::write(&session, format!("{line}\n")).unwrap();
    fs::create_dir_all(home.path().join("data")).unwrap();
    let database = home.path().join("data/usage.db");
    fs::write(&database, "cut short by a crash, so not a database").unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 100);
    // Damage inside a file that still opens as a database.
    let mut bytes = fs::read(&database).unwrap();
    let length = bytes.len();
    bytes[100..length].fill(0x5a);
    fs::write(&database, bytes).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 100);
}

#[test]
fn a_pasted_picture_does_not_leave_a_chatgpt_session_counted_twice() {
    let home = TempDir::new().unwrap();
    let session = home.path().join("codex/sessions/one.jsonl");
    fs::create_dir_all(session.parent().unwrap()).unwrap();
    let at = Utc::now().to_rfc3339();
    let usage = json!({"input_tokens":100,"output_tokens":20,"total_tokens":120});
    let mut lines = vec![
        json!({"timestamp":at,"type":"session_meta","payload":{"id":"one","cwd":"/work/atlas"}}),
        json!({"timestamp":at,"type":"response_item","payload":{"content":"x".repeat(9_000_000)}}),
        json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage}}}),
    ];
    // The same response is then logged again in Codex's other form.
    for next in [
        None,
        Some(
            json!({"timestamp":at,"type":"token_usage_record","payload":{"response_id":"resp_1","usage":usage}}),
        ),
    ] {
        lines.extend(next);
        let text = lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        fs::write(&session, text).unwrap();
        let report = refresh(home.path(), false);
        assert_eq!(report["tokens"]["input"], 100);
        assert_eq!(report["notices"], json!([]));
    }
}

/// Two Claude sessions in one project, one in another, and one Codex session.
fn sessions(home: &Path) {
    for (path, id) in [
        ("claude/projects/atlas/one.jsonl", "one"),
        ("claude/projects/atlas/two.jsonl", "two"),
        ("claude/projects/borealis/three.jsonl", "three"),
    ] {
        let line = json!({"type":"assistant","sessionId":id,"requestId":id,
            "timestamp":Utc::now().to_rfc3339(),
            "message":{"id":id,"model":"claude","usage":{"input_tokens":100,"output_tokens":20}}});
        write(&home.join(path), &format!("{line}\n"));
    }
    let at = Utc::now().to_rfc3339();
    let usage = json!({"input_tokens":1000,"output_tokens":20,"total_tokens":1020});
    let lines = [
        json!({"timestamp":at,"type":"session_meta","payload":{"id":"four","cwd":"/work/atlas"}}),
        json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage}}}),
    ];
    write(
        &home.join("codex/sessions/four.jsonl"),
        &lines.map(|line| format!("{line}\n")).concat(),
    );
}
fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
/// The history files that the database holds results for.
fn saved(home: &Path) -> Vec<String> {
    let database = rusqlite::Connection::open(home.join("data/usage.db")).unwrap();
    let mut query = database
        .prepare("SELECT path FROM files ORDER BY path")
        .unwrap();
    let paths = query.query_map([], |row| row.get::<_, String>(0)).unwrap();
    paths
        .map(|path| {
            let path = path.unwrap();
            let name = Path::new(&path).file_stem().unwrap();
            name.to_string_lossy().into_owned()
        })
        .collect()
}

fn claude(id: &str, input: u64, at: chrono::DateTime<Utc>) -> String {
    let line = json!({"type":"assistant","sessionId":id,"requestId":id,"timestamp":at.to_rfc3339(),
        "message":{"id":id,"model":"claude","usage":{"input_tokens":input,"output_tokens":20}}});
    format!("{line}\n")
}
fn configure(home: &Path, config: &Config) {
    write(
        &home.join("data/settings.json"),
        &serde_json::to_string(config).unwrap(),
    );
}

#[test]
fn usage_stays_when_its_history_file_is_deleted() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    let projects = home.path().join("claude/projects");
    fs::remove_file(projects.join("atlas/one.jsonl")).unwrap();
    fs::remove_dir_all(projects.join("borealis")).unwrap();
    for _ in 0..2 {
        let report = refresh(home.path(), false);
        assert_eq!(report["tokens"]["input"], 1300);
        assert_eq!(report["notices"], json!([]));
    }
    // New usage adds to it.
    write(
        &projects.join("atlas/five.jsonl"),
        &claude("five", 7, Utc::now()),
    );
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1307);
    // All of a tool's history at once, and then its whole folder.
    fs::remove_dir_all(&projects).unwrap();
    fs::remove_file(home.path().join("codex/sessions/four.jsonl")).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1307);
    fs::remove_dir_all(home.path().join("claude")).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1307);
}

#[test]
fn a_moved_or_copied_file_counts_once_after_the_first_is_deleted() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    refresh(home.path(), false);
    let projects = home.path().join("claude/projects");
    fs::rename(projects.join("atlas"), projects.join("renamed")).unwrap();
    fs::create_dir_all(home.path().join("codex/archived_sessions")).unwrap();
    fs::rename(
        home.path().join("codex/sessions/four.jsonl"),
        home.path().join("codex/archived_sessions/four.jsonl"),
    )
    .unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    // A session that was resumed in a new file, with the old lines copied.
    let old = fs::read_to_string(projects.join("renamed/one.jsonl")).unwrap();
    fs::remove_file(projects.join("renamed/one.jsonl")).unwrap();
    write(
        &projects.join("renamed/resumed.jsonl"),
        &(old + &claude("next", 5, Utc::now())),
    );
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1305);
}

#[test]
fn a_fork_does_not_count_its_deleted_parent_again() {
    let home = TempDir::new().unwrap();
    let start = Utc::now() - Duration::hours(2);
    let at = |minutes| (start + Duration::minutes(minutes)).to_rfc3339();
    let count = |time: String, total: u64| {
        json!({"timestamp":time,"type":"event_msg","payload":{"type":"token_count","info":{
            "total_token_usage":{"input_tokens":total,"output_tokens":0,"total_tokens":total}}}})
    };
    let text = |lines: &[Value]| {
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };
    let parent = home.path().join("codex/sessions/parent.jsonl");
    write(
        &parent,
        &text(&[
            json!({"timestamp":at(0),"type":"session_meta","payload":{"id":"parent","cwd":"/work/atlas"}}),
            count(at(1), 100),
            count(at(2), 300),
        ]),
    );
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 300);
    fs::remove_file(&parent).unwrap();
    write(
        &home.path().join("codex/sessions/child.jsonl"),
        &text(&[
            json!({"timestamp":at(30),"type":"session_meta","payload":{"id":"child","forked_from_id":"parent","cwd":"/work/atlas"}}),
            count(at(30), 100),
            count(at(30), 300),
            count(at(31), 350),
        ]),
    );
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 350);
}

#[test]
fn a_file_with_an_unreadable_line_leaves_its_usage_behind() {
    let home = TempDir::new().unwrap();
    let path = home.path().join("claude/projects/atlas/cut.jsonl");
    write(
        &path,
        &format!("{}{{\"cut\":", claude("cut", 100, Utc::now())),
    );
    let report = refresh(home.path(), false);
    assert_eq!(report["tokens"]["input"], 100);
    assert_eq!(report["notices"].as_array().unwrap().len(), 1);
    fs::remove_file(&path).unwrap();
    for _ in 0..2 {
        let report = refresh(home.path(), false);
        assert_eq!(report["tokens"]["input"], 100);
        assert_eq!(report["notices"], json!([]));
    }
}

#[test]
fn saved_usage_follows_the_settings() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    let extra = home.path().join("extra");
    write(
        &extra.join("projects/work/six.jsonl"),
        &claude("six", 40, Utc::now()),
    );
    let mut config = Config::default();
    config.custom_homes[Provider::Claude.index()] = vec![extra.clone()];
    configure(home.path(), &config);
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1340);
    fs::remove_file(extra.join("projects/work/six.jsonl")).unwrap();
    fs::remove_file(home.path().join("claude/projects/atlas/one.jsonl")).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1340);
    // A folder that is removed takes its usage along, and so does a tool that is off.
    configure(home.path(), &Config::default());
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    config.enabled[Provider::Claude.index()] = false;
    configure(home.path(), &config);
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1000);
    // Neither is lost for good.
    config.enabled[Provider::Claude.index()] = true;
    configure(home.path(), &config);
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1340);
}

#[test]
fn usage_stays_while_its_folder_is_out_of_reach() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    refresh(home.path(), false);
    // The whole folder is away, as on a drive that is not connected.
    let (claude, away) = (home.path().join("claude"), home.path().join("away"));
    fs::rename(&claude, &away).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    // Only the history is on that drive, behind a link.
    #[cfg(unix)]
    {
        fs::create_dir(&claude).unwrap();
        std::os::unix::fs::symlink(home.path().join("drive"), claude.join("projects")).unwrap();
        assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
        fs::remove_dir_all(&claude).unwrap();
    }
    fs::rename(&away, &claude).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
}

#[test]
fn usage_of_deleted_files_goes_after_a_year_and_gives_its_space_back() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    let projects = home.path().join("claude/projects");
    let large = projects.join("atlas/large.jsonl");
    let old = Utc::now() - Duration::days(400);
    let lines = (0..10_000)
        .map(|index| claude(&format!("m{index}"), 1, old))
        .collect::<String>();
    write(&large, &lines);
    let recent = projects.join("atlas/recent.jsonl");
    write(
        &recent,
        &claude("recent", 1, Utc::now() - Duration::days(300)),
    );
    refresh(home.path(), false);
    let size = || {
        fs::metadata(home.path().join("data/usage.db"))
            .unwrap()
            .len()
    };
    let before = size();
    assert!(before > 4_000_000, "{before}");
    // Old usage stays as long as its file does.
    refresh(home.path(), false);
    assert!(saved(home.path()).contains(&"large".to_owned()));
    fs::remove_file(&large).unwrap();
    fs::remove_file(&recent).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    assert_eq!(
        saved(home.path()),
        ["one", "recent", "two", "three", "four"]
    );
    assert!(size() < 100_000, "{}", size());
}

#[test]
fn a_damaged_database_is_set_aside() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    write(&home.path().join("data/usage.db"), "not a database");
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    let aside = fs::read_to_string(home.path().join("data/usage.db.damaged")).unwrap();
    assert_eq!(aside, "not a database");
}
