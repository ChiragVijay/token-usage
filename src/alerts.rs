//! Which limits are worth a notification, each once per limit window.
//!
//! A warning goes out when the limit that decides whether a tool lasts is set
//! to run out before it resets: the same test as the dot on the tray icon.
//! After a warning, the reset is worth one too. What was said is kept on disk,
//! so a restart does not repeat it.

use crate::{
    config,
    model::{LimitWindow, Provider, ProviderStatus},
    runway::{self, Forecast},
};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

/// A warning needs a reading at most this old.
const FRESH: Duration = Duration::hours(2);
/// A reset is news for this long, for a computer that was off when it came.
const RESET_NEWS: Duration = Duration::hours(24);
/// Providers round a reset differently from one check to the next. Up to a
/// twentieth of the window it is still the same one.
const SAME_RESET_PART: i32 = 20;
/// A reset ahead of time is only called one with this much left. With less it
/// may as well be another account.
const REFILLED: f64 = 90.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Gone at this moment, before the reset.
    RunsOut(DateTime<Utc>),
    /// Already gone when it was first seen.
    Spent,
    /// The limit that was warned about started again.
    Reset,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Alert {
    pub provider: Provider,
    /// The limit's label, as the provider reports it.
    pub label: String,
    pub kind: Kind,
    /// Percent of the limit left.
    pub left: f64,
    pub resets_at: DateTime<Utc>,
}

/// A warning that went out, for as long as its window lasts.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Warned {
    provider: Provider,
    label: String,
    resets_at: DateTime<Utc>,
    #[serde(default)]
    account: Option<String>,
}
impl Warned {
    fn about(&self, status: &ProviderStatus, limit: &LimitWindow) -> bool {
        self.provider == status.provider && self.label == limit.label
    }
}

/// What people were already told.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Told {
    #[serde(default)]
    warned: Vec<Warned>,
}

impl Told {
    /// An unreadable file counts as nothing said yet.
    pub fn load() -> Self {
        config::data_dir()
            .ok()
            .and_then(|dir| std::fs::read(dir.join("alerts.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> Result<()> {
        let path = config::private_data_dir()?.join("alerts.json");
        crate::storage::atomic_write(&path, &serde_json::to_vec(self)?)
            .context("What was already announced could not be saved")
    }

    /// What to say now. Everything returned is remembered as said.
    pub fn check<'a>(
        &mut self,
        statuses: impl IntoIterator<Item = &'a ProviderStatus>,
        now: DateTime<Utc>,
    ) -> Vec<Alert> {
        let statuses = statuses.into_iter().collect::<Vec<_>>();
        let mut alerts = vec![];
        self.warned.retain(|warned| {
            let status = statuses
                .iter()
                .find(|status| status.provider == warned.provider);
            // Another account has its own limits; this one is not back.
            if let Some((now, then)) = status
                .and_then(|status| status.account_fingerprint.as_ref())
                .zip(warned.account.as_ref())
                && now != then
            {
                return false;
            }
            let reset = if warned.resets_at <= now {
                // A tool that is switched off since then is not worth a word.
                status.is_some() && now - warned.resets_at <= RESET_NEWS
            } else {
                match status.and_then(|status| {
                    let limit = status
                        .limits
                        .iter()
                        .find(|limit| warned.about(status, limit))?;
                    let at = limit.resets_at?;
                    (at - warned.resets_at > slack(limit)).then_some(limit)
                }) {
                    // Started again early, or only a corrected date.
                    Some(limit) => limit.remaining() >= REFILLED,
                    None => return true,
                }
            };
            if reset {
                alerts.push(Alert {
                    provider: warned.provider,
                    label: warned.label.clone(),
                    kind: Kind::Reset,
                    left: 100.,
                    resets_at: warned.resets_at,
                });
            }
            false
        });
        for status in statuses {
            let fresh = !status.stale && status.checked_at.is_some_and(|at| now - at <= FRESH);
            let Some(limit) = runway::binding(status, now).filter(|_| fresh) else {
                continue;
            };
            let (Forecast::RunsOut(out), Some(resets_at)) =
                (runway::forecast(limit, now), limit.resets_at)
            else {
                continue;
            };
            if self.warned.iter().any(|warned| warned.about(status, limit)) {
                continue;
            }
            self.warned.push(Warned {
                provider: status.provider,
                label: limit.label.clone(),
                resets_at,
                account: status.account_fingerprint.clone(),
            });
            alerts.push(Alert {
                provider: status.provider,
                label: limit.label.clone(),
                kind: if limit.remaining() <= 0. {
                    Kind::Spent
                } else {
                    Kind::RunsOut(out)
                },
                left: limit.remaining(),
                resets_at,
            });
        }
        alerts
    }
}

fn slack(limit: &LimitWindow) -> Duration {
    limit
        .duration_minutes
        .and_then(|minutes| i64::try_from(minutes).ok())
        .and_then(Duration::try_minutes)
        .map_or(Duration::hours(1), |window| window / SAME_RESET_PART)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hours: f64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_796_000_000 + (hours * 3600.) as i64, 0).unwrap()
    }
    /// A weekly limit read at `hours`, resetting at hour 100.
    fn weekly(left: f64, hours: f64) -> ProviderStatus {
        let mut status = ProviderStatus::empty(Provider::Claude);
        status.limits = vec![limit("Weekly", left, 100.)];
        status.checked_at = Some(at(hours));
        status.stale = false;
        status
    }
    fn limit(label: &str, left: f64, reset: f64) -> LimitWindow {
        LimitWindow {
            label: label.into(),
            used_percent: 100. - left,
            resets_at: Some(at(reset)),
            duration_minutes: Some(10080),
            credits: None,
        }
    }
    fn kinds(told: &mut Told, status: &ProviderStatus, hours: f64) -> Vec<Kind> {
        told.check([status], at(hours))
            .into_iter()
            .map(|alert| alert.kind)
            .collect()
    }
    fn restart(told: &Told) -> Told {
        serde_json::from_slice(&serde_json::to_vec(told).unwrap()).unwrap()
    }

    #[test]
    fn a_warning_goes_out_once_per_window_even_after_a_restart() {
        let mut told = Told::default();
        // On pace first, then ahead of it.
        assert_eq!(kinds(&mut told, &weekly(70., 0.), 0.), []);
        let first = kinds(&mut told, &weekly(20., 10.), 10.);
        assert!(matches!(first[..], [Kind::RunsOut(_)]), "{first:?}");
        assert_eq!(kinds(&mut told, &weekly(20., 10.), 10.1), []);
        let mut told = restart(&told);
        // Calmer for a while, then ahead again, then gone: all the same window.
        assert_eq!(kinds(&mut told, &weekly(19., 70.), 70.), []);
        assert_eq!(kinds(&mut told, &weekly(4., 71.), 71.), []);
        assert_eq!(kinds(&mut told, &weekly(0., 72.), 72.), []);
        // The next window starts over.
        assert_eq!(kinds(&mut told, &weekly(0., 72.), 100.), [Kind::Reset]);
        let mut next = weekly(40., 150.);
        next.limits[0].resets_at = Some(at(268.));
        assert_eq!(kinds(&mut told, &next, 150.).len(), 1);
    }

    #[test]
    fn a_limit_already_gone_says_so() {
        let mut told = Told::default();
        assert_eq!(kinds(&mut told, &weekly(0., 50.), 50.), [Kind::Spent]);
    }

    #[test]
    fn calm_and_unsettled_limits_stay_quiet() {
        let mut told = Told::default();
        // Hour 100 minus a week is the start; half a week in, half used is a close call.
        let close = weekly(48.8, 16.);
        assert!(matches!(
            runway::forecast(&close.limits[0], at(16.)),
            Forecast::Close(_)
        ));
        assert_eq!(kinds(&mut told, &close, 16.), []);
        // Hours after a reset there is no pace yet.
        assert_eq!(kinds(&mut told, &weekly(85., -66.), -66.), []);
        // Nothing was warned about, so its reset is no news.
        assert_eq!(kinds(&mut told, &weekly(48.8, 16.), 100.), []);
    }

    #[test]
    fn a_five_hour_limit_never_warns() {
        let mut status = weekly(90., 0.);
        let mut session = limit("5-hour session", 0., 2.);
        session.duration_minutes = Some(300);
        status.limits.push(session);
        assert_eq!(kinds(&mut Told::default(), &status, 0.), []);
    }

    #[test]
    fn old_readings_do_not_warn() {
        let mut told = Told::default();
        let mut stale = weekly(20., 10.);
        stale.stale = true;
        assert_eq!(kinds(&mut told, &stale, 10.), []);
        assert_eq!(kinds(&mut told, &weekly(20., 10.), 12.5), []);
        assert_eq!(kinds(&mut told, &weekly(20., 10.), 11.).len(), 1);
    }

    #[test]
    fn a_reset_is_news_for_a_day() {
        for (later, news) in [(100., 1), (123., 1), (125., 0)] {
            let mut told = Told::default();
            kinds(&mut told, &weekly(20., 10.), 10.);
            // The computer was off since; only the old reading is there.
            let mut old = weekly(20., 10.);
            old.stale = true;
            assert_eq!(kinds(&mut told, &old, later).len(), news, "{later}");
            assert_eq!(kinds(&mut told, &old, later), []);
        }
    }

    #[test]
    fn an_early_reset_is_told_from_a_corrected_date() {
        let mut told = Told::default();
        kinds(&mut told, &weekly(20., 10.), 10.);
        // Rounded a little differently: the same window.
        let mut same = weekly(18., 11.);
        same.limits[0].resets_at = Some(at(101.));
        assert_eq!(kinds(&mut told.clone(), &same, 11.), []);
        // Refilled by the provider ahead of time.
        let mut early = weekly(100., 11.);
        early.limits[0].resets_at = Some(at(179.));
        assert_eq!(kinds(&mut told.clone(), &early, 11.), [Kind::Reset]);
        // A date moved with nothing refilled is not a reset. It is a new window to warn about.
        let mut moved = weekly(18., 11.);
        moved.limits[0].resets_at = Some(at(120.));
        let alerts = kinds(&mut told, &moved, 11.);
        assert!(matches!(alerts[..], [Kind::RunsOut(_)]), "{alerts:?}");
    }

    #[test]
    fn another_account_or_a_tool_left_out_is_not_back() {
        let mut told = Told::default();
        let mut first = weekly(20., 10.);
        first.account_fingerprint = Some("first".into());
        kinds(&mut told, &first, 10.);
        assert!(told.clone().check([], at(101.)).is_empty());
        let mut other = weekly(100., 11.);
        other.account_fingerprint = Some("other".into());
        other.limits[0].resets_at = Some(at(179.));
        assert_eq!(kinds(&mut told, &other, 11.), []);
    }

    #[test]
    fn each_limit_of_a_tool_is_its_own() {
        let mut told = Told::default();
        let mut status = weekly(60., 10.);
        status.limits.push(limit("Weekly | Opus", 15., 100.));
        let alerts = told.check([&status], at(10.));
        assert_eq!(alerts[0].label, "Weekly | Opus");
        assert!(told.check([&status], at(10.)).is_empty());
        status.limits.pop();
        status.limits[0].used_percent = 90.;
        assert_eq!(told.check([&status], at(10.))[0].label, "Weekly");
    }
}
