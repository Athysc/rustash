//! Trash folder on every target (D1, plan §5.4).
//!
//! Deleted files are moved to `<job root>/.rustash/trash/<batch>/<rel path>`.
//! The batch name starts with the run's UTC timestamp
//! (`2026-12-03T04-41-00Z_r17`, no colons so it is valid on Windows), which
//! is all the pruning needs: batches older than `trash_retention_days` are
//! removed at the start of the next run against that target.

use crate::backend::{BResult, Backend, TRASH_DIR};
use crate::names;
use std::time::{Duration, SystemTime};

/// Batch folder name for a run started at `at`.
pub fn batch_name(at: SystemTime, run_id: i64) -> String {
    let ts = humantime::format_rfc3339_seconds(at).to_string().replace(':', "-");
    format!("{ts}_r{run_id}")
}

/// Parse the timestamp at the start of a batch name.
pub fn parse_batch_time(name: &str) -> Option<SystemTime> {
    let ts = name.get(..20)?;
    // 2026-12-03T04-41-00Z -> 2026-12-03T04:41:00Z
    let mut s = ts.to_owned();
    if s.as_bytes().get(13) != Some(&b'-') || s.as_bytes().get(16) != Some(&b'-') {
        return None;
    }
    s.replace_range(13..14, ":");
    s.replace_range(16..17, ":");
    humantime::parse_rfc3339(&s).ok()
}

/// Path of a trashed entry inside a batch.
pub fn trash_path(batch: &str, rel: &str) -> String {
    names::join(&format!("{TRASH_DIR}/{batch}"), rel)
}

/// Result of pruning.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pruned {
    pub removed: Vec<String>,
    pub errors: Vec<(String, String)>,
}

/// Remove batches older than `retention_days` (relative to `now`). Folders
/// whose name does not parse are left alone.
pub fn prune(backend: &dyn Backend, now: SystemTime, retention_days: u32) -> BResult<Pruned> {
    let cutoff = now
        .checked_sub(Duration::from_secs(u64::from(retention_days) * 86_400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut out = Pruned::default();
    for name in backend.list_dir_names(TRASH_DIR)? {
        let Some(t) = parse_batch_time(&name) else { continue };
        if t < cutoff {
            let rel = format!("{TRASH_DIR}/{name}");
            match backend.remove_all(&rel) {
                Ok(()) => out.removed.push(name),
                Err(e) => out.errors.push((rel, e.to_string())),
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_names_roundtrip() {
        let t = humantime::parse_rfc3339("2026-12-03T04:41:07Z").unwrap();
        let n = batch_name(t, 17);
        assert_eq!(n, "2026-12-03T04-41-07Z_r17");
        assert_eq!(parse_batch_time(&n), Some(t));
        assert_eq!(parse_batch_time("random"), None);
        assert_eq!(parse_batch_time("2026-12-03T04:41:07Z"), None);
        assert_eq!(trash_path(&n, "a/b"), ".rustash/trash/2026-12-03T04-41-07Z_r17/a/b");
    }
}
