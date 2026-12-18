//! iCloud Drive through the slim rclone sidecar (plan §9.4).
//!
//! Rustash's engine stays in charge: it plans, guards and trashes exactly as
//! for every other target, and this backend maps each primitive to one
//! rclone rc call. **`rclone sync` is never used** for mirroring.
//!
//! | Primitive | rc call |
//! |---|---|
//! | list | `operations/list` (recursive, once per job) |
//! | mkdir | `operations/mkdir`, cached: each folder is created once per run |
//! | put | `operations/copyfile` as an async job; bytes from `core/stats` |
//! | trash move (file) | `operations/movefile` (server-side) |
//! | trash move (folder) | `sync/move` of that folder into the trash batch (server-side `DirMove`) |
//! | delete | `operations/deletefile` / `operations/purge` |
//! | stat / marker | `operations/stat`, `operations/getfile` |
//!
//! iCloud specifics (spike-measured): no hashes (size + mtime, ≥1 s
//! tolerance), case-insensitive names, mkdir/move ≈10 s each. The engine
//! therefore creates the folder tree once, level by level in parallel, and
//! runs trash moves in parallel at the end (see `rustash_core::exec`).
//!
//! The sidecar is shared by all iCloud work of a [`Cloud`] and started on
//! first use with the config password from the vault.

use super::Cloud;
use rustash_core::backend::{
    BResult, Backend, BackendError, Capabilities, EntryKind, Health, INTERNAL_DIR, Listing, MARKER_FILE, Meta,
    PART_INFIX, RemoteEntry,
};
use rustash_core::cancel::Cancel;
use rustash_core::config::Target;
use rustash_core::model::TargetKind;
use rustash_core::names;
use rustash_core::state::AccountRow;
use rustash_rclone::rc::{SLOW_POLL_MAX, run_job, run_job_with, run_quick_job};
use rustash_rclone::signin::{self, Pending, Progress, SignInError, Step};
use rustash_rclone::{PrivateDir, Problem, Rc, RcEndpoint, RcError, Rcd, RcdSource, SidecarOptions, TrustStatus};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Provider name in the accounts table.
pub const PROVIDER: &str = "icloud";
/// Parallel transfers against iCloud (it tolerates less than Graph/Drive).
pub const ICLOUD_CONCURRENCY: u32 = 3;
/// Uploads smaller than this are polled every [`SMALL_UPLOAD_POLL`] at most.
const SMALL_UPLOAD: u64 = 16 * 1024 * 1024;
const SMALL_UPLOAD_POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// Debug builds: use this rc server (a test fake) instead of the sidecar.
pub const TEST_RC_ENV: &str = "RUSTASH_TEST_ICLOUD_RC";

/// iCloud settings of a [`Cloud`].
#[derive(Debug, Clone)]
pub struct ICloudOptions {
    /// Private rclone folder (config, cache, log).
    pub dir: PrivateDir,
    /// Sidecar binary; `None` = [`rustash_rclone::locate::find_sidecar`].
    pub binary: Option<PathBuf>,
    /// Use a running rc server instead of spawning (tests).
    pub rc: Option<RcEndpoint>,
    /// rclone fs prefix for iCloud Drive's root. `icloud:` in production;
    /// tests use a local folder (`/tmp/x/`) through the real sidecar.
    pub fs_root: String,
}

impl ICloudOptions {
    /// Standard layout next to the vault (`<data dir>/rclone`). Debug builds
    /// honour `RUSTASH_TEST_ICLOUD_RC=http://user:pass@host:port`.
    pub fn standard(data_dir: &Path) -> Self {
        let rc = if cfg!(debug_assertions) {
            std::env::var(TEST_RC_ENV).ok().and_then(|u| RcEndpoint::parse(&u))
        } else {
            None
        };
        Self {
            dir: PrivateDir::in_data_dir(data_dir),
            binary: None,
            rc,
            fs_root: format!("{}:", signin::REMOTE),
        }
    }
}

/// Where rclone's log and error count stood (see [`Cloud::icloud_mark`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IcloudMark {
    pub log: u64,
    pub errors: u64,
}

/// The shared sidecar of a [`Cloud`].
#[derive(Default)]
pub struct Runtime {
    rcd: Mutex<Option<Arc<Rcd>>>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime").finish_non_exhaustive()
    }
}

fn sign_in_hint() -> &'static str {
    "re-verify on the Accounts screen or run `rustash account login icloud`"
}

impl Cloud {
    fn icloud_opts(&self) -> &ICloudOptions {
        &self.opts.icloud
    }

    /// The config password from the vault (`create`: make one if missing).
    fn icloud_config_pass(&self, create: bool) -> Result<zeroize::Zeroizing<String>, BackendError> {
        use rustash_vault::ExposeSecret;
        let vault = if create { self.vault_or_create() } else { self.vault() }.map_err(|e| match e {
            rustash_auth::AuthError::NotSignedIn => BackendError::SignInNeeded(format!(
                "iCloud Drive isn't signed in ({})",
                "Accounts, or `rustash account login icloud`"
            )),
            other => super::http::auth_to_backend(other),
        })?;
        let mut v = vault.lock().unwrap_or_else(|p| p.into_inner());
        v.reload().map_err(|e| BackendError::Other(e.to_string()))?;
        if let Some(s) = v.get(rustash_rclone::VAULT_KEY) {
            return Ok(zeroize::Zeroizing::new(s.expose_secret().to_owned()));
        }
        if !create {
            return Err(BackendError::SignInNeeded(format!(
                "iCloud Drive isn't signed in ({})",
                "Accounts, or `rustash account login icloud`"
            )));
        }
        let pass = rustash_rclone::conf::new_config_password();
        v.set(
            rustash_rclone::VAULT_KEY,
            rustash_vault::SecretString::from(pass.to_string()),
        )
        .map_err(|e| BackendError::Other(e.to_string()))?;
        // A config encrypted with an older (lost) key is unusable: start over.
        let _ = std::fs::remove_file(self.icloud_opts().dir.config());
        Ok(pass)
    }

    fn icloud_source(&self, create: bool) -> Result<RcdSource, BackendError> {
        let o = self.icloud_opts();
        if let Some(ep) = &o.rc {
            return Ok(RcdSource::Connect(ep.clone()));
        }
        let binary = match &o.binary {
            Some(b) => b.clone(),
            None => rustash_rclone::locate::find_sidecar()
                .map_err(|s| BackendError::Unavailable(rustash_rclone::locate::missing_message(&s)))?,
        };
        let config_pass = self.icloud_config_pass(create)?;
        Ok(RcdSource::Spawn(Box::new(SidecarOptions {
            binary,
            dir: o.dir.clone(),
            config_pass,
            log_level: "NOTICE",
        })))
    }

    /// The running (or lazily started) sidecar.
    pub fn icloud_rcd(&self) -> Result<Arc<Rcd>, BackendError> {
        let mut g = self.icloud.rcd.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(r) = g.as_ref() {
            return Ok(r.clone());
        }
        let r = Arc::new(Rcd::new(self.icloud_source(false)?));
        *g = Some(r.clone());
        Ok(r)
    }

    /// Mark for [`Self::icloud_status`]: rclone's log size and error count now.
    pub fn icloud_mark(&self) -> IcloudMark {
        let errors = self
            .icloud_peek_stats()
            .and_then(|st| st.get("errors").and_then(Value::as_u64))
            .unwrap_or(0);
        IcloudMark {
            log: rustash_rclone::sidecar::log_size(&self.icloud_opts().dir),
            errors,
        }
    }

    fn icloud_peek_stats(&self) -> Option<Value> {
        let rcd = self.icloud.rcd.lock().unwrap_or_else(|p| p.into_inner()).clone()?;
        rcd.peek("core/stats", json!({}))?.ok()
    }

    /// What the iCloud helper reports while nothing seems to move: uploads
    /// in flight, rclone's latest error if it is new since `mark`, and log
    /// entries written since `mark`. Empty if the sidecar is not running (it
    /// is never started for this).
    pub fn icloud_status(&self, mark: IcloudMark) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(st) = self.icloud_peek_stats() {
            let n = st.get("transferring").and_then(Value::as_array).map_or(0, Vec::len);
            if n > 0 {
                out.push(format!(
                    "rclone: {n} upload{} in progress",
                    if n == 1 { "" } else { "s" }
                ));
            }
            let errors = st.get("errors").and_then(Value::as_u64).unwrap_or(0);
            let last = st.get("lastError").and_then(Value::as_str).unwrap_or_default();
            if errors > mark.errors && !last.is_empty() {
                out.push(format!("rclone error: {last}"));
            }
        }
        out.extend(rustash_rclone::sidecar::log_since(&self.icloud_opts().dir, mark.log, 3));
        out
    }

    /// Stop the sidecar (end of a run; it restarts on demand).
    pub fn stop_icloud(&self) {
        if let Some(r) = self.icloud.rcd.lock().unwrap_or_else(|p| p.into_inner()).take() {
            r.stop();
        }
    }

    /// A fresh sidecar for sign-in: stopped, cache cleared (§9.4 step 6:
    /// a cached `webservices` map makes stale sessions fail with 421).
    fn icloud_fresh_for_sign_in(&self) -> Result<Arc<Rcd>, BackendError> {
        self.stop_icloud();
        let o = self.icloud_opts();
        o.dir
            .ensure()
            .map_err(|e| BackendError::Other(format!("{}: {e}", o.dir.root.display())))?;
        let _ = o.dir.clear_cache();
        let r = Arc::new(Rcd::new(self.icloud_source(true)?));
        r.ensure_started().map_err(rc_to_backend)?;
        *self.icloud.rcd.lock().unwrap_or_else(|p| p.into_inner()) = Some(r.clone());
        Ok(r)
    }

    fn icloud_mark_reauth(&self, problem: Problem) {
        if let Ok(s) = self.state() {
            let _ = s.set_account_reauth(PROVIDER, true, Some(problem.summary()));
        }
    }
}

fn rc_to_backend(e: RcError) -> BackendError {
    match e {
        RcError::Cancelled => BackendError::Cancelled,
        RcError::Sidecar(m) => BackendError::Unavailable(m),
        RcError::Transport(m) => BackendError::Unavailable(format!("the iCloud helper is not reachable ({m})")),
        RcError::Failed { message, .. } => match rustash_rclone::classify(&message) {
            Some(p) if p.needs_sign_in() => {
                BackendError::SignInNeeded(format!("iCloud: {} ({})", p.summary(), sign_in_hint()))
            }
            _ => BackendError::Other(format!("iCloud: {message}")),
        },
    }
}

/// Parse rclone's `ModTime` (RFC 3339 with a zone offset) to UTC nanoseconds.
pub fn parse_mod_time(s: &str) -> i64 {
    let s = s.trim();
    let Some(t) = s.find('T') else { return 0 };
    let tail = &s[t..];
    let (base, offset_s) = if let Some(b) = s.strip_suffix('Z') {
        (b.to_owned(), 0i64)
    } else if let Some(pos) = tail.rfind(['+', '-']) {
        let (b, off) = s.split_at(t + pos);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let mut parts = off[1..].split(':');
        let h: i64 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let m: i64 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        (b.to_owned(), sign * (h * 3600 + m * 60))
    } else {
        (s.to_owned(), 0)
    };
    // Fractional seconds are added by hand: going through SystemTime would cut
    // them to 100 ns on Windows, so the same timestamp would differ by OS.
    let (whole, frac_ns) = match base.split_once('.') {
        Some((w, f)) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => {
            let digits: String = f.chars().chain(std::iter::repeat('0')).take(9).collect();
            (w.to_owned(), digits.parse::<i64>().unwrap_or(0))
        }
        Some(_) => return 0,
        None => (base, 0),
    };
    match humantime::parse_rfc3339_weak(&format!("{whole}Z")) {
        Ok(st) => rustash_core::scan::system_time_ns(st) + frac_ns - offset_s * 1_000_000_000,
        Err(_) => 0,
    }
}

/// An iCloud Drive job root.
pub struct ICloudBackend {
    cloud: Arc<Cloud>,
    /// Job root below iCloud Drive's root, no leading/trailing `/`.
    root: String,
    /// Folders known to exist (job-relative); `""` is the job root.
    known_dirs: Mutex<HashSet<String>>,
    /// The run's Cancel ([`Backend::set_cancel`]). While set, reads and
    /// folder creation run as rclone async jobs that are stopped
    /// (`job/stop`) on Cancel instead of being waited for (≈10 s each).
    cancel: Mutex<Option<Cancel>>,
}

impl std::fmt::Debug for ICloudBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ICloudBackend").field("root", &self.root).finish()
    }
}

impl ICloudBackend {
    pub fn new(target: &Target, cloud: Arc<Cloud>) -> Self {
        Self {
            cloud,
            root: target.path.trim_matches('/').to_owned(),
            known_dirs: Mutex::new(HashSet::new()),
            cancel: Mutex::new(None),
        }
    }

    fn fs(&self) -> &str {
        &self.cloud.opts.icloud.fs_root
    }

    /// Path below iCloud Drive's root.
    fn full(&self, rel: &str) -> String {
        match (self.root.is_empty(), rel.is_empty()) {
            (true, _) => rel.to_owned(),
            (false, true) => self.root.clone(),
            (false, false) => format!("{}/{rel}", self.root),
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.known_dirs.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn remember_dir(&self, rel: &str) {
        let mut k = self.known();
        let mut p = rel;
        loop {
            if !k.insert(p.to_owned()) {
                break;
            }
            if p.is_empty() {
                break;
            }
            p = names::parent(p);
        }
    }

    fn forget_tree(&self, rel: &str) {
        self.known().retain(|d| !names::is_within(d, rel));
    }

    fn call(&self, method: &str, params: Value) -> BResult<Value> {
        let rcd = self.cloud.icloud_rcd()?;
        rcd.call(method, params).map_err(|e| self.map_err(e))
    }

    /// A read or a folder creation: stoppable by the run's Cancel. Calls
    /// that move or delete data use [`Self::call`] and are never cut short.
    fn call_stoppable(&self, method: &str, params: Value) -> BResult<Value> {
        let cancel = self.cancel.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(cancel) = cancel else {
            return self.call(method, params);
        };
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let rcd = self.cloud.icloud_rcd()?;
        run_quick_job(&*rcd, method, params, &|| cancel.is_cancelled()).map_err(|e| self.map_err(e))
    }

    fn map_err(&self, e: RcError) -> BackendError {
        if let RcError::Failed { message, .. } = &e
            && let Some(p) = rustash_rclone::classify(message)
            && p.needs_sign_in()
        {
            self.cloud.icloud_mark_reauth(p);
        }
        rc_to_backend(e)
    }

    fn not_found(path: &str) -> BackendError {
        BackendError::io(
            "stat",
            format!("iCloud Drive/{path}"),
            std::io::Error::from(std::io::ErrorKind::NotFound),
        )
    }

    fn stat_full(&self, full: &str) -> BResult<Option<Value>> {
        match self.call_stoppable("operations/stat", json!({ "fs": self.fs(), "remote": full })) {
            Ok(v) => Ok(Some(v.get("item").cloned().unwrap_or(Value::Null)).filter(|i| !i.is_null())),
            Err(e) if e.to_string().contains("not found") => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn is_dir(&self, rel: &str) -> BResult<Option<bool>> {
        if self.known().contains(rel) {
            return Ok(Some(true));
        }
        Ok(self
            .stat_full(&self.full(rel))?
            .map(|i| i["IsDir"].as_bool().unwrap_or(false)))
    }

    /// A fresh local folder for one upload. The counter is process-wide:
    /// several iCloud backends (sources, tests) may upload at once.
    fn scratch_dir(&self) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("rustash-icloud-{}-{n}", std::process::id()))
    }
}

impl Backend for ICloudBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::Icloud
    }

    fn location(&self) -> String {
        format!("iCloud Drive/{}", self.root)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            max_concurrency: Some(ICLOUD_CONCURRENCY),
            ..Capabilities::icloud()
        }
    }

    fn set_cancel(&self, cancel: &Cancel) {
        *self.cancel.lock().unwrap_or_else(|p| p.into_inner()) = Some(cancel.clone());
    }

    fn probe(&self) -> Health {
        if let Ok(s) = self.cloud.state()
            && let Ok(Some(row)) = s.account(PROVIDER)
            && row.needs_reauth
        {
            return Health::SignInNeeded(format!(
                "iCloud: {} ({})",
                row.last_error.as_deref().unwrap_or("re-verification needed"),
                sign_in_hint()
            ));
        }
        let res = self.call_stoppable(
            "operations/list",
            json!({ "fs": self.fs(), "remote": "", "opt": { "dirsOnly": true } }),
        );
        match res {
            Ok(_) => Health::Ready,
            Err(BackendError::SignInNeeded(m)) => Health::SignInNeeded(m),
            Err(e) => Health::Unavailable(e.to_string()),
        }
    }

    fn root_exists(&self) -> BResult<bool> {
        if self.root.is_empty() {
            return Ok(true);
        }
        let exists = self
            .stat_full(&self.root)?
            .is_some_and(|i| i["IsDir"].as_bool().unwrap_or(false));
        if exists {
            self.remember_dir("");
        }
        Ok(exists)
    }

    fn create_root(&self) -> BResult<()> {
        self.call_stoppable("operations/mkdir", json!({ "fs": self.fs(), "remote": self.root }))?;
        self.remember_dir("");
        Ok(())
    }

    fn read_marker(&self) -> BResult<Option<String>> {
        // Stat first: `getfile` on a missing file makes rclone cache that path
        // as a directory, and a later `getfile` of the marker written there
        // (same sidecar) then fails with "not a directory".
        if self.stat_full(&self.full(MARKER_FILE))?.is_none() {
            return Ok(None);
        }
        match self.call_stoppable(
            "operations/getfile",
            json!({ "fs": self.fs(), "remote": self.full(MARKER_FILE), "maxSize": 65536 }),
        ) {
            Ok(v) => Ok(v.get("result").and_then(Value::as_str).map(str::to_owned)),
            Err(e) if e.to_string().contains("not found") => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write_marker(&self, contents: &str) -> BResult<()> {
        let dir = self.scratch_dir();
        let io = |e| BackendError::io("write", dir.display().to_string(), e);
        std::fs::create_dir_all(&dir).map_err(io)?;
        std::fs::write(dir.join(MARKER_FILE), contents).map_err(io)?;
        let res = self.call(
            "operations/copyfile",
            json!({ "srcFs": dir.to_string_lossy(), "srcRemote": MARKER_FILE,
                    "dstFs": self.fs(), "dstRemote": self.full(MARKER_FILE) }),
        );
        let _ = std::fs::remove_dir_all(&dir);
        res.map(|_| ())
    }

    fn list(&self, cancel: &Cancel) -> BResult<Listing> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        // A recursive listing of a large iCloud tree takes minutes: run it as
        // an async job so Cancel works while it is going.
        let rcd = self.cloud.icloud_rcd()?;
        let v = match run_job(
            &*rcd,
            "operations/list",
            json!({ "fs": self.fs(), "remote": self.root, "opt": { "recurse": true, "noMimeType": true } }),
            &mut |_| {},
            &|| cancel.is_cancelled(),
        )
        .map_err(|e| self.map_err(e))
        {
            Ok(v) => v,
            Err(e) if e.to_string().contains("not found") => return Ok(Listing::default()),
            Err(e) => return Err(e),
        };
        let mut out = Listing::default();
        let mut dirs = vec![String::new()];
        // rclone's `Path` is relative to the fs (iCloud Drive's root), not
        // to the listed folder.
        let prefix = if self.root.is_empty() {
            String::new()
        } else {
            format!("{}/", self.root)
        };
        for e in v.get("list").and_then(Value::as_array).into_iter().flatten() {
            let path = e["Path"].as_str().unwrap_or_default();
            let Some(rel) = path.strip_prefix(&prefix) else {
                continue;
            };
            let rel = rel.to_owned();
            if rel.is_empty() || rel == MARKER_FILE || rel == INTERNAL_DIR || names::is_within(&rel, INTERNAL_DIR) {
                continue;
            }
            let is_dir = e["IsDir"].as_bool().unwrap_or(false);
            if !is_dir && names::file_name(&rel).contains(PART_INFIX) {
                out.partials.push(rel);
                continue;
            }
            if is_dir {
                dirs.push(rel.clone());
            }
            out.entries.push(RemoteEntry {
                kind: if is_dir { EntryKind::Dir } else { EntryKind::File },
                size: if is_dir { 0 } else { e["Size"].as_u64().unwrap_or(0) },
                mtime_ns: parse_mod_time(e["ModTime"].as_str().unwrap_or_default()),
                rel,
            });
        }
        let mut k = self.known();
        k.extend(dirs);
        Ok(out)
    }

    fn list_dir_names(&self, rel: &str) -> BResult<Vec<String>> {
        match self.call_stoppable("operations/list", json!({ "fs": self.fs(), "remote": self.full(rel) })) {
            Ok(v) => Ok(v
                .get("list")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| e["Name"].as_str().map(str::to_owned))
                .collect()),
            Err(e) if e.to_string().contains("not found") => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn mkdir_all(&self, rel: &str) -> BResult<()> {
        if self.known().contains(rel) {
            return Ok(());
        }
        self.call_stoppable("operations/mkdir", json!({ "fs": self.fs(), "remote": self.full(rel) }))?;
        self.remember_dir(rel);
        Ok(())
    }

    fn put(&self, rel: &str, src: &Path, _meta: &Meta, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()> {
        let (Some(dir), Some(name)) = (src.parent(), src.file_name()) else {
            return Err(BackendError::Other(format!("not a file path: {}", src.display())));
        };
        let rcd = self.cloud.icloud_rcd()?;
        // Small files finish in about a second: poll them often so the next
        // upload starts sooner. Big ones report progress at the usual pace.
        let small = std::fs::metadata(src).is_ok_and(|m| m.len() < SMALL_UPLOAD);
        // rclone copies the source's mtime (1 s precision on iCloud). The
        // upload creates missing parent folders itself.
        run_job_with(
            &*rcd,
            "operations/copyfile",
            json!({ "srcFs": dir.to_string_lossy(), "srcRemote": name.to_string_lossy(),
                    "dstFs": self.fs(), "dstRemote": self.full(rel) }),
            Some(progress),
            &|| cancel.is_cancelled(),
            if small { SMALL_UPLOAD_POLL } else { SLOW_POLL_MAX },
        )
        .map(|_| ())
        .map_err(|e| self.map_err(e))
    }

    fn set_meta(&self, _rel: &str, _meta: &Meta) -> BResult<()> {
        // Only planned in checksum mode, which iCloud (no hashes) never uses.
        Err(BackendError::Unsupported(
            "iCloud Drive cannot change a file's modification time without uploading it".into(),
        ))
    }

    fn rename(&self, from: &str, to: &str) -> BResult<()> {
        let is_dir = match self.is_dir(from)? {
            Some(d) => d,
            None => return Err(Self::not_found(&self.full(from))),
        };
        if !names::is_within(to, INTERNAL_DIR) && self.stat_full(&self.full(to))?.is_some() {
            return Err(BackendError::io(
                "rename",
                self.full(to),
                std::io::Error::from(std::io::ErrorKind::AlreadyExists),
            ));
        }
        if is_dir {
            // One server-side folder move (rclone uses iCloud's DirMove
            // because the destination does not exist yet).
            let join = |p: String| format!("{}{p}", self.fs());
            self.call(
                "sync/move",
                json!({ "srcFs": join(self.full(from)), "dstFs": join(self.full(to)),
                        "createEmptySrcDirs": true, "deleteEmptySrcDirs": true }),
            )?;
            // Some backends leave the emptied source folder behind.
            let _ = self.call(
                "operations/rmdir",
                json!({ "fs": self.fs(), "remote": self.full(from) }),
            );
            self.forget_tree(from);
            self.remember_dir(to);
        } else {
            self.call(
                "operations/movefile",
                json!({ "srcFs": self.fs(), "srcRemote": self.full(from),
                        "dstFs": self.fs(), "dstRemote": self.full(to) }),
            )?;
            self.remember_dir(names::parent(to));
        }
        Ok(())
    }

    fn remove_all(&self, rel: &str) -> BResult<()> {
        match self.is_dir(rel)? {
            None => Ok(()),
            Some(true) => {
                self.call("operations/purge", json!({ "fs": self.fs(), "remote": self.full(rel) }))?;
                self.forget_tree(rel);
                Ok(())
            }
            Some(false) => self
                .call(
                    "operations/deletefile",
                    json!({ "fs": self.fs(), "remote": self.full(rel) }),
                )
                .map(|_| ()),
        }
    }

    fn hash(&self, _rel: &str, _cancel: &Cancel) -> BResult<Option<String>> {
        Ok(None)
    }

    fn stat(&self, rel: &str) -> BResult<Option<RemoteEntry>> {
        Ok(self.stat_full(&self.full(rel))?.map(|i| {
            let is_dir = i["IsDir"].as_bool().unwrap_or(false);
            RemoteEntry {
                rel: rel.to_owned(),
                kind: if is_dir { EntryKind::Dir } else { EntryKind::File },
                size: if is_dir { 0 } else { i["Size"].as_u64().unwrap_or(0) },
                mtime_ns: parse_mod_time(i["ModTime"].as_str().unwrap_or_default()),
            }
        }))
    }
}

// ---------------------------------------------------------------- accounts

/// An iCloud sign-in in progress (between questions).
#[derive(Debug, Clone)]
pub struct Flow {
    pending: Pending,
    apple_id: String,
}

impl Flow {
    pub fn step(&self) -> &Step {
        &self.pending.step
    }
}

/// Result of one sign-in round.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// Another question (code, phone choice).
    Ask(Flow),
    /// Signed in and iCloud Drive answered.
    Connected(AccountRow),
}

fn now_rfc3339() -> String {
    humantime::format_rfc3339_seconds(SystemTime::now()).to_string()
}

fn sidecar_err(e: BackendError) -> SignInError {
    match e {
        BackendError::SignInNeeded(m) | BackendError::Unavailable(m) | BackendError::Other(m) => {
            SignInError::Sidecar(m)
        }
        other => SignInError::Sidecar(other.to_string()),
    }
}

fn after_round(cloud: &Cloud, rcd: &Rcd, apple_id: &str, p: Progress) -> Result<Outcome, SignInError> {
    match p {
        Progress::Ask(pending) => Ok(Outcome::Ask(Flow {
            pending,
            apple_id: apple_id.to_owned(),
        })),
        Progress::SessionSaved => {
            let res = signin::verify_drive(rcd, &cloud.opts.icloud.fs_root);
            if let Err(e) = &res
                && e.problem().is_some_and(Problem::discard_session)
            {
                cloud.stop_icloud();
                let _ = cloud.opts.icloud.dir.clear_cache();
            }
            res?;
            let row = AccountRow {
                provider: PROVIDER.into(),
                account: apple_id.to_owned(),
                display_name: None,
                // The trust token's age counts from here (§9.4 step 5).
                signed_in_at: now_rfc3339(),
                quota_used: None,
                quota_total: None,
                quota_at: None,
                needs_reauth: false,
                last_error: None,
            };
            cloud
                .state()
                .and_then(|s| s.put_account(&row).map_err(|e| e.to_string()))
                .map_err(SignInError::Other)?;
            Ok(Outcome::Connected(row))
        }
    }
}

/// Sign in with Apple ID + password (replaces any saved session).
pub fn begin_sign_in(cloud: &Cloud, apple_id: &str, password: &str) -> Result<Outcome, SignInError> {
    let rcd = cloud.icloud_fresh_for_sign_in().map_err(sidecar_err)?;
    let res = signin::start(&*rcd, apple_id, password).and_then(|p| after_round(cloud, &rcd, apple_id.trim(), p));
    noted(cloud, res)
}

/// A failed step that left no usable session (everything but a wrong code)
/// marks a saved account as needing re-verification, so the Accounts card,
/// `account status` and runs agree with what rclone now holds.
fn noted(cloud: &Cloud, res: Result<Outcome, SignInError>) -> Result<Outcome, SignInError> {
    if let Err(e) = &res
        && let Some(p) = e.problem()
        && p.needs_sign_in()
    {
        cloud.icloud_mark_reauth(p);
    }
    res
}

/// Re-verify with the saved credentials (Apple sends a new code). If they
/// are no longer accepted, the error says so and the UI asks for them.
pub fn begin_reverify(cloud: &Cloud) -> Result<Outcome, SignInError> {
    let account = cloud
        .state()
        .ok()
        .and_then(|s| s.account(PROVIDER).ok().flatten())
        .map(|r| r.account)
        .unwrap_or_default();
    let rcd = cloud.icloud_fresh_for_sign_in().map_err(sidecar_err)?;
    let res = signin::reverify(&*rcd).and_then(|p| after_round(cloud, &rcd, &account, p));
    noted(cloud, res)
}

/// Answer the current question.
pub fn answer(cloud: &Cloud, flow: &Flow, answer: &str) -> Result<Outcome, SignInError> {
    let rcd = cloud.icloud_rcd().map_err(sidecar_err)?;
    let res = signin::answer(&*rcd, &flow.pending, answer).and_then(|p| after_round(cloud, &rcd, &flow.apple_id, p));
    noted(cloud, res)
}

/// Sign out: stop the sidecar, delete the private rclone folder (session,
/// cache, log) and the vault key, and forget the account.
pub fn sign_out(cloud: &Cloud) -> Result<bool, String> {
    cloud.stop_icloud();
    let had = cloud.opts.icloud.dir.root.exists()
        || cloud
            .state()
            .ok()
            .and_then(|s| s.account(PROVIDER).ok().flatten())
            .is_some();
    cloud.opts.icloud.dir.remove_all().map_err(|e| e.to_string())?;
    if let Ok(v) = cloud.vault() {
        let mut v = v.lock().unwrap_or_else(|p| p.into_inner());
        let _ = v.reload();
        let _ = v.remove(rustash_rclone::VAULT_KEY);
    }
    if let Ok(s) = cloud.state() {
        let _ = s.delete_account(PROVIDER);
    }
    Ok(had)
}

/// Check the saved session online (status `--check`, *Test*).
pub fn check(cloud: &Cloud) -> Result<(), BackendError> {
    let rcd = cloud.icloud_rcd()?;
    let res = rcd.call(
        "operations/list",
        json!({ "fs": cloud.opts.icloud.fs_root, "remote": "", "opt": { "dirsOnly": true } }),
    );
    match res {
        Ok(_) => {
            if let Ok(s) = cloud.state() {
                let _ = s.set_account_reauth(PROVIDER, false, None);
            }
            Ok(())
        }
        Err(e) => {
            if let RcError::Failed { message, .. } = &e
                && let Some(p) = rustash_rclone::classify(message)
                && p.needs_sign_in()
            {
                cloud.icloud_mark_reauth(p);
            }
            Err(rc_to_backend(e))
        }
    }
}

/// The trust-token countdown for a signed-in account.
pub fn trust_status(row: &AccountRow, now: SystemTime) -> Option<TrustStatus> {
    TrustStatus::compute(&row.signed_in_at, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_time_with_offsets() {
        let z = parse_mod_time("2021-03-04T05:06:07Z");
        assert_eq!(z, 1_614_834_367_000_000_000);
        assert_eq!(parse_mod_time("2021-03-04T06:06:07+01:00"), z);
        assert_eq!(parse_mod_time("2021-03-04T00:06:07-05:00"), z);
        assert_eq!(parse_mod_time("2021-03-04T05:06:07.123456789Z"), z + 123_456_789);
        assert_eq!(parse_mod_time("2021-03-04T06:06:07.5+01:00"), z + 500_000_000);
        assert_eq!(parse_mod_time("garbage"), 0);
    }
}
