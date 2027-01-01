//! Opening the app when the person signs in to their computer.
//!
//! The operating system's own per-user list is the setting; the app keeps no
//! copy, so the switch shows the truth even after a change elsewhere:
//!
//! - Windows: a value under `HKCU\…\CurrentVersion\Run`. Task Manager and
//!   Windows Settings switch it off in a second key, `StartupApproved`.
//! - macOS: a LaunchAgent in `~/Library/LaunchAgents`.
//! - Linux: a desktop entry in `~/.config/autostart`.
//!
//! None of these needs administrator rights.

use std::path::{Path, PathBuf};

/// Starts in the tray, without opening the window.
pub const TRAY_ARGUMENT: &str = "--tray";

/// Whether this process was started that way.
pub fn in_tray() -> bool {
    std::env::args_os()
        .skip(1)
        .any(|argument| argument == TRAY_ARGUMENT)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    On,
    Off,
    /// On the list, and switched off in the system's own settings.
    Blocked,
    /// This copy cannot be started by the system, such as a Mac app that was
    /// not moved out of its disk image, or a build from `cargo run`.
    Unavailable,
}

pub fn state() -> State {
    if crate::development() {
        return State::Unavailable;
    }
    platform::state()
}

/// Puts the running copy on the list, or takes the app off it.
pub fn set(on: bool) -> Result<(), String> {
    // The entry is the installed app's.
    if crate::development() {
        return Err("A build from cargo run cannot change opening at startup.".into());
    }
    if on {
        let target = target().ok_or("This copy of the app cannot open at startup.")?;
        platform::add(&target)
    } else {
        platform::remove()
    }
    .map_err(|error| format!("Open at startup could not be changed. {error}"))
}

/// Points the entry at this copy when the one it names is gone, for example
/// because the app was moved. An entry that still works is left alone.
pub fn follow_moved_app() {
    if !crate::development()
        && let (Some(listed), Some(target)) = (platform::listed(), target())
        && !listed.exists()
        && state() == State::On
    {
        let _ = platform::add(&target);
    }
}

/// What the system should start: the program, or the app bundle on macOS.
fn target() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "macos")]
    return installed_bundle(&exe);
    #[cfg(not(target_os = "macos"))]
    Some(exe)
}

/// Whether this program runs from inside an app.
#[cfg(target_os = "macos")]
pub fn bundled() -> bool {
    std::env::current_exe().is_ok_and(|exe| crate::update::app_bundle(&exe).is_some())
}

/// The app around this program, unless it runs from a disk image or from the
/// random folder macOS uses for downloads it does not trust yet.
#[cfg(any(test, target_os = "macos"))]
fn installed_bundle(exe: &Path) -> Option<PathBuf> {
    crate::update::app_bundle(exe).filter(|bundle| {
        !bundle.starts_with("/Volumes")
            && !bundle
                .components()
                .any(|part| part.as_os_str() == "AppTranslocation")
    })
}

/// `"C:\…\token-usage.exe" --tray`
#[cfg(any(test, windows))]
fn command_line(exe: &Path) -> String {
    format!("\"{}\" {TRAY_ARGUMENT}", exe.display())
}
/// The program in a command line, quoted or not.
#[cfg(any(test, windows))]
fn program(command: &str) -> PathBuf {
    let command = command.trim();
    match command.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or_default(),
        None => command.split(" --").next().unwrap_or_default(),
    }
    .into()
}
/// Windows marks an entry it may start with an even first byte, and one the
/// person switched off with an odd one. No mark means it was never touched.
#[cfg(any(test, windows))]
fn approved(mark: Option<&[u8]>) -> bool {
    mark.and_then(|mark| mark.first())
        .is_none_or(|first| first % 2 == 0)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
            RegGetValueW, RegSetKeyValueW,
        },
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// Task Manager lists the entry under this name when the program has none.
    const NAME: &str = "Token Usage";

    fn wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain([0]).collect()
    }
    fn read(key: &str, kind: u32) -> Option<Vec<u8>> {
        let (key, name) = (wide(key), wide(NAME));
        let mut data = vec![0_u8; 8192];
        let mut size = data.len() as u32;
        // Both names end in a zero, and `size` is the room in `data`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                kind,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then(|| {
            data.truncate(size as usize);
            data
        })
    }
    fn delete(key: &str) -> io::Result<()> {
        let (key, name) = (wide(key), wide(NAME));
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    fn command() -> Option<String> {
        let units = read(RUN, RRF_RT_REG_SZ)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect::<Vec<_>>();
        Some(String::from_utf16_lossy(&units))
    }

    pub fn state() -> State {
        if command().is_none() {
            State::Off
        } else if approved(read(APPROVED, RRF_RT_REG_BINARY).as_deref()) {
            State::On
        } else {
            State::Blocked
        }
    }
    pub fn listed() -> Option<PathBuf> {
        command().map(|command| program(&command))
    }
    pub fn add(exe: &Path) -> io::Result<()> {
        let (key, name, value) = (wide(RUN), wide(NAME), wide(&command_line(exe)));
        // The size counts bytes, with the closing zero.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        // Without a mark Windows starts the entry, so an old "off" is cleared.
        delete(APPROVED)
    }
    pub fn remove() -> io::Result<()> {
        delete(RUN)?;
        delete(APPROVED)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        /// Leaves this account's own entry, if there is one, untouched.
        #[test]
        fn the_registry_entry_can_be_read_back() {
            if command().is_some() {
                return;
            }
            let exe = Path::new(r"C:\Users\Zoë B\AppData\Local\Token Usage\token-usage.exe");
            assert_eq!(state(), State::Off);
            add(exe).unwrap();
            let (on, listed) = (state(), listed());
            let mark = [3_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let (key, name) = (wide(APPROVED), wide(NAME));
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    windows_sys::Win32::System::Registry::REG_BINARY,
                    mark.as_ptr().cast(),
                    mark.len() as u32,
                )
            };
            let switched_off = state();
            add(exe).unwrap();
            let again = state();
            remove().unwrap();
            assert_eq!(on, State::On);
            assert_eq!(listed.as_deref(), Some(exe));
            assert_eq!(switched_off, State::Blocked);
            assert_eq!(again, State::On);
            assert_eq!(state(), State::Off);
            assert!(read(APPROVED, RRF_RT_REG_BINARY).is_none());
        }
    }
}

/// The agent asks `open` to start the app, so the system treats it like any
/// other launch: in the background, and only if it is not running yet.
#[cfg(any(test, target_os = "macos"))]
fn launch_agent(bundle: &Path) -> String {
    let path = bundle
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>Label</key><string>{AGENT}</string>
<key>AssociatedBundleIdentifiers</key><string>dev.chirag.token-usage</string>
<key>ProgramArguments</key>
<array>
<string>/usr/bin/open</string>
<string>-g</string>
<string>{path}</string>
<string>--args</string>
<string>{TRAY_ARGUMENT}</string>
</array>
<key>RunAtLoad</key><true/>
<key>LimitLoadToSessionType</key><string>Aqua</string>
</dict>
</plist>
"#
    )
}
#[cfg(any(test, target_os = "macos"))]
const AGENT: &str = "dev.chirag.token-usage.startup";
#[cfg(any(test, target_os = "macos"))]
fn launch_agent_bundle(plist: &str) -> Option<PathBuf> {
    let path = plist
        .split("<string>-g</string>")
        .nth(1)?
        .split("<string>")
        .nth(1)?
        .split("</string>")
        .next()?;
    Some(
        path.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .into(),
    )
}

/// The LaunchAgent file, for asking macOS whether it may run.
#[cfg(target_os = "macos")]
pub fn agent_file() -> Option<PathBuf> {
    dirs::home_dir().map(|home| {
        home.join("Library/LaunchAgents")
            .join(format!("{AGENT}.plist"))
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::{fs, io};

    pub fn state() -> State {
        if target().is_none() {
            State::Unavailable
        } else if agent_file().is_some_and(|file| file.is_file()) {
            State::On
        } else {
            State::Off
        }
    }
    pub fn listed() -> Option<PathBuf> {
        launch_agent_bundle(&fs::read_to_string(agent_file()?).ok()?)
    }
    /// macOS reads the folder at the next login, so nothing is started now.
    pub fn add(bundle: &Path) -> io::Result<()> {
        write(agent_file(), &launch_agent(bundle))
    }
    pub fn remove() -> io::Result<()> {
        erase(agent_file())
    }
}

/// An `Exec` line: the path in quotes, with the characters the desktop entry
/// format reserves escaped.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn autostart_entry(exe: &Path) -> String {
    let mut path = String::new();
    for character in exe.to_string_lossy().chars() {
        match character {
            // Escaped once for the quotes and once more for the entry's string.
            '"' | '`' | '$' => path.extend(['\\', '\\', character]),
            '\\' => path.push_str(r"\\\\"),
            '%' => path.push_str("%%"),
            _ => path.push(character),
        }
    }
    format!(
        "[Desktop Entry]
Type=Application
Name=Token Usage
Comment=AI usage, cost and limits
Exec=\"{path}\" {TRAY_ARGUMENT}
Icon=token-usage
Terminal=false
X-GNOME-Autostart-enabled=true
"
    )
}
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn autostart_program(entry: &str) -> Option<PathBuf> {
    let line = entry.lines().find_map(|line| line.strip_prefix("Exec="))?;
    let quoted = line
        .strip_prefix('"')?
        .strip_suffix(TRAY_ARGUMENT)?
        .trim_end()
        .strip_suffix('"')?;
    Some(
        quoted
            .replace(r"\\\\", "\0")
            .replace(r"\\", "")
            .replace('\0', r"\")
            .replace("%%", "%")
            .into(),
    )
}
/// Desktops switch an entry off with one of these lines instead of deleting it.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn autostart_enabled(entry: &str) -> bool {
    !entry.lines().any(|line| {
        let line = line.replace(' ', "").to_ascii_lowercase();
        line == "hidden=true" || line == "x-gnome-autostart-enabled=false"
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::*;
    use std::{fs, io};

    fn file() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("autostart/token-usage.desktop"))
    }
    fn entry() -> Option<String> {
        fs::read_to_string(file()?).ok()
    }
    pub fn state() -> State {
        match entry() {
            None => State::Off,
            Some(entry) if autostart_enabled(&entry) => State::On,
            Some(_) => State::Blocked,
        }
    }
    pub fn listed() -> Option<PathBuf> {
        autostart_program(&entry()?)
    }
    pub fn add(exe: &Path) -> io::Result<()> {
        write(file(), &autostart_entry(exe))
    }
    pub fn remove() -> io::Result<()> {
        erase(file())
    }
}

#[cfg(unix)]
fn write(file: Option<PathBuf>, text: &str) -> std::io::Result<()> {
    let file = file.ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    crate::storage::atomic_write(&file, text.as_bytes()).map_err(std::io::Error::other)
}
#[cfg(unix)]
fn erase(file: Option<PathBuf>) -> std::io::Result<()> {
    match file.map(std::fs::remove_file) {
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_to_try_out_leaves_the_entry_alone() {
        if crate::development() {
            assert_eq!(state(), State::Unavailable);
            assert!(set(true).is_err());
            assert!(set(false).is_err());
        }
    }

    #[test]
    fn windows_starts_the_quoted_program_in_the_tray() {
        let exe = Path::new(r"C:\Users\Ada B\AppData\Local\Token Usage\token-usage.exe");
        let command = command_line(exe);
        assert_eq!(
            command,
            r#""C:\Users\Ada B\AppData\Local\Token Usage\token-usage.exe" --tray"#
        );
        assert_eq!(program(&command), exe);
        assert_eq!(
            program(r"C:\token-usage.exe --tray"),
            Path::new(r"C:\token-usage.exe")
        );
    }

    #[test]
    fn windows_marks_a_switched_off_entry_with_an_odd_byte() {
        assert!(approved(None));
        assert!(approved(Some(&[2, 0, 0])));
        assert!(approved(Some(&[6, 0, 0])));
        assert!(!approved(Some(&[3, 0, 0])));
        assert!(!approved(Some(&[7, 0, 0])));
    }

    #[test]
    fn the_mac_agent_opens_the_bundle_in_the_background() {
        let bundle = Path::new("/Applications/A & B/Token Usage.app");
        let plist = launch_agent(bundle);
        assert!(plist.contains("<string>/Applications/A &amp; B/Token Usage.app</string>"));
        assert!(plist.contains("<string>--tray</string>"));
        assert_eq!(launch_agent_bundle(&plist).as_deref(), Some(bundle));
    }

    #[test]
    fn a_mac_app_outside_its_disk_image_can_start_at_login() {
        let inside = |root: &str| {
            installed_bundle(&Path::new(root).join("Token Usage.app/Contents/MacOS/token-usage"))
        };
        assert!(inside("/Applications").is_some());
        assert!(inside("/Users/ada/Applications").is_some());
        assert!(inside("/Volumes/Token Usage").is_none());
        assert!(inside("/private/var/folders/x/T/AppTranslocation/1/d").is_none());
        assert!(installed_bundle(Path::new("/src/target/debug/token-usage")).is_none());
    }

    #[test]
    fn the_linux_entry_survives_odd_paths_and_shows_when_it_is_off() {
        for path in [
            "/home/ada/.local/bin/token-usage",
            r#"/a b/100%/$x/"q"\z/t"#,
        ] {
            let entry = autostart_entry(Path::new(path));
            assert_eq!(autostart_program(&entry).as_deref(), Some(Path::new(path)));
            assert!(autostart_enabled(&entry));
        }
        let entry = autostart_entry(Path::new("/bin/token-usage"));
        assert!(entry.contains("Exec=\"/bin/token-usage\" --tray\n"));
        assert!(!autostart_enabled(&format!("{entry}Hidden=true\n")));
        assert!(!autostart_enabled(&entry.replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false"
        )));
    }
}
