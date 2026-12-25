//! What `kiro-cli` prints for `/usage`.
use crate::model::{CreditBalance, LimitWindow};
use crate::providers::live::LiveData;
use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};

/// The words without colors or the frame around them.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        if char != '\u{1b}' {
            plain.push(if matches!(char, '┃' | '│') {
                ' '
            } else {
                char
            });
            continue;
        }
        match chars.next() {
            Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            Some(']') => while chars.next().is_some_and(|c| c != '\u{7}') {},
            _ => {}
        }
    }
    plain
}
fn number(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', "")
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite() && *number >= 0.)
}
fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = &text[text.find(start)? + start.len()..];
    Some(&rest[..rest.find(end)?])
}
/// "2027-01-01", or "01/01" for the next one. Kiro's months start at midnight UTC.
fn reset(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let rest = &text[text.find("resets on ")? + "resets on ".len()..];
    let date: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '/'))
        .collect();
    let day = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .ok()
        .or_else(|| {
            let (month, day) = date.split_once('/')?;
            let day = NaiveDate::from_ymd_opt(now.year(), month.parse().ok()?, day.parse().ok()?)?;
            if day > now.date_naive() {
                Some(day)
            } else {
                day.checked_add_months(Months::new(12))
            }
        })?;
    Some(day.and_hms_opt(0, 0, 0)?.and_utc())
}
fn window(label: &str, used: f64, limit: f64) -> Option<LimitWindow> {
    (limit > 0.).then(|| LimitWindow {
        label: label.into(),
        used_percent: (used / limit * 100.).clamp(0., 100.),
        resets_at: None,
        duration_minutes: None,
        credits: Some(CreditBalance { used, limit }),
    })
}
/// "Launch grant: 5.25/100 credits used, expires in 7 days"
fn bonus(line: &str, now: DateTime<Utc>) -> Option<LimitWindow> {
    let amounts = line.split(" credits used").next()?;
    let (used, limit) = amounts.rsplit(' ').next()?.split_once('/')?;
    let mut limit = window("Bonus credits", number(used)?, number(limit)?)?;
    limit.resets_at = between(line, "expires in ", " day")
        .and_then(|days| days.trim().parse().ok())
        .filter(|days| (0..=3660).contains(days))
        .map(|days| now + chrono::Duration::days(days));
    Some(limit)
}
/// Nothing when this is not a report with its numbers.
pub fn report(text: &str, now: DateTime<Utc>) -> Option<LiveData> {
    let text = plain(text);
    let mut limits = vec![];
    let covered = text.find(" covered in plan").and_then(|end| {
        let start = text[..end].rfind('(')? + 1;
        let (used, limit) = text[start..end].split_once(" of ")?;
        Some((number(used)?, number(limit)?))
    });
    if let Some((used, limit)) = covered
        && let Some(mut credits) = window("Monthly credits", used, limit)
    {
        credits.resets_at = reset(&text, now);
        credits.duration_minutes = credits.resets_at.and_then(|at| {
            let start = at.checked_sub_months(Months::new(1))?;
            u64::try_from((at - start).num_minutes()).ok()
        });
        limits.push(credits);
    }
    limits.extend(
        text.lines()
            .filter(|line| line.contains(" credits used"))
            .filter_map(|line| bonus(line.trim(), now)),
    );
    // Shared credits have no limit of one's own: "Credits (0.22 used)".
    let shared = text
        .lines()
        .any(|line| line.trim().starts_with("Credits (") && line.contains(" used)"));
    if limits.is_empty() && !shared {
        return None;
    }
    let plan = text.lines().find_map(|line| {
        let name = line
            .split('|')
            .map(str::trim)
            .find(|part| part.starts_with("KIRO "))?;
        Some(name.to_string())
    });
    Some(LiveData {
        limits,
        plan,
        ..Default::default()
    })
}
