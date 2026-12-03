//! The `rclone rcd` child process (plan §9.4 step 1).
//!
//! - started on demand on `127.0.0.1:<random port>`;
//! - random per-launch rc credentials, passed through the child's
//!   environment (`RCLONE_RC_USER` / `RCLONE_RC_PASS`), never argv;
//! - the private encrypted config, its password in `RCLONE_CONFIG_PASS`;
//! - every `RCLONE_*` variable of the user's environment is removed first,
//!   so the user's own rclone setup cannot leak in;
//! - health check (`rc/noop`) before use, graceful `core/quit` on shutdown
//!   (kill after a grace period), and a restart if the process died.
//!
//! [`Rcd`] wraps it for callers: it starts lazily, restarts after a crash
//! (retrying the failed call once), and stops when dropped.

use crate::conf::PrivateDir;
use crate::rc::{Rc, RcClient, RcEndpoint, RcError};
use base64::Engine;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// How long the sidecar may take to answer its first `rc/noop`.
pub const START_TIMEOUT: Duration = Duration::from_secs(20);
/// Grace period after `core/quit` before the process is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// Restarts after crashes allowed per [`Rcd`].
pub const MAX_RESTARTS: u32 = 3;
/// The sidecar log is truncated at start when it grows beyond this.
const MAX_LOG: u64 = 4 * 1024 * 1024;

/// What to start.
pub struct SidecarOptions {
    pub binary: PathBuf,
    pub dir: PrivateDir,
    /// rclone config password (from the vault).
    pub config_pass: Zeroizing<String>,
    /// rclone `--log-level` (`NOTICE` by default; `DEBUG` fingerprints
    /// cookies but is still for troubleshooting only).
    pub log_level: &'static str,
}

impl std::fmt::Debug for SidecarOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidecarOptions")
            .field("binary", &self.binary)
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

fn random_token() -> Zeroizing<String> {
    let mut raw = [0u8; 18];
    getrandom::fill(&mut raw).expect("OS random number generator");
    Zeroizing::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
}

/// Remove every `RCLONE_*` variable from the child's environment.
pub fn isolate_env(cmd: &mut Command) {
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("RCLONE_") {
            cmd.env_remove(k);
        }
    }
}

/// Every sidecar child this process started, so a hard exit (second Ctrl-C,
/// app exit without destructors) can still stop them: see [`kill_all`].
static LIVE: std::sync::Mutex<Vec<std::sync::Weak<std::sync::Mutex<Child>>>> = std::sync::Mutex::new(Vec::new());

/// Kill every sidecar this process started that is still running. Call it
/// before `std::process::exit` and on application exit; normal shutdown goes
/// through [`Sidecar::stop`] / `Drop`.
pub fn kill_all() {
    let live = std::mem::take(&mut *LIVE.lock().unwrap_or_else(|e| e.into_inner()));
    for c in live.iter().filter_map(std::sync::Weak::upgrade) {
        let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(c.try_wait(), Ok(None)) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// A running `rclone rcd`.
pub struct Sidecar {
    child: std::sync::Arc<std::sync::Mutex<Child>>,
    client: RcClient,
    endpoint: RcEndpoint,
    pub version: String,
}

impl std::fmt::Debug for Sidecar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sidecar")
            .field("pid", &self.pid())
            .field("base", &self.endpoint.base)
            .field("version", &self.version)
            .finish()
    }
}

impl Sidecar {
    /// Start the sidecar and wait until it answers.
    pub fn start(o: &SidecarOptions) -> Result<Self, RcError> {
        o.dir
            .ensure_encrypted_config(&o.config_pass)
            .map_err(|e| RcError::Sidecar(format!("cannot prepare {}: {e}", o.dir.root.display())))?;
        if std::fs::metadata(o.dir.log_file()).is_ok_and(|m| m.len() > MAX_LOG) {
            let _ = std::fs::remove_file(o.dir.log_file());
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| RcError::Sidecar(format!("no free local port: {e}")))?
            .port();
        let user = random_token();
        let pass = random_token();
        let mut cmd = Command::new(&o.binary);
        isolate_env(&mut cmd);
        cmd.arg("rcd")
            .arg("--rc-addr")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--config")
            .arg(o.dir.config())
            .arg("--cache-dir")
            .arg(o.dir.cache_dir())
            .arg("--log-file")
            .arg(o.dir.log_file())
            .args(["--log-level", o.log_level])
            .arg("--ask-password=false")
            // Secrets go through the environment, never argv (§9.4).
            .env("RCLONE_RC_USER", &*user)
            .env("RCLONE_RC_PASS", &*pass)
            .env("RCLONE_CONFIG_PASS", &*o.config_pass)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: no console window flashing up from the GUI.
            cmd.creation_flags(0x0800_0000);
        }
        let child = std::sync::Arc::new(std::sync::Mutex::new(
            cmd.spawn()
                .map_err(|e| RcError::Sidecar(format!("cannot start {}: {e}", o.binary.display())))?,
        ));
        {
            let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
            live.retain(|w| w.strong_count() > 0);
            live.push(std::sync::Arc::downgrade(&child));
        }
        let endpoint = RcEndpoint {
            base: format!("http://127.0.0.1:{port}"),
            user: user.to_string(),
            pass,
        };
        let mut sc = Self {
            client: RcClient::new(&endpoint),
            child,
            endpoint,
            version: String::new(),
        };
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Ok(Some(status)) = sc.proc().try_wait() {
                return Err(RcError::Sidecar(format!(
                    "the rclone sidecar exited during start-up ({status}); see {}",
                    o.dir.log_file().display()
                )));
            }
            if sc.client.call("rc/noop", json!({})).is_ok() {
                break;
            }
            if Instant::now() > deadline {
                sc.kill();
                return Err(RcError::Sidecar(format!(
                    "the rclone sidecar did not answer within {} s; see {}",
                    START_TIMEOUT.as_secs(),
                    o.dir.log_file().display()
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // rclone reads the config lazily: prove now that our key opens it,
        // so a wrong or lost key surfaces as a clear error, not later.
        if let Err(e) = sc.client.call("config/listremotes", json!({})) {
            sc.kill();
            return Err(RcError::Sidecar(format!(
                "the private iCloud config cannot be opened with the key from the vault ({}); \
                 sign in to iCloud again to replace it",
                e.message()
            )));
        }
        sc.version = sc
            .client
            .call("core/version", json!({}))
            .ok()
            .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        tracing::debug!(pid = sc.pid(), version = %sc.version, "rclone sidecar started");
        Ok(sc)
    }

    fn proc(&self) -> std::sync::MutexGuard<'_, Child> {
        self.child.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn pid(&self) -> u32 {
        self.proc().id()
    }

    /// Where it listens, with its per-launch credentials.
    pub fn endpoint(&self) -> &RcEndpoint {
        &self.endpoint
    }

    /// `true` while the process is alive.
    pub fn is_running(&mut self) -> bool {
        matches!(self.proc().try_wait(), Ok(None))
    }

    /// Ask rclone to quit, then kill it after a grace period.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if !self.is_running() {
            let _ = self.proc().wait();
            return;
        }
        let _ = self.client.call("core/quit", json!({}));
        let deadline = Instant::now() + STOP_GRACE;
        while Instant::now() < deadline {
            if !self.is_running() {
                let _ = self.proc().wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.kill();
    }

    fn kill(&mut self) {
        let mut c = self.proc();
        let _ = c.kill();
        let _ = c.wait();
    }

    /// Kill without asking (tests simulate a crash with this).
    pub fn kill_now(&mut self) {
        self.kill();
    }
}

impl Rc for Sidecar {
    fn call(&self, method: &str, params: Value) -> Result<Value, RcError> {
        self.client.call(method, params)
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// How [`Rcd`] gets its server.
pub enum RcdSource {
    /// Start the bundled sidecar.
    Spawn(Box<SidecarOptions>),
    /// Use an rc server that is already running (test fakes).
    Connect(RcEndpoint),
}

/// A lazily started, self-restarting sidecar shared by a run's threads.
pub struct Rcd {
    source: RcdSource,
    inner: Mutex<Inner>,
}

struct Inner {
    running: Option<std::sync::Arc<Running>>,
    restarts: u32,
}

enum Running {
    Own(Box<Mutex<Sidecar>>, RcClient),
    Remote(RcClient),
}

impl Running {
    fn client(&self) -> &RcClient {
        match self {
            Self::Own(_, c) | Self::Remote(c) => c,
        }
    }
    /// `false` if our own child process has exited.
    fn alive(&self) -> bool {
        match self {
            Self::Own(sc, _) => sc.lock().unwrap_or_else(|p| p.into_inner()).is_running(),
            Self::Remote(_) => true,
        }
    }
}

impl std::fmt::Debug for Rcd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rcd").finish_non_exhaustive()
    }
}

impl Rcd {
    pub fn new(source: RcdSource) -> Self {
        Self {
            source,
            inner: Mutex::new(Inner {
                running: None,
                restarts: 0,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn running(&self) -> Result<std::sync::Arc<Running>, RcError> {
        let mut g = self.lock();
        if let Some(r) = &g.running {
            return Ok(r.clone());
        }
        let r = std::sync::Arc::new(match &self.source {
            RcdSource::Spawn(o) => {
                let sc = Sidecar::start(o)?;
                let client = RcClient::new(&sc.endpoint);
                Running::Own(Box::new(Mutex::new(sc)), client)
            }
            RcdSource::Connect(ep) => Running::Remote(RcClient::new(ep)),
        });
        g.running = Some(r.clone());
        Ok(r)
    }

    /// Start now (sign-in shows "starting" errors early).
    pub fn ensure_started(&self) -> Result<(), RcError> {
        self.running().map(|_| ())
    }

    /// Whether a server is up (without starting one).
    pub fn is_started(&self) -> bool {
        self.lock().running.is_some()
    }

    /// PID of our own sidecar, if running.
    pub fn pid(&self) -> Option<u32> {
        match self.lock().running.as_deref() {
            Some(Running::Own(sc, _)) => Some(sc.lock().unwrap_or_else(|p| p.into_inner()).pid()),
            _ => None,
        }
    }

    /// Stop the sidecar (it starts again on the next call).
    pub fn stop(&self) {
        let r = self.lock().running.take();
        if let Some(r) = r {
            match std::sync::Arc::try_unwrap(r) {
                Ok(Running::Own(sc, _)) => (*sc).into_inner().unwrap_or_else(|p| p.into_inner()).stop(),
                Ok(Running::Remote(_)) => {}
                // Still used by another thread: it is stopped when the last user drops it.
                Err(_) => {}
            }
        }
    }

    /// Simulate a crash (tests).
    pub fn kill_for_test(&self) {
        if let Some(Running::Own(sc, _)) = self.lock().running.as_deref() {
            sc.lock().unwrap_or_else(|p| p.into_inner()).kill_now();
        }
    }
}

impl Rc for Rcd {
    fn call(&self, method: &str, params: Value) -> Result<Value, RcError> {
        let r = self.running()?;
        match r.client().call(method, params.clone()) {
            Err(RcError::Transport(msg)) if !r.alive() => {
                // Crashed: drop it, start a new one (bounded), retry once.
                {
                    let mut g = self.lock();
                    if g.running.as_ref().is_some_and(|cur| std::sync::Arc::ptr_eq(cur, &r)) {
                        g.running = None;
                    }
                    g.restarts += 1;
                    if g.restarts > MAX_RESTARTS {
                        return Err(RcError::Sidecar(format!(
                            "the rclone sidecar keeps stopping ({msg}); giving up after {MAX_RESTARTS} restarts"
                        )));
                    }
                }
                tracing::warn!("rclone sidecar stopped unexpectedly ({msg}); restarting it");
                let r = self.running()?;
                r.client().call(method, params)
            }
            other => other,
        }
    }
}

impl Drop for Rcd {
    fn drop(&mut self) {
        self.stop();
    }
}
