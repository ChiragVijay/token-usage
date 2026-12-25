use super::{
    history::hash,
    http::{keychain, read, response, token, window},
    live::LiveData,
};
use crate::model::{LimitWindow, Provider};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn codex_limits(body: &Value) -> Vec<LimitWindow> {
    let bucket = body
        .pointer("/rateLimitsByLimitId/codex")
        .or_else(|| body.get("rateLimits"))
        .unwrap_or(&body["rate_limit"]);
    let mut limits = vec![];
    for (snake, camel, fallback) in [
        ("primary_window", "primary", 300),
        ("secondary_window", "secondary", 10080),
    ] {
        let data = bucket
            .get(snake)
            .or_else(|| bucket.get(camel))
            .unwrap_or(&Value::Null);
        let mins = data["windowDurationMins"]
            .as_u64()
            .or_else(|| data["limit_window_seconds"].as_u64().map(|v| v / 60))
            .unwrap_or(fallback);
        let label = if mins >= 43200 {
            "Monthly"
        } else if mins >= 10080 {
            "Weekly"
        } else {
            "Session"
        };
        if let Some(mut limit) = window(
            label,
            data.get("used_percent").unwrap_or(&data["usedPercent"]),
            data.get("reset_at").unwrap_or(&data["resetsAt"]),
            Some(mins),
        ) {
            if limit.resets_at.is_none()
                && let Some(seconds) = data["reset_after_seconds"]
                    .as_i64()
                    .filter(|seconds| (1..=31_622_400).contains(seconds))
            {
                limit.resets_at = Some(Utc::now() + chrono::Duration::seconds(seconds));
            }
            limits.push(limit);
        }
    }
    limits
}
/// OpenAI's internal plan keys, as its own pages name them.
pub fn codex_plan(key: &str) -> String {
    match key {
        "prolite" => "Pro 100",
        "pro" => "Pro 200",
        "promax" => "Pro 500",
        "self_serve_business_prolite" => "Business Premium",
        "self_serve_business_usage_based" => "Business",
        "enterprise_cbp_usage_based" => "Enterprise",
        key => key,
    }
    .into()
}
/// Codex keeps its login in the Keychain when it is set up to.
fn keychain_login(home: &Path) -> Option<Value> {
    let key = hash(&home.to_string_lossy());
    let raw = keychain("Codex Auth", Some(&format!("cli|{}", &key[..16])))?;
    serde_json::from_str(&raw).ok()
}
/// A ChatGPT login saved by OpenCode, in the shape Codex stores its own.
fn opencode_login(auth: Value) -> Value {
    let account = token(&auth, "/accountId").or_else(|| token(&auth, "/metadata/accountID"));
    json!({"tokens":{"access_token":auth["access"],"account_id":account}})
}
pub fn fetch(client: &Client, homes: &[PathBuf]) -> Result<LiveData> {
    let provider = Provider::Codex;

    let auth = homes
        .iter()
        .filter_map(|home| read(&home.join("auth.json")).or_else(|| keychain_login(home)))
        .find(|auth| token(auth, "/tokens/access_token").is_some())
        .or_else(|| {
            super::opencode::codex_auth(homes)
                .ok()
                .flatten()
                .map(opencode_login)
        })
        .context("Sign in with `codex login` to read ChatGPT limits")?;
    let access = token(&auth, "/tokens/access_token")
        .context("An API-key login does not include ChatGPT subscription limits")?;
    let mut request = client
        .get("https://chatgpt.com/backend-api/wham/usage")
        .bearer_auth(&access)
        .header("Accept", "application/json");
    if let Some(account) = token(&auth, "/tokens/account_id") {
        request = request.header("ChatGPT-Account-Id", account);
    }
    let body = response(request, provider)?;
    let limits = codex_limits(&body);
    if limits.is_empty() {
        bail!("This ChatGPT account did not report subscription limits");
    }
    Ok(LiveData {
        limits,
        plan: token(&body, "/plan_type").map(|plan| codex_plan(&plan)),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_logins_name_their_account_in_either_format() {
        for auth in [
            json!({"access":"token","accountId":"account"}),
            json!({"access":"token","metadata":{"accountID":"account"}}),
        ] {
            let login = opencode_login(auth);
            assert_eq!(
                token(&login, "/tokens/account_id").as_deref(),
                Some("account")
            );
            assert_eq!(
                token(&login, "/tokens/access_token").as_deref(),
                Some("token")
            );
        }
        assert!(
            token(
                &opencode_login(json!({"access":"token"})),
                "/tokens/account_id"
            )
            .is_none()
        );
    }
}
