//! Claude Code reads its own limits. Anthropic keeps the login for its own
//! apps, so this app runs Claude Code's `/usage` report and never reads it.
use super::{
    http::window,
    live::LiveData,
    tool::{self, SignedOut, Tool},
};
use crate::model::LimitWindow;
use anyhow::{Result, bail};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// The first version whose short commands save a renewed login before they end.
const OLDEST: (u32, u32, u32) = (2, 1, 317);

pub fn claude_limits(report: &Value) -> Vec<LimitWindow> {
    let mut limits: Vec<LimitWindow> = vec![];
    for data in report["limits"].as_array().into_iter().flatten() {
        let (label, mins) = match data["kind"].as_str() {
            Some("session") => ("5-hour session".to_string(), 300),
            Some("weekly_all") => ("Weekly".to_string(), 10080),
            Some("weekly_scoped") => {
                let Some(name) = ["/scope/model/display_name", "/scope/surface/display_name"]
                    .iter()
                    .find_map(|path| data.pointer(path)?.as_str())
                else {
                    continue;
                };
                let sep = crate::analytics::separator();
                (format!("Weekly{sep}{name}"), 10080)
            }
            _ => continue,
        };
        if limits.iter().any(|held| held.label == label) {
            continue;
        }
        limits.extend(window(
            &label,
            &data["percent"],
            &data["resets_at"],
            Some(mins),
        ));
    }
    limits
}
/// Claude Code names Ultra "max" and tells it apart by its tier.
fn plan(status: &Value) -> Option<String> {
    let plan = status["subscriptionType"].as_str()?;
    let tier = status["planTier"].as_str().unwrap_or_default();
    Some(if plan == "max" && tier.contains("20x") {
        "ultra".into()
    } else {
        plan.into()
    })
}
/// Claude Code finds its default login only while no folder is named.
fn named_folder(home: &Path, default: &Path, chosen: Option<&Path>) -> Option<PathBuf> {
    let same =
        |path: &Path| path == home || path.canonicalize().is_ok_and(|path| path.as_path() == home);
    match chosen {
        // It also tells logins apart by the folder as it was written.
        Some(chosen) if same(chosen) => Some(chosen.into()),
        None if same(default) => None,
        _ => Some(home.into()),
    }
}
fn read(program: &Path, folder: Option<&Path>) -> Result<LiveData> {
    let run = |args: &[&str], seconds| {
        let mut tool = Tool::new(program, Duration::from_secs(seconds))
            .args(args)
            // An API key has no plan limits, and would hide the plan's login.
            .without(&["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDECODE"])
            .env("DISABLE_AUTOUPDATER", "1");
        tool = match folder {
            Some(folder) => tool.env("CLAUDE_CONFIG_DIR", folder),
            None => tool.without(&["CLAUDE_CONFIG_DIR"]),
        };
        tool.run()
    };
    let answer = run(&["--version"], 10)?;
    match tool::version(&answer.text) {
        Some(version) if version >= OLDEST => {}
        // A slow or failing start says nothing about how old it is.
        None if !answer.success => {
            bail!("Claude Code could not read its limits just now. Refresh to try again.")
        }
        _ => bail!("Update the Claude Code command-line tool to read its limits."),
    }
    // The report is Claude Code's own command: it asks no model and saves no chat.
    let output = run(
        &[
            "-p",
            "/usage",
            "--output-format",
            "stream-json",
            "--verbose",
            "--setting-sources",
            "",
            "--strict-mcp-config",
            "--tools",
            "",
            "--no-session-persistence",
        ],
        60,
    )?;
    let limits = output
        .text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| line.pointer("/usage_report/rate_limits").cloned())
        .map(|report| claude_limits(&report))
        .unwrap_or_default();
    let status: Value =
        serde_json::from_str(&run(&["auth", "status"], 20)?.text).unwrap_or_default();
    if limits.is_empty() {
        if status["loggedIn"] == false {
            bail!(SignedOut(
                "Sign in to Claude Code to read subscription limits"
            ));
        }
        bail!("Claude Code could not read its limits just now. Refresh to try again.");
    }
    Ok(LiveData {
        limits,
        plan: plan(&status),
        ..Default::default()
    })
}
pub fn fetch(homes: &[PathBuf]) -> Result<LiveData> {
    let Some(program) = tool::find("claude", &[]) else {
        bail!("Install the Claude Code command-line tool to read its limits.");
    };
    let default = dirs::home_dir().unwrap_or_default().join(".claude");
    let chosen = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    tool::first_signed_in(homes, |home| {
        read(
            &program,
            named_folder(home, &default, chosen.as_deref()).as_deref(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_default_folder_is_not_named_and_others_are() {
        let default = Path::new("/home/person/.claude");
        let work = Path::new("/home/person/work");
        assert_eq!(named_folder(default, default, None), None);
        assert_eq!(named_folder(work, default, None), Some(work.into()));
        assert_eq!(named_folder(work, default, Some(work)), Some(work.into()));
        assert_eq!(
            named_folder(default, default, Some(work)),
            Some(default.into())
        );
    }

    #[test]
    fn ultra_is_told_apart_from_max() {
        let plan = |kind: &str, tier: &str| plan(&json!({"subscriptionType":kind,"planTier":tier}));
        assert_eq!(plan("max", "max_20x").as_deref(), Some("ultra"));
        assert_eq!(plan("max", "max_5x").as_deref(), Some("max"));
        assert_eq!(plan("pro", "").as_deref(), Some("pro"));
    }

    #[cfg(unix)]
    mod with_a_stand_in {
        use super::*;
        use crate::providers::tool::script;

        const REPORT: &str = r#"{"type":"system","subtype":"init"}
{"type":"assistant","usage_report":{"session":{},"rate_limits":{"limits":[{"kind":"session","percent":12,"resets_at":"2026-12-25T08:00:00Z"},{"kind":"weekly_scoped","percent":7,"resets_at":null,"scope":{"model":{"display_name":"Fable"}}}]}}}"#;

        #[test]
        fn limits_come_from_claude_codes_own_report() {
            let dir = tempfile::tempdir().unwrap();
            let asked = dir.path().join("asked");
            let claude = script(
                dir.path(),
                "claude",
                &format!(
                    "case \"$1\" in\n--version) echo '2.1.358 (Claude Code)';;\n-p) echo \"$2 $CLAUDE_CONFIG_DIR\" > '{}'; cat <<'EOF'\n{REPORT}\nEOF\n;;\nauth) echo '{{\"loggedIn\":true,\"subscriptionType\":\"max\",\"planTier\":\"max_20x\"}}';;\nesac",
                    asked.display()
                ),
            );
            let data = read(&claude, Some(Path::new("/work"))).unwrap();
            assert_eq!(data.plan.as_deref(), Some("ultra"));
            assert_eq!(data.limits.len(), 2);
            assert_eq!(data.limits[0].used_percent, 12.);
            assert!(data.limits[1].label.ends_with("Fable"));
            assert_eq!(std::fs::read_to_string(asked).unwrap(), "/usage /work\n");
        }

        #[test]
        fn an_old_version_is_never_asked_and_a_sign_out_is_told_apart() {
            let dir = tempfile::tempdir().unwrap();
            let old = script(
                dir.path(),
                "old",
                "[ \"$1\" = --version ] && echo '2.1.200 (Claude Code)' && exit\ntouch \"$0.asked\"",
            );
            let error = read(&old, None).err().unwrap();
            assert!(error.to_string().contains("command-line tool"));
            assert!(!dir.path().join("old.asked").exists());
            // One that does not start is not an old one.
            let broken = script(dir.path(), "broken", "exit 1");
            let error = read(&broken, None).err().unwrap();
            assert!(error.to_string().contains("could not read"));
            let out = script(
                dir.path(),
                "out",
                "case \"$1\" in\n--version) echo 2.1.358;;\n-p) echo '{\"usage_report\":{\"rate_limits\":null}}';;\nauth) echo '{\"loggedIn\":false}'; exit 1;;\nesac",
            );
            assert!(read(&out, None).err().unwrap().is::<SignedOut>());
        }
    }
}
