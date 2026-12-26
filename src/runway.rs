//! When an allowance runs out at the pace used so far in its window.

use crate::model::{LimitWindow, ProviderStatus};
use chrono::{DateTime, Duration, Utc};

/// Windows this short or shorter are sessions; longer ones are the allowance
/// that decides whether the week (or month) lasts.
const SESSION_MAX_MINUTES: u64 = 24 * 60;
/// A pace is read once this part of the window has passed: a tenth, about 17
/// hours of a week. One busy session right after a reset says little.
const SETTLED_PART: i32 = 10;
/// Sooner than that, only when this much is already gone.
const HEAVY_USE: f64 = 50.;
/// Even then, less time than this is not a pace.
const MIN_ELAPSED: Duration = Duration::minutes(15);

/// Running out this close to the reset is too fine a line for a warning: a
/// twentieth of the window, about 8 hours of a week or a day and a half of a month.
const CLOSE_PART: i32 = 20;
/// But an allowance that is gone this soon is always worth one.
const SOON: Duration = Duration::hours(12);

/// What the use so far says about an allowance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Forecast {
    /// Gone at this moment, which comes before the reset.
    RunsOut(DateTime<Utc>),
    /// Gone at this moment, only shortly before the reset. One quiet day and it lasts.
    Close(DateTime<Utc>),
    /// Still something left at the reset.
    Lasts,
    /// The window has only just started.
    TooEarly,
    /// The provider gives no reset, or not how long the window is.
    Unknown,
}

/// The account's short session window, if it reports one.
pub fn session(status: &ProviderStatus) -> Option<&LimitWindow> {
    status.limits.iter().find(|limit| {
        limit
            .duration_minutes
            .is_some_and(|m| m <= SESSION_MAX_MINUTES)
    })
}

/// The long allowance that binds first: the one that runs out soonest, else
/// one that might, else the one with the least left. Credit balances count when nothing else does.
pub fn binding(status: &ProviderStatus, now: DateTime<Utc>) -> Option<&LimitWindow> {
    let long = status
        .limits
        .iter()
        .filter(|limit| {
            !limit
                .duration_minutes
                .is_some_and(|m| m <= SESSION_MAX_MINUTES)
        })
        .collect::<Vec<_>>();
    // Credit pools add up: a spent trial does not matter while another has credits.
    let spent = |limit: &LimitWindow| limit.credits.is_some() && limit.remaining() <= 0.;
    let funded = long
        .iter()
        .any(|limit| limit.credits.is_some() && !spent(limit));
    let long = long
        .into_iter()
        .filter(|limit| !(funded && spent(limit)))
        .collect::<Vec<_>>();
    let pick = |limits: &[&'_ LimitWindow]| -> Option<usize> {
        limits
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let rank = |limit| match forecast(limit, now) {
                    Forecast::RunsOut(at) => (0, Some(at)),
                    Forecast::Close(at) => (1, Some(at)),
                    _ => (2, None),
                };
                rank(a)
                    .cmp(&rank(b))
                    .then(a.remaining().total_cmp(&b.remaining()))
            })
            .map(|(index, _)| index)
    };
    pick(&long).map(|index| long[index])
}

/// Whether this allowance lasts at the average pace of its window so far.
pub fn forecast(limit: &LimitWindow, now: DateTime<Utc>) -> Forecast {
    let Some(reset) = limit.resets_at.filter(|reset| *reset > now) else {
        return Forecast::Unknown;
    };
    if limit.used_percent >= 100. {
        return Forecast::RunsOut(now);
    }
    let Some(duration) = limit
        .duration_minutes
        .and_then(|minutes| i64::try_from(minutes).ok())
        .and_then(Duration::try_minutes)
    else {
        return Forecast::Unknown;
    };
    let elapsed = now - (reset - duration);
    let settled = elapsed >= duration / SETTLED_PART;
    if elapsed < MIN_ELAPSED || !settled && limit.used_percent < HEAVY_USE {
        return Forecast::TooEarly;
    }
    let per_second = limit.used_percent / elapsed.num_seconds() as f64;
    let seconds = (100. - limit.used_percent) / per_second;
    if !seconds.is_finite() || seconds > (reset - now).num_seconds() as f64 {
        return Forecast::Lasts;
    }
    let out = now + Duration::seconds(seconds as i64);
    if reset - out <= duration / CLOSE_PART && out - now > SOON {
        Forecast::Close(out)
    } else {
        Forecast::RunsOut(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;

    fn runs_out(limit: &LimitWindow, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match forecast(limit, now) {
            Forecast::RunsOut(at) => Some(at),
            _ => None,
        }
    }

    fn window(
        label: &str,
        used: f64,
        minutes: u64,
        reset_in_hours: i64,
        now: DateTime<Utc>,
    ) -> LimitWindow {
        LimitWindow {
            label: label.into(),
            used_percent: used,
            resets_at: Some(now + Duration::hours(reset_in_hours)),
            duration_minutes: Some(minutes),
            credits: None,
        }
    }

    #[test]
    fn fast_use_runs_out_before_the_reset() {
        let now = Utc::now();
        // Half the week gone, 80% used: 20% left at 80%/3.5 days runs out in under a day.
        let limit = window("Weekly", 80., 10080, 84, now);
        let out = runs_out(&limit, now).expect("runs out");
        let hours = (out - now).num_hours();
        assert!((20..=22).contains(&hours), "{hours}");
    }

    #[test]
    fn a_busy_start_to_the_week_is_not_a_forecast() {
        let now = Utc::now();
        // 11% in the first two hours: over the pace, and no reason to warn.
        let start = window("Weekly", 11., 10080, 166, now);
        assert_eq!(forecast(&start, now), Forecast::TooEarly);
        assert_eq!(runs_out(&start, now), None);
        // A tenth of the week is 16.8 hours. The same pace counts from there on.
        let before = window("Weekly", 49., 10080, 152, now);
        assert_eq!(forecast(&before, now), Forecast::TooEarly);
        let after = window("Weekly", 49., 10080, 151, now);
        assert!(runs_out(&after, now).is_some());
        // Little use by then lasts, and none at all does too.
        for used in [0., 5.] {
            let limit = window("Weekly", used, 10080, 151, now);
            assert_eq!(forecast(&limit, now), Forecast::Lasts);
        }
        // The same share of a month is three days.
        let month = |hours| forecast(&window("Monthly", 30., 43200, hours, now), now);
        assert_eq!(month(720 - 71), Forecast::TooEarly);
        assert!(matches!(month(720 - 72), Forecast::RunsOut(_)));
    }

    #[test]
    fn heavy_early_use_warns_at_once() {
        let now = Utc::now();
        // Half the week's allowance in four hours: the rest goes in four more.
        let out = runs_out(&window("Weekly", 50., 10080, 164, now), now).expect("runs out");
        assert_eq!((out - now).num_hours(), 4);
        // Minutes after the reset there is still no pace to read.
        let mut fresh = window("Weekly", 60., 10080, 168, now);
        assert_eq!(forecast(&fresh, now), Forecast::TooEarly);
        // Nor when the provider's clock is a little ahead of this one.
        fresh.resets_at = Some(now + Duration::minutes(10080 + 5));
        assert_eq!(forecast(&fresh, now), Forecast::TooEarly);
    }

    #[test]
    fn running_out_shortly_before_the_reset_is_a_close_call() {
        let now = Utc::now();
        // `gap` hours short of the reset, `ahead` hours from now.
        let ends = |minutes: u64, ahead: f64, gap: f64| {
            let gone = minutes as f64 / 60. - ahead - gap;
            let used = 100. * gone / (gone + ahead);
            let mut limit = window("Any", used, minutes, 0, now);
            limit.resets_at = Some(now + Duration::seconds(((ahead + gap) * 3600.) as i64));
            forecast(&limit, now)
        };
        let close = |forecast| matches!(forecast, Forecast::Close(_));
        let warns = |forecast| matches!(forecast, Forecast::RunsOut(_));
        // A twentieth of a week is 8.4 hours, and of 30 days 36 hours.
        assert!(close(ends(10080, 48., 8.3)));
        assert!(warns(ends(10080, 48., 8.5)));
        assert!(close(ends(43200, 96., 35.5)));
        assert!(warns(ends(43200, 96., 36.5)));
        // On the line it lasts, and just short of it it might.
        assert!(close(ends(10080, 48., 0.1)));
        assert_eq!(ends(10080, 48., -0.1), Forecast::Lasts);
        // Gone within 12 hours is a warning however near the reset is.
        assert!(close(ends(10080, 12.1, 1.)));
        assert!(warns(ends(10080, 11.9, 1.)));
        assert!(warns(ends(43200, 2., 0.5)));
        // So is an allowance that is already gone.
        let spent = window("Weekly", 100., 10080, 1, now);
        assert_eq!(forecast(&spent, now), Forecast::RunsOut(now));
    }

    #[test]
    fn a_close_call_binds_after_a_warning_and_before_the_least_left() {
        let now = Utc::now();
        let mut status = ProviderStatus::empty(Provider::Claude);
        // Half the week to go: 51% used is just over the pace.
        let (close, room) = (
            window("Weekly", 51., 10080, 84, now),
            window("Weekly | Opus", 55., 10080, 60, now),
        );
        assert!(matches!(forecast(&close, now), Forecast::Close(_)));
        status.limits = vec![room, close];
        assert_eq!(binding(&status, now).unwrap().label, "Weekly");
        status
            .limits
            .push(window("Weekly | Fable", 80., 10080, 84, now));
        assert_eq!(binding(&status, now).unwrap().label, "Weekly | Fable");
    }

    #[test]
    fn a_window_of_unknown_length_has_no_forecast() {
        let now = Utc::now();
        let mut trial = window("Trial credits", 40., 10080, 84, now);
        trial.duration_minutes = None;
        assert_eq!(forecast(&trial, now), Forecast::Unknown);
        trial.duration_minutes = Some(u64::MAX);
        assert_eq!(forecast(&trial, now), Forecast::Unknown);
        trial.resets_at = None;
        assert_eq!(forecast(&trial, now), Forecast::Unknown);
        // Past its reset, the reading is out of date.
        let past = window("Weekly", 90., 10080, -1, now);
        assert_eq!(forecast(&past, now), Forecast::Unknown);
    }

    #[test]
    fn a_window_that_just_started_does_not_bind_over_one_that_runs_out() {
        let now = Utc::now();
        let mut status = ProviderStatus::empty(Provider::Claude);
        status.limits = vec![
            window("Weekly | Opus", 45., 10080, 160, now),
            window("Weekly", 60., 10080, 100, now),
        ];
        assert_eq!(binding(&status, now).unwrap().label, "Weekly");
    }

    #[test]
    fn steady_use_lasts_until_the_reset() {
        let now = Utc::now();
        let steady = window("Weekly", 40., 10080, 84, now);
        assert_eq!(forecast(&steady, now), Forecast::Lasts);
        // Spent: out now.
        assert_eq!(
            runs_out(&window("Weekly", 100., 10080, 10, now), now),
            Some(now)
        );
    }

    #[test]
    fn the_soonest_long_window_binds_and_sessions_are_separate() {
        let now = Utc::now();
        let mut status = ProviderStatus::empty(Provider::Claude);
        status.limits = vec![
            window("5-hour session", 50., 300, 2, now),
            window("Weekly", 40., 10080, 84, now),
            window("Weekly · Opus", 80., 10080, 84, now),
        ];
        assert_eq!(session(&status).unwrap().label, "5-hour session");
        assert_eq!(binding(&status, now).unwrap().label, "Weekly · Opus");
    }

    #[test]
    fn a_spent_trial_does_not_hide_the_monthly_credits() {
        let now = Utc::now();
        let mut status = ProviderStatus::empty(Provider::Kiro);
        status.limits = [("Trial credits", 100.), ("Monthly credits", 40.)]
            .map(|(label, used)| LimitWindow {
                credits: Some(crate::model::CreditBalance { used, limit: 100. }),
                ..window(label, used, 43200, 300, now)
            })
            .into();
        assert_eq!(binding(&status, now).unwrap().label, "Monthly credits");
        status.limits.pop();
        assert_eq!(binding(&status, now).unwrap().label, "Trial credits");
    }
}
