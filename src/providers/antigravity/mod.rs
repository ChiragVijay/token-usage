//! Antigravity quotas and measured generation history, following OpenUsage's adapters.
mod history;
mod quota;
use crate::model::Provider;
use crate::providers::{http::response, live::LiveData, process};
use anyhow::{Result, bail};
pub use history::{databases, generation, history, history_with_warnings};
use quota::plan;
pub use quota::{legacy, summary};
use reqwest::blocking::Client;
use serde_json::json;
use std::time::{Duration, Instant};

/// Asks the Antigravity app or `agy` that is running on this computer. Google's
/// terms keep its login for its own software, so that login is never read here
/// and no request goes to Google.
pub fn fetch() -> Result<LiveData> {
    // Self-signed certificates are allowed solely for fixed loopback requests.
    let local_client = Client::builder()
        .timeout(Duration::from_secs(2))
        .connect_timeout(Duration::from_secs(1))
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    for server in process::servers() {
        for port in server.ports {
            for scheme in ["https", "http"] {
                if Instant::now() >= deadline {
                    break;
                }
                let call = |method: &str| {
                    response(local_client.post(format!("{scheme}://127.0.0.1:{port}/exa.language_server_pb.LanguageServerService/{method}")).header("Connect-Protocol-Version","1").header("x-codeium-csrf-token",&server.csrf).json(&json!({"metadata":{"ideName":"antigravity","extensionName":"antigravity","ideVersion":"unknown","locale":"en"}})),Provider::Antigravity)
                };
                let quotas = call("RetrieveUserQuotaSummary")
                    .ok()
                    .and_then(|body| summary(&body));
                let status = call("GetUserStatus").ok();
                if let Some(limits) = quotas {
                    return Ok(LiveData {
                        limits,
                        plan: status.as_ref().and_then(plan),
                        ..Default::default()
                    });
                }
                let limits = status
                    .as_ref()
                    .map(legacy)
                    .filter(|limits| !limits.is_empty())
                    .or_else(|| {
                        call("GetCommandModelConfigs")
                            .ok()
                            .map(|body| legacy(&body))
                    })
                    .unwrap_or_default();
                if !limits.is_empty() {
                    return Ok(LiveData {
                        limits,
                        plan: status.as_ref().and_then(plan),
                        ..Default::default()
                    });
                }
            }
        }
    }
    bail!("Antigravity is closed. Open it, then refresh to read its limits.")
}
