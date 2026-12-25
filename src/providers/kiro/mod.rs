//! Kiro credits are account allowances, never token counts or dollar spend.
//! Kiro's own command reports them, or Kiro's app has them saved. This app never
//! reads the login and sends nothing to AWS in Kiro's name.
mod quota;
mod report;
use crate::providers::{
    live::LiveData,
    tool::{self, SignedOut, Tool},
};
use anyhow::{Result, bail};
use chrono::Utc;
pub use quota::{CachedLimits, cached_limits, limits, limits_at};
pub use report::report;
use reqwest::blocking::Client;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Every report leaves an empty chat behind in Kiro, so it is not asked for on
/// each refresh.
const KEEP: Duration = Duration::from_secs(15 * 60);
static LAST: Mutex<Option<(Instant, LiveData)>> = Mutex::new(None);

pub(super) fn cli_home(local_data: &Path) -> PathBuf {
    local_data.join(if cfg!(windows) {
        "Kiro-Cli"
    } else {
        "kiro-cli"
    })
}

fn read(program: &Path) -> Result<LiveData> {
    let run = |args: &[&str], seconds| {
        Tool::new(program, Duration::from_secs(seconds))
            .args(args)
            .env("NO_COLOR", "1")
            .with_errors()
            .run()
    };
    // Asking for a report while signed out would open a sign-in page.
    let account = run(&["whoami"], 20)?;
    if account.text.to_lowercase().contains("not logged in") {
        bail!(SignedOut(
            "Sign in to Kiro or run kiro-cli login to read credit limits"
        ));
    }
    if !account.success {
        bail!("Kiro could not read its credits just now. Refresh to try again.");
    }
    // Kiro CLI 3 would hand the words "/usage" to a model, which costs credits.
    // `--v2` is the documented way to the part that answers with the report.
    let ask = ["chat", "--no-interactive", "/usage", "--v2"];
    let mut output = run(&ask, 45)?;
    if !output.success
        && output.text.contains("--v2")
        && tool::version(&run(&["--version"], 10)?.text).is_some_and(|version| version.0 < 3)
    {
        output = run(&ask[..3], 45)?;
    }
    let Some(data) = report(&output.text, Utc::now()) else {
        bail!("Kiro could not read its credits just now. Refresh to try again.");
    };
    Ok(data)
}

pub fn fetch(client: &Client, homes: &[PathBuf]) -> Result<LiveData> {
    let bundled = PathBuf::from("/Applications/Kiro CLI.app/Contents/MacOS/kiro-cli");
    let program = tool::find("kiro-cli", &[bundled])
        .filter(|_| homes.iter().any(|home| home.join("data.sqlite3").is_file()));
    let asked = program.map(|program| {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, data)) = last.as_ref().filter(|(at, _)| at.elapsed() < KEEP) {
            return Ok(data.clone());
        }
        *last = None;
        // Without a connection Kiro would open a sign-in page instead.
        if client.head("https://kiro.dev/").send().is_err() {
            bail!("Kiro could not be reached. Cached values are retained.");
        }
        let mut data = read(&program)?;
        data.checked_at = Some(Utc::now());
        *last = Some((Instant::now(), data.clone()));
        Ok(data)
    });
    match asked {
        Some(Err(error)) if !error.is::<SignedOut>() => return Err(error),
        Some(Ok(data)) => return Ok(data),
        _ => {}
    }
    // The Kiro app keeps the credits it last showed.
    if let Some(saved) = cached_limits(homes)? {
        return Ok(LiveData {
            limits: saved.limits,
            checked_at: Some(saved.checked_at),
            ..Default::default()
        });
    }
    match asked {
        Some(result) => result,
        None => bail!(SignedOut("Open Kiro and sign in to read credit limits")),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::providers::tool::script;

    #[test]
    fn a_report_is_only_asked_for_in_the_mode_that_costs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let asked = |name: &str| {
            std::fs::read_to_string(dir.path().join(format!("{name}.asked"))).unwrap_or_default()
        };
        let body = |version: &str, takes_v2: bool| {
            format!(
                "case \"$1\" in\nwhoami) echo 'Logged in with Google';;\n--version) echo 'kiro-cli {version}';;\nchat) echo \"$@\" >> \"$0.asked\"\n{}printf 'Estimated Usage | resets on 2027-01-01 | KIRO PRO\\nCredits (12.50 of 1,000 covered in plan)\\n';;\nesac",
                if takes_v2 {
                    ""
                } else {
                    "[ \"$4\" = --v2 ] && echo \"error: unexpected argument '--v2' found\" >&2 && exit 2\n"
                }
            )
        };
        let new = script(dir.path(), "new", &body("3.11.0", true));
        let data = read(&new).unwrap();
        assert_eq!(data.limits[0].credits.as_ref().unwrap().limit, 1000.);
        assert_eq!(asked("new"), "chat --no-interactive /usage --v2\n");

        let old = script(dir.path(), "old", &body("2.16.1", false));
        assert_eq!(read(&old).unwrap().limits.len(), 1);
        assert!(asked("old").ends_with("chat --no-interactive /usage\n"));

        // A later Kiro without `--v2` must not be asked in the costly way.
        let later = script(dir.path(), "later", &body("4.0.0", false));
        assert!(read(&later).is_err());
        assert_eq!(asked("later"), "chat --no-interactive /usage --v2\n");
    }

    #[test]
    fn a_signed_out_kiro_is_not_asked_for_a_report() {
        let dir = tempfile::tempdir().unwrap();
        let kiro = script(
            dir.path(),
            "kiro-cli",
            "[ \"$1\" = whoami ] && echo 'Not logged in' >&2 && exit 1\ntouch \"$0.asked\"",
        );
        assert!(read(&kiro).err().unwrap().is::<SignedOut>());
        assert!(!dir.path().join("kiro-cli.asked").exists());
    }
}
