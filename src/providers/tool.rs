//! Runs a provider's own command-line tool. Its login stays with that tool: this
//! app asks it for the limits and never reads the login or calls the service.
use super::live::LiveData;
use anyhow::{Context, Result};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fmt,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// The tool itself says that nobody is signed in, so older limits are cleared.
#[derive(Debug)]
pub struct SignedOut(pub &'static str);
impl fmt::Display for SignedOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for SignedOut {}

const OUTPUT_BYTES: u64 = 2 * 1024 * 1024;

/// Folders a desktop app is not told about: one started from the Dock or a menu
/// does not get the PATH of a terminal.
fn folders() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    folders.extend(
        [
            ".local/bin",
            ".claude/local",
            ".bun/bin",
            ".volta/bin",
            ".npm-global/bin",
        ]
        .map(|folder| home.join(folder)),
    );
    if cfg!(windows) {
        folders.extend(dirs::config_dir().map(|roaming| roaming.join("npm")));
        folders.extend(dirs::data_local_dir().map(|local| local.join("Kiro-Cli")));
    } else {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        let mut versions: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node"))
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        versions.sort();
        folders.extend(versions.into_iter().rev().map(|path| path.join("bin")));
    }
    // Never run a program out of whatever folder the app was started in.
    folders.retain(|folder| folder.is_absolute());
    let mut seen = BTreeSet::new();
    folders.retain(|folder| seen.insert(folder.clone()));
    folders
}
fn find_in(name: &str, folders: &[PathBuf], bundled: &[PathBuf]) -> Option<PathBuf> {
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd"]
    } else {
        &[""]
    };
    folders
        .iter()
        .flat_map(|folder| {
            extensions
                .iter()
                .map(move |extension| folder.join(name).with_extension(extension))
        })
        .chain(bundled.iter().cloned())
        .find(|path| path.is_file())
}
/// The tool on this computer, else the copy inside the provider's own app.
pub fn find(name: &str, bundled: &[PathBuf]) -> Option<PathBuf> {
    find_in(name, &folders(), bundled)
}

pub struct Output {
    pub text: String,
    /// False when the tool failed, or had to be stopped.
    pub success: bool,
}

pub struct Tool {
    command: Command,
    input: Option<String>,
    errors: bool,
    timeout: Duration,
}
impl Tool {
    pub fn new(program: &Path, timeout: Duration) -> Self {
        let mut command = Command::new(program);
        // Tools installed by npm start with `node`, which sits beside them.
        let mut path = folders();
        path.splice(0..0, program.parent().map(Path::to_path_buf));
        if let Ok(path) = std::env::join_paths(path) {
            command.env("PATH", path);
        }
        // An empty place to work in, so no project's settings are picked up.
        if let Ok(folder) = crate::config::private_data_dir() {
            let folder = folder.join("tools");
            if std::fs::create_dir_all(&folder).is_ok() {
                command.current_dir(folder);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        Self {
            command,
            input: None,
            errors: false,
            timeout,
        }
    }
    pub fn args(mut self, args: &[&str]) -> Self {
        self.command.args(args);
        self
    }
    pub fn env(mut self, name: &str, value: impl Into<OsString>) -> Self {
        self.command.env(name, value.into());
        self
    }
    pub fn without(mut self, names: &[&str]) -> Self {
        for name in names {
            self.command.env_remove(name);
        }
        self
    }
    /// Sends this, then keeps the tool listening until it has answered.
    pub fn input(mut self, input: String) -> Self {
        self.input = Some(input);
        self
    }
    /// Reads what the tool writes to its error output too.
    pub fn with_errors(mut self) -> Self {
        self.errors = true;
        self
    }
    pub fn run(self) -> Result<Output> {
        self.until(|_| false)
    }
    /// Runs until the tool ends, a line answers, or the time is up. What it says
    /// is never logged, because it can name the account.
    pub fn until(mut self, answered: impl Fn(&str) -> bool) -> Result<Output> {
        self.command
            .stdin(if self.input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(if self.errors {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut child = self
            .command
            .spawn()
            .context("The command-line tool could not be started")?;
        let deadline = Instant::now() + self.timeout;
        let (sender, lines) = mpsc::channel();
        let mut streams: Vec<Box<dyn Read + Send>> = vec![];
        streams.extend(child.stdout.take().map(|stream| Box::new(stream) as _));
        streams.extend(child.stderr.take().map(|stream| Box::new(stream) as _));
        for stream in streams {
            let sender = sender.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.take(OUTPUT_BYTES));
                let mut line = vec![];
                while reader
                    .read_until(b'\n', &mut line)
                    .is_ok_and(|read| read > 0)
                {
                    if sender
                        .send(String::from_utf8_lossy(&line).into_owned())
                        .is_err()
                    {
                        break;
                    }
                    line.clear();
                }
            });
        }
        drop(sender);
        let mut stdin = child.stdin.take();
        if let (Some(stdin), Some(input)) = (&mut stdin, &self.input) {
            // A tool that ends early says why in its output.
            let _ = stdin.write_all(input.as_bytes());
            let _ = stdin.flush();
        }
        let mut text = String::new();
        let mut done = false;
        loop {
            match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) => {
                    text.push_str(&line);
                    if answered(&line) {
                        done = true;
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        drop(stdin);
        // One that has answered gets a moment to put its files away.
        let deadline = if done {
            Instant::now() + Duration::from_secs(5)
        } else {
            deadline
        };
        let success = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => {
                    stop(&mut child);
                    break false;
                }
            }
        };
        Ok(Output {
            text,
            success: success || done,
        })
    }
}

/// Where Windows keeps its own programs, wherever PATH points.
#[cfg(windows)]
fn system_folder() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut directory = [0_u16; 260];
    // SAFETY: the buffer is writable for the size passed to the Windows API.
    let length =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    if length == 0 || length >= directory.len() {
        return None;
    }
    String::from_utf16(&directory[..length])
        .ok()
        .map(std::path::PathBuf::from)
}

/// Stops the tool and anything it started.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(windows)]
    if let Some(system) = system_folder() {
        use std::os::windows::process::CommandExt;
        let _ = Command::new(system.join("taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Asks about each folder until one has a login. A folder is only asked about
/// when its tool has been used there, so none is set up by asking.
pub fn first_signed_in(
    homes: &[PathBuf],
    read: impl Fn(&Path) -> Result<LiveData>,
) -> Result<LiveData> {
    let used = |home: &Path| {
        [
            ".claude.json",
            ".credentials.json",
            "settings.json",
            "auth.json",
            "config.toml",
        ]
        .iter()
        .any(|name| home.join(name).is_file())
    };
    let mut signed_out = None;
    for (index, home) in homes.iter().enumerate() {
        if index > 0 && !used(home) {
            continue;
        }
        match read(home) {
            Err(error) if error.is::<SignedOut>() => {
                signed_out.get_or_insert(error);
            }
            result => return result,
        }
    }
    Err(signed_out
        .unwrap_or_else(|| SignedOut("Sign in with the tool's own app to read its limits").into()))
}

/// The first X.Y.Z in what a tool says about its version.
pub fn version(text: &str) -> Option<(u32, u32, u32)> {
    text.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').split('.');
        let version = (
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        parts.next().is_none().then_some(version)
    })
}

/// A stand-in for a provider's tool.
///
/// A shell writes it, not this process. Tests run side by side, and one that
/// starts a tool hands its child every file open here at that moment. A script
/// still open for writing then could not be run ("Text file busy").
#[cfg(all(test, unix))]
pub fn script(folder: &Path, name: &str, body: &str) -> PathBuf {
    let path = folder.join(name);
    let written = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '%s' \"$2\" > \"$1\" && chmod 755 \"$1\"",
            "sh",
        ])
        .arg(&path)
        .arg(format!("#!/bin/sh\n{body}\n"))
        .status()
        .unwrap();
    assert!(written.success());
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_out_of_each_tools_own_words() {
        assert_eq!(version("2.1.358 (Claude Code)"), Some((2, 1, 358)));
        assert_eq!(version("kiro-cli 2.33.1\n"), Some((2, 33, 1)));
        assert_eq!(version("1.5.22"), Some((1, 5, 22)));
        assert_eq!(version("unknown"), None);
    }

    #[test]
    fn a_tool_on_the_path_comes_before_the_copy_in_an_app() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "agy.exe" } else { "agy" };
        let bundled = dir.path().join("bundled");
        std::fs::write(&bundled, []).unwrap();
        let folders = [dir.path().join("empty"), dir.path().to_path_buf()];
        let find = || find_in("agy", &folders, std::slice::from_ref(&bundled));
        assert_eq!(find(), Some(bundled.clone()));
        std::fs::write(dir.path().join(name), []).unwrap();
        assert_eq!(find(), Some(dir.path().join(name)));
        assert!(super::folders().iter().all(|folder| folder.is_absolute()));
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_tool_is_stopped_together_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let tool = script(
            dir.path(),
            "stuck",
            &format!(
                "echo started\n(sleep 2; touch '{}') &\nwait",
                mark.display()
            ),
        );
        let started = Instant::now();
        let output = Tool::new(&tool, Duration::from_millis(500)).run().unwrap();
        assert!(!output.success);
        assert_eq!(output.text, "started\n");
        assert!(started.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(2_500));
        assert!(!mark.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_listens_is_let_go_once_it_has_answered() {
        let dir = tempfile::tempdir().unwrap();
        let tool = script(
            dir.path(),
            "server",
            "read first\necho \"got $first\"\nread more\nexit 0",
        );
        let output = Tool::new(&tool, Duration::from_secs(20))
            .input("hello\n".into())
            .until(|line| line.starts_with("got"))
            .unwrap();
        assert!(output.success);
        assert_eq!(output.text, "got hello\n");
    }
}
