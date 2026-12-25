use crate::model::LimitWindow;
use crate::providers::http::window;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What `agy usage --json` prints. A valid, even empty, answer counts; a field
/// that is missing stays unknown.
pub fn limits(output: &Value) -> Option<Vec<LimitWindow>> {
    if output["status"] != "SUCCESS" {
        return None;
    }
    let groups = output.pointer("/command/data/groups")?.as_array()?;
    let mut buckets = BTreeMap::new();
    for bucket in groups
        .iter()
        .filter_map(|group| group["buckets"].as_array())
        .flatten()
    {
        // A switched-off allowance still reports a full balance.
        if bucket["disabled"] == true {
            continue;
        }
        let Some(id) = bucket["id"].as_str() else {
            continue;
        };
        let Some(fraction) = bucket["remaining_fraction"]
            .as_f64()
            .filter(|f| f.is_finite())
        else {
            continue;
        };
        buckets
            .entry(id)
            .or_insert((fraction, &bucket["reset_time"]));
    }
    let sep = crate::analytics::separator();
    Some(
        [
            ("gemini-5h", format!("Gemini{sep}5-hour"), 300),
            ("gemini-weekly", format!("Gemini{sep}weekly"), 10080),
            (
                "gemini-argon-wtu-weekly",
                format!("Gemini Argon{sep}weekly"),
                10080,
            ),
            ("3p-5h", format!("Claude / GPT{sep}5-hour"), 300),
            ("3p-weekly", format!("Claude / GPT{sep}weekly"), 10080),
        ]
        .into_iter()
        .filter_map(|(id, label, mins)| {
            let (fraction, reset) = buckets.get(id)?;
            let mut limit = window(
                &label,
                &json!((1. - fraction.clamp(0., 1.)) * 100.),
                reset,
                Some(mins),
            )?;
            if mins == 300 && *fraction >= 1. {
                limit.resets_at = None;
            }
            Some(limit)
        })
        .collect(),
    )
}
