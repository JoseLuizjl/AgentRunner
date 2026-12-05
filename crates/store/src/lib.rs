mod memory;
mod projects;
mod rows;
mod runs;
mod tasks;

use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_runner_core::DomainError;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use thiserror::Error;

pub use memory::{MemorySearchHit, NewMemory, PromptSummary, PromptVersion};
pub use projects::{DocumentHit, NewComponent, NewDocument, NewProject};
pub use rows::{format_timestamp, parse_timestamp};
pub use runs::{NewEvent, NewRun, NewSession, NewVerification, ProviderState, SessionOutcome};
pub use tasks::{
    NewFeature, NewMilestone, NewRequirement, NewTask, Requirement, TaskFilter, TaskHistoryEntry,
    TaskPatch,
};

const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/0001_initial.sql")),
    (2, include_str!("../migrations/0002_continuations.sql")),
    (3, include_str!("../migrations/0003_memory_embeddings.sql")),
    (4, include_str!("../migrations/0004_blocker_kind.sql")),
    (5, include_str!("../migrations/0005_session_events.sql")),
    (6, include_str!("../migrations/0006_session_trees.sql")),
    (7, include_str!("../migrations/0007_run_mode.sql")),
];

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error("invalid stored data: {0}")]
    Corrupt(String),
    #[error("could not prepare database directory {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "database schema version {found} is newer than this build supports ({supported}); upgrade Agent Runner"
    )]
    SchemaTooNew { found: i64, supported: i64 },
}

pub type StoreResult<T> = Result<T, StoreError>;

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

pub struct Store {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Store {
    pub fn open(path: &Path) -> StoreResult<Store> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match Store::open_once(path) {
                Err(StoreError::Sqlite(error))
                    if is_busy(&error) && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                result => return result,
            }
        }
    }

    fn open_once(path: &Path) -> StoreResult<Store> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let mut store = Store {
            conn,
            path: Some(path.to_path_buf()),
        };
        store.configure(true)?;
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> StoreResult<Store> {
        let mut store = Store {
            conn: Connection::open_in_memory()?,
            path: None,
        };
        store.configure(false)?;
        store.migrate()?;
        Ok(store)
    }

    fn configure(&self, on_disk: bool) -> StoreResult<()> {
        self.conn.busy_timeout(Duration::from_secs(10))?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        if on_disk {
            self.conn.pragma_update(None, "journal_mode", "WAL")?;
            self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        Ok(())
    }

    fn migrate(&mut self) -> StoreResult<()> {
        let current: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let supported = MIGRATIONS.last().map(|(version, _)| *version).unwrap_or(0);
        if current > supported {
            return Err(StoreError::SchemaTooNew {
                found: current,
                supported,
            });
        }
        for (version, sql) in MIGRATIONS.iter().filter(|(version, _)| *version > current) {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let applied: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            if applied < *version {
                tx.execute_batch(sql)?;
                tx.pragma_update(None, "user_version", version)?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    pub fn schema_version(&self) -> StoreResult<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn integrity_check(&self) -> StoreResult<String> {
        Ok(self
            .conn
            .query_row("PRAGMA quick_check", [], |row| row.get(0))?)
    }

    pub fn backup_to(&self, destination: &Path) -> StoreResult<()> {
        if destination.exists() {
            return Err(StoreError::Conflict(format!(
                "backup destination {} already exists",
                destination.display()
            )));
        }
        self.conn
            .execute("VACUUM INTO ?1", [destination.to_string_lossy().as_ref()])?;
        Ok(())
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    pub(crate) fn write<T>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> StoreResult<T>,
    ) -> StoreResult<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = operation(&tx)?;
        tx.commit()?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_fresh_database_and_reopens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("agent-runner.db");
        {
            let store = Store::open(&path).expect("open");
            assert_eq!(store.schema_version().expect("version"), latest_version());
        }
        let store = Store::open(&path).expect("reopen");
        assert_eq!(store.integrity_check().expect("check"), "ok");
    }

    fn latest_version() -> i64 {
        MIGRATIONS.last().map(|(version, _)| *version).unwrap_or(0)
    }

    #[test]
    fn upgrades_a_version_one_database_in_place() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("v1.db");
        {
            let conn = rusqlite::Connection::open(&path).expect("open");
            conn.execute_batch(MIGRATIONS[0].1).expect("v1 schema");
            conn.pragma_update(None, "user_version", 1)
                .expect("version");
            conn.execute(
                "INSERT INTO projects (slug, key, name, root_path, created_at, updated_at) VALUES ('old', 'OLD', 'Old', '/old', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )
            .expect("project");
        }
        let store = Store::open(&path).expect("upgrade");
        assert_eq!(store.schema_version().expect("version"), latest_version());
        let project = store.find_project("old").expect("project survives");
        assert_eq!(project.name, "Old");
    }

    #[test]
    fn concurrent_first_opens_migrate_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("race.db");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    Store::open(&path).map(|store| store.schema_version().unwrap_or(-1))
                })
            })
            .collect();
        for handle in handles {
            let version = handle.join().expect("thread").expect("open");
            assert_eq!(version, latest_version());
        }
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("db.sqlite");
        {
            let conn = Connection::open(&path).expect("open");
            conn.pragma_update(None, "user_version", 99).expect("set");
        }
        assert!(matches!(
            Store::open(&path),
            Err(StoreError::SchemaTooNew { found: 99, .. })
        ));
    }

    #[test]
    fn backs_up_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("a.db")).expect("open");
        let backup = dir.path().join("backup.db");
        store.backup_to(&backup).expect("backup");
        assert!(backup.exists());
        assert!(store.backup_to(&backup).is_err());
    }
}
