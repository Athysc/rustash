//! Source scanner (plan §5.2 step 1, §5.5, §5.6).
//!
//! Walks a source folder top-down in a deterministic (sorted) order, applies
//! the compiled exclusion matcher and prunes excluded folders so they are
//! never read. Everything not backed up is accounted for: excluded entries
//! (with the rule), skipped entries (symlinks, special files, online-only
//! placeholders, non-UTF-8 names) and unreadable folders.
//!
//! Unreadable folders and skipped files are reported as **protected** paths:
//! the planner never trashes what lies under them at the target, because
//! "could not read" must not turn into "deleted from the backup".

use crate::cancel::Cancel;
use crate::config::{Source, SymlinkPolicy};
use crate::exclude::{ExcludeMatcher, GitignoreStack, Reason, is_hidden};
use crate::names;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Entry kind in a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    File,
    Dir,
    /// Recreated as a link (`symlinks = "copy-link"`).
    Symlink,
}

/// An included entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    pub rel: String,
    pub kind: SourceKind,
    pub size: u64,
    pub mtime_ns: i64,
    /// Unix permission bits.
    pub mode: Option<u32>,
    pub readonly: bool,
    /// Link target for `copy-link` symlinks.
    pub link_target: Option<PathBuf>,
}

/// An excluded entry and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedEntry {
    pub rel: String,
    pub is_dir: bool,
    pub size: u64,
    pub reason: Reason,
}

/// Why an entry was skipped (not an exclusion rule).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipKind {
    /// `symlinks = "skip"` (the default).
    Symlink,
    /// Socket, FIFO, device file.
    SpecialFile,
    /// Windows cloud placeholder (OneDrive / iCloud for Windows "online-only").
    OnlineOnly,
    /// Name is not valid UTF-8.
    NonUtf8Name,
    /// Symlink loop or dangling link with `symlinks = "follow"`.
    BrokenLink,
    /// Could not read (permission denied, I/O error).
    Unreadable,
}

/// A skipped entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub rel: String,
    pub kind: SkipKind,
    pub message: String,
}

/// State of the source root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RootState {
    Ok,
    Missing,
    NotADirectory,
    Unreadable,
}

/// Scanner options.
#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    pub symlinks: SymlinkPolicy,
    /// Record excluded entries (preview); runs only count them.
    pub collect_excluded: bool,
}

/// Result of scanning one source.
#[derive(Debug, Clone)]
pub struct ScanResult {
    /// The scanned folder; for a multi-item source the first item, or the
    /// item `root_state` is about when that is not `Ok`.
    pub root: PathBuf,
    pub root_state: RootState,
    /// Included entries, sorted by `rel` (parents before children).
    pub entries: Vec<SourceEntry>,
    pub excluded: Vec<ExcludedEntry>,
    pub excluded_count: u64,
    pub skipped: Vec<Skipped>,
    /// Paths whose target counterparts must not be trashed.
    pub protected: Vec<String>,
    pub files: u64,
    pub bytes: u64,
    /// Multi-item sources: the items (by name) that contributed no files,
    /// so the engine can guard each one like a whole empty source.
    pub empty_roots: Vec<String>,
}

impl ScanResult {
    /// Number of included files (not folders).
    pub fn included_files(&self) -> u64 {
        self.files
    }
}

/// Convert a `SystemTime` to nanoseconds since the Unix epoch (negative before 1970).
pub fn system_time_ns(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
    }
}

/// Inverse of [`system_time_ns`].
pub fn ns_to_system_time(ns: i64) -> SystemTime {
    if ns >= 0 {
        UNIX_EPOCH + Duration::from_nanos(ns as u64)
    } else {
        UNIX_EPOCH - Duration::from_nanos(ns.unsigned_abs())
    }
}

fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    meta.modified().map(system_time_ns).unwrap_or(0)
}

#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_of(_meta: &std::fs::Metadata) -> Option<u32> {
    None
}

/// Windows "online-only" cloud placeholders: reading them forces a download.
#[cfg(windows)]
fn is_online_only(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x40000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    meta.file_attributes()
        & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

#[cfg(not(windows))]
fn is_online_only(_meta: &std::fs::Metadata) -> bool {
    false
}

struct Walker<'a> {
    matcher: &'a ExcludeMatcher,
    opts: ScanOptions,
    cancel: &'a Cancel,
    progress: &'a mut dyn FnMut(u64, u64),
    gitignore: GitignoreStack,
    /// Canonical paths of followed directories on the current branch (cycle detection).
    followed: HashSet<PathBuf>,
    /// Relative path of the folder being scanned as a source root (`""`, or
    /// an item's name in a multi-item source).
    top: String,
    out: ScanResult,
}

fn empty_result(root: &Path) -> ScanResult {
    ScanResult {
        root: root.to_path_buf(),
        root_state: RootState::Ok,
        entries: Vec::new(),
        excluded: Vec::new(),
        excluded_count: 0,
        skipped: Vec::new(),
        protected: Vec::new(),
        files: 0,
        bytes: 0,
        empty_roots: Vec::new(),
    }
}

/// Scan a configured source: a folder walk, or for a file source
/// (`kind = "file"`) just that file, relative to its folder
/// ([`Source::scan_root`]). A missing file is [`RootState::Missing`] and a
/// folder where a file was expected is [`RootState::NotADirectory`], so the
/// engine's missing-source guard stops the run instead of mirroring nothing.
pub fn scan_source(
    src: &Source,
    matcher: &ExcludeMatcher,
    opts: ScanOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<ScanResult, Cancelled> {
    if src.is_multi() {
        return scan_multi(src, matcher, opts, cancel, progress);
    }
    if !src.is_file() {
        return scan(src.scan_root(), matcher, opts, cancel, progress);
    }
    let mut out = empty_result(src.scan_root());
    match std::fs::metadata(&src.path) {
        Ok(m) if m.is_dir() => {
            out.root_state = RootState::NotADirectory;
            return Ok(out);
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.root_state = RootState::Missing;
            return Ok(out);
        }
        Err(_) => {
            out.root_state = RootState::Unreadable;
            return Ok(out);
        }
    }
    let Some(name) = src.path.file_name() else {
        out.root_state = RootState::NotADirectory;
        return Ok(out);
    };
    let mut w = Walker {
        matcher,
        opts,
        cancel,
        progress,
        gitignore: GitignoreStack::default(),
        followed: HashSet::new(),
        top: String::new(),
        out,
    };
    match name.to_str() {
        Some(name) => w.visit(&src.path, name.to_owned(), name)?,
        None => w.skip(
            name.to_string_lossy().into_owned(),
            SkipKind::NonUtf8Name,
            "file name is not valid UTF-8".into(),
            false,
        ),
    }
    Ok(w.out)
}

/// Scan a multi-item source: each item under its own name (a folder as a
/// folder entry with its contents below it, a file as a file entry). An
/// item folder is not excluded for being hidden or git-ignored (it was chosen
/// explicitly), only by path rules and the tree's unchecks; a file item is
/// checked like any file. The first item that is
/// missing or unreadable sets `root_state` and `root`.
fn scan_multi(
    src: &Source,
    matcher: &ExcludeMatcher,
    opts: ScanOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<ScanResult, Cancelled> {
    let roots = src.roots();
    let out = empty_result(roots.first().map(|(_, p)| *p).unwrap_or(Path::new("")));
    let mut w = Walker {
        matcher,
        opts,
        cancel,
        progress,
        gitignore: GitignoreStack::default(),
        followed: HashSet::new(),
        top: String::new(),
        out,
    };
    for (name, path) in roots {
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        let state = match std::fs::metadata(path) {
            Ok(m) if m.is_dir() && std::fs::read_dir(path).is_err() => Err(RootState::Unreadable),
            Ok(m) => Ok(m),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(RootState::Missing),
            Err(_) => Err(RootState::Unreadable),
        };
        let meta = match state {
            Ok(m) => m,
            Err(st) => {
                if w.out.root_state == RootState::Ok {
                    w.out.root_state = st;
                    w.out.root = path.to_path_buf();
                }
                continue;
            }
        };
        let before = w.out.files;
        if meta.is_dir() {
            // Path rules (and the tree's unchecks) apply to the item itself;
            // skip-hidden and .gitignore do not (it was chosen explicitly).
            if let Some(r) = matcher.check_path(&name, true) {
                w.exclude(name, true, 0, r);
                continue;
            }
            let canonical = std::fs::canonicalize(path).ok();
            if let Some(c) = &canonical {
                w.followed.insert(c.clone());
            }
            w.out.entries.push(SourceEntry {
                rel: name.clone(),
                kind: SourceKind::Dir,
                size: 0,
                mtime_ns: mtime_ns(&meta),
                mode: mode_of(&meta),
                readonly: meta.permissions().readonly(),
                link_target: None,
            });
            w.top = name.clone();
            w.walk_dir(path, &name)?;
            if let Some(c) = &canonical {
                w.followed.remove(c);
            }
        } else {
            w.top = String::new();
            w.visit(path, name.clone(), &name)?;
        }
        if w.out.files == before {
            w.out.empty_roots.push(name);
        }
    }
    w.out.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(w.out)
}

/// Scan a source folder. Returns `Err(())` only when cancelled.
pub fn scan(
    root: &Path,
    matcher: &ExcludeMatcher,
    opts: ScanOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<ScanResult, Cancelled> {
    let mut out = empty_result(root);
    match std::fs::metadata(root) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            out.root_state = RootState::NotADirectory;
            return Ok(out);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.root_state = RootState::Missing;
            return Ok(out);
        }
        Err(_) => {
            out.root_state = RootState::Unreadable;
            return Ok(out);
        }
    }
    if std::fs::read_dir(root).is_err() {
        out.root_state = RootState::Unreadable;
        return Ok(out);
    }
    let mut w = Walker {
        matcher,
        opts,
        cancel,
        progress,
        gitignore: GitignoreStack::default(),
        followed: HashSet::new(),
        top: String::new(),
        out,
    };
    if let Ok(c) = std::fs::canonicalize(root) {
        w.followed.insert(c);
    }
    w.walk_dir(root, "")?;
    w.out.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(w.out)
}

/// The scan was cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cancelled")]
pub struct Cancelled;

impl Walker<'_> {
    fn exclude(&mut self, rel: String, is_dir: bool, size: u64, reason: Reason) {
        self.out.excluded_count += 1;
        if self.opts.collect_excluded {
            self.out.excluded.push(ExcludedEntry {
                rel,
                is_dir,
                size,
                reason,
            });
        }
    }

    fn skip(&mut self, rel: String, kind: SkipKind, message: String, protect: bool) {
        if protect {
            self.out.protected.push(rel.clone());
        }
        self.out.skipped.push(Skipped { rel, kind, message });
    }

    fn walk_dir(&mut self, abs: &Path, rel_dir: &str) -> Result<(), Cancelled> {
        if self.cancel.is_cancelled() {
            return Err(Cancelled);
        }
        let respect_gitignore = self.matcher.options().respect_gitignore;
        let pushed = respect_gitignore && self.gitignore.push_dir(abs, rel_dir);
        let rd = match std::fs::read_dir(abs) {
            Ok(rd) => rd,
            Err(e) => {
                if !rel_dir.is_empty() {
                    self.skip(rel_dir.to_owned(), SkipKind::Unreadable, e.to_string(), true);
                }
                return Ok(());
            }
        };
        let mut children: Vec<(std::ffi::OsString, PathBuf)> = Vec::new();
        for item in rd {
            match item {
                Ok(de) => children.push((de.file_name(), de.path())),
                Err(e) => {
                    // The listing broke off: protect the whole folder.
                    let rel = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        rel_dir.to_owned()
                    };
                    self.skip(rel, SkipKind::Unreadable, e.to_string(), true);
                }
            }
        }
        children.sort();
        for (name, path) in children {
            if self.cancel.is_cancelled() {
                return Err(Cancelled);
            }
            let Some(name) = name.to_str().map(str::to_owned) else {
                let shown = name.to_string_lossy().into_owned();
                self.skip(
                    names::join(rel_dir, &shown),
                    SkipKind::NonUtf8Name,
                    "file name is not valid UTF-8".into(),
                    false,
                );
                continue;
            };
            // A source that is itself a Rustash target: never copy its
            // internal folder or marker (they would mix with the new target's).
            if rel_dir == self.top && (name == crate::backend::INTERNAL_DIR || name == crate::backend::MARKER_FILE) {
                continue;
            }
            let rel = names::join(rel_dir, &name);
            self.visit(&path, rel, &name)?;
        }
        if pushed {
            self.gitignore.pop_dir(rel_dir);
        }
        Ok(())
    }

    fn visit(&mut self, path: &Path, rel: String, name: &str) -> Result<(), Cancelled> {
        let lmeta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                self.skip(rel, SkipKind::Unreadable, e.to_string(), true);
                return Ok(());
            }
        };
        let ft = lmeta.file_type();
        let mut meta = lmeta.clone();
        let mut link_target = None;
        let mut follow_dir = false;
        if ft.is_symlink() {
            match self.opts.symlinks {
                SymlinkPolicy::Skip => {
                    self.skip(
                        rel,
                        SkipKind::Symlink,
                        "symbolic link (symlinks = \"skip\")".into(),
                        false,
                    );
                    return Ok(());
                }
                SymlinkPolicy::CopyLink => {
                    if let Some(r) = self.matcher.check_path(&rel, false) {
                        self.exclude(rel, false, 0, r);
                        return Ok(());
                    }
                    link_target = std::fs::read_link(path).ok();
                }
                SymlinkPolicy::Follow => match std::fs::metadata(path) {
                    Ok(m) => {
                        follow_dir = m.is_dir();
                        meta = m;
                    }
                    Err(e) => {
                        self.skip(rel, SkipKind::BrokenLink, format!("dangling symbolic link: {e}"), false);
                        return Ok(());
                    }
                },
            }
        }
        let is_dir = if link_target.is_some() { false } else { meta.is_dir() };
        let is_file = link_target.is_some() || meta.is_file();
        if !is_dir && !is_file {
            self.skip(rel, SkipKind::SpecialFile, "socket, FIFO or device file".into(), false);
            return Ok(());
        }

        if let Some(r) = self.matcher.check_path(&rel, is_dir) {
            self.exclude(rel, is_dir, if is_dir { 0 } else { meta.len() }, r);
            return Ok(());
        }
        if self.matcher.options().exclude_hidden && is_hidden(name, &lmeta) {
            self.exclude(rel, is_dir, if is_dir { 0 } else { meta.len() }, Reason::Hidden);
            return Ok(());
        }
        if self.matcher.options().respect_gitignore && self.gitignore.is_ignored(&rel, is_dir) {
            self.exclude(rel, is_dir, if is_dir { 0 } else { meta.len() }, Reason::Gitignore);
            return Ok(());
        }

        if is_dir {
            let mut canonical = None;
            if follow_dir || ft.is_symlink() {
                match std::fs::canonicalize(path) {
                    Ok(c) if self.followed.contains(&c) => {
                        self.skip(rel, SkipKind::BrokenLink, "symbolic link loop".into(), false);
                        return Ok(());
                    }
                    Ok(c) => canonical = Some(c),
                    Err(e) => {
                        self.skip(rel, SkipKind::BrokenLink, e.to_string(), false);
                        return Ok(());
                    }
                }
            }
            self.out.entries.push(SourceEntry {
                rel: rel.clone(),
                kind: SourceKind::Dir,
                size: 0,
                mtime_ns: mtime_ns(&meta),
                mode: mode_of(&meta),
                readonly: meta.permissions().readonly(),
                link_target: None,
            });
            if let Some(c) = &canonical {
                self.followed.insert(c.clone());
            }
            self.walk_dir(path, &rel)?;
            if let Some(c) = &canonical {
                self.followed.remove(c);
            }
            return Ok(());
        }

        if link_target.is_none() {
            if let Some(r) = self.matcher.check_size(meta.len()) {
                self.exclude(rel, false, meta.len(), r);
                return Ok(());
            }
            if is_online_only(&meta) {
                self.skip(
                    rel,
                    SkipKind::OnlineOnly,
                    "online-only cloud file (not downloaded); make it available offline to back it up".into(),
                    true,
                );
                return Ok(());
            }
        }
        let size = if link_target.is_some() { lmeta.len() } else { meta.len() };
        self.out.files += 1;
        self.out.bytes += size;
        (self.progress)(self.out.files, self.out.bytes);
        self.out.entries.push(SourceEntry {
            rel,
            kind: if link_target.is_some() {
                SourceKind::Symlink
            } else {
                SourceKind::File
            },
            size,
            mtime_ns: mtime_ns(if link_target.is_some() { &lmeta } else { &meta }),
            mode: mode_of(&meta),
            readonly: meta.permissions().readonly(),
            link_target,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CaseMode, Exclude};
    use std::fs;

    fn matcher(f: impl FnOnce(&mut Exclude)) -> ExcludeMatcher {
        let mut e = Exclude {
            case_insensitive: Some(CaseMode::Sensitive),
            ..Exclude::default()
        };
        f(&mut e);
        ExcludeMatcher::new(&Exclude::default(), &e).unwrap()
    }

    fn opts() -> ScanOptions {
        ScanOptions {
            symlinks: SymlinkPolicy::Skip,
            collect_excluded: true,
        }
    }

    fn run(root: &Path, m: &ExcludeMatcher, o: ScanOptions) -> ScanResult {
        scan(root, m, o, &Cancel::new(), &mut |_, _| {}).unwrap()
    }

    #[test]
    fn scans_sorted_and_prunes_excluded_dirs() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("a/node_modules/pkg")).unwrap();
        fs::write(r.join("a/node_modules/pkg/x.js"), "x").unwrap();
        fs::write(r.join("a/b.txt"), "hello").unwrap();
        fs::write(r.join("a/c.log"), "log").unwrap();
        fs::write(r.join("Thumbs.db"), "junk").unwrap();
        fs::write(r.join("z.txt"), "z").unwrap();
        fs::create_dir_all(r.join(".rustash/trash")).unwrap();
        fs::write(r.join(".rustash-job"), "job").unwrap();
        let m = matcher(|e| {
            e.folders = vec!["node_modules".into()];
            e.patterns = vec!["*.log".into()];
        });
        let s = run(r, &m, opts());
        let rels: Vec<_> = s.entries.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(rels, ["a", "a/b.txt", "z.txt"]);
        assert_eq!(s.files, 2);
        assert_eq!(s.bytes, 6);
        let ex: Vec<_> = s.excluded.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(ex, ["Thumbs.db", "a/c.log", "a/node_modules"]);
        assert_eq!(s.excluded_count, 3, "pruned folder contents are not visited");
        assert_eq!(s.root_state, RootState::Ok);
    }

    #[test]
    fn root_states() {
        let d = tempfile::tempdir().unwrap();
        let m = matcher(|_| {});
        assert_eq!(run(&d.path().join("nope"), &m, opts()).root_state, RootState::Missing);
        fs::write(d.path().join("f"), "").unwrap();
        assert_eq!(
            run(&d.path().join("f"), &m, opts()).root_state,
            RootState::NotADirectory
        );
    }

    #[test]
    fn size_and_hidden_filters() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("big.bin"), vec![0u8; 2048]).unwrap();
        fs::write(d.path().join("small.bin"), vec![0u8; 10]).unwrap();
        fs::write(d.path().join(".hidden"), "h").unwrap();
        // Windows: "hidden" is the Hidden attribute, not a leading dot.
        if cfg!(windows) {
            let ok = std::process::Command::new("attrib")
                .arg("+h")
                .arg(d.path().join(".hidden"))
                .status()
                .unwrap();
            assert!(ok.success());
        }
        let m = matcher(|e| {
            e.max_file_size = Some(bytesize::ByteSize::kib(1));
            e.exclude_hidden = Some(true);
        });
        let s = run(d.path(), &m, opts());
        let rels: Vec<_> = s.entries.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(rels, ["small.bin"]);
        assert!(s.excluded.iter().any(|e| matches!(e.reason, Reason::TooLarge { .. })));
        assert!(s.excluded.iter().any(|e| e.reason == Reason::Hidden));
    }

    #[test]
    fn cancellation_stops_the_walk() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), "").unwrap();
        let c = Cancel::new();
        c.cancel();
        assert!(scan(d.path(), &matcher(|_| {}), opts(), &c, &mut |_, _| {}).is_err());
    }

    #[test]
    fn gitignore_respected_when_enabled() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".gitignore"), "target/\n").unwrap();
        fs::create_dir(d.path().join("target")).unwrap();
        fs::write(d.path().join("target/out"), "").unwrap();
        fs::write(d.path().join("main.rs"), "").unwrap();
        let m = matcher(|e| e.respect_gitignore = Some(true));
        let s = run(d.path(), &m, opts());
        assert!(s.entries.iter().all(|e| !e.rel.starts_with("target")));
        assert!(s.excluded.iter().any(|e| e.reason == Reason::Gitignore));
        let s = run(d.path(), &matcher(|_| {}), opts());
        assert!(s.entries.iter().any(|e| e.rel == "target/out"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_policies() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir(r.join("real")).unwrap();
        fs::write(r.join("real/f.txt"), "f").unwrap();
        std::os::unix::fs::symlink(r.join("real"), r.join("link")).unwrap();
        std::os::unix::fs::symlink(r, r.join("real/loop")).unwrap();
        std::os::unix::fs::symlink(r.join("missing"), r.join("dangling")).unwrap();
        let m = matcher(|_| {});

        let s = run(r, &m, opts());
        assert!(s.skipped.iter().filter(|x| x.kind == SkipKind::Symlink).count() == 3);
        assert!(s.protected.is_empty());

        let s = run(
            r,
            &m,
            ScanOptions {
                symlinks: SymlinkPolicy::Follow,
                collect_excluded: true,
            },
        );
        assert!(s.entries.iter().any(|e| e.rel == "link/f.txt"));
        assert!(
            s.skipped
                .iter()
                .any(|x| x.rel == "real/loop" && x.kind == SkipKind::BrokenLink)
        );
        assert!(
            s.skipped
                .iter()
                .any(|x| x.rel == "dangling" && x.kind == SkipKind::BrokenLink)
        );

        let s = run(
            r,
            &m,
            ScanOptions {
                symlinks: SymlinkPolicy::CopyLink,
                collect_excluded: true,
            },
        );
        let l = s.entries.iter().find(|e| e.rel == "link").unwrap();
        assert_eq!(l.kind, SourceKind::Symlink);
        assert_eq!(l.link_target.as_deref(), Some(r.join("real").as_path()));
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_dir_is_protected() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let locked = d.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("x"), "").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok(); // running as root?
        let s = run(d.path(), &matcher(|_| {}), opts());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert_eq!(s.protected, ["locked"]);
        }
    }

    #[test]
    fn time_conversions_roundtrip() {
        // Windows SystemTime has 100 ns resolution.
        let values: &[i64] = if cfg!(windows) {
            &[0, 100, 1_700_000_000_123_456_700, -5_000_000_000]
        } else {
            &[0, 1, 1_700_000_000_123_456_789, -5_000_000_000]
        };
        for &ns in values {
            assert_eq!(system_time_ns(ns_to_system_time(ns)), ns);
        }
    }
}
