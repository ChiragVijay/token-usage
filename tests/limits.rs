//! What each account's limits read as, on answers shaped like the real ones.
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;
use token_usage::providers::{antigravity, history, kiro, live, opencode};

#[test]
fn claude_weekly_caps_for_one_model_are_shown_once() {
    let limits = live::claude_limits(&json!({
        "limits": [
            {"kind": "session", "percent": 10, "resets_at": null},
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
            ("5-hour session", 10.),
            ("Weekly", 40.),
            (format!("Weekly{sep}Fable").as_str(), 72.),
            (format!("Weekly{sep}Opus").as_str(), 55.)
        ]
    );
    assert!(limits[2].resets_at.is_some());
}

#[test]
fn a_chatgpt_reset_of_zero_is_no_reset() {
    let limits = live::codex_limits(&json!({"rateLimits": {
        "primary": {"usedPercent": 30, "windowDurationMins": 10080, "resetsAt": 0},
        "secondary": null
    }}));
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].label, "Weekly");
    assert_eq!(limits[0].resets_at, None);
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
    let limits = antigravity::limits(&json!({"status": "SUCCESS", "command": {"data": {"groups": [{"buckets": [
        {"id": "gemini-5h", "remaining_fraction": 1, "disabled": true},
        {"id": "gemini-weekly", "remaining_fraction": 0.25, "reset_time": "1970-01-01T00:00:00Z"},
        {"id": "gemini-argon-wtu-weekly", "remaining_fraction": 0.5, "reset_time": "2026-12-28T00:00:00Z"}
    ]}]}}}))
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

#[test]
fn only_a_go_key_is_sent_to_opencode() {
    let dir = TempDir::new().unwrap();
    let db = Connection::open(dir.path().join("opencode.db")).unwrap();
    db.execute_batch("CREATE TABLE credential(id TEXT,integration_id TEXT,active INTEGER,time_created INTEGER,time_updated INTEGER,value TEXT)").unwrap();
    let add = |name: &str, value: serde_json::Value| {
        db.execute(
            "INSERT INTO credential VALUES(?1,?1,1,1,1,?2)",
            [name, &value.to_string()],
        )
        .unwrap();
    };
    // OpenCode offers its usage address for Go keys, not for its own sign-in.
    add(
        "opencode",
        json!({"type":"oauth","access":"console-token","metadata":{"orgID":"org_1"}}),
    );
    let homes = [dir.path().to_path_buf()];
    assert_eq!(opencode::go_key(&homes).unwrap(), None);
    add("opencode-go", json!({"type":"key","key":"go-key"}));
    assert_eq!(opencode::go_key(&homes).unwrap().as_deref(), Some("go-key"));
}

#[test]
fn kiros_own_report_reads_as_credits() {
    let now = chrono::DateTime::from_timestamp(1_798_200_000, 0).unwrap();
    // Dec 25, 2026. The frame, colors and short dates come from older versions.
    let framed = "\u{1b}[1m┃            | KIRO FREE      ┃\u{1b}[0m\n┃ Monthly credits: ┃\n┃ ████ 25% (resets on 01/01) ┃\n┃ (12.50 of 50 covered in plan) ┃\n┃ Bonus credits: ┃\n┃ 1.5/100 credits used, expires in 88 days ┃\n";
    let current = "Estimated Usage | resets on 2027-01-01 | KIRO POWER\nBonus credits\nlaunch2026: 2,505.18/4,000 credits used, expires in 26 days\nCredits (1,234.5 of 10,000 covered in plan), 12.3%\n";
    for (text, plan, used, limit, bonus) in [
        (framed, "KIRO FREE", 12.5, 50., 100.),
        (current, "KIRO POWER", 1234.5, 10000., 4000.),
    ] {
        let data = kiro::report(text, now).unwrap();
        assert_eq!(data.plan.as_deref(), Some(plan));
        let credits = data.limits[0].credits.as_ref().unwrap();
        assert_eq!((credits.used, credits.limit), (used, limit));
        assert_eq!(
            data.limits[0].resets_at.unwrap().to_rfc3339(),
            "2027-01-01T00:00:00+00:00"
        );
        assert_eq!(data.limits[0].duration_minutes, Some(31 * 1440));
        assert_eq!(data.limits[1].label, "Bonus credits");
        assert_eq!(data.limits[1].credits.as_ref().unwrap().limit, bonus);
        assert!(data.limits[1].resets_at.unwrap() > now);
    }
    // A company that shares its credits sets no limit of one's own.
    let shared = kiro::report("KIRO POWER | x\nCredits (0.22 used)\n", now).unwrap();
    assert!(shared.limits.is_empty());
    // Some versions leave the numbers out, and a model's answer has none.
    assert!(kiro::report("Plan: KIRO POWER | 1 usage breakdowns", now).is_none());
    assert!(kiro::report("I can't look up your usage from here.", now).is_none());
}

#[test]
fn an_opencode_month_is_as_long_as_its_calendar_month() {
    use token_usage::runway::{Forecast, forecast};
    let at = |text: &str| history::date(text).unwrap();
    // Four days into a 31-day billing month, 12% used: 93% by its end.
    let now = at("2026-12-16T09:00:00Z");
    let window = |percent: u64| json!({"percent":percent,"resetsAt":"2027-01-12T09:00:00Z"});
    let body = json!({"usage":{"rolling":window(0),"weekly":window(0),"monthly":window(12)}});
    let limits = opencode::limits(&body, now).unwrap();
    assert_eq!(limits[2].duration_minutes, Some(31 * 24 * 60));
    assert_eq!(forecast(&limits[2], now), Forecast::Lasts);
}
