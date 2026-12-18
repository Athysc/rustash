//! OneDrive through Microsoft Graph (plan §9.2): personal accounts,
//! `Files.ReadWrite.AppFolder`, so Rustash only ever sees `Apps/Rustash`.
//!
//! - Addressing by path under the app folder
//!   (`/me/drive/special/approot:/<job root>/<rel>:`). The job root is the
//!   target's `path` (relative to the app folder).
//! - Small files: one `PUT …:/content`, then `PATCH fileSystemInfo`.
//!   Larger files: an **upload session** (fragments of a multiple of
//!   320 KiB) created with `fileSystemInfo`, resumable: the session URL,
//!   confirmed bytes and the source's size/mtime are kept in SQLite
//!   (`upload_sessions`), so an interrupted run continues where it stopped
//!   if the file is unchanged.
//! - Integrity: the returned `quickXorHash` is compared with the local file;
//!   a mismatch deletes the upload so the next run retries it.
//! - Trash moves and case renames are server-side `PATCH parentReference/name`.
//! - Listing uses `delta` on the job root (falls back to walking children).
//! - Throttling / 5xx: see [`super::http`].

use super::http::{Api, Call, Resp, enc_path, http_error, parse_time_ns, rfc3339_seconds, sleep_cancellable};
use super::{Cloud, provider_of};
use rustash_auth::Provider;
use rustash_core::backend::{
    BResult, Backend, BackendError, Capabilities, EntryKind, HashKind, Health, INTERNAL_DIR, Listing, MARKER_FILE,
    Meta, RemoteEntry,
};
use rustash_core::cancel::Cancel;
use rustash_core::config::Target;
use rustash_core::hash::Hasher;
use rustash_core::model::TargetKind;
use rustash_core::names::{self, NameRules};
use rustash_core::state::{StateDb, UploadSession};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// Lazily created API client (the vault is only unlocked when needed).
#[derive(Clone)]
pub(crate) enum LazyErr {
    SignIn(String),
    Unavailable(String),
}

impl LazyErr {
    pub(crate) fn to_backend(&self) -> BackendError {
        match self {
            Self::SignIn(m) => BackendError::SignInNeeded(m.clone()),
            Self::Unavailable(m) => BackendError::Unavailable(m.clone()),
        }
    }
    pub(crate) fn health(&self) -> Health {
        match self {
            Self::SignIn(m) => Health::SignInNeeded(m.clone()),
            Self::Unavailable(m) => Health::Unavailable(m.clone()),
        }
    }
}

pub(crate) fn make_api(cloud: &Cloud, p: Provider) -> Result<Api, LazyErr> {
    match cloud.api(p) {
        Ok(a) => Ok(a),
        Err(e) if e.needs_sign_in() => Err(LazyErr::SignIn(match e {
            rustash_auth::AuthError::NotSignedIn => {
                format!(
                    "not signed in to {} (Accounts, or `rustash account login`)",
                    p.display_name()
                )
            }
            other => other.to_string(),
        })),
        Err(e) => Err(LazyErr::Unavailable(e.to_string())),
    }
}

pub(crate) fn health_from_err(e: &BackendError) -> Health {
    match e {
        BackendError::SignInNeeded(m) => Health::SignInNeeded(m.clone()),
        other => Health::Unavailable(other.to_string()),
    }
}

/// A job root in the OneDrive app folder.
pub struct OneDriveBackend {
    target_id: String,
    /// Job root relative to the app folder (no leading/trailing `/`).
    root: String,
    cloud: Arc<Cloud>,
    api: OnceLock<Result<Api, LazyErr>>,
    state: Mutex<Option<StateDb>>,
    /// Folders known to exist (full paths, lowercase).
    dirs: Mutex<HashSet<String>>,
    /// The run's Cancel ([`Backend::set_cancel`]): throttling waits and
    /// retries of every call stop on it.
    run_cancel: OnceLock<Cancel>,
}

impl std::fmt::Debug for OneDriveBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OneDriveBackend").field("root", &self.root).finish()
    }
}

fn not_found(op: &'static str, path: &str) -> BackendError {
    BackendError::io(op, path, std::io::Error::new(std::io::ErrorKind::NotFound, "not found"))
}

impl OneDriveBackend {
    /// The run's Cancel, or a fresh one outside a run.
    fn run_cancel(&self) -> Cancel {
        self.run_cancel.get().cloned().unwrap_or_default()
    }

    pub fn new(target: &Target, cloud: Arc<Cloud>) -> Self {
        debug_assert_eq!(provider_of(target.kind), Some(Provider::Microsoft));
        Self {
            target_id: target.id.clone(),
            root: target.path.trim_matches('/').to_owned(),
            cloud,
            api: OnceLock::new(),
            state: Mutex::new(None),
            dirs: Mutex::new(HashSet::new()),

            run_cancel: OnceLock::new(),
        }
    }

    fn api(&self) -> BResult<&Api> {
        self.api
            .get_or_init(|| make_api(&self.cloud, Provider::Microsoft))
            .as_ref()
            .map_err(LazyErr::to_backend)
    }

    fn with_state<T>(&self, f: impl FnOnce(&StateDb) -> T) -> Option<T> {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if g.is_none() {
            *g = self.cloud.state().ok();
        }
        g.as_ref().map(f)
    }

    fn base(&self) -> String {
        self.cloud.endpoints(Provider::Microsoft).api
    }

    fn full(&self, rel: &str) -> String {
        names::join(&self.root, rel)
    }

    /// URL of an item by full path (relative to the app folder).
    fn item_url(&self, full: &str) -> String {
        if full.is_empty() {
            format!("{}/me/drive/special/approot", self.base())
        } else {
            format!("{}/me/drive/special/approot:/{}:", self.base(), enc_path(full))
        }
    }

    fn send(&self, c: &Call<'_>, cancel: &Cancel) -> BResult<Resp> {
        self.api()?.send(c, cancel)
    }

    fn get_item(&self, full: &str, cancel: &Cancel) -> BResult<Option<Value>> {
        let r = self.send(&Call::new("GET", self.item_url(full)), cancel)?;
        match r.status {
            404 => Ok(None),
            _ if r.ok() => Ok(Some(r.json())),
            _ => Err(http_error("stat", full, &r)),
        }
    }

    fn item_entry(rel: String, v: &Value) -> RemoteEntry {
        let folder = v.get("folder").is_some_and(|f| !f.is_null());
        let mtime = v["fileSystemInfo"]["lastModifiedDateTime"]
            .as_str()
            .or_else(|| v["lastModifiedDateTime"].as_str())
            .map(parse_time_ns)
            .unwrap_or(0);
        RemoteEntry {
            rel,
            kind: if folder { EntryKind::Dir } else { EntryKind::File },
            size: if folder { 0 } else { v["size"].as_u64().unwrap_or(0) },
            mtime_ns: mtime,
        }
    }

    fn is_internal(rel: &str) -> bool {
        rel == MARKER_FILE || rel == INTERNAL_DIR || rel.starts_with(&format!("{INTERNAL_DIR}/"))
    }

    /// Follow `@odata.nextLink` pages.
    fn pages(&self, first: String, cancel: &Cancel) -> BResult<Result<Vec<Value>, Resp>> {
        let mut out = Vec::new();
        let mut url = Some(first);
        while let Some(u) = url {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let r = self.send(&Call::new("GET", u), cancel)?;
            if !r.ok() {
                return Ok(Err(r));
            }
            let v = r.json();
            if let Some(items) = v["value"].as_array() {
                out.extend(items.iter().cloned());
            }
            url = v["@odata.nextLink"].as_str().map(str::to_owned);
        }
        Ok(Ok(out))
    }

    fn children(&self, full: &str, cancel: &Cancel) -> BResult<Option<Vec<Value>>> {
        let url = format!(
            "{}/children?$top={}",
            self.item_url(full),
            self.cloud.opts.tuning.page_size
        );
        match self.pages(url, cancel)? {
            Ok(v) => Ok(Some(v)),
            Err(r) if r.status == 404 => Ok(None),
            Err(r) => Err(http_error("list", full, &r)),
        }
    }

    /// Walk children recursively (fallback when delta is not available).
    fn walk(&self, full: &str, rel: &str, out: &mut Listing, cancel: &Cancel) -> BResult<()> {
        let Some(items) = self.children(full, cancel)? else {
            return Ok(());
        };
        for v in items {
            let Some(name) = v["name"].as_str() else { continue };
            let r = names::join(rel, name);
            if Self::is_internal(&r) {
                continue;
            }
            let e = Self::item_entry(r.clone(), &v);
            let dir = e.kind == EntryKind::Dir;
            out.entries.push(e);
            if dir {
                self.walk(&names::join(full, name), &r, out, cancel)?;
            }
        }
        Ok(())
    }

    /// Delta on the job root: every descendant in a few requests.
    fn list_delta(&self, root_id: &str, cancel: &Cancel) -> BResult<Option<Listing>> {
        let url = format!(
            "{}/me/drive/items/{}/delta?$top={}",
            self.base(),
            super::http::enc_segment(root_id),
            self.cloud.opts.tuning.page_size
        );
        let items = match self.pages(url, cancel)? {
            Ok(v) => v,
            Err(r) if matches!(r.status, 400 | 403 | 405 | 501) => return Ok(None),
            Err(r) => return Err(http_error("list", &self.root, &r)),
        };
        // id -> (name, parent id, item)
        let mut by_id: HashMap<String, (String, String, &Value)> = HashMap::new();
        for v in &items {
            if v.get("deleted").is_some_and(|d| !d.is_null()) {
                continue;
            }
            let (Some(id), Some(name)) = (v["id"].as_str(), v["name"].as_str()) else {
                continue;
            };
            let parent = v["parentReference"]["id"].as_str().unwrap_or("").to_owned();
            by_id.insert(id.to_owned(), (name.to_owned(), parent, v));
        }
        let mut paths: HashMap<String, Option<String>> = HashMap::new();
        fn path_of(
            id: &str,
            root: &str,
            by_id: &HashMap<String, (String, String, &Value)>,
            memo: &mut HashMap<String, Option<String>>,
            depth: usize,
        ) -> Option<String> {
            if id == root {
                return Some(String::new());
            }
            if let Some(p) = memo.get(id) {
                return p.clone();
            }
            let r = (|| {
                if depth > 512 {
                    return None;
                }
                let (name, parent, _) = by_id.get(id)?;
                let pp = path_of(parent, root, by_id, memo, depth + 1)?;
                Some(names::join(&pp, name))
            })();
            memo.insert(id.to_owned(), r.clone());
            r
        }
        let mut out = Listing::default();
        for (id, (_, _, v)) in &by_id {
            let Some(rel) = path_of(id, root_id, &by_id, &mut paths, 0) else {
                continue;
            };
            if rel.is_empty() || Self::is_internal(&rel) {
                continue;
            }
            out.entries.push(Self::item_entry(rel, v));
        }
        out.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(Some(out))
    }

    fn mkdir_full(&self, full: &str, cancel: &Cancel) -> BResult<()> {
        let mut cur = String::new();
        for seg in full.split('/').filter(|s| !s.is_empty()) {
            let parent = cur.clone();
            cur = names::join(&cur, seg);
            let key = cur.to_lowercase();
            if self.dirs.lock().unwrap_or_else(|p| p.into_inner()).contains(&key) {
                continue;
            }
            let r = self.send(
                &Call::new("POST", format!("{}/children", self.item_url(&parent))).json(json!({
                    "name": seg,
                    "folder": {},
                    "@microsoft.graph.conflictBehavior": "fail",
                })),
                cancel,
            )?;
            match r.status {
                _ if r.ok() => {}
                409 => match self.get_item(&cur, cancel)? {
                    Some(v) if v.get("folder").is_some_and(|f| !f.is_null()) => {}
                    Some(_) => {
                        return Err(BackendError::io(
                            "mkdir",
                            cur.clone(),
                            std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file has this name"),
                        ));
                    }
                    None => return Err(http_error("mkdir", &cur, &r)),
                },
                _ => return Err(http_error("mkdir", &cur, &r)),
            }
            self.dirs.lock().unwrap_or_else(|p| p.into_inner()).insert(key);
        }
        Ok(())
    }

    fn verify_hash(&self, full: &str, item: &Value, local: &str, cancel: &Cancel) -> BResult<()> {
        let remote = item["file"]["hashes"]["quickXorHash"].as_str().unwrap_or("");
        if remote.is_empty() || remote == local {
            return Ok(());
        }
        // Do not leave a corrupt copy that looks current by size and time.
        let _ = self.send(&Call::new("DELETE", self.item_url(full)), cancel);
        Err(BackendError::Other(format!(
            "upload {full}: checksum mismatch after upload (removed; retried next run)"
        )))
    }

    fn put_simple(&self, full: &str, data: &[u8], meta: &Meta, cancel: &Cancel) -> BResult<Value> {
        let r = self.send(
            &Call::new("PUT", format!("{}/content", self.item_url(full))).bytes(data, "application/octet-stream"),
            cancel,
        )?;
        if !r.ok() {
            return Err(http_error("upload", full, &r));
        }
        self.patch_mtime(full, meta, cancel)
    }

    fn patch_mtime(&self, full: &str, meta: &Meta, cancel: &Cancel) -> BResult<Value> {
        let r = self.send(
            &Call::new("PATCH", self.item_url(full))
                .json(json!({"fileSystemInfo": {"lastModifiedDateTime": rfc3339_seconds(meta.mtime_ns)}})),
            cancel,
        )?;
        if !r.ok() {
            return Err(http_error("set time", full, &r));
        }
        Ok(r.json())
    }

    /// Upload session: create or resume, then send fragments.
    #[allow(clippy::too_many_arguments)]
    fn put_session(
        &self,
        rel: &str,
        full: &str,
        src: &Path,
        size: u64,
        meta: &Meta,
        progress: &mut dyn FnMut(u64),
        cancel: &Cancel,
    ) -> BResult<Value> {
        let api = self.api()?;
        let now = rustash_auth::oauth::now_secs() as i64;
        let io = |e| BackendError::io("read", src.display().to_string(), e);
        // Resume a stored session if the source is unchanged.
        let mut session: Option<(String, u64)> = None;
        if let Some(Some(s)) = self.with_state(|st| st.upload_session(&self.target_id, rel).ok().flatten())
            && s.src_size == size
            && s.src_mtime_ns == meta.mtime_ns
            && s.expires_at > now + 60
        {
            let r = api.send(&Call::new("GET", s.session_url.clone()).no_auth(), cancel)?;
            if r.ok()
                && let Some(next) = next_expected(&r.json())
            {
                session = Some((s.session_url, next));
            }
        }
        if session.is_none() {
            self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
            let r = api.send(
                &Call::new("POST", format!("{}/createUploadSession", self.item_url(full))).json(json!({
                    "item": {
                        "@microsoft.graph.conflictBehavior": "replace",
                        "fileSystemInfo": {"lastModifiedDateTime": rfc3339_seconds(meta.mtime_ns)},
                    }
                })),
                cancel,
            )?;
            if !r.ok() {
                return Err(http_error("upload", full, &r));
            }
            let v = r.json();
            let Some(url) = v["uploadUrl"].as_str() else {
                return Err(BackendError::Other(format!("upload {full}: no upload URL")));
            };
            let expires = v["expirationDateTime"]
                .as_str()
                .map(|s| parse_time_ns(s) / 1_000_000_000)
                .filter(|&t| t > 0)
                .unwrap_or(now + 3600);
            self.with_state(|st| {
                st.put_upload_session(
                    &self.target_id,
                    rel,
                    &UploadSession {
                        session_url: url.to_owned(),
                        expires_at: expires,
                        bytes_confirmed: 0,
                        src_size: size,
                        src_mtime_ns: meta.mtime_ns,
                    },
                )
            });
            session = Some((url.to_owned(), 0));
        }
        let (url, mut offset) = session.expect("set above");
        let mut f = std::fs::File::open(src).map_err(io)?;
        let chunk = self.cloud.opts.tuning.ms_chunk.max(320 * 1024) / (320 * 1024) * (320 * 1024);
        let mut buf = vec![0u8; chunk];
        let mut failures = 0u32;
        progress(offset);
        loop {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            if offset >= size {
                self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                return Err(BackendError::Other(format!(
                    "upload {full}: the server did not finish the upload"
                )));
            }
            f.seek(SeekFrom::Start(offset)).map_err(io)?;
            let want = chunk.min((size - offset) as usize);
            f.read_exact(&mut buf[..want]).map_err(io)?;
            let end = offset + want as u64 - 1;
            let res = api.send(
                &Call::new("PUT", url.clone())
                    .no_auth()
                    .no_retry()
                    .header("Content-Range", format!("bytes {offset}-{end}/{size}"))
                    .bytes(&buf[..want], "application/octet-stream"),
                cancel,
            );
            match res {
                Ok(r) if r.status == 200 || r.status == 201 => {
                    self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                    progress(size);
                    return Ok(r.json());
                }
                Ok(r) if r.status == 202 => {
                    failures = 0;
                    offset = next_expected(&r.json()).unwrap_or(end + 1);
                    self.with_state(|st| {
                        if let Ok(Some(mut s)) = st.upload_session(&self.target_id, rel) {
                            s.bytes_confirmed = offset;
                            let _ = st.put_upload_session(&self.target_id, rel, &s);
                        }
                    });
                    progress(offset);
                }
                Ok(r) if r.status == 404 => {
                    // Session expired or cancelled server-side: start over next time.
                    self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                    return Err(BackendError::Other(format!(
                        "upload {full}: the upload session expired"
                    )));
                }
                Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                other => {
                    // Interrupted, throttled or rejected range: ask the server where to resume.
                    failures += 1;
                    if failures > api.retry.attempts {
                        return Err(match other {
                            Ok(r) => http_error("upload", full, &r),
                            Err(e) => e,
                        });
                    }
                    let wait = match &other {
                        Ok(r) => r
                            .header("Retry-After")
                            .and_then(|v| v.trim().parse().ok())
                            .map(std::time::Duration::from_secs),
                        Err(_) => None,
                    };
                    sleep_cancellable(
                        wait.unwrap_or(api.retry.base * (1 << failures.min(10)))
                            .min(api.retry.max_delay),
                        cancel,
                    )?;
                    let st = api.send(&Call::new("GET", url.clone()).no_auth(), cancel)?;
                    if st.status == 404 {
                        self.with_state(|s| s.delete_upload_session(&self.target_id, rel));
                        return Err(BackendError::Other(format!(
                            "upload {full}: the upload session expired"
                        )));
                    }
                    if let Some(n) = next_expected(&st.json()) {
                        offset = n;
                        progress(offset);
                    }
                }
            }
        }
    }
}

/// First `nextExpectedRanges` start (`"12345-"` → 12345).
fn next_expected(v: &Value) -> Option<u64> {
    v["nextExpectedRanges"][0].as_str()?.split('-').next()?.parse().ok()
}

fn hash_file_from(src: &Path, cancel: &Cancel) -> BResult<String> {
    rustash_core::exec::hash_file_kind(src, HashKind::QuickXor, cancel)
}

impl Backend for OneDriveBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::Onedrive
    }

    fn location(&self) -> String {
        if self.root.is_empty() {
            "OneDrive/Apps/Rustash".into()
        } else {
            format!("OneDrive/Apps/Rustash/{}", self.root)
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            case_insensitive: true,
            normalizes_unicode: true,
            mtime_precision_ns: 1_000_000_000,
            hash: Some(HashKind::QuickXor),
            server_side_move: true,
            max_file_size: Some(250 * 1024 * 1024 * 1024),
            name_rules: NameRules::Windows,
            slow_metadata: false,
            put_creates_parents: false,
            parallel_mkdir: false,
            symlinks: false,
            unix_permissions: false,
            max_concurrency: Some(4),
        }
    }

    fn set_cancel(&self, cancel: &Cancel) {
        let _ = self.run_cancel.set(cancel.clone());
    }

    fn probe(&self) -> Health {
        let api = match self.api.get_or_init(|| make_api(&self.cloud, Provider::Microsoft)) {
            Ok(a) => a,
            Err(e) => return e.health(),
        };
        if let Err(e) = api.access_token() {
            return health_from_err(&e);
        }
        // Touching the app folder creates it on first use.
        match api.send(&Call::new("GET", self.item_url("")), &self.run_cancel()) {
            Ok(r) if r.ok() => Health::Ready,
            Ok(r) => health_from_err(&http_error("probe", "app folder", &r)),
            Err(e) => health_from_err(&e),
        }
    }

    fn root_exists(&self) -> BResult<bool> {
        Ok(self
            .get_item(&self.root, &self.run_cancel())?
            .is_some_and(|v| v.get("folder").is_some_and(|f| !f.is_null())))
    }

    fn create_root(&self) -> BResult<()> {
        self.mkdir_full(&self.root, &self.run_cancel())
    }

    fn read_marker(&self) -> BResult<Option<String>> {
        let full = self.full(MARKER_FILE);
        let c = self.run_cancel();
        let r = self.send(&Call::new("GET", format!("{}/content", self.item_url(&full))), &c)?;
        let r = match r.status {
            404 => return Ok(None),
            301 | 302 | 303 | 307 => {
                let Some(loc) = r.header("Location") else {
                    return Err(BackendError::Other("marker download without location".into()));
                };
                self.send(&Call::new("GET", loc.to_owned()).no_auth(), &c)?
            }
            _ => r,
        };
        if !r.ok() {
            return Err(http_error("read", &full, &r));
        }
        Ok(Some(String::from_utf8_lossy(&r.body).into_owned()))
    }

    fn write_marker(&self, contents: &str) -> BResult<()> {
        let full = self.full(MARKER_FILE);
        let r = self.send(
            &Call::new("PUT", format!("{}/content", self.item_url(&full))).bytes(contents.as_bytes(), "text/plain"),
            &self.run_cancel(),
        )?;
        if r.ok() {
            Ok(())
        } else {
            Err(http_error("write", &full, &r))
        }
    }

    fn list(&self, cancel: &Cancel) -> BResult<Listing> {
        let Some(root) = self.get_item(&self.root, cancel)? else {
            return Ok(Listing::default());
        };
        if let Some(id) = root["id"].as_str()
            && let Some(l) = self.list_delta(id, cancel)?
        {
            return Ok(l);
        }
        let mut out = Listing::default();
        self.walk(&self.root, "", &mut out, cancel)?;
        Ok(out)
    }

    fn list_dir_names(&self, rel: &str) -> BResult<Vec<String>> {
        Ok(self
            .children(&self.full(rel), &self.run_cancel())?
            .unwrap_or_default()
            .iter()
            .filter_map(|v| v["name"].as_str().map(str::to_owned))
            .collect())
    }

    fn mkdir_all(&self, rel: &str) -> BResult<()> {
        self.mkdir_full(&self.full(rel), &self.run_cancel())
    }

    fn put(&self, rel: &str, src: &Path, meta: &Meta, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()> {
        let full = self.full(rel);
        let size = std::fs::metadata(src)
            .map_err(|e| BackendError::io("stat", src.display().to_string(), e))?
            .len();
        let item = if size <= self.cloud.opts.tuning.ms_simple_max {
            let data = std::fs::read(src).map_err(|e| BackendError::io("read", src.display().to_string(), e))?;
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let mut h = Hasher::new(HashKind::QuickXor);
            h.update(&data);
            let local = h.finish();
            let item = self.put_simple(&full, &data, meta, cancel)?;
            progress(size);
            self.verify_hash(&full, &item, &local, cancel)?;
            item
        } else {
            let item = self.put_session(rel, &full, src, size, meta, progress, cancel)?;
            let local = hash_file_from(src, cancel)?;
            self.verify_hash(&full, &item, &local, cancel)?;
            item
        };
        let _ = item;
        Ok(())
    }

    fn set_meta(&self, rel: &str, meta: &Meta) -> BResult<()> {
        self.patch_mtime(&self.full(rel), meta, &self.run_cancel()).map(|_| ())
    }

    fn rename(&self, from: &str, to: &str) -> BResult<()> {
        let c = self.run_cancel();
        let (ff, ft) = (self.full(from), self.full(to));
        let item = self.get_item(&ff, &c)?.ok_or_else(|| not_found("move", &ff))?;
        let parent = self
            .get_item(names::parent(&ft), &c)?
            .ok_or_else(|| not_found("move", names::parent(&ft)))?;
        let (Some(id), Some(pid)) = (item["id"].as_str(), parent["id"].as_str()) else {
            return Err(BackendError::Other(format!("move {ff}: item without id")));
        };
        let r = self.send(
            &Call::new(
                "PATCH",
                format!("{}/me/drive/items/{}", self.base(), super::http::enc_segment(id)),
            )
            .json(json!({"parentReference": {"id": pid}, "name": names::file_name(&ft)})),
            &c,
        )?;
        if !r.ok() {
            return Err(http_error("move", &ff, &r));
        }
        let mut d = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
        let k = ff.to_lowercase();
        d.retain(|x| !names::is_within(x, &k));
        Ok(())
    }

    fn remove_all(&self, rel: &str) -> BResult<()> {
        let full = self.full(rel);
        let r = self.send(&Call::new("DELETE", self.item_url(&full)), &self.run_cancel())?;
        if !(r.ok() || r.status == 404) {
            return Err(http_error("delete", &full, &r));
        }
        let k = full.to_lowercase();
        self.dirs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|x| !names::is_within(x, &k));
        Ok(())
    }

    fn hash(&self, rel: &str, cancel: &Cancel) -> BResult<Option<String>> {
        Ok(self
            .get_item(&self.full(rel), cancel)?
            .and_then(|v| v["file"]["hashes"]["quickXorHash"].as_str().map(str::to_owned)))
    }

    fn stat(&self, rel: &str) -> BResult<Option<RemoteEntry>> {
        Ok(self
            .get_item(&self.full(rel), &self.run_cancel())?
            .map(|v| Self::item_entry(rel.to_owned(), &v)))
    }
}
