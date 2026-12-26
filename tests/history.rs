//! What each agent's local history adds up to, on files shaped like the real ones.
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;
use token_usage::{
    model::{Provider, UsageRecord},
    providers::{antigravity, history, opencode},
};

fn write(path: &Path, lines: &[Value]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    fs::write(path, text).unwrap();
}
fn read(provider: Provider, lines: &[Value]) -> Vec<UsageRecord> {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("session.jsonl");
    write(&path, lines);
    let parsed = history::read_jsonl(&path, provider).unwrap();
    assert_eq!(parsed.skipped, 0);
    parsed.records
}
/// Reads a whole account the way the app does, from the given data folder.
fn scan(provider: Provider, home: &Path) -> Value {
    let data = TempDir::new().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_usage"));
    for other in Provider::ALL {
        command.env(
            format!("TOKEN_USAGE_{}_HOME", other.key().to_ascii_uppercase()),
            if other == provider {
                home.into()
            } else {
                data.path().join(other.key())
            },
        );
    }
    let output = command
        .args(["--offline", "--refresh", "--json", "--days", "90"])
        .env("TOKEN_USAGE_DATA_DIR", data.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["tokens"].clone()
}
fn ago(minutes: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

fn claude(message: &str, request: &str, usage: Value) -> Value {
    json!({"type":"assistant","sessionId":"one","requestId":request,"timestamp":ago(30),
        "message":{"id":message,"model":"claude-opus-5-5","usage":usage}})
}
const MESSAGE: &str = "msg_01AbCdEfGhIjKlMnOpQrStUv";

#[test]
fn claude_copied_replies_count_once_whatever_their_request() {
    let usage = json!({"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":1000});
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("projects/atlas");
    write(
        &project.join("one.jsonl"),
        &[claude(MESSAGE, "req_original", usage.clone())],
    );
    let mut copy = claude(MESSAGE, "req_copy", usage);
    copy["sessionId"] = json!("two");
    copy["forkedFrom"] = json!({"sessionId":"one"});
    write(&project.join("two.jsonl"), &[copy]);
    let tokens = scan(Provider::Claude, dir.path());
    assert_eq!(tokens["input"], 100);
    assert_eq!(tokens["output"], 20);
    assert_eq!(tokens["cache_read"], 1000);
}

#[test]
fn claude_replies_from_a_gateway_that_reuses_ids_all_count() {
    let reply = |session: &str, minutes: i64, output: u64| {
        json!({"type":"assistant","sessionId":session,"timestamp":ago(minutes),
            "message":{"id":"reply","model":"some-model","usage":{"input_tokens":100,"output_tokens":output}}})
    };
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("projects/atlas");
    // One reply in two blocks, the same in a copy of its session, and another
    // session's own reply.
    let first = [reply("one", 30, 5), reply("one", 29, 20)];
    let mut copy = first.clone();
    for line in &mut copy {
        line["sessionId"] = json!("copy");
    }
    write(&project.join("one.jsonl"), &first);
    write(&project.join("copy.jsonl"), &copy);
    write(&project.join("two.jsonl"), &[reply("two", 10, 7)]);
    let tokens = scan(Provider::Claude, dir.path());
    assert_eq!(tokens["input"], 200);
    assert_eq!(tokens["output"], 27);
}

#[test]
fn claude_advisor_usage_counts_under_the_advisor_model() {
    let usage = json!({"input_tokens":100,"output_tokens":20,"iterations":[
        {"type":"message","input_tokens":100,"output_tokens":20},
        {"type":"advisor_message","model":"claude-fable-5-2","input_tokens":5000,"output_tokens":700}]});
    let records = read(
        Provider::Claude,
        &[
            claude(MESSAGE, "req", usage.clone()),
            claude(MESSAGE, "req", usage.clone()),
        ],
    );
    assert_eq!(records.len(), 2);
    let advisor = records
        .iter()
        .find(|record| record.model == "claude-fable-5-2")
        .unwrap();
    assert_eq!(advisor.tokens.total(), 5700);
    // A compaction copy zeroes the totals but keeps the iterations.
    let mut copied = usage;
    copied["input_tokens"] = json!(0);
    copied["output_tokens"] = json!(0);
    assert!(read(Provider::Claude, &[claude(MESSAGE, "req", copied)]).is_empty());
}

#[test]
fn claude_cache_writes_keep_their_duration_and_speed() {
    let records = read(
        Provider::Claude,
        &[claude(
            MESSAGE,
            "req",
            json!({"input_tokens":1,"cache_creation_input_tokens":500,"speed":"fast",
                "cache_creation":{"ephemeral_5m_input_tokens":100,"ephemeral_1h_input_tokens":400}}),
        )],
    );
    assert_eq!(records[0].tokens.cache_write, 500);
    assert_eq!(records[0].tokens.cache_write_1h, 400);
    assert_eq!(records[0].tokens.total(), 501);
    assert_eq!(records[0].speed.as_deref(), Some("fast"));
}

#[test]
fn claude_cache_writes_are_read_from_the_split_when_the_total_is_missing() {
    let records = read(
        Provider::Claude,
        &[claude(
            MESSAGE,
            "req",
            json!({"input_tokens":1,"cache_creation":{"ephemeral_5m_input_tokens":100,"ephemeral_1h_input_tokens":400}}),
        )],
    );
    assert_eq!(records[0].tokens.cache_write, 500);
}

#[test]
fn claude_progress_copies_of_a_subagent_reply_count_once() {
    let reply = claude(
        MESSAGE,
        "req",
        json!({"input_tokens":100,"output_tokens":20}),
    );
    let progress = json!({"type":"progress","sessionId":"one","cwd":"/work/atlas","timestamp":ago(29),
        "data":{"type":"agent_progress","message":reply}});
    let records = read(Provider::Claude, &[progress.clone(), progress]);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].tokens.total(), 120);
}

fn header(id: &str, extra: Value) -> Value {
    let mut payload = json!({"id":id,"cwd":format!("/work/{id}")});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({"timestamp":ago(60),"type":"session_meta","payload":payload})
}
fn counts(minutes: i64, total: [u64; 3], last: [u64; 3]) -> Value {
    let usage = |[input, cached, output]: [u64; 3]| json!({"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output,"total_tokens":input+output});
    json!({"timestamp":ago(minutes),"type":"event_msg","payload":{"type":"token_count",
        "info":{"total_token_usage":usage(total),"last_token_usage":usage(last)}}})
}

#[test]
fn codex_cache_writes_are_part_of_input_and_not_uncached_input() {
    let usage = json!({"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":300,"output_tokens":50,"total_tokens":1050});
    let records = read(
        Provider::Codex,
        &[
            header("one", json!({})),
            json!({"timestamp":ago(5),"type":"token_usage_record","payload":{"response_id":"resp_1","usage":usage}}),
        ],
    );
    let tokens = &records[0].tokens;
    assert_eq!(
        (
            tokens.input,
            tokens.cache_read,
            tokens.cache_write,
            tokens.output
        ),
        (100, 600, 300, 50)
    );
    assert_eq!(tokens.total(), 1050);
}

#[test]
fn codex_sessions_keep_their_own_identity_after_a_copied_header() {
    let records = read(
        Provider::Codex,
        &[
            header("child", json!({"forked_from_id":"parent"})),
            header("parent", json!({})),
            counts(5, [100, 0, 10], [100, 0, 10]),
        ],
    );
    assert_eq!(records[0].session, "child");
    assert_eq!(records[0].project, "child");
}

#[test]
fn codex_first_total_does_not_bring_in_an_earlier_files_usage() {
    let records = read(
        Provider::Codex,
        &[
            header("child", json!({})),
            counts(5, [90_100, 0, 5_010], [100, 0, 10]),
            counts(4, [90_300, 0, 5_030], [200, 0, 20]),
        ],
    );
    let total: u64 = records.iter().map(|record| record.tokens.total()).sum();
    assert_eq!(total, 330);
}

#[test]
fn codex_records_use_the_model_and_speed_of_their_own_request() {
    let usage = json!({"input_tokens":10,"output_tokens":5,"total_tokens":15});
    let request = |id: &str, model: Value| json!({"timestamp":ago(5),"type":"token_usage_record","payload":{"response_id":id,"model":model,"usage":usage}});
    let settings = |settings: Value| json!({"timestamp":ago(6),"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":settings}});
    let records = read(
        Provider::Codex,
        &[
            header("one", json!({})),
            json!({"timestamp":ago(8),"type":"turn_context","payload":{"model":"gpt-6.2-sol"}}),
            request("a", json!("gpt-6-luna")),
            settings(json!({"service_tier":"priority"})),
            request("b", Value::Null),
            settings(json!({})),
            request("c", Value::Null),
            settings(json!({"service_tier":null})),
            request("d", Value::Null),
        ],
    );
    assert_eq!(records[0].model, "gpt-6-luna");
    assert_eq!(records[1].model, "gpt-6.2-sol");
    let speeds = records
        .iter()
        .map(|record| record.speed.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(speeds, [None, Some("priority"), Some("priority"), None]);
}

#[test]
fn codex_forks_and_subagents_do_not_count_their_parents_usage_again() {
    let dir = TempDir::new().unwrap();
    let day = dir.path().join("sessions/2026/12/25");
    let parent = [
        counts(50, [100, 0, 10], [100, 0, 10]),
        counts(40, [300, 0, 30], [200, 0, 20]),
    ];
    let mut original = header("parent", json!({}));
    original["timestamp"] = json!(ago(90));
    write(
        &day.join("parent.jsonl"),
        &[
            original,
            parent[0].clone(),
            parent[1].clone(),
            // Written after the forks, so no copy holds it.
            counts(1, [303, 0, 34], [3, 0, 4]),
        ],
    );
    // Copies carry the time they were written, not the original one.
    let mut fork = header("fork", json!({"forked_from_id":"parent"}));
    fork["timestamp"] = json!(ago(20));
    write(
        &day.join("fork.jsonl"),
        &[
            fork,
            counts(20, [100, 0, 10], [100, 0, 10]),
            counts(20, [300, 0, 30], [200, 0, 20]),
            counts(10, [1300, 0, 130], [1000, 0, 100]),
        ],
    );
    // A subagent started with only the parent's latest turn.
    let mut agent = header(
        "agent",
        json!({"source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent"}}}}),
    );
    agent["timestamp"] = json!(ago(20));
    write(
        &day.join("agent.jsonl"),
        &[
            agent,
            counts(20, [300, 0, 30], [200, 0, 20]),
            counts(9, [10_300, 0, 1030], [10_000, 0, 1000]),
        ],
    );
    let tokens = scan(Provider::Codex, dir.path());
    assert_eq!(tokens["input"], 11_303);
    assert_eq!(tokens["output"], 1_134);
}

#[test]
fn cursor_export_columns_match_cursors_own_names() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("usage.csv");
    fs::write(&path, "Date,Kind,Model,Max Mode,Input (w/ Cache Write),Input (w/o Cache Write),Cache Read,Output Tokens,Total Tokens,Cost\n2026-12-20T10:00:00.000Z,Included,claude-sonnet-5-6,No,1200,800,400,300,1900,0.012\n2026-12-20,Included,auto,No,500,500,0,50,550,Included\n").unwrap();
    let records = history::read_cursor_csv(&path).unwrap();
    let tokens = &records[0].tokens;
    assert_eq!(
        (
            tokens.input,
            tokens.cache_write,
            tokens.cache_read,
            tokens.output
        ),
        (800, 400, 400, 300)
    );
    assert_eq!(tokens.total(), 1900);
    assert_eq!(records[1].tokens.total(), 550);
}

fn varint(mut value: u64) -> Vec<u8> {
    let mut bytes = vec![];
    while value > 127 {
        bytes.push(value as u8 | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}
fn integer(field: u64, value: u64) -> Vec<u8> {
    [varint(field << 3), varint(value)].concat()
}
fn bytes(field: u64, data: &[u8]) -> Vec<u8> {
    [
        varint((field << 3) | 2),
        varint(data.len() as u64),
        data.to_vec(),
    ]
    .concat()
}
fn generation(model: &str, usage: &[(u64, u64)]) -> (String, token_usage::model::Tokens) {
    let usage = usage
        .iter()
        .flat_map(|(field, value)| integer(*field, *value))
        .collect::<Vec<_>>();
    let blob = bytes(
        1,
        &[
            bytes(21, model.as_bytes()),
            bytes(4, &usage),
            bytes(9, &bytes(4, &integer(1, 1791028800))),
        ]
        .concat(),
    );
    let (_, model, tokens) = antigravity::generation(&blob, None).unwrap();
    (model, tokens)
}

#[test]
fn antigravity_counts_cache_writes_and_split_output_but_not_the_model_number() {
    let (_, tokens) = generation(
        "Gemini 3.8 Flash",
        &[(1, 1298), (2, 100), (4, 7), (5, 40), (9, 25), (10, 5)],
    );
    assert_eq!(tokens.input, 100);
    assert_eq!(tokens.cache_write, 7);
    assert_eq!(tokens.output, 30);
    assert_eq!(tokens.total(), 177);
}

#[test]
fn antigravity_effort_labels_map_to_the_model_that_has_a_price() {
    for (label, model) in [
        ("Gemini 3.8 Flash (Medium)", "gemini-3.8-flash"),
        ("gemini-3.8-flash-medium", "gemini-3.8-flash"),
        ("gemini-3.1-pro-low", "gemini-3.1-pro"),
        ("gemini-3.5-flash-extra-low", "gemini-3.5-flash"),
        ("gemini-4-hydrogen-tiered-high", "gemini-4-hydrogen"),
        ("gemini-3-flash-agent", "gemini-3.5-flash"),
        ("gemini-pro-agent", "gemini-3.1-pro"),
        ("Claude Opus 4.6 (Thinking)", "claude-opus-4-6"),
        ("claude-opus-4-6-thinking", "claude-opus-4-6"),
    ] {
        assert_eq!(generation(label, &[(2, 1)]).0, model);
    }
}

#[test]
fn opencode_forks_do_not_count_their_parents_messages_again() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE session_v2(id TEXT,directory TEXT,fork_session_id TEXT,fork_boundary TEXT);
         CREATE TABLE session_message(id TEXT PRIMARY KEY,session_id TEXT,type TEXT,seq INTEGER,time_created INTEGER,data TEXT);",
    )
    .unwrap();
    for (id, parent, boundary) in [
        ("parent", None, None),
        (
            "through",
            Some("parent"),
            Some(r#"{"type":"through","messageID":"p2"}"#),
        ),
        (
            "before",
            Some("parent"),
            Some(r#"{"type":"before","messageID":"p2"}"#),
        ),
        ("damaged", Some("parent"), Some("not json")),
    ] {
        db.execute(
            "INSERT INTO session_v2 VALUES(?1,'/work/'||?1,?2,?3)",
            (id, parent, boundary),
        )
        .unwrap();
    }
    for (id, session, seq, input) in [
        ("p1", "parent", 1, 1),
        ("p2", "parent", 2, 10),
        ("t1", "through", 1, 1),
        ("t2", "through", 2, 10),
        ("t3", "through", 3, 100),
        ("b1", "before", 1, 1),
        ("b2", "before", 2, 1000),
        ("d1", "damaged", 1, 10_000),
    ] {
        db.execute(
            "INSERT INTO session_message VALUES(?1,?2,'assistant',?3,1791028800000,?4)",
            (
                id,
                session,
                seq,
                json!({"model":{"id":"model-a","providerID":"opencode-go"},"cost":0.1,"tokens":{"input":input,"output":0}})
                    .to_string(),
            ),
        )
        .unwrap();
    }
    let records = opencode::history(&path).unwrap();
    let total: u64 = records.iter().map(|record| record.tokens.total()).sum();
    assert_eq!(total, 11_111);
    let child = records
        .iter()
        .find(|record| record.session == "through")
        .unwrap();
    // The folder's name, as every other tool's projects read.
    assert_eq!(child.project, "through");
}
