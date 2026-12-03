//! Advisory locks (plan §5.8): one lock file per source, so the GUI and the
//! CLI (or two terminals) never run the same source at the same time, and one
//! per run, so a crashed run can be told apart from a live one. The OS
//! releases the locks when the process dies.
//!
//! Uses `std::fs::File::try_lock` (flock on Unix, LockFileEx on Windows).
//! Holder details live in a separate `.info` file because Windows locks also
//! block reads of the locked file.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Directory holding lock files.
#[derive(Debug, Clone)]
pub struct LockDir {
    dir: PathBuf,
}

/// A held lock; released on drop.
#[derive(Debug)]
pub struct LockGuard {
    file: Option<File>,
    info: PathBuf,
    /// Run locks are unique per run, so their file can go too.
    remove: Option<PathBuf>,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.info);
        drop(self.file.take());
        if let Some(p) = &self.remove {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Result of trying to lock.
#[derive(Debug)]
pub enum TryLock {
    Acquired(LockGuard),
    /// Held by another process; holder details if known.
    Held(Option<String>),
}

fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl LockDir {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    fn try_lock_file(&self, name: &str, holder: &str) -> std::io::Result<TryLock> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{name}.lock"));
        let info = self.dir.join(format!("{name}.info"));
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => {
                if let Ok(mut f) = File::create(&info) {
                    let _ = write!(f, "{holder}");
                }
                Ok(TryLock::Acquired(LockGuard {
                    file: Some(file),
                    info,
                    remove: None,
                }))
            }
            Err(TryLockError::WouldBlock) => Ok(TryLock::Held(std::fs::read_to_string(&info).ok())),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    /// Lock a source for a run. `holder` is shown to whoever finds it locked.
    pub fn lock_source(&self, source_id: &str, holder: &str) -> std::io::Result<TryLock> {
        self.try_lock_file(&format!("source-{}", sanitize(source_id)), holder)
    }

    /// `Some(holder)` if a source is locked by someone else right now.
    pub fn source_holder(&self, source_id: &str) -> std::io::Result<Option<String>> {
        match self.lock_source(source_id, "")? {
            TryLock::Acquired(_) => Ok(None),
            TryLock::Held(h) => Ok(Some(h.unwrap_or_else(|| "another Rustash process".into()))),
        }
    }

    /// Lock held for the whole duration of a run.
    pub fn lock_run(&self, run_id: i64) -> std::io::Result<TryLock> {
        let name = format!("run-{run_id}");
        let mut r = self.try_lock_file(&name, &format!("pid {}", std::process::id()))?;
        if let TryLock::Acquired(g) = &mut r {
            g.remove = Some(self.dir.join(format!("{name}.lock")));
        }
        Ok(r)
    }

    /// `true` if the process of `run_id` still holds its run lock.
    pub fn run_is_alive(&self, run_id: i64) -> bool {
        let path = self.dir.join(format!("run-{run_id}.lock"));
        let Ok(file) = OpenOptions::new().write(true).open(&path) else {
            return false;
        };
        let alive = matches!(file.try_lock(), Err(TryLockError::WouldBlock));
        if !alive {
            drop(file);
            let _ = std::fs::remove_file(&path);
        }
        alive
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_is_refused_until_released() {
        let d = tempfile::tempdir().unwrap();
        let l = LockDir::new(d.path());
        let g = match l.lock_source("src_1", "pid 1 (cli)").unwrap() {
            TryLock::Acquired(g) => g,
            TryLock::Held(_) => panic!("fresh lock should be free"),
        };
        match l.lock_source("src_1", "x").unwrap() {
            TryLock::Held(h) => assert_eq!(h.as_deref(), Some("pid 1 (cli)")),
            TryLock::Acquired(_) => panic!("lock must be exclusive"),
        }
        assert!(l.source_holder("src_1").unwrap().is_some());
        assert!(l.source_holder("src_2").unwrap().is_none());
        drop(g);
        assert!(matches!(l.lock_source("src_1", "y").unwrap(), TryLock::Acquired(_)));
    }

    #[test]
    fn run_liveness() {
        let d = tempfile::tempdir().unwrap();
        let l = LockDir::new(d.path());
        assert!(!l.run_is_alive(7));
        let g = l.lock_run(7).unwrap();
        assert!(l.run_is_alive(7));
        drop(g);
        assert!(!l.run_is_alive(7));
        assert!(!d.path().join("run-7.lock").exists(), "run lock files are removed");
    }
}
