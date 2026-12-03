//! Executor (plan §5.2 step 5, §5.5): applies one job's plan.
//!
//! Order: case renames (two-step, via a temp name) → displacements (type
//! changes, to trash) → folders → file transfers in parallel (bounded by
//! `concurrency`) → trash moves last, only if nothing fatal happened, each
//! re-checked against the source first.

use crate::backend::{Backend, BackendError, Meta};
use crate::cancel::Cancel;
use crate::config::DeletionMode;
use crate::names;
use crate::plan::{Op, Plan};
use crate::report::{Event, Issue, RunUi};
use crate::scan::system_time_ns;
use crate::trash;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Inputs for one job.
pub struct ExecCtx<'a> {
    pub job: usize,
    pub source_name: &'a str,
    pub backend: &'a dyn Backend,
    pub source_root: &'a Path,
    /// Deletes (trash moves and displacements) may run.
    pub allow_deletes: bool,
    pub deletion_mode: DeletionMode,
    pub trash_batch: &'a str,
    pub concurrency: usize,
    pub cancel: &'a Cancel,
    pub ui: &'a dyn RunUi,
}

/// Outcome counts.
#[derive(Debug, Default, Clone)]
pub struct ExecResult {
    pub copied: u64,
    pub updated: u64,
    pub set_meta: u64,
    pub bytes: u64,
    pub trashed_files: u64,
    pub failed: u64,
    pub skipped: u64,
    pub issues: Vec<Issue>,
    /// Paths whose target copy is not known to match the source (not indexed).
    pub not_synced: HashSet<String>,
    /// A problem that stopped the job (target unavailable, disk full, ...).
    pub fatal: Option<String>,
    /// The fatal problem was an expired / revoked sign-in (exit 3).
    pub fatal_sign_in: bool,
    pub cancelled: bool,
}

impl ExecResult {
    /// Record a fatal error (the first one wins).
    fn set_fatal(&mut self, e: &BackendError) {
        if self.fatal.is_none() {
            self.fatal = Some(e.to_string());
            self.fatal_sign_in = matches!(e, BackendError::SignInNeeded(_));
        }
    }

    fn issue(
        &mut self,
        ui: &dyn RunUi,
        ctx: &ExecCtx<'_>,
        level: &'static str,
        kind: &str,
        path: Option<&str>,
        message: String,
    ) {
        let issue = Issue {
            kind: kind.to_owned(),
            path: path.map(str::to_owned),
            message,
            level,
        };
        ui.event(&Event::Warning {
            job: Some(ctx.job),
            source: ctx.source_name.to_owned(),
            issue: issue.clone(),
        });
        self.issues.push(issue);
    }
}

fn is_fatal(e: &BackendError) -> bool {
    match e {
        BackendError::Unavailable(_) | BackendError::SignInNeeded(_) => true,
        BackendError::Io { source, .. } => matches!(
            source.kind(),
            std::io::ErrorKind::StorageFull
                | std::io::ErrorKind::ReadOnlyFilesystem
                | std::io::ErrorKind::QuotaExceeded
        ),
        _ => false,
    }
}

/// Fresh metadata of a source file (taken right before copying).
fn source_meta(path: &Path) -> std::io::Result<(u64, Meta)> {
    let m = std::fs::metadata(path)?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(m.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let mode = None;
    Ok((
        m.len(),
        Meta {
            mtime_ns: m.modified().map(system_time_ns).unwrap_or(0),
            mode,
            readonly: m.permissions().readonly(),
        },
    ))
}

/// Execute a plan. Never panics on I/O errors; everything is reported.
pub fn execute(plan: &Plan, ctx: &ExecCtx<'_>) -> ExecResult {
    let mut r = ExecResult::default();
    let ui = ctx.ui;
    let b = ctx.backend;
    // Target paths whose replacement was blocked (deletes not allowed).
    let mut blocked: Vec<String> = Vec::new();
    let is_blocked = |blocked: &[String], p: &str| blocked.iter().any(|x| names::is_within(p, x));

    // Remove (or trash) one entry.
    let delete = |path: &str| -> Result<(), BackendError> {
        match ctx.deletion_mode {
            DeletionMode::Permanent => b.remove_all(path),
            DeletionMode::Trash => {
                let to = trash::trash_path(ctx.trash_batch, path);
                b.mkdir_all(names::parent(&to))?;
                b.rename(path, &to)
            }
        }
    };
    let delete_action = match ctx.deletion_mode {
        DeletionMode::Permanent => "delete",
        DeletionMode::Trash => "trash",
    };

    // 1–3: sequential metadata operations.
    for op in &plan.ops {
        if ctx.cancel.is_cancelled() {
            r.cancelled = true;
            return r;
        }
        if r.fatal.is_some() {
            break;
        }
        match op {
            Op::CaseRename { from, to } => {
                // Not a `PART_INFIX` name: if the second step fails, the entry must
                // not be mistaken for a leftover temp file and deleted next run.
                let tmp = names::join(
                    names::parent(to),
                    &format!(".{}.rustash-case-tmp", names::file_name(to)),
                );
                let res = b.rename(from, &tmp).and_then(|()| b.rename(&tmp, to));
                match res {
                    Ok(()) => ui.event(&Event::FileDone {
                        job: ctx.job,
                        action: "rename",
                        path: to.clone(),
                        bytes: 0,
                    }),
                    Err(e) => {
                        r.failed += 1;
                        r.not_synced.insert(to.clone());
                        if is_fatal(&e) {
                            r.set_fatal(&e);
                        }
                        r.issue(ui, ctx, "error", "rename_failed", Some(to), e.to_string());
                    }
                }
            }
            Op::Displace { path, files, .. } => {
                if !ctx.allow_deletes {
                    blocked.push(path.clone());
                    r.skipped += 1;
                    r.issue(
                        ui,
                        ctx,
                        "warn",
                        "replace_blocked",
                        Some(path),
                        "not replaced: the change of type needs a deletion that was not confirmed".into(),
                    );
                    continue;
                }
                match delete(path) {
                    Ok(()) => {
                        r.trashed_files += files;
                        ui.event(&Event::FileDone {
                            job: ctx.job,
                            action: delete_action,
                            path: path.clone(),
                            bytes: 0,
                        });
                    }
                    Err(e) => {
                        blocked.push(path.clone());
                        r.failed += 1;
                        if is_fatal(&e) {
                            r.set_fatal(&e);
                        }
                        r.issue(ui, ctx, "error", "trash_failed", Some(path), e.to_string());
                    }
                }
            }
            Op::MkDir { path } => {
                if is_blocked(&blocked, path) {
                    r.skipped += 1;
                    r.not_synced.insert(path.clone());
                    continue;
                }
                if let Err(e) = b.mkdir_all(path) {
                    r.failed += 1;
                    blocked.push(path.clone());
                    r.not_synced.insert(path.clone());
                    if is_fatal(&e) {
                        r.set_fatal(&e);
                    }
                    r.issue(ui, ctx, "error", "mkdir_failed", Some(path), e.to_string());
                }
            }
            _ => {}
        }
    }

    // 4: parallel transfers.
    let transfers: Vec<&Op> = plan
        .ops
        .iter()
        .filter(|o| {
            matches!(
                o,
                Op::Copy { .. } | Op::Update { .. } | Op::SetMeta { .. } | Op::Symlink { .. }
            )
        })
        .collect();
    let total_files = transfers.len() as u64;
    let total_bytes: u64 = transfers
        .iter()
        .map(|o| match o {
            Op::Copy { size, .. } | Op::Update { size, .. } => *size,
            _ => 0,
        })
        .sum();
    ui.event(&Event::JobStarted {
        job: ctx.job,
        files: total_files,
        bytes: total_bytes,
    });
    if r.fatal.is_none() && !r.cancelled {
        let next = AtomicUsize::new(0);
        let files_done = AtomicU64::new(0);
        let bytes_done = AtomicU64::new(0);
        let shared = Mutex::new(std::mem::take(&mut r));
        let workers = ctx.concurrency.clamp(1, 64).min(transfers.len().max(1));
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(op) = transfers.get(i) else { break };
                        if ctx.cancel.is_cancelled() {
                            break;
                        }
                        {
                            let g = shared.lock().unwrap_or_else(|p| p.into_inner());
                            if g.fatal.is_some() {
                                break;
                            }
                        }
                        transfer_one(op, ctx, &blocked, &shared, &files_done, &bytes_done);
                    }
                });
            }
        });
        r = shared.into_inner().unwrap_or_else(|p| p.into_inner());
        if ctx.cancel.is_cancelled() {
            r.cancelled = true;
        }
    }

    // 5: trash moves, last.
    let trash_ops: Vec<&Op> = plan.ops.iter().filter(|o| matches!(o, Op::Trash { .. })).collect();
    if trash_ops.is_empty() || r.cancelled || ctx.cancel.is_cancelled() {
        r.cancelled |= ctx.cancel.is_cancelled();
        return r;
    }
    if let Some(f) = &r.fatal {
        let msg = format!("deletions skipped because of an earlier error: {f}");
        r.issue(ui, ctx, "warn", "deletes_skipped", None, msg);
        return r;
    }
    if !ctx.allow_deletes {
        r.skipped += trash_ops.len() as u64;
        return r;
    }
    for op in trash_ops {
        if ctx.cancel.is_cancelled() {
            r.cancelled = true;
            break;
        }
        let Op::Trash { path, files, .. } = op else { continue };
        // Re-check: the source may have gained this path during a long run.
        if std::fs::symlink_metadata(names::to_native(ctx.source_root, path)).is_ok() {
            r.skipped += 1;
            r.issue(
                ui,
                ctx,
                "warn",
                "appeared_in_source",
                Some(path),
                "not trashed: it appeared in the source during the run".into(),
            );
            continue;
        }
        match delete(path) {
            Ok(()) => {
                r.trashed_files += files;
                ui.event(&Event::FileDone {
                    job: ctx.job,
                    action: delete_action,
                    path: path.clone(),
                    bytes: 0,
                });
            }
            Err(e) => {
                r.failed += 1;
                let fatal = is_fatal(&e);
                r.issue(ui, ctx, "error", "trash_failed", Some(path), e.to_string());
                if fatal {
                    r.set_fatal(&e);
                    break;
                }
            }
        }
    }
    r
}

fn transfer_one(
    op: &Op,
    ctx: &ExecCtx<'_>,
    blocked: &[String],
    shared: &Mutex<ExecResult>,
    files_done: &AtomicU64,
    bytes_done: &AtomicU64,
) {
    let ui = ctx.ui;
    let b = ctx.backend;
    let path = op.path().to_owned();
    let lock = || shared.lock().unwrap_or_else(|p| p.into_inner());
    if blocked.iter().any(|x| names::is_within(&path, x)) {
        let mut g = lock();
        g.skipped += 1;
        g.not_synced.insert(path);
        return;
    }
    let src = names::to_native(ctx.source_root, &path);
    let finish = |action: &'static str, bytes: u64| {
        let f = files_done.fetch_add(1, Ordering::SeqCst) + 1;
        ui.event(&Event::FileDone {
            job: ctx.job,
            action,
            path: path.clone(),
            bytes,
        });
        ui.event(&Event::Progress {
            job: ctx.job,
            files_done: f,
            bytes_done: bytes_done.load(Ordering::SeqCst),
        });
    };
    let fail = |kind: &str, e: &BackendError| {
        let mut g = lock();
        if matches!(e, BackendError::Cancelled) {
            g.cancelled = true;
            g.not_synced.insert(path.clone());
            return;
        }
        g.failed += 1;
        g.not_synced.insert(path.clone());
        if is_fatal(e) {
            g.set_fatal(e);
        }
        let msg = e.to_string();
        g.issue(ui, ctx, "error", kind, Some(&path), msg);
    };

    match op {
        Op::Symlink { .. } => {
            let res = std::fs::read_link(&src)
                .map_err(|e| BackendError::io("read link", src.display().to_string(), e))
                .and_then(|t| b.put_symlink(&path, &t));
            match res {
                Ok(()) => {
                    lock().copied += 1;
                    finish("symlink", 0);
                }
                Err(e) => fail("copy_failed", &e),
            }
        }
        Op::SetMeta { .. } => match source_meta(&src) {
            Ok((_, meta)) => match b.set_meta(&path, &meta) {
                Ok(()) => {
                    lock().set_meta += 1;
                    finish("set_meta", 0);
                }
                Err(e) => fail("set_meta_failed", &e),
            },
            Err(e) => fail("copy_failed", &BackendError::io("stat", src.display().to_string(), e)),
        },
        Op::Copy { .. } | Op::Update { .. } => {
            let is_new = matches!(op, Op::Copy { .. });
            let mut attempt = 0;
            loop {
                attempt += 1;
                let (size, meta) = match source_meta(&src) {
                    Ok(m) => m,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        let mut g = lock();
                        g.skipped += 1;
                        g.not_synced.insert(path.clone());
                        g.issue(
                            ui,
                            ctx,
                            "warn",
                            "vanished",
                            Some(&path),
                            "removed from the source during the run".into(),
                        );
                        return;
                    }
                    Err(e) => {
                        fail("copy_failed", &BackendError::io("stat", src.display().to_string(), e));
                        return;
                    }
                };
                let mut last = 0u64;
                let mut progress = |n: u64| {
                    let total = bytes_done.fetch_add(n - last, Ordering::SeqCst) + (n - last);
                    last = n;
                    ui.event(&Event::Progress {
                        job: ctx.job,
                        files_done: files_done.load(Ordering::SeqCst),
                        bytes_done: total,
                    });
                };
                let res = b.put(&path, &src, &meta, &mut progress, ctx.cancel);
                if let Err(e) = res {
                    // Do not count bytes of a failed transfer twice on retry.
                    bytes_done.fetch_sub(last, Ordering::SeqCst);
                    fail("copy_failed", &e);
                    return;
                }
                // Changed while copying? Compare with a fresh stat.
                let changed = source_meta(&src).map(|(s, m)| s != size || m.mtime_ns != meta.mtime_ns);
                if matches!(changed, Ok(true)) {
                    if attempt < 2 {
                        bytes_done.fetch_sub(last, Ordering::SeqCst);
                        continue;
                    }
                    let mut g = lock();
                    g.not_synced.insert(path.clone());
                    g.issue(
                        ui,
                        ctx,
                        "warn",
                        "changed_during_backup",
                        Some(&path),
                        "changed during backup; the copy may be inconsistent and is retried next run".into(),
                    );
                }
                {
                    let mut g = lock();
                    if is_new {
                        g.copied += 1;
                    } else {
                        g.updated += 1;
                    }
                    g.bytes += size;
                }
                finish(if is_new { "copy" } else { "update" }, size);
                return;
            }
        }
        _ => {}
    }
}

/// BLAKE3 of a local file (hex), for `checksum` comparisons.
pub fn hash_file(path: &Path, cancel: &Cancel) -> Result<String, BackendError> {
    hash_file_kind(path, crate::backend::HashKind::Blake3, cancel)
}

/// Hash of a local file in the form a destination reports it
/// ([`crate::hash::Hasher::finish`]): BLAKE3 hex, MD5 hex, QuickXorHash base64.
pub fn hash_file_kind(path: &Path, kind: crate::backend::HashKind, cancel: &Cancel) -> Result<String, BackendError> {
    use std::io::Read;
    let open = |e| BackendError::io("read", path.display().to_string(), e);
    let mut f = std::fs::File::open(path).map_err(open)?;
    let mut h = crate::hash::Hasher::new(kind);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let n = f.read(&mut buf).map_err(open)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finish())
}
