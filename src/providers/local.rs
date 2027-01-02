//! Read-only helpers for agent-owned databases. Never create a missing source.
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub fn database(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(connection)
}
/// Include WAL changes: the main DB's modification time alone misses live writes.
pub fn fingerprint(path: &Path) -> Result<(u64, u64)> {
    use sha2::{Digest, Sha256};
    use std::time::UNIX_EPOCH;
    let mut digest = Sha256::new();
    let mut size = 0u64;
    for source in [
        path.to_path_buf(),
        std::path::PathBuf::from(format!("{}-wal", path.to_string_lossy())),
    ] {
        match std::fs::metadata(&source) {
            Ok(metadata) => {
                size = size.saturating_add(metadata.len());
                digest.update(metadata.len().to_le_bytes());
                digest.update(
                    metadata
                        .modified()?
                        .duration_since(UNIX_EPOCH)?
                        .as_nanos()
                        .to_le_bytes(),
                );
            }
            Err(error) if source != path && error.kind() == std::io::ErrorKind::NotFound => {
                digest.update([0])
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok((
        size,
        u64::from_le_bytes(digest.finalize()[..8].try_into().unwrap()),
    ))
}
/// The folders as they stand in saved paths, which have links resolved. For a folder
/// that is gone, that is done for the part of its path that is still there.
pub fn resolved(homes: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    homes
        .iter()
        .map(|home| {
            home.ancestors()
                .find_map(|place| {
                    let found = place.canonicalize().ok()?;
                    Some(found.join(home.strip_prefix(place).ok()?))
                })
                .unwrap_or_else(|| home.clone())
        })
        .collect()
}
/// Whether a history file was deleted from one of these folders, and is not just
/// out of reach. Its folder must still be there, with nothing but missing names on
/// the way to the file: a link may lead to a drive that is not connected.
pub fn deleted(path: &Path, homes: &[std::path::PathBuf]) -> bool {
    // The innermost one, as a folder inside another may be a drive of its own.
    let Some(home) = homes
        .iter()
        .filter(|home| path.starts_with(home))
        .max_by_key(|home| home.components().count())
    else {
        return false;
    };
    path.ancestors()
        .map(|place| (place, std::fs::symlink_metadata(place)))
        .find(|(_, found)| {
            !matches!(found, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
        .is_some_and(|(place, found)| {
            place != path && place.starts_with(home) && found.is_ok_and(|found| found.is_dir())
        })
}
pub fn table(connection: &Connection, name: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |row| row.get(0),
    )?)
}
pub fn files(root: &Path, prefix: &str, suffix: &str) -> Result<Vec<std::path::PathBuf>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let mut paths = vec![];
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(prefix) && name.ends_with(suffix) && entry.path().is_file() {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_file_missing_from_a_folder_that_is_there_was_deleted() {
        let dir = tempfile::TempDir::new().unwrap();
        let home = dir.path().join("home");
        let drive = home.join("drive");
        std::fs::create_dir_all(home.join("projects")).unwrap();
        std::fs::write(home.join("projects/kept"), b"").unwrap();
        let homes = [home.clone(), drive.clone()];
        assert!(deleted(&home.join("projects/file"), &homes));
        assert!(deleted(&home.join("gone/folder/file"), &homes));
        assert!(!deleted(&home.join("projects/kept"), &homes));
        assert!(!deleted(&drive.join("projects/file"), &homes));
        assert!(!deleted(&dir.path().join("elsewhere/file"), &homes));
    }
    #[test]
    fn cache_fingerprint_includes_live_wal_changes() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("agent.db");
        std::fs::write(&path, b"same-main-db").unwrap();
        let first = fingerprint(&path).unwrap();
        let wal = dir.path().join("agent.db-wal");
        std::fs::write(&wal, b"new-row").unwrap();
        let second = fingerprint(&path).unwrap();
        assert_ne!(first, second);
        std::fs::write(&wal, b"another-live-row").unwrap();
        assert_ne!(second, fingerprint(&path).unwrap());
    }
}
