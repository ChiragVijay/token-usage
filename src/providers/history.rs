use crate::model::{Provider, Tokens, UsageRecord};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

pub fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

/// Token counts inside a record ID. The format is fixed: IDs outlive app updates,
/// and a changed one would count saved account history twice.
pub fn token_key(tokens: &Tokens) -> String {
    format!(
        "Tokens {{ input: {}, output: {}, cache_read: {}, cache_write: {} }}",
        tokens.input, tokens.output, tokens.cache_read, tokens.cache_write
    )
}

pub fn date(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.with_timezone(&Utc))
        .or_else(|| {
            let day = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
            Some(day.and_hms_opt(0, 0, 0)?.and_utc())
        })
        .or_else(|| {
            value.parse::<i64>().ok().and_then(|v| {
                DateTime::from_timestamp_millis(if v < 10_000_000_000 {
                    v.saturating_mul(1000)
                } else {
                    v
                })
            })
        })
}
pub fn uint(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| {
            value.as_f64().and_then(|number| {
                (number.is_finite() && number >= 0. && number <= u64::MAX as f64)
                    .then_some(number as u64)
            })
        })
        .or_else(|| value.as_str().and_then(|v| v.replace(',', "").parse().ok()))
        .unwrap_or(0)
}
fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or("")
}
/// The folder's own name, so a project reads the same whichever tool was used in it.
pub(super) fn project(value: &str) -> String {
    value
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .into()
}
/// Codex counts cache reads and writes inside `input_tokens`, and reasoning
/// inside `output_tokens`.
fn codex_tokens(value: &Value) -> Tokens {
    let read = uint(&value["cached_input_tokens"]);
    let write = uint(&value["cache_write_input_tokens"]);
    Tokens {
        input: uint(&value["input_tokens"])
            .saturating_sub(read)
            .saturating_sub(write),
        output: uint(&value["output_tokens"]),
        cache_read: read,
        cache_write: write,
        cache_write_1h: 0,
    }
}
/// Claude lists cache reads and writes beside `input_tokens`, not inside it.
fn claude_tokens(usage: &Value) -> Tokens {
    let hour = uint(&usage["cache_creation"]["ephemeral_1h_input_tokens"]);
    let split = hour.saturating_add(uint(&usage["cache_creation"]["ephemeral_5m_input_tokens"]));
    let cache_write = if usage["cache_creation_input_tokens"].is_null() {
        split
    } else {
        uint(&usage["cache_creation_input_tokens"])
    };
    Tokens {
        input: uint(&usage["input_tokens"]),
        output: uint(&usage["output_tokens"]),
        cache_read: uint(&usage["cache_read_input_tokens"]),
        cache_write,
        cache_write_1h: hour.min(cache_write),
    }
}
/// Keeps one record per ID in the order the IDs first appear, with the fullest usage.
#[derive(Default)]
struct Unique {
    records: Vec<UsageRecord>,
    positions: HashMap<String, usize>,
}
impl Unique {
    fn add(&mut self, record: UsageRecord) {
        match self.positions.get(&record.id) {
            Some(&at) => {
                if self.records[at].tokens.total() <= record.tokens.total() {
                    self.records[at] = record;
                }
            }
            None => {
                self.positions.insert(record.id.clone(), self.records.len());
                self.records.push(record);
            }
        }
    }
}
fn delta(value: &Tokens, old: &Tokens) -> Tokens {
    Tokens {
        input: value.input.saturating_sub(old.input),
        output: value.output.saturating_sub(old.output),
        cache_read: value.cache_read.saturating_sub(old.cache_read),
        cache_write: value.cache_write.saturating_sub(old.cache_write),
        cache_write_1h: 0,
    }
}
pub struct Parsed {
    pub records: Vec<UsageRecord>,
    pub skipped: usize,
    /// Set when this ChatGPT session started as a copy of another one.
    pub fork: Option<Fork>,
}
/// The session a file was copied from, and when. The copy repeats the parent's
/// usage lines, which must not count again.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fork {
    pub parent: String,
    pub at: DateTime<Utc>,
}

/// Reads a line that is too long to parse to its end, a piece at a time, and says
/// whether usage is recorded in it. Quotes inside a message are escaped, so what
/// someone wrote never looks like these.
fn long_line_has_usage(mut piece: Vec<u8>, reader: &mut impl BufRead) -> Result<bool> {
    const MARKS: [&[u8]; 3] = [b"\"usage\"", b"\"token_count\"", b"\"token_usage_record\""];
    let mut found = false;
    loop {
        found |= MARKS
            .iter()
            .any(|mark| piece.windows(mark.len()).any(|window| window == *mark));
        if piece.last() == Some(&b'\n') {
            return Ok(found);
        }
        // A mark can lie across two pieces.
        piece.drain(..piece.len().saturating_sub(32));
        let kept = piece.len();
        reader
            .by_ref()
            .take(MAX_HISTORY_LINE_BYTES)
            .read_until(b'\n', &mut piece)?;
        if piece.len() == kept {
            return Ok(found);
        }
    }
}

const MAX_HISTORY_LINE_BYTES: u64 = 8 * 1024 * 1024;

/// What a line must hold to change the result. Nearly all of a history is
/// conversation, so other lines are only checked for being complete. Quotes
/// inside a message are escaped, so what someone wrote never looks like these.
fn matters(line: &str, provider: Provider) -> bool {
    let marks: &[&str] = match provider {
        Provider::Claude => &["\"usage\""],
        _ => &[
            "\"token_count\"",
            "\"token_usage_record\"",
            "\"turn_context\"",
            "\"session_meta\"",
            "\"thread_settings_applied\"",
        ],
    };
    marks.iter().any(|mark| line.contains(mark))
}

pub fn read_jsonl(path: &Path, provider: Provider) -> Result<Parsed> {
    let mut parsed = Parsed {
        records: vec![],
        skipped: 0,
        fork: None,
    };
    let mut model = "unknown".to_owned();
    let mut session = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let mut cwd = String::new();
    let mut previous = Tokens::default();
    let mut previous_total: Option<u64> = None;
    let mut identified = false;
    let mut speed: Option<String> = None;
    let mut claude = Unique::default();
    // When each reply without a request ID was first written.
    let mut first_written = HashMap::<String, DateTime<Utc>>::new();
    // Paginated rollouts report each response in token_usage_record. Older
    // rollouts only emit cumulative token_count snapshots. A file can carry
    // both for the same responses, so the two sets are never added together.
    let mut codex_usage = Unique::default();
    let mut codex_counts: Vec<UsageRecord> = Vec::new();
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader
            .by_ref()
            .take(MAX_HISTORY_LINE_BYTES + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            break;
        }
        if line.len() as u64 > MAX_HISTORY_LINE_BYTES {
            // A pasted picture makes a line this long and carries no usage, so it
            // does not make the file incomplete.
            if long_line_has_usage(std::mem::take(&mut line), &mut reader)? {
                parsed.skipped += 1;
            }
            continue;
        }
        let line = match std::str::from_utf8(&line) {
            Ok(line) => line,
            Err(_) => {
                parsed.skipped += 1;
                continue;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        if !matters(line, provider) {
            if serde_json::from_str::<serde::de::IgnoredAny>(line).is_err() {
                parsed.skipped += 1;
            }
            continue;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => {
                parsed.skipped += 1;
                continue;
            }
        };
        if provider == Provider::Codex {
            let payload = &value["payload"];
            // A forked session repeats its parent's header after its own.
            if text(&value, "type") == "session_meta" && !identified {
                identified = true;
                if !text(payload, "id").is_empty() {
                    session = text(payload, "id").into();
                }
                cwd = project(text(payload, "cwd"));
                let parent = payload["forked_from_id"].as_str().or_else(|| {
                    payload
                        .pointer("/source/subagent/thread_spawn/parent_thread_id")
                        .and_then(Value::as_str)
                });
                // With `history_base` the parent's lines stay in the parent's file.
                if payload["history_base"].is_null()
                    && let Some(parent) = parent.filter(|parent| !parent.is_empty())
                    && let Some(at) = date(text(&value, "timestamp"))
                {
                    parsed.fork = Some(Fork {
                        parent: parent.into(),
                        at,
                    });
                }
                if !text(payload, "model").is_empty() {
                    model = text(payload, "model").into();
                }
            }
            if text(&value, "type") == "turn_context" && !text(payload, "model").is_empty() {
                model = text(payload, "model").into();
            }
            if text(payload, "type") == "thread_settings_applied"
                && let Some(tier) = payload["thread_settings"].get("service_tier")
            {
                speed = tier
                    .as_str()
                    .filter(|tier| matches!(*tier, "priority" | "fast" | "flex" | "ultrafast"))
                    .map(Into::into);
            }
            if text(&value, "type") == "token_usage_record" {
                let Some(timestamp) = date(text(&value, "timestamp")) else {
                    parsed.skipped += 1;
                    continue;
                };
                let usage = &payload["usage"];
                if !usage.is_object() {
                    continue;
                }
                let tokens = codex_tokens(usage);
                if tokens.total() == 0 {
                    continue;
                }
                let response_id = text(payload, "response_id");
                let id = if response_id.is_empty() {
                    hash(&format!(
                        "codex-usage:{session}:{timestamp}:{}",
                        token_key(&tokens)
                    ))
                } else {
                    // Replayed responses keep this id, including across rollout files.
                    hash(&format!("codex-usage:{response_id}"))
                };
                codex_usage.add(UsageRecord {
                    id,
                    provider,
                    timestamp,
                    model: if text(payload, "model").is_empty() {
                        model.clone()
                    } else {
                        text(payload, "model").into()
                    },
                    session: session.clone(),
                    project: cwd.clone(),
                    tokens,
                    speed: speed.clone(),
                    reported_cost: None,
                    source: path.to_string_lossy().into_owned(),
                });
                continue;
            }
            if text(payload, "type") != "token_count" {
                continue;
            }
            let Some(timestamp) = date(text(&value, "timestamp")) else {
                parsed.skipped += 1;
                continue;
            };
            let info = &payload["info"];
            if info.is_null() {
                continue;
            }
            let total = &info["total_token_usage"];
            let last = &info["last_token_usage"];
            let tokens = if total.is_object() {
                let current = codex_tokens(total);
                let total_count = uint(&total["total_tokens"]).max(current.total());
                if previous_total == Some(total_count) {
                    continue;
                }
                // The first total can include usage that an earlier file recorded.
                let tokens = if previous_total.is_none_or(|old| total_count < old) {
                    if last.is_object() {
                        codex_tokens(last)
                    } else {
                        current.clone()
                    }
                } else {
                    delta(&current, &previous)
                };
                previous = current;
                previous_total = Some(total_count);
                tokens
            } else if last.is_object() {
                codex_tokens(last)
            } else {
                continue;
            };
            if tokens.total() == 0 {
                continue;
            }
            let id = hash(&format!(
                "codex:{session}:{timestamp}:{previous_total:?}:{}",
                token_key(&tokens)
            ));
            codex_counts.push(UsageRecord {
                id,
                provider,
                timestamp,
                model: model.clone(),
                session: session.clone(),
                project: cwd.clone(),
                tokens,
                speed: speed.clone(),
                reported_cost: None,
                source: path.to_string_lossy().into_owned(),
            });
        } else if provider == Provider::Claude {
            let outer = &value;
            // Older versions copied subagent replies into the parent as progress lines.
            let value = if text(outer, "type") == "progress" {
                &outer["data"]["message"]
            } else {
                outer
            };
            if text(value, "type") != "assistant" {
                continue;
            }
            let message = &value["message"];
            let usage = &message["usage"];
            if !usage.is_object() {
                continue;
            }
            let field = |name| [text(value, name), text(outer, name)];
            let either = |name| field(name).into_iter().find(|v| !v.is_empty());
            let Some(timestamp) = either("timestamp").and_then(date) else {
                parsed.skipped += 1;
                continue;
            };
            let message_id = text(message, "id");
            let session_id = either("sessionId").unwrap_or(&session);
            let identity = if message_id.is_empty() {
                text(value, "uuid")
            } else {
                message_id
            };
            let id = if identity.is_empty() {
                hash(&format!("claude:{session_id}:{timestamp}:{usage}"))
            } else if message_id.starts_with("msg_") && message_id.len() >= 20 {
                // Forks and side conversations repeat a reply under a new request ID.
                hash(&format!("claude:{message_id}"))
            } else if !message_id.is_empty() && text(value, "requestId").is_empty() {
                // Some gateways give replies in separate sessions the same ID. A
                // copy of a session keeps the times too, so those tell them apart.
                let first = *first_written
                    .entry(message_id.to_owned())
                    .or_insert(timestamp);
                hash(&format!("claude:{message_id}:{first}"))
            } else {
                hash(&format!("claude:{identity}:{}", text(value, "requestId")))
            };
            let tokens = claude_tokens(usage);
            let reported_cost = value["costUSD"]
                .as_f64()
                .filter(|cost| cost.is_finite() && *cost >= 0.0);
            if tokens.total() == 0 && reported_cost.is_none() {
                continue;
            }
            let record = UsageRecord {
                id,
                provider,
                timestamp,
                model: if text(message, "model").is_empty() {
                    "unknown"
                } else {
                    text(message, "model")
                }
                .into(),
                session: session_id.into(),
                project: project(either("cwd").unwrap_or("")),
                tokens,
                speed: (usage["speed"] == "fast").then(|| "fast".into()),
                reported_cost,
                source: path.to_string_lossy().into_owned(),
            };
            // An advisor's tokens bill at its own model's rate and are not part
            // of the reply's totals.
            let advisors = usage["iterations"].as_array().into_iter().flatten();
            for (index, advisor) in advisors
                .filter(|_| record.tokens.total() > 0)
                .enumerate()
                .filter(|(_, iteration)| iteration["type"] == "advisor_message")
            {
                let tokens = claude_tokens(advisor);
                let model = text(advisor, "model");
                if tokens.total() == 0 || model.is_empty() {
                    continue;
                }
                claude.add(UsageRecord {
                    id: hash(&format!("claude-advisor:{}:{index}", record.id)),
                    model: model.into(),
                    tokens,
                    speed: None,
                    reported_cost: None,
                    ..record.clone()
                });
            }
            // Streaming content blocks repeat the same message. Keep the fullest usage.
            claude.add(record);
        }
    }
    let usage_total: u64 = codex_usage
        .records
        .iter()
        .map(|record| record.tokens.total())
        .sum();
    let count_total: u64 = codex_counts
        .iter()
        .map(|record| record.tokens.total())
        .sum();
    // Keep the fuller account. Summing them doubles a rollout that writes both.
    if !codex_usage.records.is_empty() && usage_total >= count_total {
        parsed.records.extend(codex_usage.records);
    } else {
        parsed.records.extend(codex_counts);
    }
    parsed.records.extend(claude.records);
    Ok(parsed)
}

pub fn read_cursor_csv(path: &Path) -> Result<Vec<UsageRecord>> {
    let mut reader = csv::Reader::from_path(path)?;
    let headers: Vec<String> = reader
        .headers()?
        .iter()
        .map(|h| {
            h.trim()
                .trim_start_matches('\u{feff}')
                .to_lowercase()
                .replace([' ', '_', '-'], "")
        })
        .collect();
    let index = |keys: &[&str]| headers.iter().position(|h| keys.contains(&h.as_str()));
    let timestamp =
        index(&["date", "timestamp"]).context("CSV needs a Date or Timestamp column")?;
    let model = index(&["model"]).context("CSV needs a Model column")?;
    let input = index(&[
        "inputtokens",
        "inputtokens(w/ocachewrite)",
        "uncachedinputtokens",
        "input(w/ocachewrite)",
    ]);
    let output = index(&["outputtokens"]);
    let read = index(&["cachereadtokens", "cache(d)readtokens", "cacheread"]);
    let write = index(&["cachewritetokens", "cachecreationtokens"]);
    // Cursor's own export has no cache-write column, only the input with and without it.
    let written = index(&["inputtokens(w/cachewrite)", "input(w/cachewrite)"]);
    let cost = index(&["cost", "cost($)", "totalcost", "costusd"]);
    if input.is_none() && output.is_none() && cost.is_none() {
        bail!("CSV needs token or cost columns from Cursor's usage export");
    }
    let mut records = vec![];
    let mut occurrences = HashMap::new();
    for row in reader.records() {
        let row = row?;
        let field = |index: Option<usize>| index.and_then(|i| row.get(i)).unwrap_or("").trim();
        let timestamp =
            date(row.get(timestamp).unwrap_or("")).context("CSV contains an invalid timestamp")?;
        let number = |index| -> Result<u64> {
            let value = field(index);
            if value.is_empty() {
                Ok(0)
            } else {
                Ok(value
                    .replace(',', "")
                    .parse::<u64>()
                    .context("CSV token counts must be nonnegative integers")?)
            }
        };
        let uncached = number(input)?;
        let tokens = Tokens {
            input: uncached,
            output: number(output)?,
            cache_read: number(read)?,
            cache_write: if write.is_some() {
                number(write)?
            } else {
                number(written)?.saturating_sub(uncached)
            },
            cache_write_1h: 0,
        };
        let reported_cost =
            if field(cost).is_empty() || field(cost).eq_ignore_ascii_case("included") {
                None
            } else {
                let cost: f64 = field(cost)
                    .trim_start_matches('$')
                    .replace(',', "")
                    .parse()
                    .context("CSV contains an invalid cost")?;
                if !cost.is_finite() || cost < 0.0 {
                    bail!("CSV costs must be nonnegative");
                }
                Some(cost)
            };
        let model = row.get(model).unwrap_or("unknown").to_owned();
        let key = hash(&format!(
            "cursor:{timestamp}:{model}:{}:{reported_cost:?}",
            token_key(&tokens)
        ));
        let occurrence = occurrences.entry(key.clone()).or_insert(0);
        let id = format!("{key}:{occurrence}");
        *occurrence += 1;
        records.push(UsageRecord {
            id,
            provider: Provider::Cursor,
            timestamp,
            model,
            session: String::new(),
            project: "Cursor account".into(),
            tokens,
            speed: None,
            reported_cost,
            source: path.to_string_lossy().into_owned(),
        });
    }
    Ok(records)
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn oversized_history_lines_are_skipped_without_losing_later_usage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut file = File::create(&path).unwrap();
        let block = [b'x'; 8192];
        for _ in 0..(MAX_HISTORY_LINE_BYTES / block.len() as u64 + 1) {
            file.write_all(&block).unwrap();
        }
        writeln!(file).unwrap();
        writeln!(file, "{}", serde_json::json!({
            "timestamp":"2026-10-10T12:00:00Z",
            "type":"event_msg",
            "payload":{"type":"token_count", "info":{"last_token_usage":{"input_tokens":1,"output_tokens":2}}}
        })).unwrap();
        drop(file);
        let parsed = read_jsonl(&path, Provider::Codex).unwrap();
        // Nothing in that line looks like usage, so the file was read in full.
        assert_eq!(parsed.skipped, 0);
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].tokens.total(), 3);
    }

    #[test]
    fn a_long_line_counts_as_missing_only_when_it_holds_usage() {
        let picture = "x".repeat(MAX_HISTORY_LINE_BYTES as usize * 2);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        for (line, skipped) in [
            (
                serde_json::json!({"type":"user","message":{"content":[picture, "\"usage\":{}"]}}),
                0,
            ),
            (
                serde_json::json!({"type":"assistant","message":{"content":picture,"usage":{"input_tokens":1}}}),
                1,
            ),
        ] {
            std::fs::write(&path, format!("{line}\n")).unwrap();
            let parsed = read_jsonl(&path, Provider::Claude).unwrap();
            assert_eq!(parsed.skipped, skipped);
        }
    }

    fn write_rollout(path: &std::path::Path, lines: &[&str]) {
        let mut file = File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    #[test]
    fn paginated_rollouts_keep_token_usage_records_when_token_count_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-10-02T09:00:00.000Z","type":"session_meta","payload":{"id":"thread-1","cwd":"/srv/proj"}}"#,
                r#"{"timestamp":"2026-10-02T09:00:01.200Z","type":"turn_context","payload":{"model":"gpt-5.5-codex"}}"#,
                r#"{"timestamp":"2026-10-02T09:00:08.100Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":900,"cached_input_tokens":0,"output_tokens":40,"reasoning_output_tokens":10,"total_tokens":940},"turn_token_usage":{"input_tokens":9000,"output_tokens":400,"total_tokens":9400}}}"#,
            ],
        );
        let parsed = read_jsonl(&path, Provider::Codex).unwrap();
        assert_eq!(parsed.skipped, 0);
        assert_eq!(parsed.records.len(), 1);
        let record = &parsed.records[0];
        // Reasoning is already inside output. The running turn total is not added.
        assert_eq!(record.tokens.input, 900);
        assert_eq!(record.tokens.output, 40);
        assert_eq!(record.tokens.total(), 940);
        assert_eq!(record.model, "gpt-5.5-codex");
        assert_eq!(record.session, "thread-1");
        assert_eq!(record.project, "proj");
    }

    #[test]
    fn token_usage_records_and_token_count_snapshots_are_not_both_added() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        write_rollout(
            &path,
            &[
                r#"{"timestamp":"2026-10-02T09:00:08.100Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"total_tokens":120}}}"#,
                r#"{"timestamp":"2026-10-02T09:00:08.200Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"total_tokens":120},"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"total_tokens":120}}}}"#,
            ],
        );
        let parsed = read_jsonl(&path, Provider::Codex).unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].tokens.total(), 120);
        let again = read_jsonl(&path, Provider::Codex).unwrap();
        assert_eq!(parsed.records[0].id, again.records[0].id);
    }

    #[test]
    fn repeated_response_ids_count_once_and_cumulative_snapshots_still_win_when_larger() {
        let dir = tempfile::tempdir().unwrap();
        let replay = dir.path().join("replay.jsonl");
        write_rollout(
            &replay,
            &[
                r#"{"timestamp":"2026-10-02T09:00:08.100Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}"#,
                r#"{"timestamp":"2026-10-02T09:01:08.100Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}"#,
            ],
        );
        let parsed = read_jsonl(&replay, Provider::Codex).unwrap();
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].tokens.total(), 120);

        let mixed = dir.path().join("mixed.jsonl");
        write_rollout(
            &mixed,
            &[
                r#"{"timestamp":"2026-10-02T09:00:08.100Z","type":"token_usage_record","payload":{"response_id":"resp_1","usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}"#,
                r#"{"timestamp":"2026-10-02T09:00:08.200Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}}"#,
                r#"{"timestamp":"2026-10-02T09:05:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":300,"output_tokens":50,"total_tokens":350}}}}"#,
            ],
        );
        let parsed = read_jsonl(&mixed, Provider::Codex).unwrap();
        assert_eq!(
            parsed
                .records
                .iter()
                .map(|record| record.tokens.total())
                .sum::<u64>(),
            350
        );
    }
}
