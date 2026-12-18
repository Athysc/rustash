//! A local, in-memory fake of the parts of the **Microsoft identity
//! platform + Microsoft Graph** and **Google OAuth + Drive API v3** that
//! Rustash uses. Tests (and the GUI screenshot harness) point Rustash at it
//! instead of the real services; nobody signs in to a real account.
//!
//! It is stateful and strict where Rustash's correctness depends on it:
//!
//! - OAuth: authorization codes are one-time and bound to the PKCE
//!   challenge and redirect URI; Microsoft refresh tokens **rotate** (the old
//!   one stops working), Google's do not; device codes stay pending for a
//!   configurable number of polls.
//! - Graph: path addressing under the app folder, case-insensitive names,
//!   folder creation with `conflictBehavior=fail`, simple uploads up to
//!   4 MiB, upload sessions with 320 KiB-multiple fragments and
//!   `nextExpectedRanges`, `PATCH` moves/renames (409 on conflicts),
//!   `delta`, paging, QuickXorHash.
//! - Drive: ID-based items, `q` queries, multipart and resumable uploads
//!   (256 KiB-multiple chunks, `308` + `Range`), `addParents` /
//!   `removeParents` moves, md5Checksum, paging.
//!
//! Faults are injected through [`Faults`]: throttling (`429` with
//! `Retry-After`, Drive `403 userRateLimitExceeded`), `503`s, interrupted
//! upload chunks (half stored, then an error), expired access tokens and
//! revoked refresh tokens.

pub mod icloud;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rustash_core::backend::HashKind;
use rustash_core::hash::hash_bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// Account shown by the fake services.
pub const FAKE_EMAIL: &str = "tester@example.com";
pub const FAKE_NAME: &str = "Test User";
/// Graph app folder item id.
pub const APPROOT: &str = "approot";
/// Google "My Drive" root id.
pub const GROOT: &str = "root";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const MS_FRAGMENT: usize = 320 * 1024;
const G_CHUNK: usize = 256 * 1024;
const MS_SIMPLE_MAX: usize = 4 * 1024 * 1024;

/// Which fake service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Svc {
    Ms,
    Google,
}

/// Injected faults. Counters are consumed as requests arrive.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Next N file-API requests answer `429` with `Retry-After`.
    pub throttle: u32,
    pub retry_after_s: u64,
    /// Next N Drive requests answer `403 userRateLimitExceeded`.
    pub google_rate_limit: u32,
    /// Next N file-API requests answer `503`.
    pub unavailable: u32,
    /// Next N upload chunks: store about half, then fail (`500`/`503`).
    pub interrupt_chunks: u32,
    /// Refresh tokens are rejected with `invalid_grant`.
    pub revoke_refresh: bool,
    /// The authorize endpoint answers `error=access_denied`.
    pub deny_authorize: bool,
    /// Device codes stay `authorization_pending` for this many polls.
    pub device_pending_polls: u32,
    /// Device-code start answers `unauthorized_client` (Google desktop clients).
    pub google_device_unsupported: bool,
    /// Google device-code start only accepts this client ID (like Google,
    /// which only allows "TVs and Limited Input devices" clients).
    pub google_device_client: Option<String>,
    /// Every request waits this long before it is answered (latency, like
    /// a real service), outside the world lock: concurrent requests overlap.
    pub delay_ms: u64,
    /// Next N Drive folder creates are carried out, but the reply is lost
    /// (the client reads garbage and sees a network error, as on a timeout).
    pub lose_create_replies: u32,
    /// `files.generateIds` answers `403` (as if the scope did not allow it).
    pub refuse_generate_ids: bool,
    /// Creates that supply an `id` answer `400` (`location: "id"`), as if
    /// Drive did not accept pre-generated ids.
    pub reject_supplied_ids: bool,
    /// Creates of an item with this name answer a plain `400 badRequest`
    /// (nothing to do with ids), with or without an id.
    pub bad_request_name: Option<String>,
    /// Bandwidth of one upload request (bytes/s; 0 = unlimited): the
    /// request body takes `len / this` to arrive, like one TCP stream.
    pub upload_stream_bps: u64,
    /// Bandwidth shared by all upload requests (bytes/s; 0 = unlimited),
    /// like the user's uplink: bodies queue for it first come, first served.
    pub upload_link_bps: u64,
}

/// Counters for assertions.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub requests: Vec<String>,
    /// When each request in `requests` was answered (same order).
    pub request_times: Vec<Instant>,
    pub token_grants: HashMap<String, u32>,
    pub upload_bytes: u64,
    pub sessions_created: u32,
    pub sessions_resumed_queries: u32,
    pub throttled: u32,
    pub unauthorized: u32,
    /// Most requests being answered at the same time (see `Faults::delay_ms`).
    pub max_in_flight: u32,
    /// Most upload requests (`/upload/…`: multipart, session start, chunks)
    /// in progress at the same time.
    pub max_uploads_in_flight: u32,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub folder: bool,
    pub data: Vec<u8>,
    pub mtime: String,
}

struct Code {
    svc: Svc,
    client_id: String,
    challenge: String,
    redirect: String,
}

struct Upload {
    svc: Svc,
    /// Existing item to replace, or (parent, name) to create.
    existing: Option<String>,
    parent: String,
    name: String,
    mtime: Option<String>,
    total: Option<usize>,
    data: Vec<u8>,
}

struct Device {
    svc: Svc,
    client_id: String,
    polls: u32,
}

/// Everything the fake knows.
pub struct World {
    pub faults: Faults,
    pub stats: Stats,
    /// Lifetime of issued access tokens.
    pub token_ttl_s: u64,
    pub quota_total: u64,
    items: HashMap<String, Item>,
    access: HashMap<String, (Svc, Instant)>,
    /// Refresh token → (service, issuing client ID; empty = any client).
    refresh: HashMap<String, (Svc, String)>,
    codes: HashMap<String, Code>,
    uploads: HashMap<String, Upload>,
    devices: HashMap<String, Device>,
    next: u64,
    in_flight: u32,
    uploads_in_flight: u32,
    /// When the shared upload link (`Faults::upload_link_bps`) is free again.
    link_free_at: Option<Instant>,
    /// Drive ids handed out by `files.generateIds` (usable on create).
    generated: HashSet<String>,
}

fn now_rfc3339() -> String {
    humantime::format_rfc3339_millis(SystemTime::now()).to_string()
}

impl World {
    fn new() -> Self {
        let mut w = Self {
            faults: Faults::default(),
            stats: Stats::default(),
            token_ttl_s: 3600,
            quota_total: 5 * 1024 * 1024 * 1024,
            items: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::new(),
            codes: HashMap::new(),
            uploads: HashMap::new(),
            devices: HashMap::new(),
            next: 1,
            in_flight: 0,
            uploads_in_flight: 0,
            link_free_at: None,
            generated: HashSet::new(),
        };
        w.items.insert(
            APPROOT.into(),
            Item {
                id: APPROOT.into(),
                name: "Rustash".into(),
                parent: None,
                folder: true,
                data: Vec::new(),
                mtime: now_rfc3339(),
            },
        );
        w.items.insert(
            GROOT.into(),
            Item {
                id: GROOT.into(),
                name: "My Drive".into(),
                parent: None,
                folder: true,
                data: Vec::new(),
                mtime: now_rfc3339(),
            },
        );
        w
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{:06}", self.next)
    }

    fn children(&self, parent: &str) -> Vec<&Item> {
        let mut v: Vec<&Item> = self
            .items
            .values()
            .filter(|i| i.parent.as_deref() == Some(parent))
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        v
    }

    fn child_ci(&self, parent: &str, name: &str) -> Option<&Item> {
        let l = name.to_lowercase();
        self.children(parent).into_iter().find(|i| i.name.to_lowercase() == l)
    }

    /// Graph path (already decoded, `/`-separated, relative to the app folder).
    fn ms_resolve(&self, path: &str) -> Option<String> {
        let mut cur = APPROOT.to_owned();
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            cur = self.child_ci(&cur, seg)?.id.clone();
        }
        Some(cur)
    }

    fn ms_mkdirs(&mut self, path: &str) -> String {
        let mut cur = APPROOT.to_owned();
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            cur = match self.child_ci(&cur, seg) {
                Some(i) => i.id.clone(),
                None => self.create(&cur, seg, true, Vec::new(), None),
            };
        }
        cur
    }

    /// Create an item directly (tests: simulate another app).
    pub fn create(&mut self, parent: &str, name: &str, folder: bool, data: Vec<u8>, mtime: Option<String>) -> String {
        let id = self.id(if folder { "dir" } else { "file" });
        self.create_as(id, parent, name, folder, data, mtime)
    }

    fn create_as(
        &mut self,
        id: String,
        parent: &str,
        name: &str,
        folder: bool,
        data: Vec<u8>,
        mtime: Option<String>,
    ) -> String {
        self.items.insert(
            id.clone(),
            Item {
                id: id.clone(),
                name: name.to_owned(),
                parent: Some(parent.to_owned()),
                folder,
                data,
                mtime: mtime.unwrap_or_else(now_rfc3339),
            },
        );
        id
    }

    fn delete_tree(&mut self, id: &str) {
        let kids: Vec<String> = self.children(id).iter().map(|i| i.id.clone()).collect();
        for k in kids {
            self.delete_tree(&k);
        }
        self.items.remove(id);
    }

    fn is_within(&self, id: &str, ancestor: &str) -> bool {
        let mut cur = Some(id.to_owned());
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.items.get(&c).and_then(|i| i.parent.clone());
        }
        false
    }

    /// Path of an item below a root, for test assertions.
    pub fn path_of(&self, id: &str) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = self.items.get(id)?;
        while let Some(p) = &cur.parent {
            parts.push(cur.name.clone());
            cur = self.items.get(p)?;
        }
        parts.reverse();
        Some(parts.join("/"))
    }

    /// All files under a root as `(path, content)`, sorted (tests).
    pub fn files_under(&self, root: &str) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<(String, Vec<u8>)> = self
            .items
            .values()
            .filter(|i| !i.folder && self.is_within(&i.id, root))
            .filter_map(|i| Some((self.path_of(&i.id)?, i.data.clone())))
            .collect();
        v.sort();
        v
    }

    /// Item at a path below a root (exact names), tests.
    /// Every item below a root: (path, is folder).
    pub fn items_under(&self, root: &str) -> Vec<(String, bool)> {
        self.items
            .values()
            .filter(|i| i.id != root && self.is_within(&i.id, root))
            .filter_map(|i| Some((self.path_of(&i.id)?, i.folder)))
            .collect()
    }

    pub fn find(&self, root: &str, path: &str) -> Option<&Item> {
        let mut cur = root.to_owned();
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            cur = self.children(&cur).into_iter().find(|i| i.name == seg)?.id.clone();
        }
        self.items.get(&cur)
    }

    fn used(&self) -> u64 {
        self.items.values().map(|i| i.data.len() as u64).sum::<u64>() + 1024 * 1024 * 1024
    }

    fn issue(&mut self, svc: Svc, with_refresh: bool, client_id: &str) -> Value {
        let at = format!("at-{}", self.id(""));
        self.access.insert(
            at.clone(),
            (svc, Instant::now() + Duration::from_secs(self.token_ttl_s)),
        );
        let mut v = json!({
            "access_token": at,
            "token_type": "Bearer",
            "expires_in": self.token_ttl_s,
            "scope": match svc { Svc::Ms => "Files.ReadWrite.AppFolder User.Read", Svc::Google => "https://www.googleapis.com/auth/drive.file" },
        });
        if with_refresh {
            let rt = format!("rt-{}", self.id(""));
            self.refresh.insert(rt.clone(), (svc, client_id.to_owned()));
            v["refresh_token"] = json!(rt);
        }
        v
    }

    /// Make every issued access token invalid (the next API call gets 401).
    pub fn expire_access_tokens(&mut self) {
        self.access.clear();
    }

    /// Number of folders at a path below a root (duplicates count; tests).
    pub fn folder_count(&self, root: &str, path: &str) -> usize {
        self.items
            .values()
            .filter(|i| i.folder && self.is_within(&i.id, root) && self.path_of(&i.id).as_deref() == Some(path))
            .count()
    }

    /// Number of in-flight upload sessions.
    pub fn open_uploads(&self) -> usize {
        self.uploads.len()
    }
}

/// A running fake server.
pub struct FakeCloud {
    base: String,
    world: Arc<Mutex<World>>,
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl FakeCloud {
    /// Start on `127.0.0.1:<random port>`.
    pub fn start() -> Self {
        Self::start_on("127.0.0.1:0")
    }

    pub fn start_on(addr: &str) -> Self {
        let server = Arc::new(Server::http(addr).expect("bind fake cloud server"));
        let port = server.server_addr().to_ip().expect("ip listener").port();
        let base = format!("http://127.0.0.1:{port}");
        let world = Arc::new(Mutex::new(World::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        for _ in 0..32 {
            let (server, world, stop, base) = (server.clone(), world.clone(), stop.clone(), base.clone());
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match server.recv_timeout(Duration::from_millis(100)) {
                        Ok(Some(req)) => handle(req, &world, &base),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            }));
        }
        Self {
            base,
            world,
            server,
            stop,
            threads,
        }
    }

    /// `http://127.0.0.1:<port>`
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Lock the world (inspect or set faults).
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Issue tokens directly, as if the user had signed in (returns the
    /// token-endpoint JSON with `access_token`, `refresh_token`, `expires_in`).
    pub fn issue_tokens(&self, svc: Svc) -> Value {
        self.world().issue(svc, true, "")
    }
}

impl Drop for FakeCloud {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.server.unblock();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------- HTTP plumbing

struct Reply {
    status: u16,
    body: Vec<u8>,
    ctype: &'static str,
    headers: Vec<(String, String)>,
}

impl Reply {
    fn json(status: u16, v: Value) -> Self {
        Self {
            status,
            body: serde_json::to_vec(&v).unwrap_or_default(),
            ctype: "application/json",
            headers: Vec::new(),
        }
    }
    fn empty(status: u16) -> Self {
        Self {
            status,
            body: Vec::new(),
            ctype: "text/plain",
            headers: Vec::new(),
        }
    }
    fn bytes(data: Vec<u8>) -> Self {
        Self {
            status: 200,
            body: data,
            ctype: "application/octet-stream",
            headers: Vec::new(),
        }
    }
    /// Done, but the client gets no valid reply (see `Faults::lose_create_replies`).
    fn lost() -> Self {
        Self::empty(0)
    }
    fn redirect(to: &str) -> Self {
        let mut r = Self::empty(302);
        r.headers.push(("Location".into(), to.into()));
        r
    }
    fn header(mut self, k: &str, v: impl Into<String>) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

fn ms_error(status: u16, code: &str, msg: &str) -> Reply {
    Reply::json(status, json!({"error": {"code": code, "message": msg}}))
}

fn g_error(status: u16, reason: &str, msg: &str) -> Reply {
    Reply::json(
        status,
        json!({"error": {"code": status, "message": msg, "errors": [{"reason": reason, "message": msg}]}}),
    )
}

fn oauth_error(error: &str) -> Reply {
    Reply::json(
        400,
        json!({"error": error, "error_description": format!("fake: {error}")}),
    )
}

struct Req {
    method: Method,
    path: String,
    query: HashMap<String, String>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn q(&self, k: &str) -> Option<&str> {
        self.query.get(k).map(String::as_str)
    }
    fn form(&self) -> HashMap<String, String> {
        url::form_urlencoded::parse(&self.body).into_owned().collect()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    fn bearer(&self) -> Option<&str> {
        self.header("Authorization")?.strip_prefix("Bearer ")
    }
}

fn handle(mut req: Request, world: &Arc<Mutex<World>>, base: &str) {
    let mut body = Vec::new();
    let _ = req.as_reader().read_to_end(&mut body);
    let parsed = url::Url::parse(&format!("http://fake{}", req.url())).ok();
    let (path, query) = match &parsed {
        Some(u) => (
            u.path().to_owned(),
            u.query_pairs().into_owned().collect::<HashMap<_, _>>(),
        ),
        None => (req.url().to_owned(), HashMap::new()),
    };
    let r = Req {
        method: req.method().clone(),
        path,
        query,
        headers: req
            .headers()
            .iter()
            .map(|h| (h.field.as_str().as_str().to_owned(), h.value.as_str().to_owned()))
            .collect(),
        body,
    };
    let upload = r.path.starts_with("/upload/");
    let wait_until = {
        let mut w = world.lock().unwrap_or_else(|p| p.into_inner());
        w.in_flight += 1;
        w.stats.max_in_flight = w.stats.max_in_flight.max(w.in_flight);
        let now = Instant::now();
        let mut until = now + Duration::from_millis(w.faults.delay_ms);
        if upload {
            w.uploads_in_flight += 1;
            w.stats.max_uploads_in_flight = w.stats.max_uploads_in_flight.max(w.uploads_in_flight);
            let n = r.body.len() as f64;
            if w.faults.upload_stream_bps > 0 {
                until += Duration::from_secs_f64(n / w.faults.upload_stream_bps as f64);
            }
            if w.faults.upload_link_bps > 0 {
                // The body crosses the shared link after the bodies before it.
                let start = w.link_free_at.map_or(now, |t| t.max(now));
                let done = start + Duration::from_secs_f64(n / w.faults.upload_link_bps as f64);
                w.link_free_at = Some(done);
                until = until.max(done);
            }
        }
        until
    };
    let now = Instant::now();
    if wait_until > now {
        std::thread::sleep(wait_until - now);
    }
    let reply = {
        let mut w = world.lock().unwrap_or_else(|p| p.into_inner());
        w.in_flight -= 1;
        if upload {
            w.uploads_in_flight -= 1;
        }
        w.stats.requests.push(format!("{} {}", r.method, r.path));
        w.stats.request_times.push(Instant::now());
        route(&mut w, &r, base)
    };
    if reply.status == 0 {
        // A lost reply: garbage instead of HTTP, then the connection closes.
        let mut raw = req.into_writer();
        let _ = raw.write_all(b"\0lost\r\n\r\n");
        let _ = raw.flush();
        return;
    }
    let mut resp = Response::from_data(reply.body).with_status_code(StatusCode(reply.status));
    if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], reply.ctype.as_bytes()) {
        resp.add_header(h);
    }
    for (k, v) in reply.headers {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp.add_header(h);
        }
    }
    let _ = req.respond(resp);
}

fn route(w: &mut World, r: &Req, base: &str) -> Reply {
    let p = r.path.clone();
    // OAuth (no bearer token).
    match (r.method.clone(), p.as_str()) {
        (Method::Get, "/ms/oauth2/v2.0/authorize") => return authorize(w, r, Svc::Ms),
        (Method::Get, "/google/o/oauth2/v2/auth") => return authorize(w, r, Svc::Google),
        (Method::Post, "/ms/oauth2/v2.0/token") => return token(w, r, Svc::Ms),
        (Method::Post, "/google/token") => return token(w, r, Svc::Google),
        (Method::Post, "/ms/oauth2/v2.0/devicecode") => return device_start(w, r, Svc::Ms),
        (Method::Post, "/google/device/code") => return device_start(w, r, Svc::Google),
        _ => {}
    }
    // Pre-authenticated URLs (no bearer token).
    if let Some(id) = p.strip_prefix("/download/") {
        return match w.items.get(id) {
            Some(i) if !i.folder => Reply::bytes(i.data.clone()),
            _ => Reply::empty(404),
        };
    }
    if let Some(sid) = p.strip_prefix("/upload/ms/") {
        if let Some(f) = fault(w, Svc::Ms, false) {
            return f;
        }
        return ms_upload_session(w, r, sid);
    }
    if let Some(sid) = p.strip_prefix("/upload/google/") {
        if let Some(f) = fault(w, Svc::Google, false) {
            return f;
        }
        return g_upload_session(w, r, sid);
    }
    // File APIs (bearer token).
    let svc = if p.starts_with("/graph/v1.0") {
        Svc::Ms
    } else if p.starts_with("/drive/v3") || p.starts_with("/upload/drive/v3") {
        Svc::Google
    } else {
        return Reply::empty(404);
    };
    let ok = r
        .bearer()
        .and_then(|t| w.access.get(t))
        .is_some_and(|(s, exp)| *s == svc && *exp > Instant::now());
    if !ok {
        w.stats.unauthorized += 1;
        return match svc {
            Svc::Ms => ms_error(
                401,
                "InvalidAuthenticationToken",
                "Access token has expired or is not yet valid.",
            ),
            Svc::Google => g_error(401, "authError", "Invalid Credentials"),
        };
    }
    if let Some(f) = fault(w, svc, true) {
        return f;
    }
    match svc {
        Svc::Ms => graph(w, r, p.trim_start_matches("/graph/v1.0"), base),
        Svc::Google => {
            if let Some(rest) = p.strip_prefix("/upload/drive/v3") {
                drive_upload(w, r, rest, base)
            } else {
                drive(w, r, p.trim_start_matches("/drive/v3"))
            }
        }
    }
}

fn fault(w: &mut World, svc: Svc, api: bool) -> Option<Reply> {
    if w.faults.throttle > 0 {
        w.faults.throttle -= 1;
        w.stats.throttled += 1;
        let r = match svc {
            Svc::Ms => ms_error(429, "activityLimitReached", "throttled"),
            Svc::Google => g_error(429, "rateLimitExceeded", "throttled"),
        };
        return Some(r.header("Retry-After", w.faults.retry_after_s.to_string()));
    }
    if api && svc == Svc::Google && w.faults.google_rate_limit > 0 {
        w.faults.google_rate_limit -= 1;
        w.stats.throttled += 1;
        return Some(g_error(403, "userRateLimitExceeded", "User rate limit exceeded."));
    }
    if w.faults.unavailable > 0 {
        w.faults.unavailable -= 1;
        return Some(match svc {
            Svc::Ms => ms_error(503, "serviceNotAvailable", "try later"),
            Svc::Google => g_error(503, "backendError", "try later"),
        });
    }
    None
}

// ---------------------------------------------------------------- OAuth

fn authorize(w: &mut World, r: &Req, svc: Svc) -> Reply {
    let (Some(redirect), Some(state), Some(challenge), Some(client)) = (
        r.q("redirect_uri"),
        r.q("state"),
        r.q("code_challenge"),
        r.q("client_id"),
    ) else {
        return Reply::empty(400);
    };
    if r.q("code_challenge_method") != Some("S256") {
        return Reply::empty(400);
    }
    let Ok(mut to) = url::Url::parse(redirect) else {
        return Reply::empty(400);
    };
    if w.faults.deny_authorize {
        to.query_pairs_mut()
            .append_pair("error", "access_denied")
            .append_pair("state", state);
        return Reply::redirect(to.as_str());
    }
    let code = format!("code-{}", w.id(""));
    w.codes.insert(
        code.clone(),
        Code {
            svc,
            client_id: client.into(),
            challenge: challenge.into(),
            redirect: redirect.into(),
        },
    );
    to.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", state);
    Reply::redirect(to.as_str())
}

fn token(w: &mut World, r: &Req, svc: Svc) -> Reply {
    let f = r.form();
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    if get("client_id").is_empty() {
        return oauth_error("invalid_client");
    }
    if svc == Svc::Google && get("client_secret").is_empty() {
        return oauth_error("invalid_client");
    }
    let grant = get("grant_type");
    *w.stats.token_grants.entry(grant.to_owned()).or_default() += 1;
    match grant {
        "authorization_code" => {
            let Some(c) = w.codes.remove(get("code")) else {
                return oauth_error("invalid_grant");
            };
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier").as_bytes()));
            if c.svc != svc
                || c.client_id != get("client_id")
                || c.redirect != get("redirect_uri")
                || c.challenge != challenge
            {
                return oauth_error("invalid_grant");
            }
            Reply::json(200, w.issue(svc, true, get("client_id")))
        }
        "refresh_token" => {
            let rt = get("refresh_token").to_owned();
            let client = get("client_id").to_owned();
            let ok = match w.refresh.get(&rt) {
                // A refresh token only works with the client it was issued to.
                Some((s, c)) => *s == svc && (c.is_empty() || *c == client),
                None => false,
            };
            if w.faults.revoke_refresh || !ok {
                return oauth_error("invalid_grant");
            }
            if svc == Svc::Ms {
                // Microsoft rotates: the old refresh token stops working.
                w.refresh.remove(&rt);
                Reply::json(200, w.issue(svc, true, &client))
            } else {
                Reply::json(200, w.issue(svc, false, &client))
            }
        }
        "urn:ietf:params:oauth:grant-type:device_code" => {
            let dc = get("device_code").to_owned();
            let pending = w.faults.device_pending_polls;
            let Some(d) = w.devices.get_mut(&dc) else {
                return oauth_error("expired_token");
            };
            if d.svc != svc || d.client_id != get("client_id") {
                return oauth_error("invalid_grant");
            }
            d.polls += 1;
            if d.polls <= pending {
                return oauth_error("authorization_pending");
            }
            let client = d.client_id.clone();
            w.devices.remove(&dc);
            Reply::json(200, w.issue(svc, true, &client))
        }
        _ => oauth_error("unsupported_grant_type"),
    }
}

fn device_start(w: &mut World, r: &Req, svc: Svc) -> Reply {
    let client = r.form().get("client_id").cloned().unwrap_or_default();
    let wrong_client = w.faults.google_device_client.as_ref().is_some_and(|c| *c != client);
    if svc == Svc::Google && (w.faults.google_device_unsupported || wrong_client) {
        return Reply::json(
            401,
            json!({"error": "invalid_client", "error_description": "Invalid client type."}),
        );
    }
    let dc = format!("dc-{}", w.id(""));
    w.devices.insert(
        dc.clone(),
        Device {
            svc,
            client_id: client,
            polls: 0,
        },
    );
    let uri = match svc {
        Svc::Ms => "https://microsoft.com/devicelogin",
        Svc::Google => "https://www.google.com/device",
    };
    let mut v = json!({
        "device_code": dc,
        "user_code": "FAKE-CODE",
        "expires_in": 900,
        "interval": 1,
    });
    match svc {
        Svc::Ms => {
            v["verification_uri"] = json!(uri);
            v["message"] = json!(format!("To sign in, open {uri} and enter the code FAKE-CODE."));
        }
        Svc::Google => v["verification_url"] = json!(uri),
    }
    Reply::json(200, v)
}

// ---------------------------------------------------------------- Graph

fn ms_item_json(w: &World, i: &Item) -> Value {
    let mut v = json!({
        "id": i.id,
        "name": i.name,
        "size": if i.folder { w.children(&i.id).iter().map(|c| c.data.len()).sum::<usize>() } else { i.data.len() },
        "lastModifiedDateTime": i.mtime,
        "fileSystemInfo": {"lastModifiedDateTime": i.mtime},
        "parentReference": {"id": i.parent, "driveId": "fake-drive"},
    });
    if i.folder {
        v["folder"] = json!({"childCount": w.children(&i.id).len()});
    } else {
        v["file"] = json!({
            "mimeType": "application/octet-stream",
            "hashes": {"quickXorHash": hash_bytes(HashKind::QuickXor, &i.data)},
        });
    }
    v
}

fn decode_path(p: &str) -> String {
    p.split('/')
        .map(|s| {
            url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Split `approot:/a/b:/suffix` style addressing into (item id or path miss, suffix).
enum Addr {
    Id(String),
    Missing { parent_path: String, name: String },
}

fn graph(w: &mut World, r: &Req, p: &str, base: &str) -> Reply {
    if p == "/me" && r.method == Method::Get {
        return Reply::json(
            200,
            json!({"displayName": FAKE_NAME, "userPrincipalName": FAKE_EMAIL, "mail": null, "id": "fake-user"}),
        );
    }
    if p == "/me/drive" && r.method == Method::Get {
        let used = w.used();
        return Reply::json(
            200,
            json!({"id": "fake-drive", "driveType": "personal",
                   "owner": {"user": {"displayName": FAKE_NAME}},
                   "quota": {"used": used, "total": w.quota_total, "remaining": w.quota_total.saturating_sub(used), "state": "normal"}}),
        );
    }
    // Resolve the addressed item and the suffix.
    let (addr, suffix) = if let Some(rest) = p.strip_prefix("/me/drive/special/approot") {
        if let Some(rest) = rest.strip_prefix(":/") {
            let (path_enc, suffix) = match rest.find(':') {
                Some(i) => (&rest[..i], &rest[i + 1..]),
                None => (rest, ""),
            };
            let path = decode_path(path_enc);
            match w.ms_resolve(&path) {
                Some(id) => (Addr::Id(id), suffix.to_owned()),
                None => {
                    let (pp, name) = match path.rfind('/') {
                        Some(i) => (path[..i].to_owned(), path[i + 1..].to_owned()),
                        None => (String::new(), path.clone()),
                    };
                    (Addr::Missing { parent_path: pp, name }, suffix.to_owned())
                }
            }
        } else {
            (Addr::Id(APPROOT.into()), rest.to_owned())
        }
    } else if let Some(rest) = p.strip_prefix("/me/drive/items/") {
        let (id, suffix) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if !w.items.contains_key(id) || !w.is_within(id, APPROOT) {
            return ms_error(404, "itemNotFound", "not found");
        }
        (Addr::Id(id.to_owned()), suffix.to_owned())
    } else {
        return ms_error(400, "invalidRequest", "unsupported path");
    };

    match (r.method.clone(), suffix.as_str(), addr) {
        (Method::Get, "", Addr::Id(id)) => {
            let i = w.items[&id].clone();
            Reply::json(200, ms_item_json(w, &i))
        }
        (Method::Get, "/children", Addr::Id(id)) => ms_list(
            w,
            r,
            w.children(&id).iter().map(|i| i.id.clone()).collect(),
            base,
            false,
        ),
        (Method::Get, "/delta", Addr::Id(id)) => {
            let mut all: Vec<String> = w
                .items
                .values()
                .filter(|i| w.is_within(&i.id, &id))
                .map(|i| i.id.clone())
                .collect();
            all.sort();
            ms_list(w, r, all, base, true)
        }
        (Method::Post, "/children", Addr::Id(id)) => {
            let b = r.json();
            let Some(name) = b["name"].as_str() else {
                return ms_error(400, "invalidRequest", "name");
            };
            if b.get("folder").is_none() {
                return ms_error(400, "invalidRequest", "only folders");
            }
            if w.child_ci(&id, name).is_some() {
                return ms_error(409, "nameAlreadyExists", "exists");
            }
            let nid = w.create(&id, name, true, Vec::new(), None);
            let i = w.items[&nid].clone();
            Reply::json(201, ms_item_json(w, &i))
        }
        (Method::Get, "/content", Addr::Id(id)) => {
            if w.items[&id].folder {
                return ms_error(400, "notAllowed", "folder");
            }
            Reply::redirect(&format!("{base}/download/{id}"))
        }
        (Method::Put, "/content", addr) => {
            if r.body.len() > MS_SIMPLE_MAX {
                return ms_error(413, "requestTooLarge", "use an upload session");
            }
            w.stats.upload_bytes += r.body.len() as u64;
            let id = match addr {
                Addr::Id(id) => {
                    if w.items[&id].folder {
                        return ms_error(409, "nameAlreadyExists", "a folder");
                    }
                    let it = w.items.get_mut(&id).expect("exists");
                    it.data = r.body.clone();
                    it.mtime = now_rfc3339();
                    id
                }
                Addr::Missing { parent_path, name } => {
                    let parent = w.ms_mkdirs(&parent_path);
                    w.create(&parent, &name, false, r.body.clone(), None)
                }
            };
            let i = w.items[&id].clone();
            Reply::json(201, ms_item_json(w, &i))
        }
        (Method::Post, "/createUploadSession", addr) => {
            let b = r.json();
            let mtime = b["item"]["fileSystemInfo"]["lastModifiedDateTime"]
                .as_str()
                .map(str::to_owned);
            let (existing, parent, name) = match addr {
                Addr::Id(id) => {
                    let it = &w.items[&id];
                    if it.folder {
                        return ms_error(409, "nameAlreadyExists", "a folder");
                    }
                    (Some(id.clone()), it.parent.clone().unwrap_or_default(), it.name.clone())
                }
                Addr::Missing { parent_path, name } => {
                    let Some(parent) = w.ms_resolve(&parent_path) else {
                        return ms_error(404, "itemNotFound", "parent");
                    };
                    (None, parent, name)
                }
            };
            let sid = format!("s{}", w.id(""));
            w.uploads.insert(
                sid.clone(),
                Upload {
                    svc: Svc::Ms,
                    existing,
                    parent,
                    name,
                    mtime,
                    total: None,
                    data: Vec::new(),
                },
            );
            w.stats.sessions_created += 1;
            Reply::json(
                200,
                json!({"uploadUrl": format!("{base}/upload/ms/{sid}"),
                       "expirationDateTime": humantime::format_rfc3339_seconds(SystemTime::now() + Duration::from_secs(86_400)).to_string(),
                       "nextExpectedRanges": ["0-"]}),
            )
        }
        (Method::Patch, "", Addr::Id(id)) => {
            if id == APPROOT {
                return ms_error(403, "accessDenied", "app folder");
            }
            let b = r.json();
            let cur_parent = w.items[&id].parent.clone().unwrap_or_default();
            let new_parent = b["parentReference"]["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or(cur_parent);
            let new_name = b["name"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| w.items[&id].name.clone());
            if !w.items.contains_key(&new_parent) || !w.items[&new_parent].folder {
                return ms_error(404, "itemNotFound", "parent");
            }
            if w.is_within(&new_parent, &id) {
                return ms_error(400, "invalidRequest", "into itself");
            }
            if let Some(c) = w.child_ci(&new_parent, &new_name)
                && c.id != id
            {
                return ms_error(409, "nameAlreadyExists", "exists");
            }
            let it = w.items.get_mut(&id).expect("exists");
            it.parent = Some(new_parent);
            it.name = new_name;
            if let Some(m) = b["fileSystemInfo"]["lastModifiedDateTime"].as_str() {
                it.mtime = m.to_owned();
            }
            let i = it.clone();
            Reply::json(200, ms_item_json(w, &i))
        }
        (Method::Delete, "", Addr::Id(id)) => {
            if id == APPROOT {
                return ms_error(403, "accessDenied", "app folder");
            }
            w.delete_tree(&id);
            Reply::empty(204)
        }
        (_, _, Addr::Missing { .. }) => ms_error(404, "itemNotFound", "The resource could not be found."),
        _ => ms_error(400, "invalidRequest", "unsupported"),
    }
}

fn ms_list(w: &World, r: &Req, ids: Vec<String>, base: &str, delta: bool) -> Reply {
    let top: usize = r.q("$top").and_then(|t| t.parse().ok()).unwrap_or(200).clamp(1, 1000);
    let skip: usize = r.q("$skiptoken").and_then(|t| t.parse().ok()).unwrap_or(0);
    let page: Vec<Value> = ids
        .iter()
        .skip(skip)
        .take(top)
        .filter_map(|id| w.items.get(id))
        .map(|i| ms_item_json(w, i))
        .collect();
    let mut v = json!({"value": page});
    if skip + top < ids.len() {
        let mut u = url::Url::parse(&format!("{base}{}", r.path)).expect("url");
        u.query_pairs_mut()
            .append_pair("$top", &top.to_string())
            .append_pair("$skiptoken", &(skip + top).to_string());
        v["@odata.nextLink"] = json!(u.as_str());
    } else if delta {
        v["@odata.deltaLink"] = json!(format!("{base}{}?token=latest", r.path));
    }
    Reply::json(200, v)
}

/// `(byte range, total)` of a `Content-Range` header.
type ContentRange = (Option<(usize, usize)>, Option<usize>);

fn content_range(r: &Req) -> Option<ContentRange> {
    // "bytes a-b/total" or "bytes */total"
    let v = r.header("Content-Range")?.strip_prefix("bytes ")?;
    let (range, total) = v.split_once('/')?;
    let total = if total == "*" { None } else { Some(total.parse().ok()?) };
    if range == "*" {
        return Some((None, total));
    }
    let (a, b) = range.split_once('-')?;
    Some((Some((a.parse().ok()?, b.parse().ok()?)), total))
}

fn finish_upload(w: &mut World, sid: &str) -> Option<String> {
    let u = w.uploads.remove(sid)?;
    let id = match u.existing.filter(|e| w.items.contains_key(e)) {
        Some(id) => {
            let it = w.items.get_mut(&id).expect("exists");
            it.data = u.data;
            it.mtime = u.mtime.unwrap_or_else(now_rfc3339);
            if u.svc == Svc::Google && !u.name.is_empty() {
                it.name = u.name;
            }
            id
        }
        None => {
            if u.svc == Svc::Ms
                && let Some(old) = w.child_ci(&u.parent, &u.name).map(|i| i.id.clone())
            {
                w.delete_tree(&old);
            }
            w.create(&u.parent, &u.name, false, u.data, u.mtime)
        }
    };
    Some(id)
}

fn ms_upload_session(w: &mut World, r: &Req, sid: &str) -> Reply {
    if !w.uploads.contains_key(sid) {
        return ms_error(404, "itemNotFound", "upload session not found");
    }
    match r.method {
        Method::Get => {
            w.stats.sessions_resumed_queries += 1;
            let n = w.uploads[sid].data.len();
            Reply::json(
                200,
                json!({"nextExpectedRanges": [format!("{n}-")], "expirationDateTime": "2999-01-01T00:00:00Z"}),
            )
        }
        Method::Delete => {
            w.uploads.remove(sid);
            Reply::empty(204)
        }
        Method::Put => {
            if r.bearer().is_some() {
                return ms_error(400, "invalidRequest", "do not send Authorization to the upload URL");
            }
            let Some((Some((a, b)), Some(total))) = content_range(r) else {
                return ms_error(400, "invalidRequest", "Content-Range");
            };
            let have = w.uploads[sid].data.len();
            if a != have || b < a || b - a + 1 != r.body.len() || b >= total {
                return ms_error(416, "invalidRange", "unexpected range");
            }
            if b + 1 < total && !r.body.len().is_multiple_of(MS_FRAGMENT) {
                return ms_error(400, "invalidRequest", "fragment must be a multiple of 320 KiB");
            }
            if w.faults.interrupt_chunks > 0 {
                w.faults.interrupt_chunks -= 1;
                let keep = (r.body.len() / 2) / MS_FRAGMENT * MS_FRAGMENT;
                let u = w.uploads.get_mut(sid).expect("exists");
                u.data.extend_from_slice(&r.body[..keep]);
                u.total = Some(total);
                w.stats.upload_bytes += keep as u64;
                return ms_error(500, "generalException", "connection reset (fake)");
            }
            w.stats.upload_bytes += r.body.len() as u64;
            let u = w.uploads.get_mut(sid).expect("exists");
            u.data.extend_from_slice(&r.body);
            u.total = Some(total);
            if u.data.len() == total {
                let Some(id) = finish_upload(w, sid) else {
                    return Reply::empty(500);
                };
                let i = w.items[&id].clone();
                Reply::json(201, ms_item_json(w, &i))
            } else {
                let n = u.data.len();
                Reply::json(202, json!({"nextExpectedRanges": [format!("{n}-")]}))
            }
        }
        _ => Reply::empty(405),
    }
}

// ---------------------------------------------------------------- Drive

fn g_file_json(i: &Item) -> Value {
    let mut v = json!({
        "kind": "drive#file",
        "id": i.id,
        "name": i.name,
        "parents": i.parent.iter().collect::<Vec<_>>(),
        "modifiedTime": i.mtime,
        "trashed": false,
    });
    if i.folder {
        v["mimeType"] = json!(FOLDER_MIME);
    } else {
        v["mimeType"] = json!("application/octet-stream");
        v["size"] = json!(i.data.len().to_string());
        v["md5Checksum"] = json!(hash_bytes(HashKind::Md5, &i.data));
    }
    v
}

/// Longest `q` the fake accepts. Google documents no limit; this stands
/// for the URL-length limits of its front ends (a few KB), so a client that
/// batches too much fails here first.
pub const MAX_QUERY_LEN: usize = 4000;

/// Split `q` at `sep` outside quoted strings.
fn split_outside_quotes(q: &str, sep: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut rest = q;
    while let Some(c) = rest.chars().next() {
        if c == '\\' && in_q && rest.len() > 1 {
            let mut it = rest.chars();
            cur.push(it.next().unwrap_or_default());
            if let Some(n) = it.next() {
                cur.push(n);
            }
            rest = it.as_str();
            continue;
        }
        if c == '\'' {
            in_q = !in_q;
        }
        if !in_q && rest.starts_with(sep) {
            parts.push(std::mem::take(&mut cur));
            rest = &rest[sep.len()..];
            continue;
        }
        cur.push(c);
        rest = &rest[c.len_utf8()..];
    }
    parts.push(cur);
    parts
}

/// Minimal `q` support: `'<id>' in parents` (or several, as
/// `('<a>' in parents or '<b>' in parents …)`), `name = '<x>'`,
/// `mimeType = / != '<x>'`, `trashed = false`, joined by `and`.
fn g_query(w: &World, q: &str) -> Result<Vec<String>, String> {
    if q.len() > MAX_QUERY_LEN {
        return Err(format!("query too long ({} characters)", q.len()));
    }
    let unq = |s: &str| -> Option<String> {
        let s = s.trim().strip_prefix('\'')?.strip_suffix('\'')?;
        Some(s.replace("\\'", "'").replace("\\\\", "\\"))
    };
    let mut parents: Vec<String> = Vec::new();
    let mut name = None;
    let mut mime_eq = None;
    let mut mime_ne = None;
    let mut trashed_false = false;
    for c in split_outside_quotes(q, " and ") {
        let c = c.trim();
        if let Some(group) = c.strip_prefix('(').and_then(|g| g.strip_suffix(')')) {
            for alt in split_outside_quotes(group, " or ") {
                let x = alt
                    .trim()
                    .strip_suffix(" in parents")
                    .ok_or("only parents may be or-ed")?;
                parents.push(unq(x).ok_or("bad parents clause")?);
            }
        } else if let Some(x) = c.strip_suffix(" in parents") {
            parents.push(unq(x).ok_or("bad parents clause")?);
        } else if let Some(x) = c.strip_prefix("name = ") {
            name = Some(unq(x).ok_or("bad name clause")?);
        } else if let Some(x) = c.strip_prefix("mimeType = ") {
            mime_eq = Some(unq(x).ok_or("bad mimeType clause")?);
        } else if let Some(x) = c.strip_prefix("mimeType != ") {
            mime_ne = Some(unq(x).ok_or("bad mimeType clause")?);
        } else if c == "trashed = false" {
            trashed_false = true;
        } else {
            return Err(format!("unsupported clause {c:?}"));
        }
    }
    if parents.is_empty() {
        return Err("queries must name a parent".into());
    }
    if !trashed_false {
        return Err("queries must exclude trashed items".into());
    }
    let mime = |i: &Item| {
        if i.folder {
            FOLDER_MIME
        } else {
            "application/octet-stream"
        }
    };
    Ok(parents
        .iter()
        .flat_map(|p| w.children(p))
        .filter(|i| name.as_ref().is_none_or(|n| &i.name == n))
        .filter(|i| mime_eq.as_ref().is_none_or(|m| mime(i) == m))
        .filter(|i| mime_ne.as_ref().is_none_or(|m| mime(i) != m))
        .map(|i| i.id.clone())
        .collect())
}

fn drive(w: &mut World, r: &Req, p: &str) -> Reply {
    if p == "/about" {
        return Reply::json(
            200,
            json!({"user": {"displayName": FAKE_NAME, "emailAddress": FAKE_EMAIL},
                   "storageQuota": {"limit": w.quota_total.to_string(), "usage": w.used().to_string()}}),
        );
    }
    if p == "/files/generateIds" && r.method == Method::Get {
        if w.faults.refuse_generate_ids {
            return g_error(403, "insufficientPermissions", "generateIds not allowed");
        }
        if r.q("space").unwrap_or("drive") != "drive" || r.q("type").unwrap_or("files") != "files" {
            return g_error(400, "invalid", "space/type");
        }
        let n: usize = r.q("count").and_then(|c| c.parse().ok()).unwrap_or(10).clamp(1, 1000);
        let ids: Vec<String> = (0..n).map(|_| w.id("gen")).collect();
        w.generated.extend(ids.iter().cloned());
        return Reply::json(200, json!({"kind": "drive#generatedIds", "space": "drive", "ids": ids}));
    }
    if p == "/files" {
        return match r.method {
            Method::Get => {
                let ids = match g_query(w, r.q("q").unwrap_or("")) {
                    Ok(v) => v,
                    Err(e) => return g_error(400, "invalid", &e),
                };
                let size: usize = r
                    .q("pageSize")
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(100)
                    .clamp(1, 1000);
                let skip: usize = r.q("pageToken").and_then(|t| t.parse().ok()).unwrap_or(0);
                let files: Vec<Value> = ids
                    .iter()
                    .skip(skip)
                    .take(size)
                    .map(|id| g_file_json(&w.items[id]))
                    .collect();
                let mut v = json!({"files": files});
                if skip + size < ids.len() {
                    v["nextPageToken"] = json!((skip + size).to_string());
                }
                Reply::json(200, v)
            }
            Method::Post => {
                let b = r.json();
                let Some(name) = b["name"].as_str() else {
                    return g_error(400, "required", "name");
                };
                let parent = b["parents"][0].as_str().unwrap_or(GROOT).to_owned();
                if !w.items.get(&parent).is_some_and(|i| i.folder) {
                    return g_error(404, "notFound", "parent");
                }
                let folder = b["mimeType"].as_str() == Some(FOLDER_MIME);
                let mtime = b["modifiedTime"].as_str().map(str::to_owned);
                if w.faults.bad_request_name.as_deref() == Some(name) {
                    return g_error(400, "badRequest", "Bad Request");
                }
                if w.faults.reject_supplied_ids && b["id"].is_string() {
                    return Reply::json(
                        400,
                        json!({"error": {"code": 400, "message": "The provided file ID is not usable.",
                               "errors": [{"reason": "invalid", "location": "id", "locationType": "other",
                                           "message": "The provided file ID is not usable."}]}}),
                    );
                }
                let id = match b["id"].as_str() {
                    Some(given) => {
                        if w.items.contains_key(given) {
                            return g_error(409, "duplicate", "A file already exists with the provided ID.");
                        }
                        if !w.generated.contains(given) {
                            return g_error(400, "invalid", "The provided file ID is not usable.");
                        }
                        w.create_as(given.to_owned(), &parent, name, folder, Vec::new(), mtime)
                    }
                    None => w.create(&parent, name, folder, Vec::new(), mtime),
                };
                if folder && w.faults.lose_create_replies > 0 {
                    w.faults.lose_create_replies -= 1;
                    return Reply::lost();
                }
                Reply::json(200, g_file_json(&w.items[&id]))
            }
            _ => Reply::empty(405),
        };
    }
    let Some(id) = p.strip_prefix("/files/") else {
        return g_error(404, "notFound", "path");
    };
    if !w.items.contains_key(id) || id == GROOT && r.method != Method::Get {
        return g_error(404, "notFound", &format!("File not found: {id}"));
    }
    match r.method {
        Method::Get => {
            let i = &w.items[id];
            if r.q("alt") == Some("media") {
                if i.folder {
                    return g_error(403, "fileNotDownloadable", "folder");
                }
                return Reply::bytes(i.data.clone());
            }
            Reply::json(200, g_file_json(i))
        }
        Method::Patch => g_patch(w, r, id),
        Method::Delete => {
            w.delete_tree(id);
            Reply::empty(204)
        }
        _ => Reply::empty(405),
    }
}

fn g_patch(w: &mut World, r: &Req, id: &str) -> Reply {
    let b = r.json();
    if let Some(add) = r.q("addParents") {
        if !w.items.get(add).is_some_and(|i| i.folder) {
            return g_error(404, "notFound", "parent");
        }
        if w.is_within(add, id) {
            return g_error(400, "invalid", "into itself");
        }
        let cur = w.items[id].parent.clone().unwrap_or_default();
        if r.q("removeParents") != Some(cur.as_str()) {
            return g_error(400, "invalid", "removeParents must be the current parent");
        }
        w.items.get_mut(id).expect("exists").parent = Some(add.to_owned());
    }
    let it = w.items.get_mut(id).expect("exists");
    if let Some(n) = b["name"].as_str() {
        it.name = n.to_owned();
    }
    if let Some(m) = b["modifiedTime"].as_str() {
        it.mtime = m.to_owned();
    }
    Reply::json(200, g_file_json(it))
}

/// Parse `multipart/related`: (metadata JSON, content).
fn multipart(r: &Req) -> Option<(Value, Vec<u8>)> {
    let ct = r.header("Content-Type")?;
    let boundary = ct.split("boundary=").nth(1)?.trim_matches('"');
    let delim = format!("--{boundary}");
    let body = &r.body;
    let find = |hay: &[u8], needle: &[u8], from: usize| {
        hay[from..]
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|p| p + from)
    };
    let mut parts = Vec::new();
    let mut pos = find(body, delim.as_bytes(), 0)? + delim.len();
    loop {
        if body[pos..].starts_with(b"--") {
            break;
        }
        let hdr_end = find(body, b"\r\n\r\n", pos)? + 4;
        let next = find(body, format!("\r\n{delim}").as_bytes(), hdr_end)?;
        parts.push(body[hdr_end..next].to_vec());
        pos = next + 2 + delim.len();
    }
    let meta = serde_json::from_slice(parts.first()?).ok()?;
    Some((meta, parts.get(1).cloned().unwrap_or_default()))
}

fn drive_upload(w: &mut World, r: &Req, p: &str, base: &str) -> Reply {
    let existing = p.strip_prefix("/files/").map(str::to_owned);
    if let Some(id) = &existing
        && (!w.items.contains_key(id) || w.items[id].folder)
    {
        return g_error(404, "notFound", "file");
    }
    if p != "/files" && existing.is_none() {
        return g_error(404, "notFound", "path");
    }
    match r.q("uploadType") {
        Some("multipart") => {
            let Some((meta, data)) = multipart(r) else {
                return g_error(400, "badContent", "multipart");
            };
            w.stats.upload_bytes += data.len() as u64;
            let mtime = meta["modifiedTime"].as_str().map(str::to_owned);
            let id = match existing {
                Some(id) => {
                    let it = w.items.get_mut(&id).expect("exists");
                    it.data = data;
                    it.mtime = mtime.unwrap_or_else(now_rfc3339);
                    if let Some(n) = meta["name"].as_str() {
                        it.name = n.to_owned();
                    }
                    id
                }
                None => {
                    let parent = meta["parents"][0].as_str().unwrap_or(GROOT).to_owned();
                    if !w.items.get(&parent).is_some_and(|i| i.folder) {
                        return g_error(404, "notFound", "parent");
                    }
                    let name = meta["name"].as_str().unwrap_or("Untitled").to_owned();
                    w.create(&parent, &name, false, data, mtime)
                }
            };
            Reply::json(200, g_file_json(&w.items[&id]))
        }
        Some("resumable") => {
            let meta = r.json();
            let total = r.header("X-Upload-Content-Length").and_then(|v| v.parse().ok());
            let (parent, name) = match &existing {
                Some(id) => (
                    w.items[id].parent.clone().unwrap_or_default(),
                    meta["name"].as_str().unwrap_or("").to_owned(),
                ),
                None => {
                    let parent = meta["parents"][0].as_str().unwrap_or(GROOT).to_owned();
                    if !w.items.get(&parent).is_some_and(|i| i.folder) {
                        return g_error(404, "notFound", "parent");
                    }
                    (parent, meta["name"].as_str().unwrap_or("Untitled").to_owned())
                }
            };
            let sid = format!("g{}", w.id(""));
            w.uploads.insert(
                sid.clone(),
                Upload {
                    svc: Svc::Google,
                    existing,
                    parent,
                    name,
                    mtime: meta["modifiedTime"].as_str().map(str::to_owned),
                    total,
                    data: Vec::new(),
                },
            );
            w.stats.sessions_created += 1;
            Reply::empty(200).header("Location", format!("{base}/upload/google/{sid}"))
        }
        _ => g_error(400, "invalid", "uploadType"),
    }
}

fn g_308(n: usize) -> Reply {
    let r = Reply::empty(308);
    if n == 0 {
        r
    } else {
        r.header("Range", format!("bytes=0-{}", n - 1))
    }
}

fn g_upload_session(w: &mut World, r: &Req, sid: &str) -> Reply {
    if !w.uploads.contains_key(sid) {
        return g_error(404, "notFound", "upload session");
    }
    if r.method != Method::Put {
        return Reply::empty(405);
    }
    let Some((range, total)) = content_range(r) else {
        return g_error(400, "invalid", "Content-Range");
    };
    let have = w.uploads[sid].data.len();
    let Some((a, b)) = range else {
        // Status query.
        w.stats.sessions_resumed_queries += 1;
        return g_308(have);
    };
    let total = total.or(w.uploads[sid].total);
    let Some(total) = total else {
        return g_error(400, "invalid", "total size unknown");
    };
    if a != have || b < a || b - a + 1 != r.body.len() || b >= total {
        return g_308(have);
    }
    if b + 1 < total && !r.body.len().is_multiple_of(G_CHUNK) {
        return g_error(400, "invalid", "chunk must be a multiple of 256 KiB");
    }
    if w.faults.interrupt_chunks > 0 {
        w.faults.interrupt_chunks -= 1;
        let keep = (r.body.len() / 2) / G_CHUNK * G_CHUNK;
        let u = w.uploads.get_mut(sid).expect("exists");
        u.data.extend_from_slice(&r.body[..keep]);
        u.total = Some(total);
        w.stats.upload_bytes += keep as u64;
        return g_error(503, "backendError", "connection reset (fake)");
    }
    w.stats.upload_bytes += r.body.len() as u64;
    let u = w.uploads.get_mut(sid).expect("exists");
    u.data.extend_from_slice(&r.body);
    u.total = Some(total);
    if u.data.len() == total {
        let Some(id) = finish_upload(w, sid) else {
            return Reply::empty(500);
        };
        Reply::json(200, g_file_json(&w.items[&id]))
    } else {
        let n = u.data.len();
        g_308(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parser() {
        let mut w = World::new();
        let a = w.create(GROOT, "it's", true, vec![], None);
        w.create(GROOT, "b.txt", false, vec![1], None);
        assert_eq!(g_query(&w, "'root' in parents and trashed = false").unwrap().len(), 2);
        assert_eq!(
            g_query(&w, "'root' in parents and name = 'it\\'s' and trashed = false").unwrap(),
            std::slice::from_ref(&a)
        );
        assert_eq!(
            g_query(
                &w,
                &format!("'root' in parents and trashed = false and mimeType != '{FOLDER_MIME}'")
            )
            .unwrap()
            .len(),
            1
        );
        assert!(g_query(&w, "fullText contains 'x'").is_err());
        // Several parents at once; quotes and " or " inside names are data.
        let c = w.create(&a, "x or 'y' in parents", false, vec![], None);
        let both = g_query(
            &w,
            &format!("('root' in parents or '{a}' in parents) and trashed = false"),
        )
        .unwrap();
        assert_eq!(both.len(), 3);
        assert!(both.contains(&c));
        assert_eq!(
            g_query(
                &w,
                "name = 'x or \\'y\\' in parents' and ('root' in parents or 'nope' in parents) and trashed = false"
            )
            .unwrap()
            .len(),
            0
        );
        assert!(g_query(&w, "'root' in parents").is_err(), "trashed = false is required");
        assert!(
            g_query(
                &w,
                &format!("({}) and trashed = false", vec!["'root' in parents"; 200].join(" or "))
            )
            .is_err()
        );
    }
}
