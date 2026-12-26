//! Compares this build with the latest stable GitHub release and applies it.
use serde::Deserialize;
#[cfg(any(test, windows, target_os = "macos"))]
use std::io::{self, Read, Write};
#[cfg(any(test, windows, target_os = "macos"))]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
#[cfg(any(windows, target_os = "macos"))]
use std::{
    fs::{self, File},
    process::{Command, Stdio},
};

const LATEST: &str = "https://api.github.com/repos/ChiragVijay/token-usage/releases/latest";
const WINDOWS_ASSET: &str = "token-usage.exe";
const MAC_ASSET: &str = "token-usage.dmg";
#[cfg(any(windows, target_os = "macos"))]
const OPENED: &str =
    "The update was downloaded. It could not replace this copy, so the file was opened.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub url: String,
    /// What GitHub says the file is, to check the download against.
    file: Expected,
}

/// The size and SHA-256 GitHub lists beside a release file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Expected {
    size: Option<u64>,
    sha256: Option<String>,
}

#[derive(Debug)]
pub enum Check {
    Current,
    Available(Offer),
    /// A newer release exists, without the download for this system.
    MissingDownload {
        version: String,
    },
    Unsupported,
}

pub enum Install {
    /// A helper is waiting for this process to exit, then it replaces and relaunches.
    Restarting,
    Opened(String),
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn platform_asset() -> Option<&'static str> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn asset_for(os: &str, arch: &str) -> Option<&'static str> {
    if os == "windows" && arch == "x86_64" {
        Some(WINDOWS_ASSET)
    } else if os == "macos" && arch == "aarch64" {
        Some(MAC_ASSET)
    } else {
        None
    }
}

/// How long after a look for a new version the next one follows.
pub const LOOK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon a failed look is repeated.
pub const LOOK_RETRY: Duration = Duration::from_secs(30 * 60);

/// When to look for a new version next. Some systems stop the timer while the
/// computer sleeps, and the clock can be set back, so whichever gets there
/// first counts.
#[derive(Clone, Copy, Debug)]
pub struct NextLook {
    timer: Instant,
    clock: SystemTime,
}
impl NextLook {
    pub fn after(wait: Duration) -> Self {
        Self::from(wait, Instant::now(), SystemTime::now())
    }
    pub fn due(&self) -> bool {
        self.due_at(Instant::now(), SystemTime::now())
    }
    fn from(wait: Duration, timer: Instant, clock: SystemTime) -> Self {
        Self {
            timer: timer + wait,
            clock: clock + wait,
        }
    }
    fn due_at(&self, timer: Instant, clock: SystemTime) -> bool {
        timer >= self.timer || clock >= self.clock
    }
}

/// Whether to offer a version nobody asked for. A version put off with Delay
/// stays away while the app runs. A newer one, or the next launch, asks again.
pub fn offer_unasked(latest: &str, current: &str, delayed: Option<&str>) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => {
            latest > current
                && delayed
                    .and_then(parse_version)
                    .is_none_or(|put| latest > put)
        }
        _ => false,
    }
}

pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().strip_prefix('v').unwrap_or(text.trim());
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() || text.is_empty() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn check() -> Result<Check, String> {
    let Some(asset) = platform_asset() else {
        return Ok(Check::Unsupported);
    };
    let body = fetch_latest()?;
    if body.is_empty() {
        return Ok(Check::Current);
    }
    decide(&body, current_version(), asset)
}

pub fn install(offer: &Offer) -> Result<Install, String> {
    if platform_asset().is_none() {
        return Err("Updates are available for Windows x64 and Apple Silicon Macs.".into());
    }
    if !trusted_download(&offer.url) {
        return Err("The release download is not from this repository.".into());
    }
    #[cfg(windows)]
    return install_windows(offer);
    #[cfg(target_os = "macos")]
    return install_macos(offer);
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("Updates run on Windows and macOS.".into())
}

pub(crate) fn decide(body: &str, current: &str, asset: &str) -> Result<Check, String> {
    let release: GithubRelease = serde_json::from_str(body)
        .map_err(|_| "GitHub returned an unreadable release.".to_string())?;
    if release.draft || release.prerelease {
        return Ok(Check::Current);
    }
    let Some(latest) = parse_version(&release.tag_name) else {
        return Ok(Check::Current);
    };
    let Some(running) = parse_version(current) else {
        return Err("The app version could not be read.".into());
    };
    if latest <= running {
        return Ok(Check::Current);
    }
    let version = format!("{}.{}.{}", latest.0, latest.1, latest.2);
    // Prefer the versioned download, with a fallback for older releases.
    // Local install and staging names stay stable regardless of the asset name.
    let versioned = asset
        .rsplit_once('.')
        .map(|(stem, extension)| format!("{stem}-{version}.{extension}"))
        .unwrap_or_else(|| asset.to_string());
    let Some(asset) = release
        .assets
        .iter()
        .find(|item| item.name == versioned)
        .or_else(|| release.assets.iter().find(|item| item.name == asset))
    else {
        return Ok(Check::MissingDownload { version });
    };
    if !trusted_download(&asset.browser_download_url) {
        return Err("The release download is not from this repository.".into());
    }
    Ok(Check::Available(Offer {
        version,
        url: asset.browser_download_url.clone(),
        file: Expected {
            size: asset.size,
            sha256: asset
                .digest
                .as_deref()
                .and_then(|digest| digest.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase),
        },
    }))
}

fn trusted_download(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url
            .path()
            .starts_with("/ChiragVijay/token-usage/releases/download/")
}

fn fetch_latest() -> Result<String, String> {
    let response = client()?
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .map_err(|_| "GitHub could not be reached.".to_string())?;
    if response.status().as_u16() == 404 {
        return Ok(String::new());
    }
    if !response.status().is_success() {
        return Err("GitHub did not return the latest release.".into());
    }
    let bytes = crate::input::read(response, crate::input::RESPONSE_BYTES)
        .map_err(|_| "GitHub returned an unreadable release.".to_string())?;
    String::from_utf8(bytes).map_err(|_| "GitHub returned an unreadable release.".to_string())
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .user_agent(concat!("TokenUsage/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "The update client could not start.".into())
}

#[cfg(any(windows, target_os = "macos"))]
fn download(offer: &Offer, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|_| "The update folder could not be created.")?;
    }
    let mut response = client()?
        .get(&offer.url)
        .send()
        .map_err(|_| "The update could not be downloaded.")?;
    if !response.status().is_success() {
        return Err("The update could not be downloaded.".into());
    }
    let partial = dest.with_extension("partial");
    let mut file = File::create(&partial).map_err(|_| "The update could not be saved.")?;
    let saved = save(&mut response, &mut file, &offer.file);
    file.sync_all().ok();
    drop(file);
    if saved.is_err() {
        let _ = fs::remove_file(&partial);
    }
    saved?;
    fs::rename(&partial, dest).map_err(|_| "The update could not be saved.")?;
    Ok(())
}

/// Far above any release, for one whose size is not listed.
#[cfg(any(test, windows, target_os = "macos"))]
const LARGEST: u64 = 1024 * 1024 * 1024;

/// Copies the download and checks that it is the file GitHub listed. A damaged
/// one would replace a working app with one that does not start.
#[cfg(any(test, windows, target_os = "macos"))]
fn save(from: impl Read, to: &mut impl Write, expected: &Expected) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    let mut from = from.take(expected.size.unwrap_or(LARGEST).saturating_add(1));
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("The update could not be downloaded.".into()),
        };
        to.write_all(&buffer[..count])
            .map_err(|_| "The update could not be saved.")?;
        hash.update(&buffer[..count]);
        size += count as u64;
    }
    let hash = hash.finalize();
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    if expected
        .size
        .map_or(size > LARGEST, |listed| size != listed)
        || expected.sha256.as_ref().is_some_and(|sha| *sha != hash)
    {
        return Err("The download was damaged, so nothing was changed. Try again.".into());
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn update_dir() -> Result<PathBuf, String> {
    let path = crate::config::data_dir()
        .map_err(|_| "No folder is available for the update.".to_string())?
        .join("updates");
    fs::create_dir_all(&path).map_err(|_| "The update folder could not be created.")?;
    Ok(path)
}

#[cfg(any(windows, target_os = "macos"))]
fn directory_writable(dir: &Path) -> bool {
    let probe = dir.join(".token-usage-write-probe");
    fs::write(&probe, b"").is_ok() && fs::remove_file(&probe).is_ok()
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    if macos.file_name()? != "MacOS" {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name()? != "Contents" {
        return None;
    }
    let bundle = contents.parent()?;
    if bundle.extension()? != "app" {
        return None;
    }
    Some(bundle.to_path_buf())
}

#[cfg(any(windows, target_os = "macos"))]
fn open_file(path: &Path) -> Result<(), String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("powershell.exe");
        command
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "$ErrorActionPreference = 'Stop'; Start-Process -FilePath $env:TOKEN_USAGE_FILE",
            ])
            .env("TOKEN_USAGE_FILE", path);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/open");
        command.arg(path);
        command
    } else {
        return Err("The update was downloaded, but it could not be opened.".into());
    };
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "The update was downloaded, but it could not be opened.".to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("The update was downloaded, but it could not be opened.".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn opened(path: &Path) -> Result<Install, String> {
    open_file(path)?;
    Ok(Install::Opened(OPENED.into()))
}

/// Where a Windows update is stored and which file it replaces.
/// The destination is always the running executable. After the per-user
/// install, that file is `%LOCALAPPDATA%\Token Usage\token-usage.exe`.
#[cfg(any(test, windows))]
pub(crate) fn windows_update_files(
    running: &Path,
    parent_writable: bool,
    update_dir: &Path,
) -> (PathBuf, PathBuf) {
    let source = if parent_writable {
        running
            .parent()
            .unwrap_or(Path::new("."))
            .join("token-usage.update.exe")
    } else {
        update_dir.join(WINDOWS_ASSET)
    };
    (source, running.to_path_buf())
}

#[cfg(windows)]
fn install_windows(offer: &Offer) -> Result<Install, String> {
    let exe = std::env::current_exe().map_err(|_| "The running program could not be found.")?;
    let parent_writable = exe.parent().is_some_and(directory_writable);
    let updates = if parent_writable {
        PathBuf::new()
    } else {
        update_dir()?
    };
    let (source, destination) = windows_update_files(&exe, parent_writable, &updates);
    download(offer, &source)?;
    if !directory_writable(exe.parent().unwrap_or(Path::new("."))) {
        return opened(&source);
    }
    if !replace_after_exit(std::process::id(), &source, &destination) {
        return opened(&source);
    }
    Ok(Install::Restarting)
}

/// Wait until `process_id` exits, then move `source` onto `destination` and start it.
/// This is the same helper the GitHub updater uses.
#[cfg(windows)]
pub(crate) fn replace_after_exit(process_id: u32, source: &Path, destination: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let Ok(folder) = update_dir() else {
        return false;
    };
    let script_path = folder.join("replace.ps1");
    if fs::write(&script_path, WINDOWS_REPLACE).is_err() {
        return false;
    }
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .arg(process_id.to_string())
        .arg(source)
        .arg(destination)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

#[cfg(target_os = "macos")]
fn install_macos(offer: &Offer) -> Result<Install, String> {
    use std::os::unix::process::CommandExt;
    let dir = update_dir()?;
    let dmg = dir.join(MAC_ASSET);
    download(offer, &dmg)?;
    let Some(bundle) = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(app_bundle)
        .filter(|bundle| {
            bundle
                .parent()
                .is_some_and(|parent| directory_writable(parent))
        })
    else {
        return opened(&dmg);
    };
    let Some(staged) = stage_app(&dmg, &dir) else {
        return opened(&dmg);
    };
    let script_path = dir.join("replace.sh");
    if fs::write(&script_path, MAC_REPLACE).is_err() {
        return opened(&dmg);
    }
    let spawned = Command::new("/bin/sh")
        .arg(&script_path)
        .arg(std::process::id().to_string())
        .arg(&staged)
        .arg(&bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if spawned.is_err() {
        return opened(&dmg);
    }
    Ok(Install::Restarting)
}

#[cfg(target_os = "macos")]
fn stage_app(dmg: &Path, dir: &Path) -> Option<PathBuf> {
    let mount = dir.join(format!("mount-{}", std::process::id()));
    let _ = fs::remove_dir_all(&mount);
    fs::create_dir_all(&mount).ok()?;
    let attached = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(dmg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    let staged = dir.join("stage").join("Token Usage.app");
    let copied = attached && {
        let _ = fs::remove_dir_all(dir.join("stage"));
        fs::create_dir_all(dir.join("stage")).is_ok()
            && Command::new("/usr/bin/ditto")
                .arg(mount.join("Token Usage.app"))
                .arg(&staged)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
            && staged.join("Contents/MacOS/token-usage").is_file()
    };
    let _ = Command::new("/usr/bin/hdiutil")
        .args(["detach", "-force"])
        .arg(&mount)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = fs::remove_dir_all(&mount);
    if copied { Some(staged) } else { None }
}

#[cfg(windows)]
const WINDOWS_REPLACE: &str = r#"param([string]$ProcessId, [string]$Source, [string]$Destination)
$ErrorActionPreference = "Stop"
Wait-Process -Id ([int]$ProcessId) -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500
$Previous = "$Destination.previous"
Remove-Item -LiteralPath $Previous -Force -ErrorAction SilentlyContinue
try {
  if (Test-Path -LiteralPath $Destination) { Move-Item -LiteralPath $Destination -Destination $Previous -Force }
  Move-Item -LiteralPath $Source -Destination $Destination -Force
  Start-Process -FilePath $Destination
  Remove-Item -LiteralPath $Previous -Force -ErrorAction SilentlyContinue
} catch {
  # The working copy comes back when the new one is in its place and does not start.
  if (Test-Path -LiteralPath $Previous) { Move-Item -LiteralPath $Previous -Destination $Destination -Force -ErrorAction SilentlyContinue }
  if (Test-Path -LiteralPath $Source) { Start-Process -FilePath $Source } else { Start-Process -FilePath $Destination }
}
Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
"#;

#[cfg(target_os = "macos")]
const MAC_REPLACE: &str = include_str!("update/macos-replace.sh");

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    digest: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, draft: bool, prerelease: bool, assets: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{prerelease},"assets":[{assets}]}}"#
        )
    }

    fn asset(name: &str) -> String {
        format!(
            r#"{{"name":"{name}","browser_download_url":"https://github.com/ChiragVijay/token-usage/releases/download/v0.3.0/{name}"}}"#
        )
    }

    #[test]
    fn versions_compare_numerically_and_accept_a_v_prefix() {
        assert_eq!(parse_version("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("0.2.0"), Some((0, 2, 0)));
        assert!(parse_version("0.10.0") > parse_version("0.9.0"));
        assert_eq!(parse_version("0.2.0-beta"), None);
        assert_eq!(parse_version("v1"), None);
    }

    #[test]
    fn a_damaged_download_is_refused() {
        let body = r#"{"tag_name":"v1.0.0","assets":[{"name":"token-usage-1.0.0.exe","size":9,
            "digest":"sha256:EB0A2EB2E3C3E9F3F4B9A0B7F0A5F8F1D7B0C0D0E0F0A0B0C0D0E0F0A0B0C0D0",
            "browser_download_url":"https://github.com/ChiragVijay/token-usage/releases/download/v1.0.0/token-usage-1.0.0.exe"}]}"#;
        let Check::Available(offer) = decide(body, "0.4.0", WINDOWS_ASSET).unwrap() else {
            panic!("expected 1.0.0 to be offered to 0.4.0");
        };
        assert_eq!(offer.version, "1.0.0");
        assert_eq!(offer.file.size, Some(9));
        assert!(offer.file.sha256.unwrap().starts_with("eb0a2eb2"));

        let good = Expected {
            size: Some(3),
            sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()),
        };
        let mut saved = vec![];
        assert!(save(&b"abc"[..], &mut saved, &good).is_ok());
        assert_eq!(saved, b"abc");
        for wrong in [&b"abd"[..], b"ab", b"abcd", b""] {
            assert!(save(wrong, &mut vec![], &good).is_err());
        }
        // A release without a listed hash still has its size checked.
        let bare = Expected {
            size: Some(3),
            sha256: None,
        };
        assert!(save(&b"abc"[..], &mut vec![], &bare).is_ok());
        assert!(save(&b"ab"[..], &mut vec![], &bare).is_err());
    }

    #[test]
    fn a_delayed_version_waits_for_a_newer_one_or_the_next_launch() {
        assert!(offer_unasked("0.3.0", "0.2.0", None));
        assert!(offer_unasked("v0.3.0", "0.2.0", None));
        assert!(!offer_unasked("0.2.0", "0.2.0", None));
        assert!(!offer_unasked("0.1.9", "0.2.0", None));
        assert!(!offer_unasked("0.3.0", "0.2.0", Some("0.3.0")));
        assert!(!offer_unasked("0.2.9", "0.2.0", Some("0.3.0")));
        assert!(offer_unasked("0.3.1", "0.2.0", Some("0.3.0")));
        assert!(offer_unasked("0.10.0", "0.2.0", Some("0.9.0")));
    }

    #[test]
    fn a_running_app_looks_again_after_a_day() {
        let (timer, clock) = (Instant::now(), SystemTime::now());
        let next = NextLook::from(LOOK_AGAIN, timer, clock);
        let second = Duration::from_secs(1);
        assert!(!next.due_at(timer, clock));
        assert!(!next.due_at(timer + LOOK_AGAIN - second, clock + LOOK_AGAIN - second));
        assert!(next.due_at(timer + LOOK_AGAIN, clock + LOOK_AGAIN));
        // The computer slept through the day, and its timer stood still.
        assert!(next.due_at(timer + second, clock + LOOK_AGAIN));
        // The clock was set back a week.
        assert!(next.due_at(timer + LOOK_AGAIN, clock - 7 * LOOK_AGAIN));
    }

    #[test]
    fn latest_stable_release_selects_the_platform_asset() {
        let body = release(
            "v0.3.0",
            false,
            false,
            &format!("{},{}", asset("token-usage.exe"), asset("token-usage.dmg")),
        );
        let exe = decide(&body, "0.2.0", WINDOWS_ASSET).unwrap();
        match exe {
            Check::Available(offer) => {
                assert_eq!(offer.version, "0.3.0");
                assert!(offer.url.ends_with("/token-usage.exe"));
            }
            _ => panic!("expected the exe"),
        }
        let dmg = decide(&body, "0.2.0", MAC_ASSET).unwrap();
        assert!(matches!(dmg, Check::Available(offer) if offer.url.ends_with("/token-usage.dmg")));
        assert!(matches!(
            decide(&body, "0.3.0", WINDOWS_ASSET).unwrap(),
            Check::Current
        ));
        assert!(matches!(
            decide(&body, "0.4.0", WINDOWS_ASSET).unwrap(),
            Check::Current
        ));
        assert!(matches!(
            decide(
                &release("v0.9.0", true, false, &asset(WINDOWS_ASSET)),
                "0.2.0",
                WINDOWS_ASSET
            )
            .unwrap(),
            Check::Current
        ));
        assert!(matches!(
            decide(
                &release("v0.9.0", false, true, &asset(WINDOWS_ASSET)),
                "0.2.0",
                WINDOWS_ASSET
            )
            .unwrap(),
            Check::Current
        ));
        match decide(
            &release("v0.9.0", false, false, &asset(MAC_ASSET)),
            "0.2.0",
            WINDOWS_ASSET,
        )
        .unwrap()
        {
            Check::MissingDownload { version } => assert_eq!(version, "0.9.0"),
            other => panic!("expected a missing download, got {other:?}"),
        }
    }

    #[test]
    fn downloads_must_come_from_this_repository() {
        assert!(trusted_download(
            "https://github.com/ChiragVijay/token-usage/releases/download/v0.3.0/token-usage.exe"
        ));
        assert!(!trusted_download(
            "https://example.com/ChiragVijay/token-usage/releases/download/v0.3.0/token-usage.exe"
        ));
        assert!(!trusted_download(
            "https://github.com/other/token-usage/releases/download/v0.3.0/token-usage.exe"
        ));
        assert_eq!(
            LATEST,
            "https://api.github.com/repos/ChiragVijay/token-usage/releases/latest"
        );
    }

    #[test]
    fn an_app_bundle_is_the_folder_around_the_running_executable() {
        let bundle = app_bundle(Path::new(
            "/Applications/Token Usage.app/Contents/MacOS/token-usage",
        ))
        .unwrap();
        assert_eq!(bundle, Path::new("/Applications/Token Usage.app"));
        assert!(app_bundle(Path::new("/tmp/token-usage")).is_none());
    }

    #[test]
    fn windows_update_replaces_the_running_executable() {
        let install = Path::new("Local")
            .join("Token Usage")
            .join("token-usage.exe");
        let updates = Path::new("Local").join("token-usage").join("updates");
        let (source, destination) = windows_update_files(&install, true, &updates);
        assert_eq!(destination, install);
        assert_eq!(
            source,
            Path::new("Local")
                .join("Token Usage")
                .join("token-usage.update.exe")
        );
        assert_ne!(destination, updates.join(WINDOWS_ASSET));
        let (source, destination) = windows_update_files(&install, false, &updates);
        assert_eq!(destination, install);
        assert_eq!(source, updates.join(WINDOWS_ASSET));
        let installed = Path::new(r"C:\Users\Ada\AppData\Local\Token Usage\token-usage.exe");
        let (_, destination) = windows_update_files(installed, true, &updates);
        assert_eq!(destination, installed);
    }

    #[test]
    fn updates_match_the_released_architectures() {
        assert_eq!(asset_for("windows", "x86_64"), Some(WINDOWS_ASSET));
        assert_eq!(asset_for("macos", "aarch64"), Some(MAC_ASSET));
        assert_eq!(asset_for("macos", "x86_64"), None);
        assert_eq!(asset_for("windows", "aarch64"), None);
        assert_eq!(asset_for("linux", "x86_64"), None);
    }

    #[cfg(windows)]
    #[test]
    fn opening_a_missing_download_reports_failure() {
        let dir = tempfile::tempdir().unwrap();
        assert!(open_file(&dir.path().join("missing update.exe")).is_err());
    }
}
