//! Small adapter dispatcher; each provider owns its network and accounting formats.
pub use super::{
    claude::claude_limits,
    codex::{codex_limits, codex_plan},
    cursor::{cursor_limits, parse_cursor_events},
};
use crate::model::{LimitWindow, Provider, UsageRecord};
use anyhow::Result;
use chrono::{DateTime, Utc};
use reqwest::blocking::Client;
use std::{path::PathBuf, time::Duration};
#[derive(Clone, Default)]
pub struct LiveData {
    pub limits: Vec<LimitWindow>,
    pub plan: Option<String>,
    pub records: Vec<UsageRecord>,
    /// Why the account's usage history could not be read. Its limits still count.
    pub history_error: Option<String>,
    /// When the limits were read, if that was not just now.
    pub checked_at: Option<DateTime<Utc>>,
    /// A hash of the account that answered, for a tool with more than one sign-in.
    pub account: Option<String>,
}
pub(super) fn fingerprint(provider: Provider, homes: &[PathBuf]) -> Result<Option<String>> {
    match provider {
        Provider::OpenCode => super::opencode::fingerprint(homes),
        _ => Ok(None),
    }
}
pub fn fetch(provider: Provider, homes: &[PathBuf], history: bool) -> Result<LiveData> {
    let client = Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("TokenUsage/", env!("CARGO_PKG_VERSION")))
        .build()?;
    match provider {
        Provider::Codex => super::codex::fetch(homes),
        Provider::Claude => super::claude::fetch(homes),
        Provider::Cursor => super::cursor::fetch(&client, homes, history),
        Provider::Kiro => super::kiro::fetch(&client, homes),
        Provider::Antigravity => super::antigravity::fetch(homes),
        Provider::OpenCode => super::opencode::fetch(&client, homes),
    }
}
