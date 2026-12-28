use crate::{
    config::private_data_dir,
    model::{Provider, Snapshot, UsageRecord},
    providers::history::Fork,
};
use anyhow::Result;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use std::path::Path;

/// ChatGPT and Claude records changed IDs. A file that cannot be read in full
/// keeps its older usage, which would then count beside the new records.
fn forget_renamed_records(connection: &Connection) -> Result<()> {
    let json: Option<String> = connection
        .query_row("SELECT json FROM snapshot WHERE id=1", [], |row| row.get(0))
        .optional()?;
    let Some(mut snapshot) = json.and_then(|json| serde_json::from_str::<Snapshot>(&json).ok())
    else {
        return Ok(());
    };
    snapshot
        .records
        .retain(|record| !matches!(record.provider, Provider::Codex | Provider::Claude));
    // Ask for a fresh read instead of showing those accounts as unused.
    snapshot.refreshed_at = None;
    connection.execute(
        "UPDATE snapshot SET json=?1 WHERE id=1",
        [serde_json::to_string(&snapshot)?],
    )?;
    Ok(())
}

pub struct Store(Connection);
impl Store {
    pub fn open() -> Result<Self> {
        Self::at(&private_data_dir()?.join("usage.db"))
    }
    pub fn at(path: &Path) -> Result<Self> {
        let damaged = |error: &anyhow::Error| {
            error
                .downcast_ref::<rusqlite::Error>()
                .and_then(rusqlite::Error::sqlite_error_code)
                .is_some_and(|code| {
                    matches!(code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                })
        };
        match Self::connect(path) {
            // It only holds what the next refresh reads again, so a damaged file
            // is replaced instead of failing every refresh from then on.
            Err(error) if damaged(&error) => {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{}{suffix}", path.to_string_lossy()));
                }
                Self::connect(path)
            }
            result => result,
        }
    }
    fn connect(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
            CREATE TABLE IF NOT EXISTS snapshot (id INTEGER PRIMARY KEY CHECK (id=1), json TEXT NOT NULL);
            ")?;
        // Re-read normalized history when parser semantics change, preserving the account snapshot.
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 5 {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch("DROP TABLE IF EXISTS files;")?;
            forget_renamed_records(&transaction)?;
            transaction.execute_batch("PRAGMA user_version=5;")?;
            transaction.commit()?;
        }
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS files (path TEXT PRIMARY KEY, size INTEGER NOT NULL, modified INTEGER NOT NULL, records TEXT NOT NULL, fork TEXT);",
        )?;
        Ok(Self(connection))
    }
    pub fn load(&self) -> Result<Option<Snapshot>> {
        let value: Option<String> = self
            .0
            .query_row("SELECT json FROM snapshot WHERE id=1", [], |row| row.get(0))
            .optional()?;
        value
            .map(|value| {
                let mut snapshot: Snapshot = serde_json::from_str(&value)?;
                snapshot.normalize_providers();
                Ok(snapshot)
            })
            .transpose()
    }
    pub fn save(&self, snapshot: &Snapshot) -> Result<()> {
        self.0.execute(
            "INSERT INTO snapshot VALUES(1, ?1) ON CONFLICT(id) DO UPDATE SET json=excluded.json",
            [serde_json::to_string(snapshot)?],
        )?;
        Ok(())
    }
    pub fn cached(
        &self,
        path: &Path,
        size: u64,
        modified: u64,
    ) -> Result<Option<(Vec<UsageRecord>, Option<Fork>)>> {
        let value: Option<(String, Option<String>)> = self
            .0
            .query_row(
                "SELECT records,fork FROM files WHERE path=?1 AND size=?2 AND modified=?3",
                params![path.to_string_lossy(), size as i64, modified as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        value
            .map(|(records, fork)| {
                let fork = fork.map(|fork| serde_json::from_str(&fork)).transpose()?;
                Ok((serde_json::from_str(&records)?, fork))
            })
            .transpose()
    }
    pub fn cache(
        &self,
        path: &Path,
        size: u64,
        modified: u64,
        records: &[UsageRecord],
        fork: Option<&Fork>,
    ) -> Result<()> {
        self.0.execute("INSERT INTO files VALUES(?1,?2,?3,?4,?5) ON CONFLICT(path) DO UPDATE SET size=excluded.size,modified=excluded.modified,records=excluded.records,fork=excluded.fork", params![path.to_string_lossy(), size as i64, modified as i64, serde_json::to_string(records)?, fork.map(serde_json::to_string).transpose()?])?;
        Ok(())
    }
    /// Drops the saved records of history files that `gone` says were deleted.
    pub fn forget(&self, gone: impl Fn(&Path) -> bool) -> Result<()> {
        let paths = self
            .0
            .prepare("SELECT path FROM files")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Looked up before the transaction, so a slow disk never holds the database.
        let paths = paths
            .into_iter()
            // A name that is not Unicode was saved with this mark in it, so the
            // file cannot be found by the saved path.
            .filter(|path| !path.contains(char::REPLACEMENT_CHARACTER) && gone(Path::new(path)))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return Ok(());
        }
        let transaction = self.0.unchecked_transaction()?;
        for path in paths {
            transaction.execute("DELETE FROM files WHERE path=?1", [path])?;
        }
        transaction.commit()?;
        Ok(())
    }
    /// Gives unused space back to the disk. SQLite fills it again by itself, so
    /// the file is only rewritten when much of it is empty.
    pub fn shrink(&self) -> Result<()> {
        let count = |name: &str| {
            self.0
                .query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0))
        };
        let (unused, pages) = (count("freelist_count")?, count("page_count")?);
        if unused * count("page_size")? >= 1 << 20 && unused * 4 >= pages {
            self.0.execute_batch("VACUUM;")?;
        }
        Ok(())
    }
}
