//! When an allowance runs out at the pace used so far in its window.

use crate::model::{LimitWindow, ProviderStatus};
use chrono::{DateTime, Duration, Utc};

/// Windows this short or shorter are sessions; longer ones are the allowance
/// that decides whether the week (or month) lasts.
const SESSION_MAX_MINUTES: u64 = 24 * 60;
/// Too little of the window has passed to read a pace from it.
const MIN_ELAPSED: Duration = Duration::minutes(15);

/// The account's short session window, if it reports one.
pub fn session(status: &ProviderStatus) -> Option<&LimitWindow> {
    status.limits.iter().find(|limit| {
        limit
            .duration_minutes
            .is_some_and(|m| m <= SESSION_MAX_MINUTES)
    })
}

/// The long allowance that binds first: the one that runs out soonest, else
/// the one with the least left. Credit balances count when nothing else does.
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
                let (ra, rb) = (runs_out(a, now), runs_out(b, now));
                match (ra, rb) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => a.remaining().total_cmp(&b.remaining()),
                }
            })
            .map(|(index, _)| index)
    };
    pick(&long).map(|index| long[index])
}

/// The moment this allowance runs out at the average pace of its window so
/// far, when that comes before the reset. `None` means it lasts, or there is
/// not enough to go on.
pub fn runs_out(limit: &LimitWindow, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let reset = limit.resets_at?;
    if reset <= now {
        return None;
    }
    if limit.used_percent >= 100. {
        return Some(now);
    }
    let duration = Duration::minutes(i64::try_from(limit.duration_minutes?).ok()?);
    let elapsed = now - (reset - duration);
    if elapsed < MIN_ELAPSED || limit.used_percent <= 0. {
        return None;
    }
    let per_second = limit.used_percent / elapsed.num_seconds() as f64;
    let seconds = (100. - limit.used_percent) / per_second;
    if !seconds.is_finite() || seconds > (reset - now).num_seconds() as f64 {
        return None;
    }
    Some(now + Duration::seconds(seconds as i64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;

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
    fn steady_use_lasts_until_the_reset() {
        let now = Utc::now();
        assert!(runs_out(&window("Weekly", 40., 10080, 84, now), now).is_none());
        // Just reset: too early to read a pace.
        assert!(runs_out(&window("Weekly", 5., 10080, 168, now), now).is_none());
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
