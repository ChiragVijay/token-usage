//! What each account's limits read as, on answers shaped like the real ones.
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;
use token_usage::providers::{antigravity, kiro, live, opencode};

#[test]
fn claude_weekly_caps_for_one_model_are_shown_once() {
    let limits = live::claude_limits(&json!({
        "five_hour": null,
        "seven_day": {"utilization": 40, "resets_at": "2026-12-28T00:00:00Z"},
        "seven_day_opus": {"utilization": 55, "resets_at": "2026-12-28T00:00:00Z"},
        "limits": [
            {"kind": "session", "percent": 10},
            {"kind": "weekly_all", "percent": 40, "resets_at": "2026-12-28T00:00:00Z"},
            {"kind": "weekly_scoped", "percent": 72, "resets_at": "2026-12-28T00:00:00Z",
                "scope": {"model": {"display_name": "Fable"}}},
            {"kind": "weekly_scoped", "percent": 55, "scope": {"model": {"display_name": "Opus"}}},
            {"kind": "weekly_scoped", "scope": {"model": {"display_name": "Sonnet"}}}
        ]
    }));
    let rows = limits
        .iter()
        .map(|limit| (limit.label.as_str(), limit.used_percent))
        .collect::<Vec<_>>();
    let sep = token_usage::analytics::separator();
    assert_eq!(
        rows,
        [
            ("Weekly", 40.),
            (format!("Weekly{sep}Opus").as_str(), 55.),
            (format!("Weekly{sep}Fable").as_str(), 72.)
        ]
    );
    assert!(limits[2].resets_at.is_some());
}

#[test]
fn chatgpt_resets_can_be_given_as_a_wait_and_zero_is_no_reset() {
    let window = |extra: serde_json::Value| {
        let mut data = json!({"used_percent": 30, "limit_window_seconds": 604800});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        live::codex_limits(&json!({"rate_limit": {"primary_window": data}})).remove(0)
    };
    let reset = window(json!({"reset_after_seconds": 3600}))
        .resets_at
        .unwrap();
    let wait = (reset - chrono::Utc::now()).num_seconds();
    assert!((3590..=3600).contains(&wait), "{wait}");
    assert_eq!(window(json!({"reset_at": 0})).resets_at, None);
    assert_eq!(window(json!({})).resets_at, None);
}

#[test]
fn chatgpt_plan_keys_read_as_openai_names_them() {
    for (key, name) in [
        ("prolite", "Pro 100"),
        ("pro", "Pro 200"),
        ("promax", "Pro 500"),
        ("self_serve_business_prolite", "Business Premium"),
        ("plus", "plus"),
        ("something_new", "something_new"),
    ] {
        assert_eq!(live::codex_plan(key), name);
    }
}

#[test]
fn antigravity_skips_allowances_that_are_switched_off() {
    let limits = antigravity::summary(&json!({"groups": [{"buckets": [
        {"bucketId": "gemini-5h", "remainingFraction": 1, "disabled": true},
        {"bucketId": "gemini-weekly", "remainingFraction": 0.25, "resetTime": "1970-01-01T00:00:00Z"},
        {"bucketId": "gemini-argon-wtu-weekly", "remainingFraction": 0.5, "resetTime": "2026-12-28T00:00:00Z"}
    ]}]}))
    .unwrap();
    assert_eq!(limits.len(), 2);
    assert_eq!(limits[0].used_percent, 75.);
    assert_eq!(limits[0].resets_at, None);
    assert!(limits[1].label.contains("Argon"));
}

#[test]
fn kiro_overage_is_not_part_of_the_plans_credits() {
    let limits = kiro::limits(&json!({"usageBreakdownList": [{
        "resourceType": "CREDIT",
        "currentUsageWithPrecision": 1250.5, "usageLimitWithPrecision": 1000.0,
        "currentOveragesWithPrecision": 250.5, "nextDateReset": 1798761600.0
    }]}));
    assert_eq!(limits[0].credits.as_ref().unwrap().used, 1000.);
    assert_eq!(limits[0].used_percent, 100.);
    assert_eq!(limits[0].resets_at.unwrap().timestamp(), 1798761600);
}

#[test]
fn kiro_bonuses_without_a_status_end_on_their_date() {
    let now = chrono::DateTime::from_timestamp(1_798_000_000, 0).unwrap();
    let limits = kiro::limits_at(
        &json!({"usageBreakdownList": [{
            "resourceType": "CREDIT", "currentUsage": 1, "usageLimit": 1000,
            "bonuses": [
                {"currentUsage": 1, "usageLimit": 25, "expiresAt": 1_797_000_000},
                {"currentUsage": 2, "usageLimit": 50, "expiresAt": 1_799_000_000}
            ]
        }]}),
        now,
    );
    assert_eq!(limits.len(), 2);
    assert_eq!(limits[1].credits.as_ref().unwrap().limit, 50.);
    assert_eq!(limits[1].resets_at.unwrap().timestamp(), 1_799_000_000);
}

fn console(expires: i64, server: &str) -> (TempDir, Connection) {
    let dir = TempDir::new().unwrap();
    let db = Connection::open(dir.path().join("opencode.db")).unwrap();
    db.execute_batch("CREATE TABLE credential(id TEXT,integration_id TEXT,active INTEGER,time_created INTEGER,time_updated INTEGER,value TEXT)").unwrap();
    db.execute(
        "INSERT INTO credential VALUES('console','opencode',1,1,1,?1)",
        [
            json!({"type":"oauth","access":"console-token","refresh":"r","expires":expires,
                "metadata":{"server":server,"orgID":"org_1"}})
            .to_string(),
        ],
    )
    .unwrap();
    (dir, db)
}

#[test]
fn opencode_console_sign_in_reads_the_workspaces_go_plan() {
    let now = chrono::DateTime::from_timestamp(1_798_000_000, 0).unwrap();
    let later = 1_798_000_100_000;
    let (dir, db) = console(later, "https://opencode.ai/console");
    let homes = [dir.path().to_path_buf()];
    let login = opencode::go_login(&homes, now).unwrap().unwrap();
    assert_eq!(login.token, "console-token");
    assert_eq!(login.workspace.as_deref(), Some("org_1"));
    assert!(!login.expired);
    // A Go key is the more specific login.
    db.execute(
        "INSERT INTO credential VALUES('key','opencode-go',1,1,1,?1)",
        [json!({"type":"key","key":"go-key"}).to_string()],
    )
    .unwrap();
    let login = opencode::go_login(&homes, now).unwrap().unwrap();
    assert_eq!(login.token, "go-key");
    assert_eq!(login.workspace, None);

    let (dir, _db) = console(1_797_000_000_000, "https://console.opencode.ai");
    let login = opencode::go_login(&[dir.path().into()], now).unwrap();
    assert!(login.unwrap().expired);

    for server in [
        "https://opencode.ai.evil.example",
        "http://opencode.ai",
        "https://company.example",
    ] {
        let (dir, _db) = console(later, server);
        assert!(
            opencode::go_login(&[dir.path().into()], now)
                .unwrap()
                .is_none(),
            "{server}"
        );
    }
}

#[test]
fn opencode_plan_names_follow_the_console() {
    for (product, name) in [
        ("go", Some("Go")),
        ("go-plus", Some("Go Plus")),
        ("go-teams", Some("Go Teams")),
        ("other", None),
    ] {
        assert_eq!(opencode::plan(&json!({"product": product})), name);
    }
}
