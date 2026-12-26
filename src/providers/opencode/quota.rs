use crate::model::LimitWindow;
use crate::providers::http::window;
use anyhow::{Context, Result};
use chrono::{DateTime, Months, Utc};
use serde_json::Value;

pub fn limits(body: &Value, captured_at: DateTime<Utc>) -> Result<Vec<LimitWindow>> {
    let usage = body
        .get("usage")
        .filter(|v| v.is_object())
        .context("OpenCode returned an unreadable usage response")?;
    let mut limits = vec![];
    for (key, label, minutes) in [
        ("rolling", "5-hour session", 300),
        ("weekly", "Weekly", 10080),
        ("monthly", "Monthly", 43200),
    ] {
        let data = &usage[key];
        let mut limit = window(label, &data["percent"], &data["resetsAt"], Some(minutes))
            .context("OpenCode did not report all Go usage windows")?;
        if key == "rolling"
            && limit.used_percent == 0.
            && limit
                .resets_at
                .is_some_and(|reset| ((reset - captured_at).num_seconds() - 18000).abs() <= 2)
        {
            limit.resets_at = None;
        }
        // A billing month is as long as its calendar month. Counting 30 days in
        // a longer one reads the pace too high and warns about limits that last.
        if key == "monthly" {
            limit.duration_minutes = limit
                .resets_at
                .and_then(|at| {
                    let start = at.checked_sub_months(Months::new(1))?;
                    u64::try_from((at - start).num_minutes()).ok()
                })
                .or(limit.duration_minutes);
        }
        limits.push(limit);
    }
    Ok(limits)
}
