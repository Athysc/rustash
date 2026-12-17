//! A fake rclone rc server for iCloud Drive (plan §13 "Backends").
//!
//! Rustash talks to it exactly as to the real sidecar. It plays **Apple's
//! side of rclone's `iclouddrive` sign-in** (`config/create`/`config/update`
//! with the real state names and option names of rclone v1.76.0: push code,
//! `sms`, phone choice, SMS code, re-verify with the saved password) and
//! injects the iCloud-specific failures seen in the Phase 0 spike:
//!
//! - `web_access_off`: sign-in succeeds, Drive calls fail with the verbatim
//!   `requestPCS ... 412 "User has not disabled iCloud DRS."`;
//! - [`FakeICloud::turn_on_web_access`]: the saved session becomes stale and
//!   fails with `requestPCS ... 421` until the next sign-in;
//! - `trust_expired`: `trust token expired, please reauth`;
//! - `adp`: `requestPCS(iclouddrive): timed out waiting for device approval`.
//!
//! **File operations are not faked.** Everything else (`operations/*`,
//! `sync/move`, `job/*`, `core/stats`) is forwarded to a real slim rclone
//! sidecar with the `icloud:` prefix rewritten to a local folder that stands
//! in for iCloud Drive. Without a sidecar binary only an empty root listing
//! is answered (enough for sign-in tests).

use base64::Engine as _;
use rustash_rclone::{PrivateDir, Rc, RcEndpoint, RcError, Rcd, RcdSource, SidecarOptions};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tiny_http::{Header, Request, Response, Server};

pub const FAKE_APPLE_ID: &str = "tester@icloud.example";
pub const FAKE_APPLE_PASSWORD: &str = "correct horse battery";
/// Code "shown on the trusted device".
pub const FAKE_2FA_CODE: &str = "123456";
/// Code "sent by SMS".
pub const FAKE_SMS_CODE: &str = "654321";

const DRS_412: &str = r#"requestPCS(iclouddrive): HTTP error 412 (412 Precondition Failed) returned body: "{\"message\":\"User has not disabled iCloud DRS.\",\"status\":\"failure\"}""#;
const STALE_421: &str = r#"requestPCS(iclouddrive): HTTP error 421 (421 Misdirected Request) returned body: "{\"success\":false,\"error\":1}""#;
const TRUST_EXPIRED: &str = "trust token expired, please reauth";
const ADP_TIMEOUT: &str = "requestPCS(iclouddrive): timed out waiting for device approval after 5 minutes";

/// Account settings and faults (change them with [`FakeICloud::set`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ICloudFaults {
    pub web_access_off: bool,
    pub stale_session: bool,
    pub trust_expired: bool,
    pub adp: bool,
    /// The account has no trusted devices: rclone goes straight to SMS.
    pub no_trusted_devices: bool,
    /// Async `operations/mkdir` takes this long (real iCloud: ≈10 s per
    /// folder). The fake runs the job itself and honours `job/stop`.
    pub slow_mkdir_ms: u64,
}

/// Counters for assertions.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ICloudStats {
    pub sign_ins: u32,
    pub codes_pushed: u32,
    pub sms_sent: u32,
    pub forwarded: u32,
    /// Slow folder jobs started / stopped by `job/stop` before finishing.
    pub slow_jobs: u32,
    pub jobs_stopped: u32,
}

#[derive(Debug, Default)]
struct World {
    faults: ICloudFaults,
    stats: ICloudStats,
    /// `Some(session_ok)` when the `icloud` remote exists.
    remote: Option<bool>,
    /// Jobs the fake runs itself ([`ICloudFaults::slow_mkdir_ms`]).
    jobs: std::collections::HashMap<i64, SlowJob>,
}

#[derive(Debug, Default, Clone, Copy)]
struct SlowJob {
    finished: bool,
    stopped: bool,
}

/// Ids of the fake's own jobs (far above rclone's).
const SLOW_JOB_BASE: i64 = 1 << 40;

fn job_id(p: &Value) -> Option<i64> {
    let id = p["jobid"].as_i64().or_else(|| {
        p["group"]
            .as_str()
            .and_then(|g| g.strip_prefix("job/"))
            .and_then(|n| n.parse().ok())
    })?;
    (id >= SLOW_JOB_BASE).then_some(id)
}

/// `job/*` and `core/stats*` calls about one of the fake's own jobs.
fn slow_job_call(method: &str, id: i64, w: &mut World) -> (u16, Value) {
    let Some(j) = w.jobs.get_mut(&id) else {
        return rc_error(method, "job not found");
    };
    match method {
        "job/stop" => {
            if !j.finished && !j.stopped {
                j.stopped = true;
                w.stats.jobs_stopped += 1;
            }
            (200, json!({}))
        }
        "job/status" => {
            let ok = j.finished && !j.stopped;
            (
                200,
                json!({ "id": id, "finished": j.finished || j.stopped, "success": ok,
                        "error": if j.stopped { "context canceled" } else { "" }, "output": {} }),
            )
        }
        "core/stats" => (200, json!({ "bytes": 0 })),
        _ => (200, json!({})),
    }
}

/// Start a slow `operations/mkdir` job: the folder appears after `ms`
/// unless the job is stopped first.
fn start_slow_mkdir(world: &Arc<Mutex<World>>, w: &mut World, p: &Value, local_root: &str, ms: u64) -> (u16, Value) {
    let id = SLOW_JOB_BASE + i64::from(w.stats.slow_jobs);
    w.stats.slow_jobs += 1;
    w.jobs.insert(id, SlowJob::default());
    let mut p = p.clone();
    rewrite(&mut p, local_root);
    let dir = Path::new(p["fs"].as_str().unwrap_or_default()).join(p["remote"].as_str().unwrap_or_default());
    let world = world.clone();
    std::thread::spawn(move || {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            if world.lock().unwrap_or_else(|e| e.into_inner()).jobs[&id].stopped {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::create_dir_all(&dir);
        if let Some(j) = world.lock().unwrap_or_else(|e| e.into_inner()).jobs.get_mut(&id) {
            j.finished = true;
        }
    });
    (200, json!({ "jobid": id }))
}

/// The running fake.
pub struct FakeICloud {
    endpoint: RcEndpoint,
    world: Arc<Mutex<World>>,
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
    root: PathBuf,
    upstream: Option<Arc<Rcd>>,
    scratch: Option<PathBuf>,
}

impl std::fmt::Debug for FakeICloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeICloud")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn token() -> String {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).expect("random");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

impl FakeICloud {
    /// Start on a random port. `root` stands in for iCloud Drive; `rclone`
    /// is the slim sidecar used for file operations (`None`: sign-in only).
    pub fn start(root: &Path, rclone: Option<PathBuf>) -> Self {
        Self::start_on("127.0.0.1:0", root, rclone)
    }

    pub fn start_on(addr: &str, root: &Path, rclone: Option<PathBuf>) -> Self {
        std::fs::create_dir_all(root).expect("fake iCloud root");
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let (upstream, scratch) = match rclone {
            Some(bin) => {
                let dir = std::env::temp_dir().join(format!("rustash-fake-icloud-{}", token()));
                let rcd = Rcd::new(RcdSource::Spawn(Box::new(SidecarOptions {
                    binary: bin,
                    dir: PrivateDir::new(&dir),
                    config_pass: zeroize::Zeroizing::new(token()),
                    log_level: "NOTICE",
                })));
                rcd.ensure_started().expect("start the upstream rclone sidecar");
                (Some(Arc::new(rcd)), Some(dir))
            }
            None => (None, None),
        };
        let server = Arc::new(Server::http(addr).expect("bind fake iCloud rc server"));
        let port = server.server_addr().to_ip().expect("ip listener").port();
        let endpoint = RcEndpoint {
            base: format!("http://127.0.0.1:{port}"),
            user: format!("u{}", token()),
            pass: zeroize::Zeroizing::new(token()),
        };
        let auth = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", endpoint.user, endpoint.pass.as_str()))
        );
        let world = Arc::new(Mutex::new(World::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        let local_root = format!("{}/", root.to_string_lossy().replace('\\', "/"));
        for _ in 0..8 {
            let (server, world, stop, auth, up, lr) = (
                server.clone(),
                world.clone(),
                stop.clone(),
                auth.clone(),
                upstream.clone(),
                local_root.clone(),
            );
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match server.recv_timeout(Duration::from_millis(100)) {
                        Ok(Some(req)) => handle(req, &world, &auth, up.as_deref(), &lr),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            }));
        }
        Self {
            endpoint,
            world,
            server,
            stop,
            threads,
            root,
            upstream,
            scratch,
        }
    }

    pub fn endpoint(&self) -> &RcEndpoint {
        &self.endpoint
    }

    /// The folder standing in for iCloud Drive.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn has_upstream(&self) -> bool {
        self.upstream.is_some()
    }

    pub fn set(&self, f: impl FnOnce(&mut ICloudFaults)) {
        f(&mut self.world.lock().unwrap_or_else(|p| p.into_inner()).faults);
    }

    /// The user turns "Access iCloud Data on the Web" on: the saved session
    /// is now stale (rclone's cached `pcsRequired`) until the next sign-in.
    pub fn turn_on_web_access(&self) {
        self.set(|f| {
            f.web_access_off = false;
            f.stale_session = true;
        });
    }

    pub fn stats(&self) -> ICloudStats {
        self.world.lock().unwrap_or_else(|p| p.into_inner()).stats.clone()
    }

    pub fn signed_in(&self) -> bool {
        self.world.lock().unwrap_or_else(|p| p.into_inner()).remote == Some(true)
    }
}

impl Drop for FakeICloud {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.server.unblock();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        if let Some(u) = self.upstream.take() {
            u.stop();
        }
        if let Some(d) = self.scratch.take() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

fn reply(req: Request, status: u16, body: &Value) {
    let h = Header::from_bytes("Content-Type", "application/json").expect("header");
    let _ = req.respond(
        Response::from_string(body.to_string())
            .with_status_code(status)
            .with_header(h),
    );
}

fn rc_error(method: &str, msg: &str) -> (u16, Value) {
    (500, json!({ "error": msg, "path": method, "status": 500 }))
}

fn ask_code(error: Option<&str>) -> Value {
    json!({
        "State": "2fa_do",
        "Option": { "Name": "config_2fa",
            "Help": "Two-factor authentication: enter your 2FA code or type 'sms' for a text message" },
        "Error": error.unwrap_or_default(),
    })
}

fn ask_phone() -> Value {
    json!({
        "State": "2fa_sms_select",
        "Option": { "Name": "config_2fa_phone", "Help": "Select phone number for SMS verification",
            "Examples": [ { "Value": "1_sms", "Help": "+1 (•••) •••-••12" }, { "Value": "2_voice", "Help": "+44 ••••• •••34 (voice)" } ] },
        "Error": "",
    })
}

fn ask_sms(id: &str, mode: &str) -> Value {
    json!({
        "State": format!("2fa_sms_{id}_{mode}"),
        "Option": { "Name": "config_2fa_sms", "Help": "Enter the verification code sent to +1 (•••) •••-••12" },
        "Error": "",
    })
}

fn done(w: &mut World) -> Value {
    w.remote = Some(true);
    w.stats.sign_ins += 1;
    // A fresh session fixes stale/expired state (web access must still be on).
    w.faults.stale_session = false;
    w.faults.trust_expired = false;
    json!({ "State": "", "Option": null, "Error": "", "Result": "" })
}

fn push_code(w: &mut World) -> Value {
    if w.faults.no_trusted_devices {
        return ask_phone();
    }
    w.stats.codes_pushed += 1;
    ask_code(None)
}

/// rclone-side config calls (Apple's part of the sign-in).
fn config_call(method: &str, p: &Value, w: &mut World) -> (u16, Value) {
    match method {
        "config/listremotes" => (
            200,
            json!({ "remotes": if w.remote.is_some() { vec!["icloud"] } else { vec![] } }),
        ),
        "config/delete" => {
            if p["name"] == "icloud" {
                w.remote = None;
            }
            (200, json!({}))
        }
        "config/create" => {
            if p["type"] != "iclouddrive" {
                return rc_error(method, "the fake iCloud only knows type iclouddrive");
            }
            w.remote = None;
            let id = p["parameters"]["apple_id"].as_str().unwrap_or_default();
            let pw = p["parameters"]["password"].as_str().unwrap_or_default();
            if id.is_empty() {
                return rc_error(method, "an Apple ID is required");
            }
            if !id.eq_ignore_ascii_case(FAKE_APPLE_ID) || pw != FAKE_APPLE_PASSWORD {
                return rc_error(method, "sign in failed: incorrect username or password");
            }
            w.remote = Some(false);
            (200, push_code(w))
        }
        "config/update" => {
            let opt = &p["opt"];
            if w.remote.is_none() {
                return rc_error(method, "couldn't find type field in config");
            }
            if opt["continue"] != true {
                // Re-verify: state "" with the saved password.
                w.remote = Some(false);
                return (200, push_code(w));
            }
            let state = opt["state"].as_str().unwrap_or_default();
            let result = opt["result"].as_str().unwrap_or_default();
            match state {
                "2fa_do" if result.is_empty() => (200, ask_code(Some("2FA codes can't be blank"))),
                "2fa_do" if result.eq_ignore_ascii_case("sms") => (200, ask_phone()),
                "2fa_do" if result == FAKE_2FA_CODE => (200, done(w)),
                "2fa_do" => rc_error(
                    method,
                    "validate2FACode failed: HTTP error 400 (400 Bad Request) returned body: \"{\\\"service_errors\\\":[{\\\"code\\\":\\\"-21669\\\"}]}\"",
                ),
                "2fa_sms_select" => match result.split_once('_') {
                    Some((id @ ("1" | "2"), mode)) => {
                        w.stats.sms_sent += 1;
                        (200, ask_sms(id, mode))
                    }
                    _ => rc_error(method, &format!("invalid phone selection {result:?}")),
                },
                s if s.starts_with("2fa_sms_") => {
                    if result == FAKE_SMS_CODE {
                        (200, done(w))
                    } else {
                        rc_error(method, "validateSMSCode: HTTP error 400 (400 Bad Request)")
                    }
                }
                other => rc_error(method, &format!("unknown state {other:?}")),
            }
        }
        _ => rc_error(method, "not supported by the fake iCloud"),
    }
}

/// Whether a call addresses iCloud (`icloud:` fs strings).
fn touches_icloud(p: &Value) -> bool {
    ["fs", "srcFs", "dstFs"]
        .iter()
        .any(|k| p[k].as_str().is_some_and(|s| s.starts_with("icloud:")))
}

fn icloud_problem(w: &World) -> Option<&'static str> {
    match w.remote {
        None => Some("didn't find section in config file (\"icloud\")"),
        Some(false) => Some("missing icloud trust token: try refreshing it with \"rclone config reconnect icloud:\""),
        Some(true) if w.faults.adp => Some(ADP_TIMEOUT),
        Some(true) if w.faults.web_access_off => Some(DRS_412),
        Some(true) if w.faults.stale_session => Some(STALE_421),
        Some(true) if w.faults.trust_expired => Some(TRUST_EXPIRED),
        Some(true) => None,
    }
}

fn rewrite(p: &mut Value, local_root: &str) {
    for k in ["fs", "srcFs", "dstFs"] {
        if let Some(s) = p[k].as_str()
            && let Some(rest) = s.strip_prefix("icloud:")
        {
            p[k] = json!(format!("{local_root}{}", rest.trim_start_matches('/')));
        }
    }
}

fn handle(mut req: Request, world: &Arc<Mutex<World>>, auth: &str, upstream: Option<&Rcd>, local_root: &str) {
    let ok_auth = req
        .headers()
        .iter()
        .any(|h| h.field.equiv("Authorization") && h.value.as_str() == auth);
    if !ok_auth {
        return reply(req, 401, &json!({ "error": "authentication required", "status": 401 }));
    }
    let method = req.url().trim_start_matches('/').to_owned();
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    let mut p: Value = serde_json::from_str(&body).unwrap_or(json!({}));

    let (status, out) = {
        let mut w = world.lock().unwrap_or_else(|e| e.into_inner());
        match method.as_str() {
            "rc/noop" => (200, p.clone()),
            "core/version" => (200, json!({ "version": "v1.76.0-fake-icloud" })),
            "core/quit" | "fscache/clear" => (200, json!({})),
            "fake/faults" => {
                if let Ok(f) = serde_json::from_value::<ICloudFaults>(p.clone()) {
                    w.faults = f;
                }
                (200, json!({ "faults": w.faults, "stats": w.stats }))
            }
            "fake/turn-on-web-access" => {
                w.faults.web_access_off = false;
                w.faults.stale_session = true;
                (200, json!({}))
            }
            m if m.starts_with("config/") => config_call(m, &p, &mut w),
            m if (m.starts_with("job/") || m.starts_with("core/stats")) && job_id(&p).is_some() => {
                slow_job_call(m, job_id(&p).unwrap_or_default(), &mut w)
            }
            "operations/mkdir"
                if w.faults.slow_mkdir_ms > 0
                    && p["_async"] == true
                    && touches_icloud(&p)
                    && icloud_problem(&w).is_none() =>
            {
                let ms = w.faults.slow_mkdir_ms;
                start_slow_mkdir(world, &mut w, &p, local_root, ms)
            }
            m => {
                if touches_icloud(&p)
                    && let Some(problem) = icloud_problem(&w)
                {
                    rc_error(m, problem)
                } else {
                    w.stats.forwarded += 1;
                    (0, Value::Null) // forward below, without holding the lock
                }
            }
        }
    };
    if status != 0 {
        return reply(req, status, &out);
    }
    let Some(up) = upstream else {
        // Sign-in probes only: an empty iCloud Drive.
        if method == "operations/list" {
            return reply(req, 200, &json!({ "list": [] }));
        }
        return reply(
            req,
            500,
            &json!({ "error": "the fake iCloud has no rclone sidecar for file operations", "status": 500 }),
        );
    };
    rewrite(&mut p, local_root);
    match up.call(&method, p) {
        Ok(v) => reply(req, 200, &v),
        Err(RcError::Failed { status, message, .. }) => {
            reply(req, status, &json!({ "error": message, "status": status }))
        }
        Err(e) => reply(req, 502, &json!({ "error": e.to_string(), "status": 502 })),
    }
}
