//! Antigravity quotas and measured generation history, following OpenUsage's adapters.
mod history;
mod quota;
use crate::providers::{
    live::LiveData,
    tool::{self, SignedOut, Tool},
};
use anyhow::{Result, bail};
pub use history::{databases, generation, history, history_with_warnings};
pub use quota::limits;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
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
    let limits = limits(&serde_json::from_str::<Value>(&output.text).ok()?)?;
    Some(LiveData {
        limits,
        ..Default::default()
    })
}

/// When `agy` last failed to answer. It takes a long time to say so, so the
/// checks in the background then leave it alone for a while.
static FAILED: Mutex<Option<Instant>> = Mutex::new(None);
const PAUSE: Duration = Duration::from_secs(15 * 60);

fn failed() -> MutexGuard<'static, Option<Instant>> {
    FAILED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The next check asks `agy` even if it has just failed. For a refresh that
/// someone asked for.
pub fn ask_again() {
    *failed() = None;
}

/// Asks `agy` and nothing else. Google's terms keep the login for its own
/// software and do not name the running app as something others may ask, so
/// neither is touched here.
pub fn fetch(homes: &[PathBuf]) -> Result<LiveData> {
    let Some(program) = tool::find("agy", &[]) else {
        bail!("Install agy, the Antigravity command-line tool, to read its limits.");
    };
    // Its folder appears with its first use. Asked before that, it would want a
    // sign-in with nobody there.
    let used = homes.iter().any(|home| {
        home.file_name()
            .is_some_and(|name| name == "antigravity-cli")
            && home.is_dir()
    });
    if !used {
        bail!(SignedOut(
            "Run agy once and sign in to read Antigravity limits"
        ));
    }
    // Not held while `agy` runs: the window may be waiting in `ask_again`.
    let paused = failed().is_some_and(|at| at.elapsed() <= PAUSE);
    if !paused {
        let data = read(&program);
        *failed() = data.is_none().then(Instant::now);
        if let Some(data) = data {
            return Ok(data);
        }
    }
    bail!("agy could not read its limits. Check that it is signed in, then refresh.")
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
