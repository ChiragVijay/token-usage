use crate::model::{Provider, ProviderStatus};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub const DEFAULT_REFRESH_SECONDS: u64 = 1800;
pub const REFRESH_INTERVALS: [u64; 4] = [300, 600, 1800, 3600];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default = "default_online")]
    pub online: bool,
    #[serde(deserialize_with = "enabled")]
    pub enabled: [bool; Provider::COUNT],
    /// Show an agent on the dashboard even when discovery did not find it.
    #[serde(default, deserialize_with = "show_hidden")]
    pub show_hidden: [bool; Provider::COUNT],
    pub dark: bool,
    pub privacy: bool,
    pub refresh_seconds: u64,
    /// Send a notification when a limit is set to run out early, or is back.
    pub alerts: bool,
    #[serde(deserialize_with = "custom_homes")]
    pub custom_homes: [Vec<PathBuf>; Provider::COUNT],
    pub cursor_imports: Vec<PathBuf>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            online: default_online(),
            enabled: [true; Provider::COUNT],
            show_hidden: [false; Provider::COUNT],
            dark: false,
            privacy: false,
            refresh_seconds: DEFAULT_REFRESH_SECONDS,
            alerts: false,
            custom_homes: Default::default(),
            cursor_imports: vec![],
        }
    }
}
fn default_online() -> bool {
    true
}
fn show_hidden<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[bool; Provider::COUNT], D::Error> {
    let values = Vec::<bool>::deserialize(deserializer)?;
    let mut result = [false; Provider::COUNT];
    for (slot, value) in result.iter_mut().zip(values) {
        *slot = value;
    }
    Ok(result)
}
/// The dashboard lists an agent when discovery found it, or when Settings
/// turned it on. A custom folder or a Cursor CSV counts as that choice.
pub fn listed_on_dashboard(config: &Config, status: &ProviderStatus) -> bool {
    let index = status.provider.index();
    if !config.enabled[index] {
        return false;
    }
    status.detected
        || config.show_hidden[index]
        || !config.custom_homes[index].is_empty()
        || (status.provider == Provider::Cursor && !config.cursor_imports.is_empty())
}
fn enabled<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[bool; Provider::COUNT], D::Error> {
    let values = Vec::<bool>::deserialize(deserializer)?;
    let mut result = [true; Provider::COUNT];
    for (slot, value) in result.iter_mut().zip(values) {
        *slot = value;
    }
    Ok(result)
}
fn custom_homes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[Vec<PathBuf>; Provider::COUNT], D::Error> {
    let values = Vec::<Vec<PathBuf>>::deserialize(deserializer)?;
    let mut result = std::array::from_fn(|_| vec![]);
    for (slot, value) in result.iter_mut().zip(values) {
        *slot = value;
    }
    Ok(result)
}
static DEVELOPMENT: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Keeps what this process saves apart from the installed app's. Both can run at
/// once, and each writes its own full copy of the settings.
pub fn use_development_folder() {
    let _ = DEVELOPMENT.set(());
}

pub fn data_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("TOKEN_USAGE_DATA_DIR").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/share")))
        .context("No per-user application data directory is available")
        .map(|base| {
            base.join(if DEVELOPMENT.get().is_some() {
                "token-usage-development"
            } else {
                "token-usage"
            })
        })
}
pub(crate) fn private_data_dir() -> Result<PathBuf> {
    let path = data_dir()?;
    crate::storage::private_directory(&path)?;
    Ok(path)
}
impl Config {
    pub fn load() -> Result<Self> {
        let path = data_dir()?.join("settings.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        let mut config: Self = serde_json::from_slice(&crate::input::read(
            fs::File::open(&path)?,
            crate::input::AUTH_BYTES,
        )?)
        .context("Settings could not be read")?;
        if !REFRESH_INTERVALS.contains(&config.refresh_seconds) {
            config.refresh_seconds = DEFAULT_REFRESH_SECONDS;
        }
        Ok(config)
    }
    pub fn save(&self) -> Result<()> {
        let path = private_data_dir()?.join("settings.json");
        crate::storage::atomic_write(&path, &serde_json::to_vec_pretty(self)?)
            .context("Settings could not be saved")
    }
}

/// Where the main window was last placed, in logical pixels. Kept apart from
/// settings so moving the window never counts as a settings change.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl Placement {
    pub fn load() -> Option<Self> {
        let bytes = fs::read(data_dir().ok()?.join("window.json")).ok()?;
        let placement: Self = serde_json::from_slice(&bytes).ok()?;
        placement.sane().then_some(placement)
    }
    pub fn save(&self) -> Result<()> {
        let path = private_data_dir()?.join("window.json");
        crate::storage::atomic_write(&path, &serde_json::to_vec(self)?)
            .context("Window position could not be saved")
    }
    fn sane(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
            && self.width >= 420.
            && self.height >= 400.
            && self.width <= 10_000.
            && self.height <= 10_000.
    }
}

#[cfg(test)]
mod placement_tests {
    use super::{Config, Placement};
    #[test]
    fn alerts_are_off_until_turned_on() {
        assert!(!Config::default().alerts);
        let old: Config = serde_json::from_str(r#"{"online":true,"privacy":true}"#).unwrap();
        assert!(!old.alerts);
        let on: Config = serde_json::from_str(r#"{"alerts":true}"#).unwrap();
        assert!(on.alerts);
    }
    #[test]
    fn placements_outside_reason_are_ignored() {
        let ok = Placement {
            x: -1200.,
            y: 40.,
            width: 1280.,
            height: 860.,
        };
        assert!(ok.sane());
        assert!(!Placement { width: 10., ..ok }.sane());
        assert!(!Placement { x: f32::NAN, ..ok }.sane());
    }
}
