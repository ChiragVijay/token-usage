//! Local history collection: parser adapters share cache and recovery policy here.
use super::{antigravity, discovery, history, homes, kiro, local, opencode};
use crate::{
    config::Config,
    model::{Provider, Tokens, UsageRecord},
    store::Store,
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};
use walkdir::WalkDir;

pub(super) struct LocalScan {
    pub installations: Vec<String>,
    pub detected: bool,
    pub sources: usize,
    pub records: BTreeMap<String, UsageRecord>,
    pub notices: Vec<String>,
    pub cached_limits: Option<kiro::CachedLimits>,
    errors: usize,
    /// Older usage kept for a failed source; any fresh record replaces it.
    retained: BTreeSet<String>,
    complete_sources: BTreeSet<String>,
}

impl LocalScan {
    fn extend(&mut self, records: impl IntoIterator<Item = UsageRecord>) {
        for record in records {
            // Copied sessions repeat a record in several files. Keep the fullest
            // copy, and always the same one, whatever order the files arrive in.
            let rank = |record: &UsageRecord| {
                (
                    std::cmp::Reverse(record.tokens.total()),
                    record.timestamp,
                    record.source.clone(),
                )
            };
            if !self.retained.remove(&record.id)
                && self
                    .records
                    .get(&record.id)
                    .is_some_and(|held| rank(held) <= rank(&record))
            {
                continue;
            }
            self.records.insert(record.id.clone(), record);
        }
    }

    fn preserve(&mut self, records: impl IntoIterator<Item = UsageRecord>) {
        for record in records {
            if !self.complete_sources.contains(&record.source) {
                self.records.entry(record.id.clone()).or_insert_with(|| {
                    self.retained.insert(record.id.clone());
                    record
                });
            }
        }
    }

    /// Fresh records win; a failed or incomplete source retains its older usage.
    fn accept(&mut self, path: &Path, result: Result<history::Parsed>, previous: &[UsageRecord]) {
        let errors = match result {
            Ok(parsed) => {
                if parsed.skipped == 0 {
                    let source = path.to_string_lossy().into_owned();
                    // Only usage kept for a failed source can be here under this name.
                    // Without any, walking all records for every file is wasted.
                    if !self.retained.is_empty() {
                        self.records.retain(|_, record| record.source != source);
                    }
                    self.complete_sources.insert(source);
                }
                self.extend(parsed.records);
                parsed.skipped
            }
            Err(_) => 1,
        };
        self.errors += errors;
        if errors > 0 {
            self.preserve(
                previous
                    .iter()
                    .filter(|record| record.source == path.to_string_lossy())
                    .cloned(),
            );
        }
    }

    // Discovery/traversal failures have no reliable source path to recover by.
    fn discovery_failed(&mut self, previous: &[UsageRecord]) {
        self.errors += 1;
        self.preserve(previous.iter().cloned());
    }
}

fn complete(records: Vec<UsageRecord>) -> history::Parsed {
    history::Parsed {
        records,
        skipped: 0,
        fork: None,
    }
}

/// How long the usage of a deleted file is kept after its last record. It is more
/// than any period shows, and keeps the database from growing forever.
const KEPT_DAYS: i64 = 366;

/// Tools that write a file for each session. Claude Code deletes them after a month.
/// OpenCode has one database for everything, and a new one takes the old one's path.
pub(super) fn keeps_deleted(provider: Provider) -> bool {
    matches!(
        provider,
        Provider::Codex | Provider::Claude | Provider::Antigravity
    )
}

/// The usage read earlier from files that this scan did not find. Record IDs tell
/// a file that was only moved or copied, so its usage does not count again.
fn deleted_files(
    provider: Provider,
    directories: &[PathBuf],
    found: &BTreeSet<String>,
    store: &Mutex<Store>,
) -> Result<Vec<(PathBuf, history::Parsed)>> {
    let homes = local::resolved(directories);
    store
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .kept(
            provider,
            chrono::Utc::now() - chrono::Duration::days(KEPT_DAYS),
            |path| {
                !found.contains(path) && homes.iter().any(|home| Path::new(path).starts_with(home))
            },
        )
}

/// Cache only complete parses of sources that stayed unchanged throughout the read.
/// The lock covers storage access, never parsing an agent-owned source. A cache
/// that cannot be used costs time, never the usage itself.
fn read_cached(
    path: &Path,
    store: &Mutex<Store>,
    parse: impl FnOnce() -> Result<history::Parsed>,
) -> Result<history::Parsed> {
    let (size, modified) = local::fingerprint(path)?;
    if let Some((records, fork)) = store
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .cached(path, size, modified)
        .ok()
        .flatten()
    {
        return Ok(history::Parsed {
            records,
            skipped: 0,
            fork,
        });
    }
    let parsed = parse()?;
    if parsed.skipped > 0 {
        let _ = store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .cache_incomplete(path, &parsed.records, parsed.fork.as_ref());
    } else if local::fingerprint(path).is_ok_and(|after| after == (size, modified)) {
        let _ = store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .cache(path, size, modified, &parsed.records, parsed.fork.as_ref());
    }
    Ok(parsed)
}

/// A forked ChatGPT session starts with a copy of its parent's usage lines under
/// new times and IDs. Drop that leading run: the parent's file already counts it.
fn remove_copied_usage(files: &mut [(PathBuf, Result<history::Parsed>)]) {
    let mut sessions = BTreeMap::<String, Vec<(chrono::DateTime<chrono::Utc>, Tokens)>>::new();
    if files
        .iter()
        .all(|(_, parsed)| parsed.as_ref().map_or(true, |parsed| parsed.fork.is_none()))
    {
        return;
    }
    for (_, parsed) in files.iter() {
        let Ok(parsed) = parsed else { continue };
        let Some(first) = parsed.records.first() else {
            continue;
        };
        let usage = parsed
            .records
            .iter()
            .map(|record| (record.timestamp, record.tokens.clone()))
            .collect::<Vec<_>>();
        let held = sessions.entry(first.session.clone()).or_default();
        if held.len() < usage.len() {
            *held = usage;
        }
    }
    for (_, parsed) in files {
        let Ok(parsed) = parsed else { continue };
        let Some(parent) = parsed
            .fork
            .as_ref()
            .and_then(|fork| Some((sessions.get(&fork.parent)?, fork.at)))
            .map(|(usage, at)| {
                usage
                    .iter()
                    .filter(|(time, _)| *time <= at)
                    .map(|(_, tokens)| tokens)
                    .collect::<Vec<_>>()
            })
        else {
            continue;
        };
        let child = parsed
            .records
            .iter()
            .map(|record| &record.tokens)
            .collect::<Vec<_>>();
        let start = child
            .iter()
            .zip(&parent)
            .take_while(|(copy, original)| copy == original)
            .count();
        // After a compaction only the parent's latest lines are copied.
        let end = (1..=child.len().min(parent.len()))
            .rev()
            .find(|len| child[..*len] == parent[parent.len() - len..])
            .unwrap_or(0);
        parsed.records.drain(..start.max(end));
    }
}

pub(super) fn scan_local(
    provider: Provider,
    config: &Config,
    directories: &[PathBuf],
    environment: &discovery::Environment,
    store: &Mutex<Store>,
    previous: &[UsageRecord],
) -> LocalScan {
    let installations = discovery::detect(provider, directories, environment);
    let mut scan = LocalScan {
        detected: !installations.is_empty(),
        installations,
        sources: 0,
        records: BTreeMap::new(),
        notices: vec![],
        cached_limits: None,
        errors: 0,
        retained: BTreeSet::new(),
        complete_sources: BTreeSet::new(),
    };
    match provider {
        Provider::Kiro => match kiro::cached_limits(directories) {
            Ok(cached) => scan.cached_limits = cached,
            Err(_) => scan.discovery_failed(previous),
        },
        Provider::Antigravity | Provider::OpenCode => {
            let paths = if provider == Provider::OpenCode {
                opencode::databases(directories)
            } else {
                antigravity::databases(directories)
            };
            match paths {
                Ok(paths) => {
                    let found = paths
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect();
                    for path in paths {
                        scan.sources += 1;
                        let result = read_cached(&path, store, || {
                            if provider == Provider::OpenCode {
                                opencode::history(&path).map(complete)
                            } else {
                                antigravity::history_with_warnings(&path).map(
                                    |(records, skipped)| history::Parsed {
                                        records,
                                        skipped,
                                        fork: None,
                                    },
                                )
                            }
                        });
                        scan.accept(&path, result, previous);
                    }
                    if keeps_deleted(provider) {
                        match deleted_files(provider, directories, &found, store) {
                            Ok(files) => {
                                for (path, parsed) in files {
                                    scan.sources += 1;
                                    scan.accept(&path, Ok(parsed), previous);
                                }
                            }
                            Err(_) => scan.discovery_failed(previous),
                        }
                    }
                }
                Err(_) => scan.discovery_failed(previous),
            }
        }
        Provider::Codex | Provider::Claude => {
            if provider == Provider::Codex {
                match opencode::databases(&homes(Provider::OpenCode, config)) {
                    Ok(paths) => {
                        for path in paths {
                            // This is a different projection of the OpenCode database;
                            // it cannot share its path-only cache with OpenCode history.
                            let result = opencode::codex_history(&path).map(complete);
                            if result
                                .as_ref()
                                .is_ok_and(|parsed| !parsed.records.is_empty())
                            {
                                scan.sources += 1;
                                scan.detected = true;
                            }
                            scan.accept(&path, result, previous);
                        }
                    }
                    Err(_) => scan.discovery_failed(previous),
                }
            }
            let subdirs: &[&str] = if provider == Provider::Codex {
                &["sessions", "archived_sessions"]
            } else {
                &["projects"]
            };
            let mut files = vec![];
            for home in directories {
                for subdir in subdirs {
                    let root = home.join(subdir);
                    if !root.exists() {
                        continue;
                    }
                    for entry in WalkDir::new(root).follow_links(false) {
                        let entry = match entry {
                            Ok(entry) => entry,
                            Err(_) => {
                                scan.discovery_failed(previous);
                                continue;
                            }
                        };
                        if !entry.file_type().is_file()
                            || entry.path().extension().is_none_or(|ext| ext != "jsonl")
                        {
                            continue;
                        }
                        scan.sources += 1;
                        let result = read_cached(entry.path(), store, || {
                            history::read_jsonl(entry.path(), provider)
                        });
                        files.push((entry.into_path(), result));
                    }
                }
            }
            let found = files
                .iter()
                .map(|(path, _)| path.to_string_lossy().into_owned())
                .collect();
            match deleted_files(provider, directories, &found, store) {
                Ok(deleted) => {
                    scan.sources += deleted.len();
                    files.extend(deleted.into_iter().map(|(path, parsed)| (path, Ok(parsed))));
                }
                Err(_) => scan.discovery_failed(previous),
            }
            remove_copied_usage(&mut files);
            for (path, result) in files {
                scan.accept(&path, result, previous);
            }
        }
        Provider::Cursor => {
            for path in &config.cursor_imports {
                let result = history::read_cursor_csv(path).map(complete);
                if result.is_ok() {
                    scan.sources += 1;
                }
                scan.accept(path, result, previous);
            }
            if config.cursor_imports.is_empty() && !config.online {
                scan.extend(previous.iter().cloned());
                if !previous.is_empty() {
                    scan.sources = 1;
                }
            }
        }
    }
    if scan.errors > 0 {
        scan.notices.push(format!(
            "{}: {} of its history could not be read, so its usage may read too low. Refresh to retry.",
            provider.account_name(),
            if scan.errors == 1 {
                "1 file or line".to_owned()
            } else {
                format!("{} files or lines", scan.errors)
            }
        ));
    }
    scan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn record(path: &Path, id: &str, provider: Provider, input: u64) -> UsageRecord {
        UsageRecord {
            id: id.into(),
            provider,
            timestamp: chrono::Utc::now(),
            model: "fixture-model".into(),
            session: "fixture-session".into(),
            project: String::new(),
            tokens: Tokens {
                input,
                ..Tokens::default()
            },
            speed: None,
            reported_cost: None,
            source: path.to_string_lossy().into_owned(),
        }
    }

    fn scan(
        dir: &Path,
        provider: Provider,
        config: &Config,
        previous: &[UsageRecord],
    ) -> LocalScan {
        let environment = discovery::Environment {
            home: dir.into(),
            path: vec![],
            local_data: dir.into(),
            program_dirs: vec![],
            applications: vec![],
        };
        let store = Mutex::new(Store::at(&dir.join("cache.db")).unwrap());
        scan_local(
            provider,
            config,
            &[dir.into()],
            &environment,
            &store,
            previous,
        )
    }

    #[test]
    fn stable_cache_hits_skip_parsing_and_changed_sources_are_reparsed() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, b"first").unwrap();
        let store = Mutex::new(Store::at(&dir.path().join("cache.db")).unwrap());
        read_cached(&path, &store, || {
            Ok(complete(vec![record(&path, "old", Provider::Claude, 10)]))
        })
        .unwrap();
        let cached = read_cached(&path, &store, || {
            panic!("A stable source should use its cache")
        })
        .unwrap();
        assert_eq!(cached.records[0].id, "old");
        fs::write(&path, b"a changed source").unwrap();
        let changed = read_cached(&path, &store, || {
            Ok(complete(vec![record(&path, "new", Provider::Claude, 20)]))
        })
        .unwrap();
        assert_eq!(changed.records[0].id, "new");
    }

    #[test]
    fn sources_changed_during_parsing_are_not_cached() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, b"first").unwrap();
        let store = Mutex::new(Store::at(&dir.path().join("cache.db")).unwrap());
        let first_fingerprint = local::fingerprint(&path).unwrap();
        let parsed = read_cached(&path, &store, || {
            fs::write(&path, b"another write during parsing").unwrap();
            Ok(complete(vec![record(
                &path,
                "partial",
                Provider::Claude,
                10,
            )]))
        })
        .unwrap();
        assert_eq!(parsed.records.len(), 1);
        let store = store.lock().unwrap();
        for (size, modified) in [first_fingerprint, local::fingerprint(&path).unwrap()] {
            assert!(store.cached(&path, size, modified).unwrap().is_none());
        }
    }

    #[test]
    fn a_cache_that_cannot_be_used_does_not_lose_usage() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, b"first").unwrap();
        let database = dir.path().join("cache.db");
        let store = Mutex::new(Store::at(&database).unwrap());
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch("DROP TABLE files;")
            .unwrap();
        let parsed = read_cached(&path, &store, || {
            Ok(complete(vec![record(&path, "read", Provider::Claude, 10)]))
        })
        .unwrap();
        assert_eq!(parsed.records[0].id, "read");
    }

    #[test]
    fn incomplete_parses_are_retried_even_when_the_file_is_unchanged() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, b"incomplete").unwrap();
        let store = Mutex::new(Store::at(&dir.path().join("cache.db")).unwrap());
        let parsed = read_cached(&path, &store, || {
            Ok(history::Parsed {
                records: vec![record(&path, "partial", Provider::Claude, 10)],
                fork: None,
                skipped: 1,
            })
        })
        .unwrap();
        assert_eq!(parsed.skipped, 1);
        let retry = read_cached(&path, &store, || {
            Ok(complete(vec![record(
                &path,
                "retried",
                Provider::Claude,
                20,
            )]))
        })
        .unwrap();
        assert_eq!(retry.records[0].id, "retried");
    }

    #[test]
    fn source_removed_after_parsing_still_returns_its_completed_usage() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");
        fs::write(&path, b"first").unwrap();
        let store = Mutex::new(Store::at(&dir.path().join("cache.db")).unwrap());
        let (size, modified) = local::fingerprint(&path).unwrap();
        let parsed = read_cached(&path, &store, || {
            fs::remove_file(&path).unwrap();
            Ok(complete(vec![record(
                &path,
                "completed",
                Provider::Claude,
                10,
            )]))
        })
        .unwrap();
        assert_eq!(parsed.records[0].id, "completed");
        assert!(
            store
                .lock()
                .unwrap()
                .cached(&path, size, modified)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn incomplete_jsonl_keeps_prior_usage_from_that_source_and_prefers_fresh_records() {
        let dir = TempDir::new().unwrap();
        let projects = dir.path().join("projects");
        fs::create_dir(&projects).unwrap();
        let path = projects.join("session.jsonl");
        let line = serde_json::json!({
            "type": "assistant", "sessionId": "session", "requestId": "request",
            "timestamp": "2026-10-02T13:00:00Z",
            "message": { "id": "message", "model": "fixture-model", "usage": { "input_tokens": 100, "output_tokens": 20 } }
        });
        fs::write(&path, format!("{line}\n{{\"unfinished\":")).unwrap();
        let fresh = history::read_jsonl(&path, Provider::Claude)
            .unwrap()
            .records
            .remove(0);
        let mut old = fresh.clone();
        old.tokens.input = 1;
        let retained = record(&path, "retained", Provider::Claude, 50);
        let removed = record(
            &projects.join("removed.jsonl"),
            "removed",
            Provider::Claude,
            900,
        );
        let result = scan(
            dir.path(),
            Provider::Claude,
            &Config::default(),
            &[old, retained, removed],
        );
        assert_eq!(result.records.len(), 2);
        assert_eq!(result.records[&fresh.id].tokens.input, 100);
        assert!(result.records.contains_key("retained"));
        assert_eq!(result.notices.len(), 1);
    }

    #[test]
    fn unreadable_jsonl_retains_only_its_own_previous_usage() {
        let dir = TempDir::new().unwrap();
        let projects = dir.path().join("projects");
        fs::create_dir(&projects).unwrap();
        let path = projects.join("bad.jsonl");
        fs::write(&path, b"invalid json\n").unwrap();
        let previous = [
            record(&path, "retained", Provider::Claude, 100),
            record(
                &projects.join("removed.jsonl"),
                "removed",
                Provider::Claude,
                200,
            ),
        ];
        let result = scan(dir.path(), Provider::Claude, &Config::default(), &previous);
        assert_eq!(result.records.len(), 1);
        assert!(result.records.contains_key("retained"));
        assert_eq!(result.notices.len(), 1);
    }

    #[test]
    fn failing_cursor_imports_retain_usage_without_reviving_removed_imports() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("missing.csv");
        let config = Config {
            cursor_imports: vec![path.clone()],
            ..Config::default()
        };
        let previous = [
            record(&path, "retained", Provider::Cursor, 100),
            record(
                &dir.path().join("removed.csv"),
                "removed",
                Provider::Cursor,
                200,
            ),
        ];
        let result = scan(dir.path(), Provider::Cursor, &config, &previous);
        assert_eq!(result.records.len(), 1);
        assert!(result.records.contains_key("retained"));
        assert_eq!(result.notices.len(), 1);
    }

    #[test]
    fn successful_empty_sources_and_removed_sources_clear_old_usage() {
        let dir = TempDir::new().unwrap();
        let projects = dir.path().join("projects");
        fs::create_dir(&projects).unwrap();
        let path = projects.join("empty.jsonl");
        fs::write(&path, b"").unwrap();
        let previous = [
            record(&path, "empty", Provider::Claude, 100),
            record(
                &projects.join("removed.jsonl"),
                "removed",
                Provider::Claude,
                200,
            ),
        ];
        let result = scan(dir.path(), Provider::Claude, &Config::default(), &previous);
        assert!(result.records.is_empty());
        assert!(result.notices.is_empty());
    }

    #[test]
    fn database_failures_use_the_same_source_scoped_recovery_policy() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("opencode.db");
        fs::write(&path, b"not a database").unwrap();
        let previous = [
            record(&path, "retained", Provider::OpenCode, 100),
            record(
                &dir.path().join("removed.db"),
                "removed",
                Provider::OpenCode,
                200,
            ),
        ];
        let result = scan(
            dir.path(),
            Provider::OpenCode,
            &Config::default(),
            &previous,
        );
        assert_eq!(result.records.len(), 1);
        assert!(result.records.contains_key("retained"));
        assert_eq!(result.notices.len(), 1);
    }

    #[test]
    fn discovery_failure_preserves_unknown_sources_but_never_overrides_successful_reads() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("empty.jsonl");
        let previous = [
            record(&path, "cleared", Provider::Claude, 100),
            record(
                &dir.path().join("unknown.jsonl"),
                "retained",
                Provider::Claude,
                200,
            ),
        ];
        for failure_first in [true, false] {
            let mut result = scan(dir.path(), Provider::Claude, &Config::default(), &[]);
            if failure_first {
                result.discovery_failed(&previous);
            }
            result.accept(&path, Ok(complete(vec![])), &previous);
            if !failure_first {
                result.discovery_failed(&previous);
            }
            assert_eq!(result.records.len(), 1);
            assert!(result.records.contains_key("retained"));
        }
    }
}
