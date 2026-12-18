//! Google Drive through the Drive API v3 (plan §9.3), scope `drive.file`:
//! Rustash only sees what it created.
//!
//! - Drive is **ID-based** and allows duplicate names in a folder. Paths are
//!   resolved through a path→id cache (folder ids persisted in SQLite
//!   `remote_dirs`; every id is refreshed by the listing at the start of a
//!   job). Duplicates are reported and left alone, never guessed.
//! - The job root is the target's `path` under "My Drive" (e.g.
//!   `Rustash/Documents`), created on the first run. A root made by this
//!   run is known to be empty, so nothing below it is looked up first.
//! - Folders are created under ids from `files.generateIds`, given to
//!   their path first: a create retried after a timeout answers `409`
//!   instead of making a second folder. One creator per path at a time;
//!   different folders are created in parallel. Uploads create their parent
//!   folders; only empty folders are created separately, after the files.
//!   Writes are paced (about 3/s, `Tuning::g_writes_per_s`).
//! - Small files: one multipart upload (metadata + content). Larger files:
//!   **resumable sessions** (chunks of a multiple of 256 KiB), resumed from
//!   SQLite (`upload_sessions`) after an interruption if the source is
//!   unchanged. Existing files are updated by id (no duplicates).
//! - Integrity: `md5Checksum` is compared with the local file; a mismatch
//!   removes the upload so the next run retries it.
//! - Trash moves and renames: `files.update` with `addParents` /
//!   `removeParents`, server-side.

use super::http::{Api, Call, Resp, enc_segment, http_error, parse_time_ns, rfc3339_millis, sleep_cancellable};
use super::onedrive::{LazyErr, health_from_err, make_api};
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const FIELDS: &str = "id,name,mimeType,size,modifiedTime,md5Checksum,parents";
/// Listing requests sent at once at the start of a job.
const LIST_WORKERS: usize = 6;
/// Folders whose children one listing request asks for
/// (`'a' in parents or 'b' in parents …`). Google documents no limit on the
/// query; its front ends refuse URLs of several KB, and rclone's Drive
/// backend has grouped 50 parents per query for years. 50 Drive ids (about
/// 33 characters) make a query of about 2.5 KB, 3 KB URL-encoded.
const LIST_BATCH: usize = 50;
/// Upper bound for the parents part of one query, in characters, should
/// ids ever be longer than today.
const LIST_QUERY_BUDGET: usize = 3000;
/// Drive resumable sessions live about a week.
const SESSION_TTL_S: i64 = 6 * 24 * 3600;

#[derive(Debug, Clone)]
struct Node {
    id: String,
    folder: bool,
}

/// The id given to a folder path before it is created, and the
/// [`GDriveBackend::id_generation`] it was given in.
type Slot = Option<(String, u64)>;

/// Folder ids fetched per `files.generateIds` call.
const ID_BATCH: usize = 100;

/// A `400` on a folder create that carried an id: could the id be the
/// reason? Google documents no error reason for a rejected supplied id, so
/// any 400 qualifies unless the error names another field or parameter as
/// its `location` (e.g. `name`, `parents`, `fields`). The caller then
/// confirms by sending the same create without the id.
fn may_be_about_the_id(r: &Resp) -> bool {
    let v = r.json();
    match v["error"]["errors"][0]["location"].as_str() {
        Some(loc) => loc.eq_ignore_ascii_case("id"),
        None => true,
    }
}

/// A job root in Google Drive.
pub struct GDriveBackend {
    target_id: String,
    /// Job root under My Drive (no leading/trailing `/`).
    root: String,
    cloud: Arc<Cloud>,
    api: OnceLock<Result<Api, LazyErr>>,
    state: Mutex<Option<StateDb>>,
    /// rel (job-root relative, `""` = root) → node.
    ids: Mutex<HashMap<String, Node>>,
    /// One slot per folder path being created (`""` = the job root, `/a/b` =
    /// a segment of the root's own path under My Drive): the folder id given
    /// to that path before it is created ([`Slot`]). Drive allows duplicate
    /// names, but not duplicate ids: a create retried after a lost reply, or
    /// sent again by another worker, answers `409` instead of making a
    /// second folder. Holding the slot also keeps the other workers from
    /// sending that same create in vain (each one would cost a write).
    /// Different folders (siblings) are created at the same time.
    folder_slots: Mutex<HashMap<String, Arc<Mutex<Slot>>>>,
    /// Unused ids from `files.generateIds`.
    id_pool: Mutex<Vec<String>>,
    /// `files.generateIds` was refused, or Drive rejected a supplied folder
    /// id ([`Self::create_folder`]): for the rest of the run, folders are
    /// created without ids (still one creator per path, through the slots).
    no_generated_ids: std::sync::atomic::AtomicBool,
    /// Bumped whenever cached paths are dropped ([`Self::forget`],
    /// [`Self::invalidate_all`]): ids given out before no longer apply.
    id_generation: AtomicU64,
    /// After a complete listing of the job root ([`Backend::list`]): the
    /// paths it could not vouch for (names shared by several items, folders
    /// not descended into). Any other path missing from `ids` does not
    /// exist, so no lookup request is needed before creating it.
    listed: Mutex<Option<HashSet<String>>>,
    /// The run's Cancel ([`Backend::set_cancel`]): throttling waits and
    /// retries of every call stop on it.
    run_cancel: OnceLock<Cancel>,
}

impl std::fmt::Debug for GDriveBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GDriveBackend").field("root", &self.root).finish()
    }
}

fn not_found(op: &'static str, path: &str) -> BackendError {
    BackendError::io(op, path, std::io::Error::new(std::io::ErrorKind::NotFound, "not found"))
}

/// Escape a name for a Drive query string literal.
pub fn q_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn is_folder(v: &Value) -> bool {
    v["mimeType"].as_str() == Some(FOLDER_MIME)
}

fn boundary() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("rustash-{:x}-{:x}", t, N.fetch_add(1, Ordering::Relaxed))
}

/// `f` over `items` on up to `workers` threads; results in `items`' order.
fn par_map<T: Sync, R: Send>(items: &[T], workers: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.len() <= 1 || workers <= 1 {
        return items.iter().map(&f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..workers.min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(item) = items.get(i) else { break };
                    *slots[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(f(item));
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .expect("every item ran")
        })
        .collect()
}

/// Split a level's folders into listing batches: at most [`LIST_BATCH`]
/// folders, and at most [`LIST_QUERY_BUDGET`] characters of query, each.
fn list_batches(level: &[(String, String)]) -> Vec<&[(String, String)]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut len = 0;
    for (i, (id, _)) in level.iter().enumerate() {
        let clause = id.len() + " in parents or ''".len();
        if i > start && (i - start == LIST_BATCH || len + clause > LIST_QUERY_BUDGET) {
            out.push(&level[start..i]);
            start = i;
            len = 0;
        }
        len += clause;
    }
    if start < level.len() {
        out.push(&level[start..]);
    }
    out
}

fn multipart_body(meta: &Value, data: &[u8], boundary: &str) -> Vec<u8> {
    let mut b = Vec::with_capacity(data.len() + 512);
    b.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n").as_bytes());
    b.extend_from_slice(&serde_json::to_vec(meta).unwrap_or_default());
    b.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
    b.extend_from_slice(data);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

/// `Range: bytes=0-N` → next offset `N+1`; no header → 0.
fn range_next(r: &Resp) -> u64 {
    r.header("Range")
        .and_then(|v| v.trim().strip_prefix("bytes=0-"))
        .and_then(|n| n.parse::<u64>().ok())
        .map_or(0, |n| n + 1)
}

impl GDriveBackend {
    /// The run's Cancel, or a fresh one outside a run.
    fn run_cancel(&self) -> Cancel {
        self.run_cancel.get().cloned().unwrap_or_default()
    }

    pub fn new(target: &Target, cloud: Arc<Cloud>) -> Self {
        debug_assert_eq!(provider_of(target.kind), Some(Provider::Google));
        Self {
            target_id: target.id.clone(),
            root: target.path.trim_matches('/').to_owned(),
            cloud,
            api: OnceLock::new(),
            state: Mutex::new(None),
            ids: Mutex::new(HashMap::new()),
            folder_slots: Mutex::new(HashMap::new()),
            id_pool: Mutex::new(Vec::new()),
            no_generated_ids: std::sync::atomic::AtomicBool::new(false),
            id_generation: AtomicU64::new(0),
            listed: Mutex::new(None),
            run_cancel: OnceLock::new(),
        }
    }

    fn api(&self) -> BResult<&Api> {
        self.api
            .get_or_init(|| make_api(&self.cloud, Provider::Google))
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

    fn ep(&self) -> rustash_auth::Endpoints {
        self.cloud.endpoints(Provider::Google)
    }

    fn send(&self, c: &Call<'_>, cancel: &Cancel) -> BResult<Resp> {
        self.api()?.send(c, cancel)
    }

    fn cached(&self, rel: &str) -> Option<Node> {
        self.ids.lock().unwrap_or_else(|p| p.into_inner()).get(rel).cloned()
    }

    fn remember(&self, rel: &str, n: Node) {
        if n.folder {
            self.with_state(|s| s.set_remote_dir(&self.target_id, rel, &n.id));
        }
        self.ids
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(rel.to_owned(), n);
    }

    fn forget(&self, rel: &str) {
        self.ids
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|k, _| !names::is_within(k, rel));
        self.with_state(|s| s.forget_remote_dirs(&self.target_id, rel));
        // A path created again (after a move or delete) needs a new id.
        self.id_generation.fetch_add(1, Ordering::SeqCst);
    }

    /// After a 404 on a cached id: drop every cached id (they are re-read).
    fn invalidate_all(&self) {
        self.ids.lock().unwrap_or_else(|p| p.into_inner()).clear();
        *self.listed.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.with_state(|s| s.forget_remote_dirs(&self.target_id, ""));
        self.id_generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Children of a folder (all pages).
    fn list_children(&self, folder_id: &str, extra: &str, cancel: &Cancel) -> BResult<Vec<Value>> {
        self.list_query(
            &format!("'{}' in parents", q_escape(folder_id)),
            folder_id,
            extra,
            cancel,
        )
    }

    /// Children of several folders in one query (all pages), by parent id.
    /// Under `drive.file` each item has one parent; an item whose parent is
    /// not among `folder_ids` is ignored.
    fn list_children_of(&self, folder_ids: &[&str], cancel: &Cancel) -> BResult<HashMap<String, Vec<Value>>> {
        let parents = folder_ids
            .iter()
            .map(|id| format!("'{}' in parents", q_escape(id)))
            .collect::<Vec<_>>()
            .join(" or ");
        let parents = if folder_ids.len() > 1 {
            format!("({parents})")
        } else {
            parents
        };
        let first = folder_ids.first().copied().unwrap_or_default();
        let mut by_parent: HashMap<String, Vec<Value>> = HashMap::new();
        for v in self.list_query(&parents, first, "", cancel)? {
            let parent = v["parents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|p| folder_ids.contains(p));
            if let Some(p) = parent {
                by_parent.entry(p.to_owned()).or_default().push(v);
            }
        }
        Ok(by_parent)
    }

    /// Items matching `parents` (a `… in parents` clause), not trashed, all pages.
    /// `folder_id` names the folder (or first folder) in errors.
    fn list_query(&self, parents: &str, folder_id: &str, extra: &str, cancel: &Cancel) -> BResult<Vec<Value>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let q = format!("{parents} and trashed = false{extra}");
            let mut url =
                url::Url::parse(&format!("{}/files", self.ep().api)).map_err(|e| BackendError::Other(e.to_string()))?;
            url.query_pairs_mut()
                .append_pair("q", &q)
                .append_pair("pageSize", &self.cloud.opts.tuning.page_size.to_string())
                .append_pair("fields", &format!("nextPageToken,files({FIELDS})"))
                .append_pair("spaces", "drive");
            if let Some(t) = &token {
                url.query_pairs_mut().append_pair("pageToken", t);
            }
            let r = self.send(&Call::new("GET", url.to_string()), cancel)?;
            if r.status == 404 {
                self.invalidate_all();
                return Err(not_found("list", folder_id));
            }
            if !r.ok() {
                return Err(http_error("list", folder_id, &r));
            }
            let v = r.json();
            if let Some(f) = v["files"].as_array() {
                out.extend(f.iter().cloned());
            }
            token = v["nextPageToken"].as_str().map(str::to_owned);
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    /// The single child named exactly `name`; duplicates are an error.
    fn find_child(&self, parent_id: &str, name: &str, cancel: &Cancel) -> BResult<Option<Value>> {
        let extra = format!(" and name = '{}'", q_escape(name));
        let hits: Vec<Value> = self
            .list_children(parent_id, &extra, cancel)?
            .into_iter()
            .filter(|v| v["name"].as_str() == Some(name))
            .collect();
        match hits.len() {
            0 => Ok(None),
            1 => Ok(hits.into_iter().next()),
            n => Err(BackendError::Other(format!(
                "Google Drive holds {n} items named {name:?} in the same folder; Rustash leaves duplicates alone"
            ))),
        }
    }

    /// An unused id from `files.generateIds` (fetched [`ID_BATCH`] at a
    /// time), or `None` where Drive refuses to generate ids.
    fn take_id(&self, cancel: &Cancel) -> BResult<Option<String>> {
        if self.no_generated_ids.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let mut pool = self.id_pool.lock().unwrap_or_else(|p| p.into_inner());
        if pool.is_empty() {
            let url = format!(
                "{}/files/generateIds?count={ID_BATCH}&space=drive&type=files",
                self.ep().api
            );
            let r = self.send(&Call::new("GET", url), cancel)?;
            if !r.ok() {
                if (400..500).contains(&r.status) && r.status != 401 {
                    // Not throttling (retried by `send`): Drive will not give ids.
                    tracing::warn!(
                        "Google Drive did not generate ids (HTTP {}); creating folders without",
                        r.status
                    );
                    self.no_generated_ids.store(true, Ordering::SeqCst);
                    return Ok(None);
                }
                return Err(http_error("mkdir", "generated ids", &r));
            }
            pool.extend(
                r.json()["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_owned)),
            );
        }
        Ok(pool.pop())
    }

    /// The slot of a folder path (see `folder_slots`).
    fn folder_slot(&self, key: &str) -> Arc<Mutex<Slot>> {
        self.folder_slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    /// Create folder `name` in `parent_id` under the id its path was given
    /// (`slot`, held locked by the caller; an id is given first if there is
    /// none). Idempotent: retried after a timeout or a `5xx`, the same id is
    /// sent again, and `409` (the first try did create it) counts as done
    /// once the folder is confirmed to be that one.
    fn create_folder(&self, parent_id: &str, name: &str, slot: &mut Slot, cancel: &Cancel) -> BResult<String> {
        let generation = self.id_generation.load(Ordering::SeqCst);
        if self.no_generated_ids.load(Ordering::SeqCst) {
            // Ids were switched off (possibly while this path held one).
            *slot = None;
        } else if slot.as_ref().is_none_or(|(_, g)| *g != generation) {
            *slot = self.take_id(cancel)?.map(|id| (id, generation));
        }
        let body = json!({
            "name": name,
            "mimeType": FOLDER_MIME,
            "parents": [parent_id],
        });
        let post = |id: Option<&str>| {
            let mut b = body.clone();
            if let Some(id) = id {
                b["id"] = json!(id);
            }
            self.send(
                &Call::new("POST", format!("{}/files?fields=id", self.ep().api)).json(b),
                cancel,
            )
        };
        let mut r = post(slot.as_ref().map(|(id, _)| id.as_str()))?;
        if r.status == 400 && slot.is_some() && may_be_about_the_id(&r) {
            // Maybe Drive does not accept this supplied id. Only a 400 can
            // mean that (a used id is a 409), and the same create without
            // the id tells for sure: if it succeeds, the id was the problem;
            // if it fails too, the 400 was about something else and ids stay
            // on. Nothing was created by the rejected request, and this path
            // is still held (slot lock), so this cannot make a duplicate.
            let plain = post(None)?;
            if plain.ok() {
                *slot = None;
                if !self.no_generated_ids.swap(true, Ordering::SeqCst) {
                    let (reason, msg) = r.error_reason();
                    tracing::warn!(
                        "Google Drive rejected a pre-generated folder id (HTTP 400 {reason}: {msg}); \
                         creating folders without ids for the rest of this run"
                    );
                }
                self.id_pool.lock().unwrap_or_else(|p| p.into_inner()).clear();
            }
            r = plain;
        }
        if r.status == 409
            && let Some((id, _)) = slot.clone()
        {
            let v = self.get_meta(&id, cancel)?.unwrap_or_default();
            let ours = is_folder(&v)
                && v["trashed"].as_bool() != Some(true)
                && v["name"].as_str() == Some(name)
                && v["parents"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|x| x == parent_id));
            if ours {
                return Ok(id);
            }
            // The id is taken by something else: the next try gets a new one.
            *slot = None;
            return Err(BackendError::Other(format!(
                "mkdir {name}: Google Drive already uses the folder id given to it; retried next run"
            )));
        }
        if !r.ok() {
            return Err(http_error("mkdir", name, &r));
        }
        r.json()["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| BackendError::Other("mkdir: no id returned".into()))
    }

    /// Create a segment of the job root's own path (`prefix` under My Drive).
    fn create_root_segment(&self, parent_id: &str, prefix: &str, seg: &str, cancel: &Cancel) -> BResult<String> {
        let slot = self.folder_slot(&format!("/{prefix}"));
        let mut slot = slot.lock().unwrap_or_else(|p| p.into_inner());
        self.create_folder(parent_id, seg, &mut slot, cancel)
    }

    /// Id of the job root; created along with missing parents if `create`.
    fn root_id(&self, create: bool, cancel: &Cancel) -> BResult<Option<String>> {
        if let Some(n) = self.cached("") {
            return Ok(Some(n.id));
        }
        if let Some(Some(id)) = self.with_state(|s| s.remote_dir(&self.target_id, "").ok().flatten()) {
            let r = self.send(
                &Call::new(
                    "GET",
                    format!(
                        "{}/files/{}?fields=id,mimeType,trashed",
                        self.ep().api,
                        enc_segment(&id)
                    ),
                ),
                cancel,
            )?;
            let v = r.json();
            if r.ok() && is_folder(&v) && v["trashed"].as_bool() != Some(true) {
                self.ids.lock().unwrap_or_else(|p| p.into_inner()).insert(
                    String::new(),
                    Node {
                        id: id.clone(),
                        folder: true,
                    },
                );
                return Ok(Some(id));
            }
            self.invalidate_all();
        }
        let mut cur = "root".to_owned();
        let mut prefix = String::new();
        let mut created = false;
        for seg in self.root.split('/').filter(|s| !s.is_empty()) {
            prefix = names::join(&prefix, seg);
            if created {
                // Inside a folder made just now: nothing to look up.
                cur = self.create_root_segment(&cur, &prefix, seg, cancel)?;
                continue;
            }
            cur = match self.find_child(&cur, seg, cancel)? {
                Some(v) if is_folder(&v) => v["id"].as_str().unwrap_or_default().to_owned(),
                Some(_) => {
                    return Err(BackendError::io(
                        "mkdir",
                        seg,
                        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file has this name"),
                    ));
                }
                None if create => {
                    created = true;
                    self.create_root_segment(&cur, &prefix, seg, cancel)?
                }
                None => return Ok(None),
            };
        }
        if created {
            // This run made the job root, so it is empty: like after a complete
            // listing, any path not cached does not exist, and new folders and
            // files need no lookup first. (A root found existing, made by
            // another run or machine, is listed or looked up as before.)
            self.ids.lock().unwrap_or_else(|p| p.into_inner()).clear();
            self.with_state(|s| s.forget_remote_dirs(&self.target_id, ""));
            *self.listed.lock().unwrap_or_else(|p| p.into_inner()) = Some(HashSet::new());
        }
        self.remember(
            "",
            Node {
                id: cur.clone(),
                folder: true,
            },
        );
        Ok(Some(cur))
    }

    /// Resolve a job-relative path.
    fn resolve(&self, rel: &str, cancel: &Cancel) -> BResult<Option<Node>> {
        if rel.is_empty() {
            return Ok(self.root_id(false, cancel)?.map(|id| Node { id, folder: true }));
        }
        if let Some(n) = self.cached(rel) {
            return Ok(Some(n));
        }
        if self.known_absent(rel) {
            return Ok(None);
        }
        let Some(parent) = self.resolve(names::parent(rel), cancel)? else {
            return Ok(None);
        };
        if !parent.folder {
            return Ok(None);
        }
        let Some(v) = self.find_child(&parent.id, names::file_name(rel), cancel)? else {
            return Ok(None);
        };
        let n = Node {
            id: v["id"].as_str().unwrap_or_default().to_owned(),
            folder: is_folder(&v),
        };
        self.remember(rel, n.clone());
        Ok(Some(n))
    }

    /// `rel` is not in Drive: the job root was listed completely this run
    /// and `rel` was not in it (nor created since, or it would be cached).
    fn known_absent(&self, rel: &str) -> bool {
        self.listed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|unsure| !unsure.iter().any(|u| names::is_within(rel, u)))
    }

    fn get_meta(&self, id: &str, cancel: &Cancel) -> BResult<Option<Value>> {
        let r = self.send(
            &Call::new(
                "GET",
                format!("{}/files/{}?fields={FIELDS}", self.ep().api, enc_segment(id)),
            ),
            cancel,
        )?;
        match r.status {
            404 => {
                self.invalidate_all();
                Ok(None)
            }
            _ if r.ok() => Ok(Some(r.json())),
            _ => Err(http_error("stat", id, &r)),
        }
    }

    fn entry(rel: String, v: &Value) -> RemoteEntry {
        let folder = is_folder(v);
        RemoteEntry {
            rel,
            kind: if folder { EntryKind::Dir } else { EntryKind::File },
            size: if folder {
                0
            } else {
                v["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0)
            },
            mtime_ns: v["modifiedTime"].as_str().map(parse_time_ns).unwrap_or(0),
        }
    }

    /// Id of the job root, created if missing (one caller at a time).
    fn ensure_root(&self, cancel: &Cancel) -> BResult<String> {
        if let Some(n) = self.cached("") {
            return Ok(n.id);
        }
        let slot = self.folder_slot("");
        let _one_at_a_time = slot.lock().unwrap_or_else(|p| p.into_inner());
        self.root_id(true, cancel)?
            .ok_or_else(|| BackendError::Other("cannot create the destination folder".into()))
    }

    /// Id of the folder `rel`, created along with missing parents. Safe to
    /// call from several threads: each folder is created under the id given
    /// to its path (see `folder_slots`), so it is made once even when a
    /// reply is lost, while different folders are made in parallel. Folders
    /// already known take no lock at all.
    fn mkdir_rel(&self, rel: &str, cancel: &Cancel) -> BResult<String> {
        if let Some(n) = self.cached(rel).filter(|n| n.folder) {
            return Ok(n.id);
        }
        let mut cur_id = self.ensure_root(cancel)?;
        let mut cur = String::new();
        for seg in rel.split('/').filter(|s| !s.is_empty()) {
            cur = names::join(&cur, seg);
            if let Some(n) = self.cached(&cur).filter(|n| n.folder) {
                cur_id = n.id;
                continue;
            }
            let slot = self.folder_slot(&cur);
            let mut slot = slot.lock().unwrap_or_else(|p| p.into_inner());
            cur_id = match self.resolve(&cur, cancel)? {
                Some(n) if n.folder => n.id,
                Some(_) => {
                    return Err(BackendError::io(
                        "mkdir",
                        cur.clone(),
                        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file has this name"),
                    ));
                }
                None => {
                    let id = self.create_folder(&cur_id, seg, &mut slot, cancel)?;
                    self.remember(
                        &cur,
                        Node {
                            id: id.clone(),
                            folder: true,
                        },
                    );
                    id
                }
            };
        }
        Ok(cur_id)
    }

    fn verify_md5(&self, rel: &str, item: &Value, local: &str, cancel: &Cancel) -> BResult<()> {
        let remote = item["md5Checksum"].as_str().unwrap_or("");
        if remote.is_empty() || remote.eq_ignore_ascii_case(local) {
            return Ok(());
        }
        if let Some(id) = item["id"].as_str() {
            let _ = self.send(
                &Call::new("DELETE", format!("{}/files/{}", self.ep().api, enc_segment(id))),
                cancel,
            );
        }
        self.forget(rel);
        Err(BackendError::Other(format!(
            "upload {rel}: checksum mismatch after upload (removed; retried next run)"
        )))
    }

    fn upload_multipart(
        &self,
        rel: &str,
        existing: Option<&str>,
        parent_id: &str,
        data: &[u8],
        meta: &Meta,
        cancel: &Cancel,
    ) -> BResult<Value> {
        let ep = self.ep();
        let (method, url, md) = match existing {
            Some(id) => (
                "PATCH",
                format!(
                    "{}/files/{}?uploadType=multipart&fields={FIELDS}",
                    ep.upload,
                    enc_segment(id)
                ),
                json!({"modifiedTime": rfc3339_millis(meta.mtime_ns)}),
            ),
            None => (
                "POST",
                format!("{}/files?uploadType=multipart&fields={FIELDS}", ep.upload),
                json!({"name": names::file_name(rel), "parents": [parent_id], "modifiedTime": rfc3339_millis(meta.mtime_ns)}),
            ),
        };
        let b = boundary();
        let body = multipart_body(&md, data, &b);
        let ct = format!("multipart/related; boundary={b}");
        let r = self.send(&Call::new(method, url).bytes(&body, &ct), cancel)?;
        if !r.ok() {
            if r.status == 404 {
                self.invalidate_all();
            }
            return Err(http_error("upload", rel, &r));
        }
        Ok(r.json())
    }

    #[allow(clippy::too_many_arguments)]
    fn upload_resumable(
        &self,
        rel: &str,
        existing: Option<&str>,
        parent_id: &str,
        src: &Path,
        size: u64,
        meta: &Meta,
        progress: &mut dyn FnMut(u64),
        cancel: &Cancel,
    ) -> BResult<Value> {
        let api = self.api()?;
        let ep = self.ep();
        let now = rustash_auth::oauth::now_secs() as i64;
        let io = |e| BackendError::io("read", src.display().to_string(), e);
        let status_query = |url: &str| {
            api.send(
                &Call::new("PUT", url.to_owned())
                    .no_auth()
                    .header("Content-Range", format!("bytes */{size}")),
                cancel,
            )
        };
        let mut session: Option<(String, u64)> = None;
        if let Some(Some(s)) = self.with_state(|st| st.upload_session(&self.target_id, rel).ok().flatten())
            && s.src_size == size
            && s.src_mtime_ns == meta.mtime_ns
            && s.expires_at > now + 60
        {
            let r = status_query(&s.session_url)?;
            if r.status == 200 || r.status == 201 {
                self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                return Ok(r.json());
            }
            if r.status == 308 {
                session = Some((s.session_url, range_next(&r)));
            }
        }
        if session.is_none() {
            self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
            let (method, url, md) = match existing {
                Some(id) => (
                    "PATCH",
                    format!(
                        "{}/files/{}?uploadType=resumable&fields={FIELDS}",
                        ep.upload,
                        enc_segment(id)
                    ),
                    json!({"modifiedTime": rfc3339_millis(meta.mtime_ns)}),
                ),
                None => (
                    "POST",
                    format!("{}/files?uploadType=resumable&fields={FIELDS}", ep.upload),
                    json!({"name": names::file_name(rel), "parents": [parent_id], "modifiedTime": rfc3339_millis(meta.mtime_ns)}),
                ),
            };
            let r = api.send(
                &Call::new(method, url)
                    .json(md)
                    .header("X-Upload-Content-Length", size.to_string())
                    .header("X-Upload-Content-Type", "application/octet-stream"),
                cancel,
            )?;
            if !r.ok() {
                if r.status == 404 {
                    self.invalidate_all();
                }
                return Err(http_error("upload", rel, &r));
            }
            let Some(loc) = r.header("Location").map(str::to_owned) else {
                return Err(BackendError::Other(format!("upload {rel}: no session location")));
            };
            self.with_state(|st| {
                st.put_upload_session(
                    &self.target_id,
                    rel,
                    &UploadSession {
                        session_url: loc.clone(),
                        expires_at: now + SESSION_TTL_S,
                        bytes_confirmed: 0,
                        src_size: size,
                        src_mtime_ns: meta.mtime_ns,
                    },
                )
            });
            session = Some((loc, 0));
        }
        let (url, mut offset) = session.expect("set above");
        let chunk = self.cloud.opts.tuning.g_chunk.max(256 * 1024) / (256 * 1024) * (256 * 1024);
        let mut f = std::fs::File::open(src).map_err(io)?;
        // No bigger than the file: a 6 MB upload needs no 32 MiB buffer.
        let mut buf = vec![0u8; chunk.min(usize::try_from(size).unwrap_or(chunk))];
        let mut failures = 0u32;
        progress(offset);
        loop {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            if offset >= size {
                // All bytes are there but the session did not finish: ask once more.
                let r = status_query(&url)?;
                if r.status == 200 || r.status == 201 {
                    self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                    return Ok(r.json());
                }
                self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                return Err(BackendError::Other(format!(
                    "upload {rel}: the server did not finish the upload"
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
                Ok(r) if r.status == 308 => {
                    failures = 0;
                    offset = range_next(&r);
                    self.with_state(|st| {
                        if let Ok(Some(mut s)) = st.upload_session(&self.target_id, rel) {
                            s.bytes_confirmed = offset;
                            let _ = st.put_upload_session(&self.target_id, rel, &s);
                        }
                    });
                    progress(offset);
                }
                Ok(r) if r.status == 404 || r.status == 410 => {
                    self.with_state(|st| st.delete_upload_session(&self.target_id, rel));
                    return Err(BackendError::Other(format!("upload {rel}: the upload session expired")));
                }
                Err(BackendError::Cancelled) => return Err(BackendError::Cancelled),
                other => {
                    failures += 1;
                    if failures > api.retry.attempts {
                        return Err(match other {
                            Ok(r) => http_error("upload", rel, &r),
                            Err(e) => e,
                        });
                    }
                    sleep_cancellable(
                        (api.retry.base * (1 << failures.min(10))).min(api.retry.max_delay),
                        cancel,
                    )?;
                    let st = status_query(&url)?;
                    match st.status {
                        200 | 201 => {
                            self.with_state(|s| s.delete_upload_session(&self.target_id, rel));
                            progress(size);
                            return Ok(st.json());
                        }
                        308 => {
                            offset = range_next(&st);
                            progress(offset);
                        }
                        404 | 410 => {
                            self.with_state(|s| s.delete_upload_session(&self.target_id, rel));
                            return Err(BackendError::Other(format!("upload {rel}: the upload session expired")));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn download(&self, id: &str, cancel: &Cancel) -> BResult<Vec<u8>> {
        let r = self.send(
            &Call::new("GET", format!("{}/files/{}?alt=media", self.ep().api, enc_segment(id))),
            cancel,
        )?;
        if !r.ok() {
            return Err(http_error("read", id, &r));
        }
        Ok(r.body)
    }
}

impl Backend for GDriveBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::Gdrive
    }

    fn location(&self) -> String {
        format!("Google Drive/{}", self.root)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            case_insensitive: false,
            normalizes_unicode: false,
            mtime_precision_ns: 1_000_000,
            hash: Some(HashKind::Md5),
            server_side_move: true,
            max_file_size: Some(5 * 1024 * 1024 * 1024 * 1024),
            name_rules: NameRules::Posix,
            slow_metadata: false,
            // `put` creates the parent folders (`mkdir_rel`), and folders can
            // be created in parallel (per-path locks): files start uploading
            // at once, and only empty folders are created separately.
            put_creates_parents: true,
            parallel_mkdir: true,
            symlinks: false,
            unix_permissions: false,
            // The upper bound; the number used comes from the config
            // (`Config::concurrency_for`, default 8).
            max_concurrency: Some(rustash_core::config::GDRIVE_CONCURRENCY_MAX),
        }
    }

    fn set_cancel(&self, cancel: &Cancel) {
        let _ = self.run_cancel.set(cancel.clone());
    }

    fn probe(&self) -> Health {
        let api = match self.api.get_or_init(|| make_api(&self.cloud, Provider::Google)) {
            Ok(a) => a,
            Err(e) => return e.health(),
        };
        if let Err(e) = api.access_token() {
            return health_from_err(&e);
        }
        match api.send(
            &Call::new("GET", format!("{}/about?fields=user(emailAddress)", self.ep().api)),
            &self.run_cancel(),
        ) {
            Ok(r) if r.ok() => Health::Ready,
            Ok(r) => health_from_err(&http_error("probe", "Google Drive", &r)),
            Err(e) => health_from_err(&e),
        }
    }

    fn root_exists(&self) -> BResult<bool> {
        Ok(self.root_id(false, &self.run_cancel())?.is_some())
    }

    fn create_root(&self) -> BResult<()> {
        self.ensure_root(&self.run_cancel()).map(|_| ())
    }

    fn read_marker(&self) -> BResult<Option<String>> {
        let c = self.run_cancel();
        match self.resolve(MARKER_FILE, &c)? {
            Some(n) if !n.folder => Ok(Some(String::from_utf8_lossy(&self.download(&n.id, &c)?).into_owned())),
            _ => Ok(None),
        }
    }

    fn write_marker(&self, contents: &str) -> BResult<()> {
        let c = self.run_cancel();
        let root = self.ensure_root(&c)?;
        let existing = self.resolve(MARKER_FILE, &c)?.filter(|n| !n.folder);
        let meta = Meta {
            mtime_ns: rustash_core::scan::system_time_ns(std::time::SystemTime::now()),
            mode: None,
            readonly: false,
        };
        let v = self.upload_multipart(
            MARKER_FILE,
            existing.as_ref().map(|n| n.id.as_str()),
            &root,
            contents.as_bytes(),
            &meta,
            &c,
        )?;
        if let Some(id) = v["id"].as_str() {
            self.remember(
                MARKER_FILE,
                Node {
                    id: id.to_owned(),
                    folder: false,
                },
            );
        }
        Ok(())
    }

    fn list(&self, cancel: &Cancel) -> BResult<Listing> {
        let mut out = Listing::default();
        *self.listed.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let Some(root) = self.root_id(false, cancel)? else {
            return Ok(out);
        };
        {
            let mut ids = self.ids.lock().unwrap_or_else(|p| p.into_inner());
            ids.clear();
            ids.insert(
                String::new(),
                Node {
                    id: root.clone(),
                    folder: true,
                },
            );
        }
        // Paths this listing cannot vouch for (see `listed`).
        let mut unsure: HashSet<String> = HashSet::new();
        // Level by level: the folders of a level are listed in batches of up
        // to LIST_BATCH folders per request, the batches in parallel (it used
        // to take one request per folder on every run).
        let mut level = vec![(root, String::new())];
        while !level.is_empty() {
            let batches = list_batches(&level);
            let listed = par_map(&batches, LIST_WORKERS, |b| {
                let ids: Vec<&str> = b.iter().map(|(id, _)| id.as_str()).collect();
                self.list_children_of(&ids, cancel)
            });
            let mut kids_of: HashMap<String, Vec<Value>> = HashMap::new();
            for batch in listed {
                kids_of.extend(batch?);
            }
            let mut next = Vec::new();
            for (id, rel) in &level {
                let kids = kids_of.remove(id).unwrap_or_default();
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for v in &kids {
                    if let Some(n) = v["name"].as_str() {
                        *counts.entry(n).or_default() += 1;
                    }
                }
                for v in &kids {
                    let (Some(name), Some(kid)) = (v["name"].as_str(), v["id"].as_str()) else {
                        continue;
                    };
                    let r = names::join(rel, name);
                    let internal = rel.is_empty() && (name == MARKER_FILE || name == INTERNAL_DIR);
                    if counts[name] > 1 {
                        if !internal {
                            out.errors.push((
                                r.clone(),
                                format!("{} items share this name in Google Drive; left alone", counts[name]),
                            ));
                        }
                        unsure.insert(r);
                        continue;
                    }
                    let folder = is_folder(v);
                    let mime = v["mimeType"].as_str().unwrap_or("");
                    self.remember(
                        &r,
                        Node {
                            id: kid.to_owned(),
                            folder,
                        },
                    );
                    if internal {
                        // Rustash's own folder is not listed further.
                        unsure.insert(r);
                        continue;
                    }
                    if !folder && mime.starts_with("application/vnd.google-apps.") {
                        out.errors
                            .push((r, "a Google Docs file; Rustash leaves it alone".into()));
                        continue;
                    }
                    out.entries.push(Self::entry(r.clone(), v));
                    if folder {
                        next.push((kid.to_owned(), r));
                    }
                }
            }
            level = next;
        }
        *self.listed.lock().unwrap_or_else(|p| p.into_inner()) = Some(unsure);
        out.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(out)
    }

    fn list_dir_names(&self, rel: &str) -> BResult<Vec<String>> {
        let c = self.run_cancel();
        let Some(n) = self.resolve(rel, &c)? else {
            return Ok(Vec::new());
        };
        if !n.folder {
            return Ok(Vec::new());
        }
        let kids = self.list_children(&n.id, "", &c)?;
        for v in &kids {
            if let (Some(name), Some(id)) = (v["name"].as_str(), v["id"].as_str()) {
                self.remember(
                    &names::join(rel, name),
                    Node {
                        id: id.to_owned(),
                        folder: is_folder(v),
                    },
                );
            }
        }
        Ok(kids
            .iter()
            .filter_map(|v| v["name"].as_str().map(str::to_owned))
            .collect())
    }

    fn mkdir_all(&self, rel: &str) -> BResult<()> {
        self.mkdir_rel(rel, &self.run_cancel()).map(|_| ())
    }

    fn put(&self, rel: &str, src: &Path, meta: &Meta, progress: &mut dyn FnMut(u64), cancel: &Cancel) -> BResult<()> {
        let size = std::fs::metadata(src)
            .map_err(|e| BackendError::io("stat", src.display().to_string(), e))?
            .len();
        let parent_id = self.mkdir_rel(names::parent(rel), cancel)?;
        let existing = match self.resolve(rel, cancel)? {
            Some(n) if n.folder => {
                return Err(BackendError::io(
                    "upload",
                    rel,
                    std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a folder has this name"),
                ));
            }
            other => other.map(|n| n.id),
        };
        let (item, local) = if size <= self.cloud.opts.tuning.g_simple_max {
            let data = std::fs::read(src).map_err(|e| BackendError::io("read", src.display().to_string(), e))?;
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let mut h = Hasher::new(HashKind::Md5);
            h.update(&data);
            let item = self.upload_multipart(rel, existing.as_deref(), &parent_id, &data, meta, cancel)?;
            progress(size);
            (item, h.finish())
        } else {
            let item =
                self.upload_resumable(rel, existing.as_deref(), &parent_id, src, size, meta, progress, cancel)?;
            (item, rustash_core::exec::hash_file_kind(src, HashKind::Md5, cancel)?)
        };
        if let Some(id) = item["id"].as_str() {
            self.remember(
                rel,
                Node {
                    id: id.to_owned(),
                    folder: false,
                },
            );
        }
        self.verify_md5(rel, &item, &local, cancel)
    }

    fn set_meta(&self, rel: &str, meta: &Meta) -> BResult<()> {
        let c = self.run_cancel();
        let n = self.resolve(rel, &c)?.ok_or_else(|| not_found("set time", rel))?;
        let r = self.send(
            &Call::new(
                "PATCH",
                format!("{}/files/{}?fields=id", self.ep().api, enc_segment(&n.id)),
            )
            .json(json!({"modifiedTime": rfc3339_millis(meta.mtime_ns)})),
            &c,
        )?;
        if r.ok() {
            Ok(())
        } else {
            if r.status == 404 {
                self.invalidate_all();
            }
            Err(http_error("set time", rel, &r))
        }
    }

    fn rename(&self, from: &str, to: &str) -> BResult<()> {
        let c = self.run_cancel();
        let n = self.resolve(from, &c)?.ok_or_else(|| not_found("move", from))?;
        if self.resolve(to, &c)?.is_some() {
            return Err(BackendError::io(
                "move",
                to,
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "already exists"),
            ));
        }
        let from_parent = self
            .resolve(names::parent(from), &c)?
            .ok_or_else(|| not_found("move", from))?;
        let to_parent = self
            .resolve(names::parent(to), &c)?
            .filter(|p| p.folder)
            .ok_or_else(|| not_found("move", names::parent(to)))?;
        let mut url = format!("{}/files/{}?fields=id", self.ep().api, enc_segment(&n.id));
        if from_parent.id != to_parent.id {
            url.push_str(&format!(
                "&addParents={}&removeParents={}",
                enc_segment(&to_parent.id),
                enc_segment(&from_parent.id)
            ));
        }
        let r = self.send(&Call::new("PATCH", url).json(json!({"name": names::file_name(to)})), &c)?;
        if !r.ok() {
            if r.status == 404 {
                self.invalidate_all();
            }
            return Err(http_error("move", from, &r));
        }
        self.forget(from);
        self.remember(to, n);
        Ok(())
    }

    fn remove_all(&self, rel: &str) -> BResult<()> {
        let c = self.run_cancel();
        let Some(n) = self.resolve(rel, &c)? else {
            return Ok(());
        };
        let r = self.send(
            &Call::new("DELETE", format!("{}/files/{}", self.ep().api, enc_segment(&n.id))),
            &c,
        )?;
        if !(r.ok() || r.status == 404) {
            return Err(http_error("delete", rel, &r));
        }
        self.forget(rel);
        Ok(())
    }

    fn hash(&self, rel: &str, cancel: &Cancel) -> BResult<Option<String>> {
        let Some(n) = self.resolve(rel, cancel)? else {
            return Ok(None);
        };
        Ok(self
            .get_meta(&n.id, cancel)?
            .and_then(|v| v["md5Checksum"].as_str().map(str::to_owned)))
    }

    fn stat(&self, rel: &str) -> BResult<Option<RemoteEntry>> {
        let c = self.run_cancel();
        let Some(n) = self.resolve(rel, &c)? else {
            return Ok(None);
        };
        Ok(self.get_meta(&n.id, &c)?.map(|v| Self::entry(rel.to_owned(), &v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_batches_respect_count_and_query_budget() {
        let level = |n: usize, id_len: usize| -> Vec<(String, String)> {
            (0..n).map(|i| (format!("{i:0>id_len$}"), String::new())).collect()
        };
        let sizes = |l: &[(String, String)]| list_batches(l).iter().map(|b| b.len()).collect::<Vec<_>>();
        assert_eq!(sizes(&level(0, 33)), Vec::<usize>::new());
        assert_eq!(sizes(&level(1, 33)), [1]);
        assert_eq!(sizes(&level(120, 33)), [50, 50, 20]);
        // Unusually long ids: the query budget splits sooner.
        let long = level(30, 200);
        let b = sizes(&long);
        assert!(b.iter().all(|&n| n * (200 + 17) <= LIST_QUERY_BUDGET + 217), "{b:?}");
        assert_eq!(b.iter().sum::<usize>(), 30);
        // One huge id still gets its own batch.
        assert_eq!(sizes(&level(2, 5000)), [1, 1]);
    }

    #[test]
    fn only_400s_not_placed_elsewhere_may_be_about_the_id() {
        let resp = |body: &str| Resp::for_tests(400, body);
        assert!(may_be_about_the_id(&resp(
            r#"{"error":{"errors":[{"reason":"invalid","location":"id"}]}}"#
        )));
        assert!(may_be_about_the_id(&resp(
            r#"{"error":{"errors":[{"reason":"badRequest"}]}}"#
        )));
        assert!(!may_be_about_the_id(&resp(
            r#"{"error":{"errors":[{"reason":"invalid","location":"parents"}]}}"#
        )));
        assert!(!may_be_about_the_id(&resp(
            r#"{"error":{"errors":[{"reason":"badRequest","location":"fields"}]}}"#
        )));
    }
}
