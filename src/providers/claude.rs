use super::{
    history::hash,
    http::{expired, keychain, read, response, token, window},
    live::LiveData,
};
use crate::model::{LimitWindow, Provider};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use reqwest::blocking::Client;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn claude_limits(body: &Value) -> Vec<LimitWindow> {
    let mut limits = vec![];
    let weekly = |name: &str| format!("Weekly{}{name}", crate::analytics::separator());
    for (key, label, mins) in [
        ("five_hour", "5-hour session".to_string(), 300),
        ("seven_day", "Weekly".to_string(), 10080),
        ("seven_day_sonnet", weekly("Sonnet"), 10080),
        ("seven_day_opus", weekly("Opus"), 10080),
    ] {
        if let Some(limit) = window(
            &label,
            &body[key]["utilization"],
            &body[key]["resets_at"],
            Some(mins),
        ) {
            limits.push(limit);
        }
    }
    // Weekly caps for one model, like Fable, have no field of their own.
    for data in body["limits"].as_array().into_iter().flatten() {
        if data["kind"] != "weekly_scoped" {
            continue;
        }
        let Some(name) = data
            .pointer("/scope/model/display_name")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let label = weekly(name);
        if limits.iter().any(|held| held.label == label) {
            continue;
        }
        limits.extend(window(
            &label,
            &data["percent"],
            &data["resets_at"],
            Some(10080),
        ));
    }
    limits
}
/// Claude Code names Ultra "max" and tells it apart by its rate-limit tier.
fn plan(login: &Value) -> Option<String> {
    let plan = token(login, "/claudeAiOauth/subscriptionType")?;
    let tier = token(login, "/claudeAiOauth/rateLimitTier").unwrap_or_default();
    Some(if plan == "max" && tier.contains("20x") {
        "ultra".into()
    } else {
        plan
    })
}
/// The Keychain items that can hold a config folder's login. Only the default
/// folder uses the plain name, so another folder never borrows its account.
fn keychain_items(home: &Path, default: &Path, chosen: Option<&Path>) -> Vec<String> {
    let scoped = |path: &Path| {
        format!(
            "Claude Code-credentials-{}",
            &hash(&path.to_string_lossy())[..8]
        )
    };
    let same =
        |path: &Path| path == home || path.canonicalize().is_ok_and(|path| path.as_path() == home);
    let mut items = vec![];
    // Claude Code hashes the folder as it was written in CLAUDE_CONFIG_DIR.
    if let Some(chosen) = chosen.filter(|path| same(path)) {
        items.push(scoped(chosen));
    }
    items.push(scoped(home));
    if same(default) {
        items.push("Claude Code-credentials".into());
    }
    items.dedup();
    items
}
fn valid(login: &Value, now: i64) -> bool {
    login
        .pointer("/claudeAiOauth/expiresAt")
        .and_then(Value::as_i64)
        .is_none_or(|at| at > now)
}
/// The first login that still works, else the first one found.
fn login(homes: &[PathBuf], now: i64, keychain: impl Fn(&str) -> Option<String>) -> Option<Value> {
    let default = dirs::home_dir().unwrap_or_default().join(".claude");
    let chosen = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let mut found = None;
    for home in homes {
        // On a Mac the Keychain holds the live login; a file there is a leftover.
        let logins = keychain_items(home, &default, chosen.as_deref())
            .into_iter()
            .filter_map(|item| serde_json::from_str(&keychain(&item)?).ok())
            .chain(read(&home.join(".credentials.json")));
        for login in logins {
            if token(&login, "/claudeAiOauth/accessToken").is_none() {
                continue;
            }
            if valid(&login, now) {
                return Some(login);
            }
            found.get_or_insert(login);
        }
    }
    found
}
pub fn fetch(client: &Client, homes: &[PathBuf]) -> Result<LiveData> {
    let provider = Provider::Claude;

    let now = Utc::now().timestamp_millis();
    let login = login(homes, now, |item| keychain(item, None));
    // A `claude setup-token` token can run Claude but not read its limits, so it
    // is only worth trying when there is no login.
    let access = match &login {
        Some(login) if !valid(login, now) => bail!("{}", expired(provider)),
        Some(login) => token(login, "/claudeAiOauth/accessToken"),
        None => std::env::var("CLAUDE_CODE_OAUTH_TOKEN")
            .ok()
            .filter(|v| !v.is_empty()),
    }
    .context("Sign in to Claude Code to read subscription limits")?;
    let body = response(
        client
            .get("https://api.anthropic.com/api/oauth/usage")
            .bearer_auth(access)
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("Accept", "application/json"),
        provider,
    )?;
    let limits = claude_limits(&body);
    if limits.is_empty() {
        bail!("This Claude account did not report subscription limits");
    }
    let plan = login.as_ref().and_then(plan);
    Ok(LiveData {
        limits,
        plan,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(access: &str, expires: i64) -> Value {
        json!({"claudeAiOauth":{"accessToken":access,"expiresAt":expires,
            "subscriptionType":"max","rateLimitTier":"default_claude_max_20x"}})
    }

    #[test]
    fn the_keychain_login_beats_a_leftover_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        std::fs::write(
            home.join(".credentials.json"),
            saved("leftover", 5_000).to_string(),
        )
        .unwrap();
        let item = format!(
            "Claude Code-credentials-{}",
            &hash(&home.to_string_lossy())[..8]
        );
        let access = |now, held: Option<Value>| {
            let login = login(std::slice::from_ref(&home), now, |name| {
                // Another folder's account is never offered in its place.
                assert_ne!(name, "Claude Code-credentials");
                (name == item).then(|| held.as_ref().map(Value::to_string))?
            })
            .unwrap();
            token(&login, "/claudeAiOauth/accessToken").unwrap()
        };
        assert_eq!(access(1_000, Some(saved("live", 5_000))), "live");
        assert_eq!(access(1_000, None), "leftover");
        assert_eq!(access(1_000, Some(saved("old", 500))), "leftover");
        assert_eq!(access(9_000, Some(saved("old", 500))), "old");
    }

    #[test]
    fn the_default_folder_also_reads_the_plain_keychain_item() {
        let default = Path::new("/home/person/.claude");
        assert_eq!(
            keychain_items(default, default, None).last().unwrap(),
            "Claude Code-credentials"
        );
        let other = Path::new("/home/person/work");
        assert_eq!(
            keychain_items(other, default, Some(other)),
            [format!(
                "Claude Code-credentials-{}",
                &hash("/home/person/work")[..8]
            )]
        );
    }

    #[test]
    fn ultra_is_told_apart_from_max() {
        let mut login = saved("live", 0);
        assert_eq!(plan(&login).as_deref(), Some("ultra"));
        login["claudeAiOauth"]["rateLimitTier"] = json!("default_claude_max_5x");
        assert_eq!(plan(&login).as_deref(), Some("max"));
        login["claudeAiOauth"]["subscriptionType"] = json!("pro");
        assert_eq!(plan(&login).as_deref(), Some("pro"));
    }
}
