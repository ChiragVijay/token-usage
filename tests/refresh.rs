//! What a refresh keeps, drops and marks as old, run the way the app runs it.
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;
use token_usage::{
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
