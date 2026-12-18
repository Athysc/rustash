//! Local and mounted folders (external drives, NAS mounts, a second disk).
//!
//! - Atomic writes: copy to `.<name>.rustash-part-<rand>` in the same folder,
//!   fsync, set mtime and permissions, then rename over the final name
//!   (`MoveFileExW` with replace on Windows). Leftovers from interrupted runs
//!   are listed as partials and removed by the engine at the next run.
//! - Long paths on Windows: `std::fs` adds the `\\?\` prefix for absolute
//!   paths itself; target roots are validated as absolute.
//! - Case sensitivity is probed on the actual file system (an exFAT stick on
//!   Linux is case-insensitive, an NTFS folder can be case-sensitive).

use filetime::FileTime;
use rustash_core::backend::{
    BResult, Backend, BackendError, Capabilities, EntryKind, HashKind, Health, INTERNAL_DIR, Listing, MARKER_FILE,
    Meta, PART_INFIX, RemoteEntry,
};
use rustash_core::cancel::Cancel;
use rustash_core::model::TargetKind;
use rustash_core::names::{self, NameRules};
use rustash_core::scan::{ns_to_system_time, system_time_ns};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

const CHUNK: usize = 1 << 20;

/// A job root on a local or mounted file system.
#[derive(Debug)]
pub struct LocalBackend {
    root: PathBuf,
    case_insensitive: OnceLock<bool>,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Unique suffix for temp names (pid + counter + time; no RNG needed).
fn unique() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}{:x}", std::process::id(), n, t)
}

fn io<T>(op: &'static str, path: &Path, r: std::io::Result<T>) -> BResult<T> {
    r.map_err(|e| BackendError::io(op, path.display().to_string(), e))
}

/// Swap the case of ASCII letters; `None` if nothing changes.
fn swap_case(name: &str) -> Option<String> {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    (s != name).then_some(s)
}

/// Do two paths name the same file system entry (e.g. two spellings of one
/// name on a case-insensitive directory)? Unknown counts as "different", so
/// callers never treat a distinct file as the one being renamed.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Windows: compare volume serial number + file index (via `same-file`,
/// which opens both paths with backup semantics so folders work too).
#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    ::same_file::is_same_file(a, b).unwrap_or(false)
}

/// Read-only probe: does some entry of `dir` resolve under a case-swapped name?
fn probe_case_readonly(dir: &Path) -> Option<bool> {
    for e in fs::read_dir(dir).ok()?.flatten().take(64) {
        let name = e.file_name();
        let Some(swapped) = name.to_str().and_then(swap_case) else {
            continue;
        };
        let orig = e.path();
        fs::symlink_metadata(&orig).ok()?;
        return Some(same_file(&orig, &dir.join(swapped)));
    }
    None
}

/// Write probe: create a tiny file and look it up case-swapped.
fn probe_case_write(dir: &Path) -> Option<bool> {
    let name = format!(".rustash-case-probe-{}", unique());
    let p = dir.join(&name);
    fs::write(&p, b"").ok()?;
    let r = fs::symlink_metadata(dir.join(swap_case(&name)?)).is_ok();
    let _ = fs::remove_file(&p);
    Some(r)
}

#[cfg(unix)]
fn apply_mode(path: &Path, meta: &Meta) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match meta.mode {
        Some(mode) => fs::set_permissions(path, fs::Permissions::from_mode(mode)),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
fn apply_mode(path: &Path, meta: &Meta) -> std::io::Result<()> {
    let mut p = fs::metadata(path)?.permissions();
    if p.readonly() != meta.readonly {
        p.set_readonly(meta.readonly);
        fs::set_permissions(path, p)?;
    }
    Ok(())
}

/// Windows refuses to replace or delete read-only files: clear the flag first.
fn clear_readonly(path: &Path) {
    if cfg!(windows)
        && let Ok(m) = fs::symlink_metadata(path)
        && m.permissions().readonly()
        && !m.file_type().is_symlink()
    {
        let mut p = m.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        let _ = fs::set_permissions(path, p);
    }
}

fn set_mtime(path: &Path, ns: i64) -> std::io::Result<()> {
    filetime::set_file_mtime(path, FileTime::from_system_time(ns_to_system_time(ns)))
}

impl LocalBackend {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            case_insensitive: OnceLock::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn abs(&self, rel: &str) -> PathBuf {
        names::to_native(&self.root, rel)
    }

    fn detect_case_insensitive(&self) -> bool {
        let default = cfg!(windows);
        if self.root.is_dir() {
            probe_case_readonly(&self.root)
                .or_else(|| probe_case_write(&self.root))
                .unwrap_or(default)
        } else {
            self.root.parent().and_then(probe_case_readonly).unwrap_or(default)
        }
    }

    fn entry_from_meta(rel: String, m: &fs::Metadata) -> RemoteEntry {
        let kind = if m.file_type().is_symlink() {
            EntryKind::Symlink
        } else if m.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::File
        };
        RemoteEntry {
            rel,
            kind,
            size: if kind == EntryKind::Dir { 0 } else { m.len() },
            mtime_ns: m.modified().map(system_time_ns).unwrap_or(0),
        }
    }

    fn walk(&self, dir: &Path, rel_dir: &str, out: &mut Listing, cancel: &Cancel) -> BResult<()> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                out.errors.push((rel_dir.to_owned(), e.to_string()));
                return Ok(());
            }
        };
        let mut items: Vec<_> = rd.filter_map(Result::ok).collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            let Some(name) = e.file_name().to_str().map(str::to_owned) else {
                out.errors.push((
                    names::join(rel_dir, &e.file_name().to_string_lossy()),
                    "file name is not valid UTF-8".into(),
                ));
                continue;
            };
            if rel_dir.is_empty() && (name == INTERNAL_DIR || name == MARKER_FILE) {
                continue;
            }
            let rel = names::join(rel_dir, &name);
            if name.contains(PART_INFIX) {
                out.partials.push(rel);
                continue;
            }
            let m = match fs::symlink_metadata(e.path()) {
                Ok(m) => m,
                Err(err) => {
                    out.errors.push((rel, err.to_string()));
                    continue;
                }
            };
            let entry = Self::entry_from_meta(rel.clone(), &m);
            let is_dir = entry.kind == EntryKind::Dir;
            out.entries.push(entry);
            if is_dir {
                self.walk(&e.path(), &rel, out, cancel)?;
            }
        }
        Ok(())
    }

    fn copy_into(&self, src: &Path, tmp: &Path, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()> {
        let mut input = io("open", src, fs::File::open(src))?;
        let mut out = io("create", tmp, fs::File::create(tmp))?;
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        loop {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let n = io("read", src, input.read(&mut buf))?;
            if n == 0 {
                break;
            }
            io("write", tmp, out.write_all(&buf[..n]))?;
            done += n as u64;
            progress(done);
        }
        io("fsync", tmp, out.sync_all())?;
        Ok(())
    }
}

impl Backend for LocalBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::Local
    }

    fn location(&self) -> String {
        dunce_display(&self.root)
    }

    fn capabilities(&self) -> Capabilities {
        let ci = *self.case_insensitive.get_or_init(|| self.detect_case_insensitive());
        Capabilities {
            case_insensitive: ci,
            normalizes_unicode: false,
            mtime_precision_ns: if cfg!(windows) { 100 } else { 1 },
            hash: Some(HashKind::Blake3),
            server_side_move: true,
            max_file_size: None,
            name_rules: NameRules::native(),
            slow_metadata: false,
            put_creates_parents: false,
            parallel_mkdir: false,
            symlinks: cfg!(unix),
            unix_permissions: cfg!(unix),
            max_concurrency: None,
        }
    }

    fn probe(&self) -> Health {
        match fs::metadata(&self.root) {
            Ok(m) if m.is_dir() => Health::Ready,
            Ok(_) => Health::Unavailable(format!("{} is not a folder", self.location())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match self.root.parent() {
                Some(p) if p.is_dir() => Health::Ready,
                _ => Health::Unavailable(format!(
                    "{} not found (is the drive mounted?)",
                    self.root.parent().map(dunce_display).unwrap_or_else(|| self.location())
                )),
            },
            Err(e) => Health::Unavailable(format!("{}: {e}", self.location())),
        }
    }

    fn root_exists(&self) -> BResult<bool> {
        match fs::metadata(&self.root) {
            Ok(m) => Ok(m.is_dir()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(BackendError::io("stat", self.location(), e)),
        }
    }

    fn create_root(&self) -> BResult<()> {
        // Only the last component: a missing parent means an unmounted drive.
        match fs::create_dir(&self.root) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && self.root.is_dir() => Ok(()),
            Err(e) => Err(BackendError::io("create folder", self.location(), e)),
        }
    }

    fn read_marker(&self) -> BResult<Option<String>> {
        let p = self.root.join(MARKER_FILE);
        match fs::read_to_string(&p) {
            Ok(s) => Ok(Some(s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(BackendError::io("read", p.display().to_string(), e)),
        }
    }

    fn write_marker(&self, contents: &str) -> BResult<()> {
        let p = self.root.join(MARKER_FILE);
        let tmp = self.root.join(format!("{MARKER_FILE}{PART_INFIX}{}", unique()));
        io("write", &tmp, fs::write(&tmp, contents))?;
        let r = fs::rename(&tmp, &p);
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        io("write", &p, r)
    }

    fn list(&self, cancel: &Cancel) -> BResult<Listing> {
        let mut out = Listing::default();
        if self.root.is_dir() {
            self.walk(&self.root, "", &mut out, cancel)?;
        }
        Ok(out)
    }

    fn list_dir_names(&self, rel: &str) -> BResult<Vec<String>> {
        let p = self.abs(rel);
        match fs::read_dir(&p) {
            Ok(rd) => {
                let mut v: Vec<String> = rd
                    .filter_map(Result::ok)
                    .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                    .collect();
                v.sort();
                Ok(v)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(BackendError::io("list", p.display().to_string(), e)),
        }
    }

    fn mkdir_all(&self, rel: &str) -> BResult<()> {
        let p = self.abs(rel);
        io("create folder", &p, fs::create_dir_all(&p))
    }

    fn put(&self, rel: &str, src: &Path, meta: &Meta, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()> {
        let dest = self.abs(rel);
        let tmp = dest.with_file_name(format!(".{}{PART_INFIX}{}", names::file_name(rel), unique()));
        let res = (|| {
            self.copy_into(src, &tmp, progress, cancel)?;
            io("set mtime", &tmp, set_mtime(&tmp, meta.mtime_ns))?;
            io("set permissions", &tmp, apply_mode(&tmp, meta))?;
            clear_readonly(&dest);
            io("rename", &dest, fs::rename(&tmp, &dest))
        })();
        if res.is_err() {
            clear_readonly(&tmp);
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    #[cfg(unix)]
    fn put_symlink(&self, rel: &str, link_target: &Path) -> BResult<()> {
        let dest = self.abs(rel);
        let tmp = dest.with_file_name(format!(".{}{PART_INFIX}{}", names::file_name(rel), unique()));
        io("create link", &tmp, std::os::unix::fs::symlink(link_target, &tmp))?;
        let r = fs::rename(&tmp, &dest);
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        io("rename", &dest, r)
    }

    fn set_meta(&self, rel: &str, meta: &Meta) -> BResult<()> {
        let p = self.abs(rel);
        clear_readonly(&p);
        io("set mtime", &p, set_mtime(&p, meta.mtime_ns))?;
        io("set permissions", &p, apply_mode(&p, meta))
    }

    fn rename(&self, from: &str, to: &str) -> BResult<()> {
        let (f, t) = (self.abs(from), self.abs(to));
        if fs::symlink_metadata(&t).is_ok() {
            // Only a case-only rename of the same entry may find `to` present.
            if !same_file(&f, &t) {
                return Err(BackendError::io(
                    "rename",
                    t.display().to_string(),
                    std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
                ));
            }
        }
        io("rename", &f, fs::rename(&f, &t))
    }

    fn remove_all(&self, rel: &str) -> BResult<()> {
        let p = self.abs(rel);
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {
                if cfg!(windows) {
                    // Read-only files inside block remove_dir_all on Windows.
                    let mut l = Listing::default();
                    let _ = self.walk(&p, rel, &mut l, &Cancel::new());
                    for e in &l.entries {
                        clear_readonly(&self.abs(&e.rel));
                    }
                }
                io("delete", &p, fs::remove_dir_all(&p))
            }
            Ok(_) => {
                clear_readonly(&p);
                io("delete", &p, fs::remove_file(&p))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(BackendError::io("delete", p.display().to_string(), e)),
        }
    }

    fn hash(&self, rel: &str, cancel: &Cancel) -> BResult<Option<String>> {
        hash_file(&self.abs(rel), cancel).map(Some)
    }

    fn stat(&self, rel: &str) -> BResult<Option<RemoteEntry>> {
        let p = self.abs(rel);
        match fs::symlink_metadata(&p) {
            Ok(m) => Ok(Some(Self::entry_from_meta(rel.to_owned(), &m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(BackendError::io("stat", p.display().to_string(), e)),
        }
    }
}

/// BLAKE3 of a local file (hex).
pub fn hash_file(path: &Path, cancel: &Cancel) -> BResult<String> {
    let mut f = io("open", path, fs::File::open(path))?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let n = io("read", path, f.read(&mut buf))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Display a path without the `\\?\` prefix on Windows.
fn dunce_display(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(ns: i64) -> Meta {
        Meta {
            mtime_ns: ns,
            mode: None,
            readonly: false,
        }
    }

    #[test]
    fn put_is_atomic_and_preserves_mtime() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src.bin");
        fs::write(&src, vec![7u8; 3 * CHUNK + 5]).unwrap();
        let b = LocalBackend::new(d.path().join("root"));
        assert_eq!(b.probe(), Health::Ready);
        assert!(!b.root_exists().unwrap());
        b.create_root().unwrap();
        b.mkdir_all("a/b").unwrap();
        let mut seen = 0;
        let mtime = 1_600_000_000_123_456_700;
        b.put("a/b/f.bin", &src, &meta(mtime), &mut |n| seen = n, &Cancel::new())
            .unwrap();
        assert_eq!(seen, 3 * CHUNK as u64 + 5);
        let e = b.stat("a/b/f.bin").unwrap().unwrap();
        assert_eq!(e.size, seen);
        assert_eq!(e.mtime_ns, mtime);
        let l = b.list(&Cancel::new()).unwrap();
        assert_eq!(
            l.entries.iter().map(|e| e.rel.as_str()).collect::<Vec<_>>(),
            ["a", "a/b", "a/b/f.bin"]
        );
        assert!(l.partials.is_empty());
        assert_eq!(
            b.hash("a/b/f.bin", &Cancel::new()).unwrap(),
            Some(hash_file(&src, &Cancel::new()).unwrap())
        );
    }

    #[test]
    fn cancelled_put_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        fs::write(&src, b"data").unwrap();
        let b = LocalBackend::new(d.path().join("root"));
        b.create_root().unwrap();
        fs::write(b.root().join("f"), b"old").unwrap();
        let c = Cancel::new();
        c.cancel();
        assert!(matches!(
            b.put("f", &src, &meta(0), &mut |_| {}, &c),
            Err(BackendError::Cancelled)
        ));
        assert_eq!(fs::read(b.root().join("f")).unwrap(), b"old");
        let l = b.list(&Cancel::new()).unwrap();
        assert!(l.partials.is_empty());
        assert_eq!(l.entries.len(), 1);
    }

    #[test]
    fn listing_hides_internal_entries_and_reports_partials() {
        let d = tempfile::tempdir().unwrap();
        let b = LocalBackend::new(d.path());
        b.write_marker("job").unwrap();
        b.mkdir_all(".rustash/trash/x").unwrap();
        fs::write(d.path().join(".f.rustash-part-123"), b"").unwrap();
        fs::write(d.path().join("real"), b"").unwrap();
        let l = b.list(&Cancel::new()).unwrap();
        assert_eq!(l.entries.len(), 1);
        assert_eq!(l.partials, [".f.rustash-part-123"]);
        assert_eq!(b.read_marker().unwrap().as_deref(), Some("job"));
        assert_eq!(b.list_dir_names(".rustash/trash").unwrap(), ["x"]);
        assert!(b.list_dir_names("missing").unwrap().is_empty());
    }

    #[test]
    fn probe_detects_missing_parent() {
        let d = tempfile::tempdir().unwrap();
        let b = LocalBackend::new(d.path().join("not-mounted/Backup"));
        assert!(matches!(b.probe(), Health::Unavailable(m) if m.contains("is the drive mounted")));
        assert!(b.create_root().is_err(), "never creates missing parents");
    }

    #[test]
    fn rename_refuses_to_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let b = LocalBackend::new(d.path());
        fs::write(d.path().join("a"), b"a").unwrap();
        fs::write(d.path().join("b"), b"b").unwrap();
        assert!(b.rename("a", "b").is_err());
        b.rename("a", "c").unwrap();
        b.remove_all("c").unwrap();
        b.remove_all("missing").unwrap();
    }

    #[test]
    fn case_probe_matches_platform_on_temp_dir() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("Probe"), b"").unwrap();
        let b = LocalBackend::new(d.path());
        // tmpfs/ext4 on Linux: case-sensitive. NTFS on Windows: insensitive.
        assert_eq!(b.capabilities().case_insensitive, cfg!(windows));
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_copied() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("s");
        fs::write(&src, b"x").unwrap();
        let b = LocalBackend::new(d.path().join("r"));
        b.create_root().unwrap();
        let m = Meta {
            mtime_ns: 0,
            mode: Some(0o640),
            readonly: false,
        };
        b.put("f", &src, &m, &mut |_| {}, &Cancel::new()).unwrap();
        let mode = fs::metadata(b.root().join("f")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }
}
