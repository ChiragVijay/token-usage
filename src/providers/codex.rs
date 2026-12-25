//! Codex reads its own limits. This app asks the app server that OpenAI gives
//! other programs, and never reads the login.
use super::{
    http::{token, window},
    live::LiveData,
    tool::{self, SignedOut, Tool},
};
use crate::model::LimitWindow;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub fn codex_limits(body: &Value) -> Vec<LimitWindow> {
    let bucket = body
        .pointer("/rateLimitsByLimitId/codex")
        .unwrap_or(&body["rateLimits"]);
    let mut limits = vec![];
    for (name, fallback) in [("primary", 300), ("secondary", 10080)] {
        let data = &bucket[name];
        let mins = data["windowDurationMins"].as_u64().unwrap_or(fallback);
        let label = if mins >= 43200 {
            "Monthly"
        } else if mins >= 10080 {
            "Weekly"
        } else {
            "Session"
        };
        limits.extend(window(
            label,
            &data["usedPercent"],
            &data["resetsAt"],
            Some(mins),
        ));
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
/// The copies of Codex that come inside OpenAI's own Mac apps.
fn bundled() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    let home = dirs::home_dir().unwrap_or_default();
    [home.join("Applications"), "/Applications".into()]
        .iter()
        .flat_map(|root| {
            [
                "ChatGPT.app/Contents/Resources/codex",
                "ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
                "Codex.app/Contents/Resources/codex",
            ]
            .map(|path| root.join(path))
        })
        .collect()
}
fn read(program: &Path, home: &Path) -> Result<LiveData> {
    let request = [
        json!({"id":1,"method":"initialize","params":{"clientInfo":{
            "name":"token_usage","title":"Token Usage","version":env!("CARGO_PKG_VERSION")}}}),
        json!({"method":"initialized"}),
        json!({"id":2,"method":"account/rateLimits/read"}),
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let answer = |line: &str| {
        serde_json::from_str::<Value>(line)
            .ok()
            .filter(|line| line["id"] == 2)
    };
    let output = Tool::new(program, Duration::from_secs(45))
        .args(&["app-server"])
        .env("CODEX_HOME", home)
        .input(request)
        .until(|line| answer(line).is_some())?;
    let Some(body) = output.text.lines().find_map(answer) else {
        bail!("Codex could not read its limits just now. Refresh to try again.");
    };
    if let Some(error) = body.get("error") {
        let message = error["message"].as_str().unwrap_or_default();
        if message.contains("authentication required") {
            bail!(SignedOut(
                "Sign in with `codex login` to read ChatGPT limits"
            ));
        }
        // An older Codex does not know the question.
        if error["code"] == -32601 || message.contains("unknown variant") {
            bail!("Update the Codex command-line tool to read its limits.");
        }
        bail!("Codex could not read its limits just now. Refresh to try again.");
    }
    let body = &body["result"];
    let limits = codex_limits(body);
    if limits.is_empty() {
        bail!("This ChatGPT account did not report subscription limits");
    }
    Ok(LiveData {
        limits,
        plan: token(body, "/rateLimitsByLimitId/codex/planType")
            .or_else(|| token(body, "/rateLimits/planType"))
            .map(|plan| codex_plan(&plan)),
        ..Default::default()
    })
}
pub fn fetch(homes: &[PathBuf]) -> Result<LiveData> {
    let Some(program) = tool::find("codex", &bundled()) else {
        bail!("Install the Codex command-line tool to read its limits.");
    };
    // Codex refuses a home folder that is not there.
    if !homes.iter().any(|home| home.is_dir()) {
        bail!(SignedOut(
            "Sign in with `codex login` to read ChatGPT limits"
        ));
    }
    tool::first_signed_in(homes, |home| {
        if !home.is_dir() {
            bail!(SignedOut(
                "Sign in with `codex login` to read ChatGPT limits"
            ));
        }
        read(&program, home)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::providers::tool::script;

    fn answering(folder: &Path, name: &str, answer: &str) -> PathBuf {
        script(
            folder,
            name,
            &format!(
                "echo \"$1 $CODEX_HOME\" > \"$0.asked\"\nread hello\necho \"$hello\" >> \"$0.asked\"\necho '{{\"id\":1,\"result\":{{}}}}'\nread ready\nread question\necho '{{\"method\":\"note\"}}'\necho '{answer}'\nread more"
            ),
        )
    }

    #[test]
    fn limits_come_from_codexs_own_app_server() {
        let dir = tempfile::tempdir().unwrap();
        let codex = answering(
            dir.path(),
            "codex",
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":99}},"rateLimitsByLimitId":{"codex":{"planType":"prolite","primary":{"usedPercent":25,"windowDurationMins":300,"resetsAt":1798700000},"secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1799000000}}}}}"#,
        );
        let data = read(&codex, Path::new("/work")).unwrap();
        assert_eq!(data.plan.as_deref(), Some("Pro 100"));
        assert_eq!(data.limits[0].used_percent, 25.);
        assert_eq!(data.limits[1].label, "Weekly");
        let asked = std::fs::read_to_string(dir.path().join("codex.asked")).unwrap();
        assert!(asked.starts_with("app-server /work\n"));
        // It says who is asking, never that it is Codex itself.
        assert!(asked.contains(r#""name":"token_usage""#));
    }

    #[test]
    fn a_sign_out_and_an_old_version_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let out = answering(
            dir.path(),
            "out",
            r#"{"error":{"code":-32600,"message":"codex account authentication required to read rate limits"},"id":2}"#,
        );
        assert!(read(&out, dir.path()).err().unwrap().is::<SignedOut>());
        let old = answering(
            dir.path(),
            "old",
            r#"{"error":{"code":-32600,"message":"Invalid request: unknown variant"},"id":2}"#,
        );
        let error = read(&old, dir.path()).err().unwrap();
        assert!(!error.is::<SignedOut>());
        assert!(error.to_string().contains("command-line tool"));
    }
}
