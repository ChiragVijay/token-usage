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
