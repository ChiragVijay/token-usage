//! Antigravity quotas and measured generation history, following OpenUsage's adapters.
mod history;
mod quota;
use crate::model::Provider;
use crate::providers::{
    http::response,
    live::LiveData,
    process,
    tool::{self, Tool},
};
use anyhow::{Result, bail};
pub use history::{databases, generation, history, history_with_warnings};
use quota::plan;
pub use quota::{command, legacy, summary};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Google's terms name this command as a way for other programs to use
/// Antigravity. It starts no chat and asks no model.
fn read(program: &Path) -> Option<LiveData> {
    let run = |args: &[&str], seconds| {
        Tool::new(program, Duration::from_secs(seconds))
            .args(args)
            // Only the word "true" keeps its updater from starting.
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .run()
            .ok()
            .filter(|output| output.success)
    };
    let version = tool::version(&run(&["--version"], 10)?.text)?;
    // Its log would keep the address of the account.
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let output = if version >= (1, 5, 22) {
        run(&["--log-file", nowhere, "usage", "--json"], 90)?
    } else {
        let ask = ["-p", "/quota", "--output-format", "json"];
        run(&[&ask[..], &["--log-file", nowhere]].concat(), 90)?
    };
    let limits = command(&serde_json::from_str::<Value>(&output.text).ok()?)?;
    Some(LiveData {
        limits,
        ..Default::default()
    })
}

/// Asks `agy` where it is used, else the Antigravity app that is running on this
/// computer. Google's terms keep the login for its own software, so that login is
/// never read here and no request goes to Google.
pub fn fetch(homes: &[PathBuf]) -> Result<LiveData> {
    // An `agy` that cannot answer takes a long time to say so.
    static FAILED: Mutex<Option<Instant>> = Mutex::new(None);
    let used = homes.iter().any(|home| {
        home.file_name()
            .is_some_and(|name| name == "antigravity-cli")
            && home.is_dir()
    });
    if used && let Some(program) = tool::find("agy", &[]) {
        let mut failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
        if failed.is_none_or(|at| at.elapsed() > Duration::from_secs(15 * 60)) {
            let data = read(&program);
            *failed = data.is_none().then(Instant::now);
            if let Some(data) = data {
                return Ok(data);
            }
        }
    }
    running()
}

fn running() -> Result<LiveData> {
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::providers::tool::script;

    const USAGE: &str = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.25,"reset_time":"2026-12-28T00:00:00Z"},{"id":"gemini-5h","window":"5h","remaining_fraction":0.5,"disabled":true}]}]}}}"#;

    #[test]
    fn limits_come_from_the_command_google_names() {
        let dir = tempfile::tempdir().unwrap();
        for (version, asked) in [
            ("1.5.22", "--log-file /dev/null usage --json true\n"),
            (
                "1.4.0",
                "-p /quota --output-format json --log-file /dev/null true\n",
            ),
        ] {
            let agy = script(
                dir.path(),
                "agy",
                &format!(
                    "[ \"$1\" = --version ] && echo {version} && exit\necho \"$@ $AGY_CLI_DISABLE_AUTO_UPDATE\" > \"$0.asked\"\ncat <<'EOF'\n{USAGE}\nEOF"
                ),
            );
            let limits = read(&agy).unwrap().limits;
            assert_eq!(limits.len(), 1);
            assert_eq!(limits[0].used_percent, 75.);
            let seen = std::fs::read_to_string(dir.path().join("agy.asked")).unwrap();
            assert_eq!(seen, asked);
        }
        let failing = script(dir.path(), "failing", "exit 3");
        assert!(read(&failing).is_none());
    }
}
