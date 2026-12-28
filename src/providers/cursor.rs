use super::{
    history::{date, hash, token_key, uint},
    http::{Rejected, keychain, read, response, token, window},
    live::LiveData,
};
use crate::model::{LimitWindow, Provider, Tokens, UsageRecord};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

mod auth;

/// Where usage read from the account says it came from. Anything else is a CSV.
pub(super) const ACCOUNT: &str = "Cursor account API";

pub fn cursor_limits(body: &Value) -> Vec<LimitWindow> {
    let duration = period_minutes(body);
    let weekly = duration.is_some_and(|minutes| (6 * 1440..=8 * 1440).contains(&minutes));
    let usage = &body["planUsage"];
    let spent = number(&usage["totalSpend"])
        .or_else(|| number(&usage["used"]))
        .or_else(|| Some(number(&usage["limit"])? - number(&usage["remaining"])?));
    let share = |used: Option<f64>, limit: &Value| {
        Some(used? / number(limit).filter(|limit| *limit > 0.)? * 100.)
    };
    let total = number(&usage["totalPercentUsed"]);
    let auto = number(&usage["autoPercentUsed"])
        .or_else(|| share(number(&usage["autoSpend"]), &usage["autoLimit"]));
    let api = number(&usage["apiPercentUsed"])
        .or_else(|| share(number(&usage["apiSpend"]), &usage["apiLimit"]));
    let team = &body["spendLimitUsage"];
    let team = team["limitType"] == "team" || number(&team["pooledLimit"]).is_some_and(|v| v > 0.);
    // A team seat billed by the dollar reports both model pools, and often the
    // total, as 0% while it spends. Its dollars are the only real reading.
    let pools = auto.is_some_and(|v| v > 0.)
        || api.is_some_and(|v| v > 0.)
        || (auto.is_some() && api.is_some() && spent.unwrap_or(0.) == 0.);
    let dollars = share(spent, &usage["limit"]);
    let (total, auto, api) = match (team, pools) {
        (true, false) => (dollars.or(total), None, None),
        // The seat's old dollar allowance says nothing about its pools.
        (true, true) => (total, auto, api),
        (false, _) => (total.or(dollars), auto, api),
    };
    let label = if weekly { "Weekly" } else { "Monthly" };
    [
        (total, label),
        (auto.filter(|_| !weekly), "Cursor models"),
        (api.filter(|_| !weekly), "Other models"),
    ]
    .into_iter()
    .filter_map(|(percent, label)| {
        window(label, &json!(percent?), &body["billingCycleEnd"], duration)
    })
    .collect()
}

fn period_minutes(body: &Value) -> Option<u64> {
    let start = date(
        &body["billingCycleStart"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| body["billingCycleStart"].to_string()),
    )?;
    let end = date(
        &body["billingCycleEnd"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| body["billingCycleEnd"].to_string()),
    )?;
    u64::try_from((end - start).num_minutes())
        .ok()
        .filter(|v| *v > 0)
}

/// The billing period is independent of the subscription's payment cadence.
/// A legacy account can also have a separate weekly Grok Bot allowance.
fn account_limits(
    current: &Value,
    plan: &Value,
    sand: &Value,
    summary: &Value,
) -> Result<Vec<LimitWindow>> {
    let info = &plan["planInfo"];
    let unified = sand["isUnified"] == true || info["isMerged"] == true;
    let weekly = unified
        || info["includedUsagePeriod"] == "INCLUDED_USAGE_PERIOD_WEEKLY"
        || info["includedUsagePeriod"] == 2
        || period_minutes(current).is_some_and(|m| (6 * 1440..=8 * 1440).contains(&m));
    if weekly {
        let shared = window(
            "Weekly",
            &sand["usagePercent"],
            &sand["nextResetTimestampUtc"],
            Some(10080),
        )
        .filter(|_| unified);
        let current_is_weekly =
            period_minutes(current).is_some_and(|m| (6 * 1440..=8 * 1440).contains(&m));
        // Never project a stale monthly percentage onto a weekly reset.
        let from_current = if current_is_weekly
            || (period_minutes(current).is_none()
                && (info["includedUsagePeriod"] == "INCLUDED_USAGE_PERIOD_WEEKLY"
                    || info["includedUsagePeriod"] == 2))
        {
            let reset = if info["includedUsageResetsAt"].is_null() && current_is_weekly {
                &current["billingCycleEnd"]
            } else {
                &info["includedUsageResetsAt"]
            };
            cursor_limits(current).into_iter().next().map(|mut w| {
                w.label = "Weekly".into();
                w.duration_minutes = Some(10080);
                w.resets_at = window("Weekly", &json!(w.used_percent), reset, Some(10080))
                    .and_then(|w| w.resets_at);
                w
            })
        } else {
            None
        };
        return shared
            .or(from_current)
            .map(|w| vec![w])
            .context("Cursor's weekly allowance is unavailable. Previous results are retained.");
    }
    let mut limits = cursor_limits(current);
    if limits.is_empty() {
        let fallback = json!({
            "billingCycleStart": summary["billingCycleStart"],
            "billingCycleEnd": summary["billingCycleEnd"],
            "planUsage": summary["individualUsage"]["plan"],
        });
        limits = cursor_limits(&fallback);
        if limits.is_empty() {
            for (path, label) in [
                ("/individualUsage/overall", "Monthly"),
                ("/teamUsage/pooled", "Team monthly"),
            ] {
                if let Some(bucket) = summary.pointer(path)
                    && let Some(limit) = number(&bucket["limit"]).filter(|v| *v > 0.)
                    && let Some(used) = number(&bucket["used"])
                    && let Some(w) = window(
                        label,
                        &json!(used / limit * 100.),
                        &summary["billingCycleEnd"],
                        period_minutes(summary),
                    )
                {
                    limits.push(w);
                }
            }
        }
    }
    // Accounts that share a company pool, or have no Grok Bot allowance, still
    // get a percentage here that measures nothing.
    let own_week = sand["usesPooledEnterpriseAllowance"] != true
        && sand["hasNonZeroIncludedLimit"] != false
        && sand["includedLimitZero"] != true;
    if own_week
        && let Some(w) = window(
            "Grok Bot weekly",
            &sand["usagePercent"],
            &sand["nextResetTimestampUtc"],
            Some(10080),
        )
    {
        limits.push(w);
    }
    if limits.is_empty() {
        bail!("Cursor returned an unsupported allowance format. Previous results are retained.");
    }
    Ok(limits)
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|v| v.is_finite() && *v >= 0.)
}

pub fn fetch(client: &Client, homes: &[PathBuf], history: bool) -> Result<LiveData> {
    let chosen = std::env::var("CURSOR_AUTH_TOKEN")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::env::var("CURSOR_ACCESS_TOKEN")
                .ok()
                .filter(|v| !v.is_empty())
        });
    let ask = |login: Login| account(client, login, history);
    // A sign-in given on purpose is the only one used.
    if let Some(access) = chosen {
        return ask(Login::new(access));
    }
    let cli = homes
        .iter()
        .filter_map(|home| token(&read(&home.join("auth.json"))?, "/accessToken"))
        .map(Login::new);
    first_accepted(cli, || cursor_desktop_login(homes), ask)
}

/// Asks with each command-line sign-in, then with the desktop app's. The command
/// line keeps its file after the sign-in expires, also when only the app is used.
fn first_accepted<T>(
    cli: impl Iterator<Item = Login>,
    desktop: impl FnOnce() -> Result<Option<Login>>,
    ask: impl Fn(Login) -> Result<T>,
) -> Result<T> {
    let mut rejected = None;
    for login in cli {
        match ask(login) {
            Err(error) if error.is::<Rejected>() => rejected = Some(error),
            result => return result,
        }
    }
    match (desktop(), rejected) {
        (Ok(Some(login)), _) => ask(login),
        (_, Some(error)) => Err(error),
        (Err(error), None) => Err(error),
        (Ok(None), None) => bail!("Sign in to Cursor CLI, or import a usage CSV"),
    }
}

/// The limits, and the history if wanted, of one signed-in account.
fn account(client: &Client, login: Login, history: bool) -> Result<LiveData> {
    let provider = Provider::Cursor;
    let Login { access, subject } = login;
    let rpc = |method: &str| {
        response(
            client
                .post(format!(
                    "https://api2.cursor.sh/aiserver.v1.DashboardService/{method}"
                ))
                .bearer_auth(&access)
                .header("connect-protocol-version", "1")
                .header("x-cursor-client-type", "cli")
                .json(&json!({})),
            provider,
        )
    };
    let (current, plan, sand) = std::thread::scope(|scope| {
        let current = scope.spawn(|| rpc("GetCurrentPeriodUsage"));
        let plan = scope.spawn(|| rpc("GetPlanInfo"));
        let sand = scope.spawn(|| rpc("GetSandUsageStatus"));
        (
            current.join().unwrap(),
            plan.join().unwrap(),
            sand.join().unwrap(),
        )
    });
    let body = current.as_ref().ok().cloned().unwrap_or(Value::Null);
    let plan = plan.unwrap_or(Value::Null);
    let sand = sand.unwrap_or(Value::Null);
    let summary =
        if cursor_limits(&body).is_empty() || body["spendLimitUsage"]["limitType"] == "team" {
            session_cookie(&access, subject.as_deref())
                .ok()
                .and_then(|(cookie, _)| {
                    response(
                        client
                            .get("https://cursor.com/api/usage-summary")
                            .header("Cookie", cookie),
                        provider,
                    )
                    .ok()
                })
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
    let limits = account_limits(&body, &plan, &sand, &summary)
        .map_err(|error| current.err().unwrap_or(error))?;
    // The history is a separate service. When it fails, the limits still stand.
    let (records, history_error) = if history {
        match cursor_history(client, &access, subject.as_deref()) {
            Ok(records) => (records, None),
            Err(error) => (vec![], Some(format!("Cursor history: {error}"))),
        }
    } else {
        Default::default()
    };
    Ok(LiveData {
        limits,
        plan: plan_name(&sand, &plan, &body, &summary),
        records,
        history_error,
        checked_at: None,
        account: subject.as_deref().map(hash),
    })
}
fn plan_name(sand: &Value, plan: &Value, body: &Value, summary: &Value) -> Option<String> {
    // Company seats can carry a personal plan name beside their real one.
    let company = token(summary, "/membershipType")
        .filter(|plan| matches!(plan.to_ascii_lowercase().as_str(), "enterprise" | "team"));
    token(sand, "/cursorPlanName")
        .filter(|_| sand["isUnified"] == true)
        .or(company)
        .or_else(|| token(plan, "/planInfo/planName"))
        .or_else(|| token(body, "/membershipType"))
        .or_else(|| token(body, "/plan"))
        .or_else(|| token(summary, "/membershipType"))
}
/// `subject` is the account, as "issuer|user".
struct Login {
    access: String,
    subject: Option<String>,
}
impl Login {
    fn new(access: String) -> Self {
        Self {
            subject: subject(&access),
            access,
        }
    }
}
fn subject(access: &str) -> Option<String> {
    let claims: Value = access
        .split('.')
        .nth(1)
        .and_then(|data| URL_SAFE_NO_PAD.decode(data).ok())
        .and_then(|data| serde_json::from_slice(&data).ok())?;
    token(&claims, "/sub")
}
fn cursor_desktop_login(homes: &[PathBuf]) -> Result<Option<Login>> {
    let mut decode_error = None;
    for home in homes {
        let path = home.join("User/globalStorage/state.vscdb");
        if !path.exists() {
            continue;
        }
        if let Ok(connection) =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            && let Ok(value) = connection.query_row(
                "SELECT value FROM ItemTable WHERE key='cursorAuth/accessToken'",
                [],
                |row| row.get::<_, String>(0),
            )
        {
            match auth::decode(&value, home) {
                Ok(access) if !access.is_empty() => {
                    // Cursor 3.27 logins no longer name their account themselves.
                    let subject = subject(&access).or_else(|| {
                        let profile: String = connection
                            .query_row(
                                "SELECT value FROM ItemTable WHERE key='cursorAuth/cachedScopedProfile'",
                                [],
                                |row| row.get(0),
                            )
                            .ok()?;
                        token(&serde_json::from_str(&profile).ok()?, "/authId")
                    });
                    return Ok(Some(Login { access, subject }));
                }
                Ok(_) => {}
                Err(error) => decode_error = Some(error),
            }
        }
    }
    if let Some(access) = keychain("cursor-access-token", Some("cursor-user")) {
        return Ok(Some(Login::new(access)));
    }
    match decode_error {
        Some(error) => Err(error),
        None => Ok(None),
    }
}
fn session_cookie(access: &str, subject: Option<&str>) -> Result<(String, String)> {
    let subject = subject.context("Cursor login did not identify an account")?;
    let user = subject.rsplit('|').next().unwrap_or(subject);
    let cookie = format!(
        "WorkosCursorSessionToken={}",
        urlencoding::encode(&format!("{user}::{access}"))
    );
    Ok((cookie, hash(subject)))
}
/// One page of history. An account or page with no events leaves the list out.
fn events(body: &Value) -> Result<&[Value]> {
    match &body["usageEventsDisplay"] {
        Value::Array(events) => Ok(events),
        Value::Null if body.is_object() => Ok(&[]),
        _ => bail!("Cursor returned an unsupported history format"),
    }
}
fn cursor_history(
    client: &Client,
    access: &str,
    subject: Option<&str>,
) -> Result<Vec<UsageRecord>> {
    let (cookie, account) = session_cookie(access, subject)?;
    let now = Utc::now();
    let since = now - chrono::Duration::days(90);
    let mut events = vec![];
    let mut completed = false;
    let mut expected = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    for page in 1..=1000 {
        if Instant::now() >= deadline {
            bail!("Cursor history timed out. Previous results are retained.");
        }
        let body = response(client.post("https://cursor.com/api/dashboard/get-filtered-usage-events").header("Origin","https://cursor.com").header("Cookie",&cookie).json(&json!({"page":page,"pageSize":1000,"startDate":since.timestamp_millis().to_string(),"endDate":now.timestamp_millis().to_string()})),Provider::Cursor)?;
        let batch = self::events(&body)?;
        if let Some(total) = body["totalUsageEventsCount"].as_u64() {
            if expected.is_some_and(|old| old != total) {
                bail!("Cursor history changed during refresh. Refresh to retry.");
            }
            expected = Some(total);
        }
        events.extend(batch.iter().cloned());
        if batch.len() < 1000 {
            completed = true;
            break;
        }
    }
    if !completed || expected.is_some_and(|total| total != events.len() as u64) {
        bail!("Cursor returned incomplete history. Previous results are retained.");
    }
    parse_cursor_events(&events, &account)
}
pub fn parse_cursor_events(events: &[Value], account: &str) -> Result<Vec<UsageRecord>> {
    let mut records = vec![];
    let mut occurrences = HashMap::new();
    for event in events {
        let usage = &event["tokenUsage"];
        if !usage.is_object() {
            continue;
        }
        let stamp = event["timestamp"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| event["timestamp"].to_string());
        let timestamp = date(&stamp).context("Cursor returned an invalid timestamp")?;
        let model = event["model"]
            .as_str()
            .context("Cursor returned an unnamed model")?
            .to_owned();
        let tokens = Tokens {
            input: uint(&usage["inputTokens"]),
            output: uint(&usage["outputTokens"]),
            cache_read: uint(&usage["cacheReadTokens"]),
            cache_write: uint(&usage["cacheWriteTokens"]),
            cache_write_1h: 0,
        };
        let reported_cost = number(&usage["totalCents"]).map(|cost| cost / 100.0);
        let key = hash(&format!(
            "{account}:{timestamp}:{model}:{}:{reported_cost:?}",
            token_key(&tokens)
        ));
        let occurrence = occurrences.entry(key.clone()).or_insert(0);
        let id = format!("{key}:{occurrence}");
        *occurrence += 1;
        records.push(UsageRecord {
            id,
            provider: Provider::Cursor,
            timestamp,
            model,
            session: event["conversationId"].as_str().unwrap_or("").into(),
            project: "Cursor account".into(),
            tokens,
            speed: None,
            reported_cost,
            source: ACCOUNT.into(),
        });
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_command_line_sign_in_gives_way_to_the_app() {
        let login = |name: &str| Login::new(name.into());
        let ask = |login: Login| match login.access.as_str() {
            "expired" => bail!(Rejected(Provider::Cursor)),
            "offline" => bail!("Cursor could not be reached."),
            _ => Ok(login.access),
        };
        let run = |cli: &[&str], desktop: Result<Option<Login>>| {
            let cli = cli.iter().map(|name| login(name)).collect::<Vec<_>>();
            first_accepted(cli.into_iter(), || desktop, ask).map_err(|error| error.to_string())
        };
        assert_eq!(run(&["cli"], Ok(Some(login("app")))).unwrap(), "cli");
        assert_eq!(run(&["expired"], Ok(Some(login("app")))).unwrap(), "app");
        assert_eq!(run(&[], Ok(Some(login("app")))).unwrap(), "app");
        // Only a refusal moves on; a lost connection says nothing about the sign-in.
        assert!(run(&["offline"], Ok(Some(login("app")))).is_err());
        let again = "Sign in to Cursor again, then refresh";
        assert_eq!(run(&["expired"], Ok(None)).unwrap_err(), again);
        assert_eq!(
            run(&["expired"], Err(anyhow::anyhow!("unreadable"))).unwrap_err(),
            again
        );
        assert_eq!(
            run(&[], Err(anyhow::anyhow!("unreadable"))).unwrap_err(),
            "unreadable"
        );
    }

    fn monthly() -> Value {
        json!({"billingCycleStart":"2026-10-01T00:00:00Z","billingCycleEnd":"2026-11-01T00:00:00Z",
            "planUsage":{"totalPercentUsed":100,"autoPercentUsed":62.86,"apiPercentUsed":0}})
    }

    #[test]
    fn unified_weekly_pool_replaces_stale_monthly_and_api_allowances() {
        let sand = json!({"isUnified":true,"usagePercent":10.20585,"cursorPlanName":"Premium",
            "currentPeriodStart":"2026-10-15T10:27:36.178Z","nextResetTimestampUtc":"2026-10-22T10:27:36.178Z"});
        let limits = account_limits(&monthly(), &Value::Null, &sand, &monthly()).unwrap();
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].label, "Weekly");
        assert_eq!(limits[0].used_percent, 10.20585);
        assert_eq!(limits[0].duration_minutes, Some(10080));
        assert_eq!(limits[0].resets_at, date("2026-10-22T10:27:36.178Z"));
    }

    #[test]
    fn legacy_accounts_keep_monthly_pools_and_separate_grok_bot_week() {
        let sand =
            json!({"isUnified":false,"usagePercent":8,"nextResetTimestampUtc":"1792664856178"});
        let limits = account_limits(&monthly(), &Value::Null, &sand, &Value::Null).unwrap();
        assert_eq!(
            limits.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(),
            [
                "Monthly",
                "Cursor models",
                "Other models",
                "Grok Bot weekly"
            ]
        );
        assert_eq!(limits[0].duration_minutes, Some(31 * 1440));
        assert_ne!(limits[0].resets_at, limits[3].resets_at);
    }

    #[test]
    fn weekly_rpc_period_works_without_optional_endpoints() {
        let current = json!({"billingCycleStart":"1792060056178","billingCycleEnd":"1792664856178",
            "planUsage":{"totalPercentUsed":42,"autoPercentUsed":42,"apiPercentUsed":0}});
        let limits = account_limits(&current, &Value::Null, &Value::Null, &Value::Null).unwrap();
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].label, "Weekly");
        assert_eq!(limits[0].resets_at, date("1792664856178"));
    }

    #[test]
    fn plan_period_is_used_when_cycle_start_is_missing() {
        for period in [json!(2), json!("INCLUDED_USAGE_PERIOD_WEEKLY")] {
            let plan = json!({"planInfo":{"includedUsagePeriod":period,"includedUsageResetsAt":"1792664856178"}});
            let current = json!({"planUsage":{"totalPercentUsed":25}});
            let limits = account_limits(&current, &plan, &Value::Null, &Value::Null).unwrap();
            assert_eq!(limits[0].label, "Weekly");
            assert_eq!(limits[0].resets_at, date("1792664856178"));
        }
    }

    #[test]
    fn unified_accounts_never_fall_back_to_a_stale_monthly_percentage() {
        assert!(
            account_limits(
                &monthly(),
                &Value::Null,
                &json!({"isUnified":true}),
                &monthly()
            )
            .is_err()
        );
        assert!(account_limits(&Value::Null, &Value::Null, &Value::Null, &Value::Null).is_err());
        assert!(account_limits(&Value::Null, &Value::Null, &Value::Null, &json!([])).is_err());
    }

    #[test]
    fn weekly_plan_without_allowance_reset_never_uses_payment_renewal() {
        let current = json!({"billingCycleEnd":"2026-11-30T00:00:00Z",
            "planUsage":{"totalPercentUsed":25}});
        let plan = json!({"planInfo":{"includedUsagePeriod":"INCLUDED_USAGE_PERIOD_WEEKLY"}});
        let limits = account_limits(&current, &plan, &Value::Null, &Value::Null).unwrap();
        assert_eq!(limits[0].label, "Weekly");
        assert_eq!(limits[0].resets_at, None);
    }

    #[test]
    fn unreadable_desktop_login_does_not_hide_another_profile() {
        let root = tempfile::tempdir().unwrap();
        let homes = [root.path().join("first"), root.path().join("second")];
        for (home, value) in homes
            .iter()
            .zip(["cursor-safe-storage:v2:secret", "test-token"])
        {
            std::fs::create_dir_all(home.join("User/globalStorage")).unwrap();
            let connection =
                rusqlite::Connection::open(home.join("User/globalStorage/state.vscdb")).unwrap();
            connection
                .execute("CREATE TABLE ItemTable (key TEXT, value TEXT)", [])
                .unwrap();
            connection
                .execute(
                    "INSERT INTO ItemTable VALUES ('cursorAuth/accessToken', ?1)",
                    [value],
                )
                .unwrap();
        }
        assert_eq!(
            cursor_desktop_login(&homes).unwrap().unwrap().access,
            "test-token"
        );
    }

    #[test]
    fn a_login_that_hides_its_account_uses_the_saved_profile() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("User/globalStorage");
        std::fs::create_dir_all(&storage).unwrap();
        let connection = rusqlite::Connection::open(storage.join("state.vscdb")).unwrap();
        connection
            .execute_batch(
                r#"CREATE TABLE ItemTable (key TEXT, value TEXT);
                INSERT INTO ItemTable VALUES ('cursorAuth/accessToken','curs_opaque');
                INSERT INTO ItemTable VALUES ('cursorAuth/cachedScopedProfile','{"authId":"grok|user_1"}');"#,
            )
            .unwrap();
        let login = cursor_desktop_login(&[dir.path().into()]).unwrap().unwrap();
        let (cookie, account) = session_cookie(&login.access, login.subject.as_deref()).unwrap();
        assert_eq!(cookie, "WorkosCursorSessionToken=user_1%3A%3Acurs_opaque");
        // The same account keeps the same history whichever login names it.
        let claims = URL_SAFE_NO_PAD.encode(json!({"sub":"grok|user_1"}).to_string());
        let jwt = format!("header.{claims}.signature");
        let named = session_cookie(&jwt, subject(&jwt).as_deref()).unwrap();
        assert_eq!(account, named.1);
        assert!(session_cookie("curs_opaque", None).is_err());
    }

    #[test]
    fn an_account_without_events_has_an_empty_history_not_a_failed_one() {
        assert!(events(&json!({})).unwrap().is_empty());
        assert!(
            events(&json!({"totalUsageEventsCount":0}))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            events(&json!({"usageEventsDisplay":[{}]})).unwrap().len(),
            1
        );
        assert!(events(&json!({"usageEventsDisplay":"no"})).is_err());
        assert!(events(&json!("maintenance")).is_err());
    }

    #[test]
    fn dollar_billed_team_seats_do_not_read_as_unused() {
        let seat = json!({"spendLimitUsage":{"limitType":"team"},
            "planUsage":{"totalPercentUsed":0,"autoPercentUsed":0,"apiPercentUsed":0,"totalSpend":1500,"limit":2000}});
        let limits = cursor_limits(&seat);
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].used_percent, 75.);
        // With real pools, the old $20 allowance must not become a total.
        let pooled = json!({"spendLimitUsage":{"pooledLimit":50000},
            "planUsage":{"autoPercentUsed":12,"apiPercentUsed":0,"totalSpend":1500,"limit":2000}});
        assert_eq!(
            cursor_limits(&pooled)
                .iter()
                .map(|w| w.label.as_str())
                .collect::<Vec<_>>(),
            ["Cursor models", "Other models"]
        );
        let remaining = json!({"planUsage":{"limit":2000,"remaining":500}});
        assert_eq!(cursor_limits(&remaining)[0].used_percent, 75.);
    }

    #[test]
    fn grok_bot_week_shows_only_for_accounts_that_have_one() {
        for flag in [
            json!({"usesPooledEnterpriseAllowance":true}),
            json!({"hasNonZeroIncludedLimit":false}),
            json!({"includedLimitZero":true}),
        ] {
            let mut sand = json!({"usagePercent":0,"nextResetTimestampUtc":"1792664856178"});
            sand.as_object_mut()
                .unwrap()
                .extend(flag.as_object().unwrap().clone());
            let limits = account_limits(&monthly(), &Value::Null, &sand, &Value::Null).unwrap();
            assert!(limits.iter().all(|w| w.label != "Grok Bot weekly"));
        }
    }

    #[test]
    fn merged_plans_use_the_shared_week() {
        let plan = json!({"planInfo":{"isMerged":true}});
        let sand = json!({"usagePercent":30,"nextResetTimestampUtc":"1792664856178"});
        let limits = account_limits(&monthly(), &plan, &sand, &Value::Null).unwrap();
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].label, "Weekly");
        assert_eq!(limits[0].used_percent, 30.);
    }

    #[test]
    fn company_seats_are_not_named_after_a_personal_plan() {
        let plan = json!({"planInfo":{"planName":"Pro"}});
        let name = |summary: Value| plan_name(&Value::Null, &plan, &Value::Null, &summary);
        assert_eq!(
            name(json!({"membershipType":"enterprise"})).as_deref(),
            Some("enterprise")
        );
        assert_eq!(
            name(json!({"membershipType":"free"})).as_deref(),
            Some("Pro")
        );
    }

    #[test]
    fn team_summary_and_dollar_amounts_supply_missing_percentages() {
        let summary = json!({"billingCycleEnd":"2026-11-01T00:00:00Z",
            "individualUsage":{"overall":{"used":71,"limit":10000}}});
        let limits = account_limits(&Value::Null, &Value::Null, &Value::Null, &summary).unwrap();
        assert!((limits[0].used_percent - 0.71).abs() < 1e-9);
        let current = json!({"planUsage":{"totalSpend":"250","limit":"1000","autoSpend":100,"autoLimit":500}});
        let limits = cursor_limits(&current);
        assert_eq!(limits[0].used_percent, 25.);
        assert_eq!(limits[1].used_percent, 20.);
    }

    #[test]
    fn reported_fractional_cents_and_token_strings_preserve_models_and_duplicates() {
        let event = json!({"timestamp":"1792060056178","model":"composer-2.5-fast",
            "tokenUsage":{"inputTokens":"1000","outputTokens":200,"cacheReadTokens":"500","cacheWriteTokens":0,"totalCents":"12.345"}});
        let records = parse_cursor_events(&[event.clone(), event], "test-account").unwrap();
        assert_eq!(records.len(), 2);
        assert_ne!(records[0].id, records[1].id);
        assert_eq!(records[0].tokens.total(), 1700);
        assert_eq!(records[0].model, "composer-2.5-fast");
        assert!((records[0].reported_cost.unwrap() - 0.12345).abs() < 1e-9);
        assert_eq!(
            crate::analytics::record_cost(&records[0]),
            Some((0.12345, false))
        );
        for (cost, expected) in [
            (json!(0), Some(0.)),
            (json!(-1), None),
            (json!("NaN"), None),
            (Value::Null, None),
        ] {
            let event = json!({"timestamp":"1792060056178","model":"unlisted-model","tokenUsage":{"totalCents":cost}});
            assert_eq!(
                parse_cursor_events(&[event], "test").unwrap()[0].reported_cost,
                expected
            );
        }
    }
}
