//! SQLite state: run history, per-job results, events and the file index
//! (plan §7.5). WAL mode with a busy timeout so the GUI can watch a CLI run.
//!
//! Phase 1 creates the tables the local engine uses (`runs`, `run_jobs`,
//! `run_events`, `file_index`). Cloud-only tables (`remote_dirs`,
//! `upload_sessions`) arrive with their backends in Phase 2. Trash batches
//! are pruned from the batch folder names at the target, so they need no
//! table.

use rusqlite::{Connection, OptionalExtension, params};
use rusqlite_migration::{M, Migrations};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// Errors from the state DB.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("state database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("state database migration: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("cannot create {path}: {source}")]
    Io { path: String, source: std::io::Error },
}

pub type SResult<T> = Result<T, StateError>;

/// Runs kept in history (older ones are pruned).
pub const HISTORY_RETENTION: u32 = 200;
/// Events stored per run (warnings/errors beyond this are counted, not stored).
pub const MAX_EVENTS_PER_RUN: u32 = 2000;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(
            r#"
CREATE TABLE runs (
  id                INTEGER PRIMARY KEY,
  trigger           TEXT NOT NULL CHECK (trigger IN ('gui','cli')),
  scope             TEXT NOT NULL,
  dry_run           INTEGER NOT NULL DEFAULT 0,
  deletes_confirmed INTEGER,
  started_at        TEXT NOT NULL,
  finished_at       TEXT,
  status            TEXT NOT NULL,
  exit_code         INTEGER,
  pid               INTEGER, host TEXT, app_version TEXT
);
CREATE TABLE run_jobs (
  run_id        INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  source_id     TEXT NOT NULL,
  target_id     TEXT NOT NULL,
  source_name   TEXT NOT NULL,
  target_kind   TEXT NOT NULL,
  status        TEXT NOT NULL,
  files_copied  INTEGER DEFAULT 0, bytes_copied INTEGER DEFAULT 0,
  files_updated INTEGER DEFAULT 0, files_trashed INTEGER DEFAULT 0,
  files_skipped INTEGER DEFAULT 0, files_failed  INTEGER DEFAULT 0,
  excluded      INTEGER DEFAULT 0, duration_ms   INTEGER,
  error         TEXT,
  PRIMARY KEY (run_id, source_id, target_id)
);
CREATE TABLE run_events (
  id        INTEGER PRIMARY KEY,
  run_id    INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  ts        TEXT NOT NULL,
  level     TEXT NOT NULL,
  source_id TEXT, target_id TEXT,
  kind      TEXT NOT NULL,
  rel_path  TEXT, message TEXT
);
CREATE INDEX run_events_run ON run_events(run_id);
CREATE TABLE file_index (
  target_id   TEXT NOT NULL,
  rel_path    TEXT NOT NULL,
  size        INTEGER NOT NULL,
  mtime_ns    INTEGER NOT NULL,
  blake3      BLOB,
  remote_id   TEXT,
  remote_hash TEXT,
  synced_at   TEXT NOT NULL,
  PRIMARY KEY (target_id, rel_path)
) WITHOUT ROWID;
"#,
        ),
        // Phase 1b: last scan size per source, for the GUI dashboard.
        M::up(
            r#"
CREATE TABLE source_stats (
  source_id  TEXT PRIMARY KEY,
  files      INTEGER NOT NULL,
  bytes      INTEGER NOT NULL,
  excluded   INTEGER NOT NULL DEFAULT 0,
  scanned_at TEXT NOT NULL
);
"#,
        ),
        // Phase 2: cloud destinations (plan §7.5). Upload-session URLs are
        // pre-authenticated: never logged, deleted on completion or expiry.
        M::up(
            r#"
CREATE TABLE remote_dirs (
  target_id TEXT NOT NULL,
  rel_path  TEXT NOT NULL,
  remote_id TEXT NOT NULL,
  PRIMARY KEY (target_id, rel_path)
) WITHOUT ROWID;
CREATE TABLE upload_sessions (
  target_id       TEXT NOT NULL,
  rel_path        TEXT NOT NULL,
  session_url     TEXT NOT NULL,
  expires_at      INTEGER NOT NULL,
  bytes_confirmed INTEGER NOT NULL,
  src_size        INTEGER NOT NULL,
  src_mtime_ns    INTEGER NOT NULL,
  PRIMARY KEY (target_id, rel_path)
);
CREATE TABLE accounts (
  provider     TEXT PRIMARY KEY,
  account      TEXT NOT NULL,
  display_name TEXT,
  signed_in_at TEXT NOT NULL,
  quota_used   INTEGER,
  quota_total  INTEGER,
  quota_at     TEXT,
  needs_reauth INTEGER NOT NULL DEFAULT 0,
  last_error   TEXT
);
"#,
        ),
    ])
}

/// A resumable upload in progress (Graph upload session / Drive resumable session).
#[derive(Clone, PartialEq, Eq)]
pub struct UploadSession {
    pub session_url: String,
    /// Unix seconds.
    pub expires_at: i64,
    pub bytes_confirmed: u64,
    pub src_size: u64,
    pub src_mtime_ns: i64,
}

impl std::fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The URL authorizes uploads by itself: never print it.
        f.debug_struct("UploadSession")
            .field("session_url", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .field("bytes_confirmed", &self.bytes_confirmed)
            .field("src_size", &self.src_size)
            .finish()
    }
}

/// Non-secret account facts for status displays (tokens live in the vault).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRow {
    pub provider: String,
    pub account: String,
    pub display_name: Option<String>,
    pub signed_in_at: String,
    pub quota_used: Option<u64>,
    pub quota_total: Option<u64>,
    pub quota_at: Option<String>,
    /// The last refresh was rejected: sign in again.
    pub needs_reauth: bool,
    pub last_error: Option<String>,
}

/// Size of a source at its last scan (any run, dry runs included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStats {
    pub source_id: String,
    pub files: u64,
    pub bytes: u64,
    pub excluded: u64,
    pub scanned_at: String,
}

/// Current time as RFC 3339 UTC (seconds).
pub fn now_rfc3339() -> String {
    humantime::format_rfc3339_seconds(std::time::SystemTime::now()).to_string()
}

/// One finished job, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct JobRow {
    pub run_id: i64,
    pub source_id: String,
    pub target_id: String,
    pub source_name: String,
    pub target_kind: String,
    pub status: String,
    pub files_copied: u64,
    pub bytes_copied: u64,
    pub files_updated: u64,
    pub files_trashed: u64,
    pub files_skipped: u64,
    pub files_failed: u64,
    pub excluded: u64,
    pub duration_ms: u64,
    pub error: Option<String>,
    /// From the run (for `status`).
    pub started_at: String,
    pub dry_run: bool,
}

/// One run with its jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunRow {
    pub id: i64,
    pub trigger: String,
    pub scope: String,
    pub dry_run: bool,
    pub deletes_confirmed: Option<bool>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: String,
    pub exit_code: Option<i64>,
    pub jobs: Vec<JobRow>,
}

/// A stored warning or error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventRow {
    pub ts: String,
    pub level: String,
    pub source_id: Option<String>,
    pub target_id: Option<String>,
    pub kind: String,
    pub rel_path: Option<String>,
    pub message: Option<String>,
}

/// An indexed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub rel: String,
    pub size: u64,
    pub mtime_ns: i64,
}

/// Handle to `state.db`.
pub struct StateDb {
    conn: Connection,
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn u(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

impl StateDb {
    /// Open (and create/migrate) the DB at `path`.
    pub fn open(path: &Path) -> SResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| StateError::Io {
                path: dir.display().to_string(),
                source,
            })?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    /// In-memory DB (tests).
    pub fn open_in_memory() -> SResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> SResult<Self> {
        conn.busy_timeout(Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrations().to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    /// Record the start of a run; returns its id.
    pub fn begin_run(&self, trigger: &str, scope: &str, dry_run: bool) -> SResult<i64> {
        let host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .ok();
        self.conn.execute(
            "INSERT INTO runs (trigger, scope, dry_run, started_at, status, pid, host, app_version)
             VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?6, ?7)",
            params![
                trigger,
                scope,
                dry_run,
                now_rfc3339(),
                std::process::id(),
                host,
                crate::VERSION
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Store the answer to the deletion confirmation (`None` = not asked).
    pub fn set_deletes_confirmed(&self, run_id: i64, answer: Option<bool>) -> SResult<()> {
        self.conn.execute(
            "UPDATE runs SET deletes_confirmed = ?2 WHERE id = ?1",
            params![run_id, answer],
        )?;
        Ok(())
    }

    /// Finish a run and prune old history.
    pub fn finish_run(&self, run_id: i64, status: &str, exit_code: u8) -> SResult<()> {
        self.conn.execute(
            "UPDATE runs SET finished_at = ?2, status = ?3, exit_code = ?4 WHERE id = ?1",
            params![run_id, now_rfc3339(), status, exit_code],
        )?;
        self.conn.execute(
            "DELETE FROM runs WHERE id NOT IN (SELECT id FROM runs ORDER BY id DESC LIMIT ?1)",
            params![HISTORY_RETENTION],
        )?;
        Ok(())
    }

    /// Store one job result.
    pub fn record_job(&self, run_id: i64, j: &JobRow) -> SResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO run_jobs (run_id, source_id, target_id, source_name, target_kind, status,
               files_copied, bytes_copied, files_updated, files_trashed, files_skipped, files_failed,
               excluded, duration_ms, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                run_id,
                j.source_id,
                j.target_id,
                j.source_name,
                j.target_kind,
                j.status,
                i(j.files_copied),
                i(j.bytes_copied),
                i(j.files_updated),
                i(j.files_trashed),
                i(j.files_skipped),
                i(j.files_failed),
                i(j.excluded),
                i(j.duration_ms),
                j.error
            ],
        )?;
        Ok(())
    }

    /// Store warnings/errors for a run (capped at [`MAX_EVENTS_PER_RUN`]).
    pub fn record_events(&mut self, run_id: i64, events: &[EventRow]) -> SResult<()> {
        let tx = self.conn.transaction()?;
        let existing: i64 = tx.query_row("SELECT COUNT(*) FROM run_events WHERE run_id = ?1", [run_id], |r| {
            r.get(0)
        })?;
        let room = (i64::from(MAX_EVENTS_PER_RUN) - existing).max(0) as usize;
        {
            let mut st = tx.prepare(
                "INSERT INTO run_events (run_id, ts, level, source_id, target_id, kind, rel_path, message)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for e in events.iter().take(room) {
                st.execute(params![
                    run_id,
                    e.ts,
                    e.level,
                    e.source_id,
                    e.target_id,
                    e.kind,
                    e.rel_path,
                    e.message
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Events of a run.
    pub fn events(&self, run_id: i64) -> SResult<Vec<EventRow>> {
        let mut st = self.conn.prepare(
            "SELECT ts, level, source_id, target_id, kind, rel_path, message FROM run_events
             WHERE run_id = ?1 ORDER BY id",
        )?;
        let rows = st.query_map([run_id], |r| {
            Ok(EventRow {
                ts: r.get(0)?,
                level: r.get(1)?,
                source_id: r.get(2)?,
                target_id: r.get(3)?,
                kind: r.get(4)?,
                rel_path: r.get(5)?,
                message: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Remember the size of a source after a scan.
    pub fn record_source_stats(&self, source_id: &str, files: u64, bytes: u64, excluded: u64) -> SResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO source_stats (source_id, files, bytes, excluded, scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![source_id, i(files), i(bytes), i(excluded), now_rfc3339()],
        )?;
        Ok(())
    }

    /// Last known size of every scanned source.
    pub fn source_stats(&self) -> SResult<Vec<SourceStats>> {
        let mut st = self
            .conn
            .prepare("SELECT source_id, files, bytes, excluded, scanned_at FROM source_stats ORDER BY source_id")?;
        let rows = st.query_map([], |r| {
            Ok(SourceStats {
                source_id: r.get(0)?,
                files: u(r.get(1)?),
                bytes: u(r.get(2)?),
                excluded: u(r.get(3)?),
                scanned_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Runs still marked `running` (possibly by another process), newest first.
    pub fn running_runs(&self) -> SResult<Vec<RunRow>> {
        let ids: Vec<i64> = {
            let mut st = self
                .conn
                .prepare("SELECT id FROM runs WHERE status = 'running' ORDER BY id DESC")?;
            st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let mut out = Vec::new();
        for id in ids {
            if let Some(r) = self.run(id)? {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// Number of files Rustash recorded at a target.
    pub fn index_count(&self, target_id: &str) -> SResult<u64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM file_index WHERE target_id = ?1",
            [target_id],
            |r| r.get(0),
        )?;
        Ok(u(n))
    }

    /// Replace the index of a target with what is there after a run.
    pub fn index_replace(&mut self, target_id: &str, entries: &[IndexEntry]) -> SResult<()> {
        let now = now_rfc3339();
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM file_index WHERE target_id = ?1", [target_id])?;
        {
            let mut st = tx.prepare(
                "INSERT OR REPLACE INTO file_index (target_id, rel_path, size, mtime_ns, synced_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for e in entries {
                st.execute(params![target_id, e.rel, i(e.size), e.mtime_ns, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Cached folder id of a cloud target path (Google Drive).
    pub fn remote_dir(&self, target_id: &str, rel: &str) -> SResult<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT remote_id FROM remote_dirs WHERE target_id = ?1 AND rel_path = ?2",
                params![target_id, rel],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_remote_dir(&self, target_id: &str, rel: &str, remote_id: &str) -> SResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO remote_dirs (target_id, rel_path, remote_id) VALUES (?1, ?2, ?3)",
            params![target_id, rel, remote_id],
        )?;
        Ok(())
    }

    /// Forget cached folder ids at and below `rel` (`""` = the whole target).
    pub fn forget_remote_dirs(&self, target_id: &str, rel: &str) -> SResult<()> {
        if rel.is_empty() {
            self.conn
                .execute("DELETE FROM remote_dirs WHERE target_id = ?1", [target_id])?;
        } else {
            let like = format!(
                "{}/%",
                rel.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
            );
            self.conn.execute(
                "DELETE FROM remote_dirs WHERE target_id = ?1 AND (rel_path = ?2 OR rel_path LIKE ?3 ESCAPE '\\')",
                params![target_id, rel, like],
            )?;
        }
        Ok(())
    }

    pub fn upload_session(&self, target_id: &str, rel: &str) -> SResult<Option<UploadSession>> {
        Ok(self
            .conn
            .query_row(
                "SELECT session_url, expires_at, bytes_confirmed, src_size, src_mtime_ns
                 FROM upload_sessions WHERE target_id = ?1 AND rel_path = ?2",
                params![target_id, rel],
                |r| {
                    Ok(UploadSession {
                        session_url: r.get(0)?,
                        expires_at: r.get(1)?,
                        bytes_confirmed: u(r.get(2)?),
                        src_size: u(r.get(3)?),
                        src_mtime_ns: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn put_upload_session(&self, target_id: &str, rel: &str, s: &UploadSession) -> SResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO upload_sessions
             (target_id, rel_path, session_url, expires_at, bytes_confirmed, src_size, src_mtime_ns)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                target_id,
                rel,
                s.session_url,
                s.expires_at,
                i(s.bytes_confirmed),
                i(s.src_size),
                s.src_mtime_ns
            ],
        )?;
        Ok(())
    }

    pub fn delete_upload_session(&self, target_id: &str, rel: &str) -> SResult<()> {
        self.conn.execute(
            "DELETE FROM upload_sessions WHERE target_id = ?1 AND rel_path = ?2",
            params![target_id, rel],
        )?;
        Ok(())
    }

    /// Drop sessions that expired before `now` (Unix seconds).
    pub fn prune_upload_sessions(&self, now: i64) -> SResult<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM upload_sessions WHERE expires_at < ?1", [now])?)
    }

    /// Number of stored upload sessions (all targets).
    pub fn upload_session_count(&self) -> SResult<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM upload_sessions", [], |r| r.get(0))?;
        Ok(u(n))
    }

    /// Account facts per provider (`gdrive`, `onedrive`).
    pub fn accounts(&self) -> SResult<Vec<AccountRow>> {
        let mut st = self.conn.prepare(
            "SELECT provider, account, display_name, signed_in_at, quota_used, quota_total, quota_at,
                    needs_reauth, last_error FROM accounts ORDER BY provider",
        )?;
        let rows = st.query_map([], |r| {
            Ok(AccountRow {
                provider: r.get(0)?,
                account: r.get(1)?,
                display_name: r.get(2)?,
                signed_in_at: r.get(3)?,
                quota_used: r.get::<_, Option<i64>>(4)?.map(u),
                quota_total: r.get::<_, Option<i64>>(5)?.map(u),
                quota_at: r.get(6)?,
                needs_reauth: r.get::<_, i64>(7)? != 0,
                last_error: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn account(&self, provider: &str) -> SResult<Option<AccountRow>> {
        Ok(self.accounts()?.into_iter().find(|a| a.provider == provider))
    }

    /// Record a successful sign-in (clears any re-auth flag).
    pub fn put_account(&self, a: &AccountRow) -> SResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO accounts
             (provider, account, display_name, signed_in_at, quota_used, quota_total, quota_at, needs_reauth, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                a.provider,
                a.account,
                a.display_name,
                a.signed_in_at,
                a.quota_used.map(i),
                a.quota_total.map(i),
                a.quota_at,
                i64::from(a.needs_reauth),
                a.last_error
            ],
        )?;
        Ok(())
    }

    /// Update the cached quota.
    pub fn set_account_quota(&self, provider: &str, used: Option<u64>, total: Option<u64>) -> SResult<()> {
        self.conn.execute(
            "UPDATE accounts SET quota_used = ?2, quota_total = ?3, quota_at = ?4 WHERE provider = ?1",
            params![provider, used.map(i), total.map(i), now_rfc3339()],
        )?;
        Ok(())
    }

    /// Flag (or clear) "sign in again" for a provider.
    pub fn set_account_reauth(&self, provider: &str, needs: bool, error: Option<&str>) -> SResult<()> {
        self.conn.execute(
            "UPDATE accounts SET needs_reauth = ?2, last_error = ?3 WHERE provider = ?1",
            params![provider, i64::from(needs), error],
        )?;
        Ok(())
    }

    pub fn delete_account(&self, provider: &str) -> SResult<()> {
        self.conn
            .execute("DELETE FROM accounts WHERE provider = ?1", [provider])?;
        Ok(())
    }

    /// Indexed files of a target, sorted by path.
    pub fn index_entries(&self, target_id: &str) -> SResult<Vec<IndexEntry>> {
        let mut st = self
            .conn
            .prepare("SELECT rel_path, size, mtime_ns FROM file_index WHERE target_id = ?1 ORDER BY rel_path")?;
        let rows = st.query_map([target_id], |r| {
            Ok(IndexEntry {
                rel: r.get(0)?,
                size: u(r.get(1)?),
                mtime_ns: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn job_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<JobRow> {
        Ok(JobRow {
            run_id: r.get(0)?,
            source_id: r.get(1)?,
            target_id: r.get(2)?,
            source_name: r.get(3)?,
            target_kind: r.get(4)?,
            status: r.get(5)?,
            files_copied: u(r.get(6)?),
            bytes_copied: u(r.get(7)?),
            files_updated: u(r.get(8)?),
            files_trashed: u(r.get(9)?),
            files_skipped: u(r.get(10)?),
            files_failed: u(r.get(11)?),
            excluded: u(r.get(12)?),
            duration_ms: u(r.get::<_, Option<i64>>(13)?.unwrap_or(0)),
            error: r.get(14)?,
            started_at: r.get(15)?,
            dry_run: r.get(16)?,
        })
    }

    const JOB_COLS: &'static str = "j.run_id, j.source_id, j.target_id, j.source_name, j.target_kind, j.status,
        j.files_copied, j.bytes_copied, j.files_updated, j.files_trashed, j.files_skipped, j.files_failed,
        j.excluded, j.duration_ms, j.error, r.started_at, r.dry_run";

    /// Latest real (non-dry-run) result per (source, target).
    pub fn last_jobs(&self) -> SResult<Vec<JobRow>> {
        let sql = format!(
            "SELECT {} FROM run_jobs j JOIN runs r ON r.id = j.run_id
             WHERE r.dry_run = 0 AND j.run_id = (
               SELECT MAX(j2.run_id) FROM run_jobs j2 JOIN runs r2 ON r2.id = j2.run_id
               WHERE r2.dry_run = 0 AND j2.source_id = j.source_id AND j2.target_id = j.target_id)
             ORDER BY j.source_name, j.target_id",
            Self::JOB_COLS
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([], Self::job_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Recent runs, newest first, optionally only those touching a source.
    pub fn history(&self, limit: u32, source_id: Option<&str>) -> SResult<Vec<RunRow>> {
        let mut st = self.conn.prepare(
            "SELECT id, trigger, scope, dry_run, deletes_confirmed, started_at, finished_at, status, exit_code
             FROM runs r
             WHERE ?2 IS NULL OR EXISTS (SELECT 1 FROM run_jobs j WHERE j.run_id = r.id AND j.source_id = ?2)
             ORDER BY id DESC LIMIT ?1",
        )?;
        let runs = st
            .query_map(params![limit, source_id], |r| {
                Ok(RunRow {
                    id: r.get(0)?,
                    trigger: r.get(1)?,
                    scope: r.get(2)?,
                    dry_run: r.get(3)?,
                    deletes_confirmed: r.get(4)?,
                    started_at: r.get(5)?,
                    finished_at: r.get(6)?,
                    status: r.get(7)?,
                    exit_code: r.get(8)?,
                    jobs: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let sql = format!(
            "SELECT {} FROM run_jobs j JOIN runs r ON r.id = j.run_id WHERE j.run_id = ?1 ORDER BY j.source_name, j.target_id",
            Self::JOB_COLS
        );
        let mut jst = self.conn.prepare(&sql)?;
        runs.into_iter()
            .map(|mut run| {
                run.jobs = jst.query_map([run.id], Self::job_from_row)?.collect::<Result<_, _>>()?;
                Ok(run)
            })
            .collect()
    }

    /// A run by id.
    pub fn run(&self, run_id: i64) -> SResult<Option<RunRow>> {
        let found: Option<i64> = self
            .conn
            .query_row("SELECT id FROM runs WHERE id = ?1", [run_id], |r| r.get(0))
            .optional()?;
        if found.is_none() {
            return Ok(None);
        }
        Ok(self
            .history(HISTORY_RETENTION, None)?
            .into_iter()
            .find(|r| r.id == run_id))
    }

    /// Mark runs left `running` by a crashed or killed process as
    /// `interrupted`. `alive(run_id)` tells whether the run's process still
    /// holds its run lock ([`crate::lock::LockDir::run_is_alive`]).
    pub fn mark_stale_runs(&self, alive: impl Fn(i64) -> bool) -> SResult<usize> {
        let mut st = self.conn.prepare("SELECT id FROM runs WHERE status = 'running'")?;
        let stale: Vec<i64> = st
            .query_map([], |r| r.get::<_, i64>(0))?
            .filter_map(Result::ok)
            .filter(|id| !alive(*id))
            .collect();
        for id in &stale {
            self.conn.execute(
                "UPDATE runs SET status = 'interrupted', finished_at = COALESCE(finished_at, ?2) WHERE id = ?1",
                params![id, now_rfc3339()],
            )?;
        }
        Ok(stale.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_tables() {
        let db = StateDb::open_in_memory().unwrap();
        db.set_remote_dir("t", "", "root-id").unwrap();
        db.set_remote_dir("t", "a", "A").unwrap();
        db.set_remote_dir("t", "a/b", "B").unwrap();
        db.set_remote_dir("t", "a_c", "C").unwrap();
        db.forget_remote_dirs("t", "a").unwrap();
        assert_eq!(db.remote_dir("t", "a/b").unwrap(), None);
        assert_eq!(db.remote_dir("t", "a_c").unwrap().as_deref(), Some("C"));
        assert_eq!(db.remote_dir("t", "").unwrap().as_deref(), Some("root-id"));
        db.forget_remote_dirs("t", "").unwrap();
        assert_eq!(db.remote_dir("t", "a_c").unwrap(), None);

        let s = UploadSession {
            session_url: "https://upload.example/secret-session".into(),
            expires_at: 100,
            bytes_confirmed: 5,
            src_size: 10,
            src_mtime_ns: 7,
        };
        assert!(!format!("{s:?}").contains("secret-session"));
        db.put_upload_session("t", "f", &s).unwrap();
        assert_eq!(db.upload_session("t", "f").unwrap(), Some(s));
        assert_eq!(db.prune_upload_sessions(50).unwrap(), 0);
        assert_eq!(db.prune_upload_sessions(101).unwrap(), 1);
        assert_eq!(db.upload_session_count().unwrap(), 0);

        db.put_account(&AccountRow {
            provider: "onedrive".into(),
            account: "me@example.com".into(),
            signed_in_at: now_rfc3339(),
            ..Default::default()
        })
        .unwrap();
        db.set_account_quota("onedrive", Some(5), Some(10)).unwrap();
        db.set_account_reauth("onedrive", true, Some("expired")).unwrap();
        let a = db.account("onedrive").unwrap().unwrap();
        assert!(a.needs_reauth && a.quota_total == Some(10));
        db.delete_account("onedrive").unwrap();
        assert!(db.accounts().unwrap().is_empty());
    }

    #[test]
    fn source_stats_and_running_runs() {
        let db = StateDb::open_in_memory().unwrap();
        db.record_source_stats("src_a", 10, 1000, 2).unwrap();
        db.record_source_stats("src_a", 12, 1200, 3).unwrap();
        let s = db.source_stats().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].files, s[0].bytes, s[0].excluded), (12, 1200, 3));
        let id = db.begin_run("cli", "run_all", false).unwrap();
        assert_eq!(db.running_runs().unwrap()[0].id, id);
        db.finish_run(id, "ok", 0).unwrap();
        assert!(db.running_runs().unwrap().is_empty());
    }

    fn job(src: &str, tgt: &str, status: &str) -> JobRow {
        JobRow {
            source_id: src.into(),
            target_id: tgt.into(),
            source_name: src.to_uppercase(),
            target_kind: "local".into(),
            status: status.into(),
            files_copied: 3,
            bytes_copied: 100,
            ..JobRow::default()
        }
    }

    #[test]
    fn runs_jobs_history_and_status() {
        let mut db = StateDb::open_in_memory().unwrap();
        let r1 = db.begin_run("cli", "run_all", false).unwrap();
        db.record_job(r1, &job("s1", "t1", "ok")).unwrap();
        db.set_deletes_confirmed(r1, Some(true)).unwrap();
        db.finish_run(r1, "ok", 0).unwrap();
        let r2 = db.begin_run("cli", "selected", true).unwrap();
        db.record_job(r2, &job("s1", "t1", "ok")).unwrap();
        db.finish_run(r2, "ok", 0).unwrap();
        let r3 = db.begin_run("gui", "selected", false).unwrap();
        db.record_job(r3, &job("s2", "t2", "partial")).unwrap();
        db.record_events(
            r3,
            &[EventRow {
                ts: now_rfc3339(),
                level: "error".into(),
                source_id: Some("s2".into()),
                target_id: Some("t2".into()),
                kind: "copy_failed".into(),
                rel_path: Some("a/b".into()),
                message: Some("denied".into()),
            }],
        )
        .unwrap();
        db.finish_run(r3, "partial", 1).unwrap();

        let h = db.history(10, None).unwrap();
        assert_eq!(h.iter().map(|r| r.id).collect::<Vec<_>>(), [r3, r2, r1]);
        assert_eq!(h[2].deletes_confirmed, Some(true));
        assert_eq!(h[0].jobs[0].status, "partial");
        assert_eq!(db.history(10, Some("s2")).unwrap().len(), 1);
        assert_eq!(db.events(r3).unwrap()[0].kind, "copy_failed");

        let last = db.last_jobs().unwrap();
        assert_eq!(last.len(), 2);
        assert_eq!(last[0].run_id, r1, "dry runs do not count as the last backup");
        assert!(db.run(r2).unwrap().unwrap().dry_run);
        assert!(db.run(999).unwrap().is_none());
    }

    #[test]
    fn index_replace_and_count() {
        let mut db = StateDb::open_in_memory().unwrap();
        let e = |r: &str| IndexEntry {
            rel: r.into(),
            size: 1,
            mtime_ns: 5,
        };
        db.index_replace("t", &[e("a"), e("b")]).unwrap();
        assert_eq!(db.index_count("t").unwrap(), 2);
        db.index_replace("t", &[e("c")]).unwrap();
        assert_eq!(db.index_entries("t").unwrap(), [e("c")]);
        assert_eq!(db.index_count("other").unwrap(), 0);
    }

    #[test]
    fn stale_runs_are_marked_interrupted() {
        let db = StateDb::open_in_memory().unwrap();
        let r = db.begin_run("cli", "run_all", false).unwrap();
        assert_eq!(db.mark_stale_runs(|_| true).unwrap(), 0);
        assert_eq!(db.mark_stale_runs(|_| false).unwrap(), 1);
        assert_eq!(db.run(r).unwrap().unwrap().status, "interrupted");
    }

    #[test]
    fn file_db_reopens() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/state.db");
        let r = StateDb::open(&p).unwrap().begin_run("cli", "run_all", false).unwrap();
        assert!(StateDb::open(&p).unwrap().run(r).unwrap().is_some());
    }
}
