//! Go and Zen accounting; verified ChatGPT OAuth calls are attributed to Codex.
mod auth;
mod history;
mod quota;
use crate::providers::{live::LiveData, local};
use anyhow::{Result, bail};
pub use auth::{GoLogin, codex_auth, go_key, go_login};
use chrono::Utc;
pub use history::{codex_history, history};
pub use quota::{limits, plan};
use reqwest::blocking::Client;
use serde_json::Value;
use std::path::PathBuf;

pub(super) fn fingerprint(homes: &[PathBuf]) -> Result<Option<String>> {
    // A Console sign-in renews its token; the workspace stays the same.
    Ok(go_login(homes, Utc::now())?
        .map(|login| crate::providers::history::hash(&login.workspace.unwrap_or(login.token))))
}

pub fn databases(homes: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    for home in homes {
        paths.extend(local::files(home, "opencode", ".db")?);
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub fn fetch(client: &Client, homes: &[PathBuf]) -> Result<LiveData> {
    let Some(login) = go_login(homes, Utc::now())? else {
        return Ok(LiveData {
            limits: vec![],
            plan: None,
            ..Default::default()
        });
    };
    // OpenCode renews this login itself, and a renewal here would sign it out.
    if login.expired {
        bail!("Open OpenCode to renew its login, then refresh");
    }
    let mut request = client
        .get("https://opencode.ai/zen/go/v1/usage")
        .bearer_auth(&login.token)
        .header("Accept", "application/json");
    if let Some(workspace) = &login.workspace {
        request = request.header("x-opencode-org-id", workspace);
    }
    let result = request.send().map_err(|_| {
        anyhow::anyhow!("OpenCode could not be reached. Cached values are retained.")
    })?;
    let status = result.status();
    // A refusal may not carry JSON; its status still says what to do.
    let body = crate::input::json(result, crate::input::RESPONSE_BYTES);
    if status.is_success() && body.is_err() {
        bail!("OpenCode returned an unreadable usage response");
    }
    let body = body.unwrap_or_default();
    if status.as_u16() == 403
        && (login.workspace.is_some()
            || body.pointer("/error/type").and_then(Value::as_str) == Some("EntitlementError"))
    {
        return Ok(LiveData {
            limits: vec![],
            plan: None,
            ..Default::default()
        });
    }
    if matches!(status.as_u16(), 401 | 403) {
        bail!("Sign in to OpenCode Go again, then refresh");
    }
    if !status.is_success() {
        bail!(
            "OpenCode account check returned HTTP {}. Refresh to retry.",
            status.as_u16()
        );
    }
    let limits = limits(&body, Utc::now())?;
    // Only the Console names which Go plan this is.
    let named = login.workspace.as_ref().and_then(|workspace| {
        let status = client
            .get("https://opencode.ai/console/api/go/status")
            .bearer_auth(&login.token)
            .header("Accept", "application/json")
            .header("x-org-id", workspace)
            .send()
            .ok()?
            .error_for_status()
            .ok()?;
        plan(&crate::input::json(status, crate::input::RESPONSE_BYTES).ok()?)
    });
    Ok(LiveData {
        limits,
        plan: Some(named.unwrap_or("Go").into()),
        ..Default::default()
    })
}
