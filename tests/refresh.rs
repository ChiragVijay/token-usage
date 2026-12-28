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

#[test]
fn saved_results_go_with_their_history_file() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    assert_eq!(saved(home.path()), ["one", "two", "three", "four"]);
    let projects = home.path().join("claude/projects");
    fs::remove_file(projects.join("atlas/one.jsonl")).unwrap();
    fs::remove_dir_all(projects.join("borealis")).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1100);
    assert_eq!(saved(home.path()), ["two", "four"]);
    // All of a tool's history at once.
    fs::remove_dir_all(&projects).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1000);
    assert_eq!(saved(home.path()), ["four"]);
}

#[test]
fn saved_results_stay_while_their_folder_is_out_of_reach() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    refresh(home.path(), false);
    let all = ["one", "two", "three", "four"];
    // The whole folder is away, as on a drive that is not connected.
    let (claude, away) = (home.path().join("claude"), home.path().join("away"));
    fs::rename(&claude, &away).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1000);
    assert_eq!(saved(home.path()), all);
    // Only the history is on that drive, behind a link.
    #[cfg(unix)]
    {
        fs::create_dir(&claude).unwrap();
        std::os::unix::fs::symlink(home.path().join("drive"), claude.join("projects")).unwrap();
        refresh(home.path(), false);
        assert_eq!(saved(home.path()), all);
        fs::remove_dir_all(&claude).unwrap();
    }
    fs::rename(&away, &claude).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    // A tool that is switched off is not looked at.
    let mut config = Config::default();
    config.enabled[Provider::Claude.index()] = false;
    write(
        &home.path().join("data/settings.json"),
        &serde_json::to_string(&config).unwrap(),
    );
    fs::remove_file(claude.join("projects/atlas/one.jsonl")).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1000);
    assert_eq!(saved(home.path()), all);
}

#[test]
fn the_database_shrinks_when_much_of_it_is_unused() {
    let home = TempDir::new().unwrap();
    sessions(home.path());
    let large = home.path().join("claude/projects/atlas/large.jsonl");
    let lines = (0..10_000)
        .map(|index| {
            let line = json!({"type":"assistant","sessionId":"large","requestId":format!("r{index}"),
                "timestamp":Utc::now().to_rfc3339(),
                "message":{"id":format!("m{index}"),"model":"claude","usage":{"input_tokens":1,"output_tokens":1}}});
            format!("{line}\n")
        })
        .collect::<String>();
    write(&large, &lines);
    refresh(home.path(), false);
    let size = || {
        fs::metadata(home.path().join("data/usage.db"))
            .unwrap()
            .len()
    };
    let before = size();
    assert!(before > 4_000_000, "{before}");
    fs::remove_file(&large).unwrap();
    assert_eq!(refresh(home.path(), false)["tokens"]["input"], 1300);
    assert!(size() < 100_000, "{}", size());
}
