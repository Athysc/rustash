//! The destination abstraction (plan §9.1).
//!
//! Every target kind implements [`Backend`]. The engine only uses these
//! primitives, so the planner, guards, trash handling and history are the
//! same for local folders and cloud drives.
//!
//! **Paths** are relative to the job root at the target, `/`-separated (see
//! [`crate::names`]). Paths starting with `.rustash/` address Rustash's own
//! area at the target (trash, probes) and are never returned by
//! [`Backend::list`].
//!
//! **Blocking by design.** The trait is synchronous; the executor runs it on
//! a bounded pool of worker threads. Cloud backends (Phase 2/3) wrap their
//! async HTTP / rclone-rc clients with a runtime handle internally. This keeps
//! the engine free of async plumbing while local I/O (most of the work) stays
//! plain `std::fs`. This deviates from the `async_trait` sketch in the plan,
//! deliberately.
//!
//! **Capabilities** describe what a destination can represent, so the planner
//! adapts per target. The iCloud constraints measured in the Phase 0 spike
//! (no hashes, 1 s mtime precision, case-insensitive names, slow metadata
//! operations) are expressed by [`Capabilities::icloud`].

use crate::cancel::Cancel;
use crate::model::TargetKind;
use crate::names::NameRules;
use serde::Serialize;
use std::path::Path;

/// Internal folder at every job root.
pub const INTERNAL_DIR: &str = ".rustash";
/// Marker file at every job root (plan §5.1).
pub const MARKER_FILE: &str = ".rustash-job";
/// Infix of temporary files written during atomic copies.
pub const PART_INFIX: &str = ".rustash-part-";
/// Trash folder below the internal folder.
pub const TRASH_DIR: &str = ".rustash/trash";

/// Content hash a destination can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HashKind {
    /// Computed locally (local targets).
    Blake3,
    /// Google Drive `md5Checksum`.
    Md5,
    /// OneDrive `quickXorHash`.
    QuickXor,
}

/// What a destination supports (plan §5.3, §5.7, §9.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    /// Names differing only in case refer to the same entry.
    pub case_insensitive: bool,
    /// The destination may return names in a different Unicode normal form.
    pub normalizes_unicode: bool,
    /// Granularity of stored modification times, in nanoseconds.
    pub mtime_precision_ns: u64,
    /// Content hash available for `checksum` comparison, if any.
    pub hash: Option<HashKind>,
    /// Moves (trash, case renames) happen without re-uploading.
    pub server_side_move: bool,
    /// Largest file the destination accepts.
    pub max_file_size: Option<u64>,
    /// Which names cannot be written.
    pub name_rules: NameRules,
    /// mkdir/move are slow (iCloud: ≈10 s each); progress shows metadata phases.
    pub slow_metadata: bool,
    /// Symbolic links can be recreated (`copy-link`).
    pub symlinks: bool,
    /// Unix permission bits are kept.
    pub unix_permissions: bool,
    /// Upper bound for parallel operations.
    pub max_concurrency: Option<u32>,
    /// An upload creates its missing parent folders itself (rclone on
    /// iCloud), so folders that receive files need no separate creation.
    pub put_creates_parents: bool,
    /// [`Backend::mkdir_all`] may run concurrently for different paths
    /// without ever creating a folder twice (Google Drive: per-path locks),
    /// so the executor creates folders level by level in parallel, as for
    /// [`Self::slow_metadata`] destinations.
    pub parallel_mkdir: bool,
}

impl Capabilities {
    /// iCloud Drive through the rclone sidecar, as measured by the Phase 0
    /// spike (spike/icloud/README.md): `Hashes []`, 1 s mtime precision with
    /// sub-seconds dropped, case-insensitive, mkdir/move ≈10 s.
    pub fn icloud() -> Self {
        Self {
            case_insensitive: true,
            normalizes_unicode: true,
            mtime_precision_ns: 1_000_000_000,
            hash: None,
            server_side_move: true,
            max_file_size: None,
            name_rules: NameRules::Windows,
            slow_metadata: true,
            symlinks: false,
            unix_permissions: false,
            max_concurrency: Some(4),
            put_creates_parents: true,
            parallel_mkdir: false,
        }
    }

    /// Effective mtime tolerance: `max(setting, precision)`, so a user
    /// tolerance of 0 cannot cause endless re-uploads on coarse destinations.
    pub fn mtime_tolerance_ns(&self, setting_s: u32) -> u64 {
        (u64::from(setting_s) * 1_000_000_000).max(self.mtime_precision_ns)
    }
}

/// Entry type at a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
}

/// One entry returned by [`Backend::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    /// Exactly as the destination spells it.
    pub rel: String,
    pub kind: EntryKind,
    pub size: u64,
    /// Nanoseconds since the Unix epoch (UTC).
    pub mtime_ns: i64,
}

/// Result of listing a job root.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub entries: Vec<RemoteEntry>,
    /// Leftover `*.rustash-part-*` temp files from interrupted runs.
    pub partials: Vec<String>,
    /// Entries that could not be read (path, message).
    pub errors: Vec<(String, String)>,
}

/// Metadata to apply to a written file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub mtime_ns: i64,
    /// Unix mode bits (permissions only), when known.
    pub mode: Option<u32>,
    pub readonly: bool,
}

/// Health of a destination before a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "message", rename_all = "snake_case")]
pub enum Health {
    Ready,
    /// Not reachable now (drive not mounted, offline). Exit 6 if nothing else ran.
    Unavailable(String),
    /// Sign-in needed. Exit 3.
    SignInNeeded(String),
}

/// Backend errors.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("{op} {path}: {source}")]
    Io {
        op: &'static str,
        path: String,
        source: std::io::Error,
    },
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("sign-in needed: {0}")]
    SignInNeeded(String),
    #[error("{0}")]
    Other(String),
}

impl BackendError {
    pub fn io(op: &'static str, path: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            op,
            path: path.into(),
            source,
        }
    }

    /// `true` if the entry does not exist.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
    }
}

pub type BResult<T> = Result<T, BackendError>;

/// A destination: a job root at a local folder or a cloud drive.
pub trait Backend: Send + Sync {
    /// Destination kind.
    fn kind(&self) -> TargetKind;

    /// Where the job root is, for display.
    fn location(&self) -> String;

    /// What the destination supports. May probe the destination (e.g. case
    /// sensitivity of a local file system), so call after [`Self::probe`].
    fn capabilities(&self) -> Capabilities;

    /// The run's cancellation flag, given once right after the backend is
    /// opened. Backends whose single calls can take long (iCloud: ≈10 s per
    /// request) use it to abort an in-flight read or folder creation instead
    /// of waiting for it. Calls that move or delete data are never aborted
    /// half-way. Default: ignored (calls are short or check `cancel` already).
    fn set_cancel(&self, cancel: &Cancel) {
        let _ = cancel;
    }

    /// Reachable? Signed in? Does not modify anything.
    fn probe(&self) -> Health;

    /// `true` if the job root folder exists.
    fn root_exists(&self) -> BResult<bool>;

    /// Create the job root (first run). Parents of the root must already exist
    /// for local targets, which is how an unmounted drive is detected.
    fn create_root(&self) -> BResult<()>;

    /// Read the `.rustash-job` marker, if present.
    fn read_marker(&self) -> BResult<Option<String>>;

    /// Write the `.rustash-job` marker.
    fn write_marker(&self, contents: &str) -> BResult<()>;

    /// Recursively list the job root, excluding Rustash's own entries.
    fn list(&self, cancel: &Cancel) -> BResult<Listing>;

    /// Names directly inside a folder (used for `.rustash/trash`). Missing folder ⇒ empty.
    fn list_dir_names(&self, rel: &str) -> BResult<Vec<String>>;

    /// Create a folder and missing parents.
    fn mkdir_all(&self, rel: &str) -> BResult<()>;

    /// Write a file atomically from a local source file and apply `meta`.
    /// `progress` receives the bytes written so far. On error or cancellation
    /// nothing is left at `rel` that was not there before.
    fn put(&self, rel: &str, src: &Path, meta: &Meta, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()>;

    /// Recreate a symbolic link (`copy-link`).
    fn put_symlink(&self, rel: &str, link_target: &Path) -> BResult<()> {
        let _ = (rel, link_target);
        Err(BackendError::Unsupported(
            "this destination cannot store symbolic links".into(),
        ))
    }

    /// Apply metadata to an existing file (checksum mode: content equal, mtime differs).
    fn set_meta(&self, rel: &str, meta: &Meta) -> BResult<()>;

    /// Move/rename within the job root (trash moves, case-only renames).
    /// Parent of `to` must exist. Fails if `to` exists.
    fn rename(&self, from: &str, to: &str) -> BResult<()>;

    /// Delete a file or a folder tree (permanent mode, trash pruning, temp files).
    fn remove_all(&self, rel: &str) -> BResult<()>;

    /// Content hash of a file at the target, if [`Capabilities::hash`] is set.
    fn hash(&self, rel: &str, cancel: &Cancel) -> BResult<Option<String>>;

    /// Stat one entry (re-checks before trash moves); `None` if missing.
    fn stat(&self, rel: &str) -> BResult<Option<RemoteEntry>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icloud_tolerance_never_below_one_second() {
        let c = Capabilities::icloud();
        assert_eq!(c.mtime_tolerance_ns(0), 1_000_000_000);
        assert_eq!(c.mtime_tolerance_ns(2), 2_000_000_000);
        assert!(c.case_insensitive && c.hash.is_none() && c.slow_metadata);
    }
}
