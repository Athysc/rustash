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
/// Network limits handed to rclone. Its defaults (`--timeout 5m`,
/// `--low-level-retries 10`) let one stuck iCloud request block a run for
/// close to an hour without a word; these bound it to minutes while staying
/// generous for slow uploads (`--timeout` is an idle timeout, not a cap on
/// the transfer). Rustash's own GUI watchdog reports stalls well before.
pub const NETWORK_FLAGS: [&str; 6] = ["--contimeout", "30s", "--timeout", "3m", "--low-level-retries", "5"];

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

fn open_log_for_stderr(dir: &PrivateDir) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(dir.log_file())
}

/// Current size of the sidecar log (a mark for [`log_since`]).
pub fn log_size(dir: &PrivateDir) -> u64 {
    std::fs::metadata(dir.log_file()).map(|m| m.len()).unwrap_or(0)
}

/// The last `max` log entries written after `mark` (from [`log_size`]),
/// oldest first. Multi-line entries (JSON error bodies) are folded onto one
/// line, routine start-up notices are dropped, long entries are shortened.
pub fn log_since(dir: &PrivateDir, mark: u64, max: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    /// Read at most this much from the end.
    const WINDOW: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(dir.log_file()) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    // Truncated (new sidecar) since the mark: read it all.
    let mark = if mark > len { 0 } else { mark };
    let start = mark.max(len.saturating_sub(WINDOW));
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    parse_log(&String::from_utf8_lossy(&buf), max)
}

fn parse_log(text: &str, max: usize) -> Vec<String> {
    const MAX_CHARS: usize = 240;
    let is_entry = |l: &str| l.len() > 19 && l.as_bytes()[4] == b'/' && l.as_bytes()[0].is_ascii_digit();
    let mut entries: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if is_entry(line) {
            entries.push(t.to_owned());
        } else if let Some(last) = entries.last_mut() {
            last.push(' ');
            last.push_str(t);
        } else {
            // A partial entry at the start of the window, or stderr output.
            entries.push(t.to_owned());
        }
    }
    entries.retain(|e| !e.contains("Serving remote control on"));
    let skip = entries.len().saturating_sub(max);
    entries
        .into_iter()
        .skip(skip)
        .map(|e| {
            if e.chars().count() > MAX_CHARS {
                format!("{}…", e.chars().take(MAX_CHARS).collect::<String>())
            } else {
                e
            }
        })
        .collect()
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
            .args(NETWORK_FLAGS)
            // Secrets go through the environment, never argv (§9.4).
            .env("RCLONE_RC_USER", &*user)
            .env("RCLONE_RC_PASS", &*pass)
            .env("RCLONE_CONFIG_PASS", &*o.config_pass)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // rclone moves its own stderr into `--log-file`, but anything
            // printed before that (bad flags, a Go panic at start-up) would
            // be lost: append it to the same log.
            .stderr(open_log_for_stderr(&o.dir).map_or_else(|_| Stdio::null(), Stdio::from));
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

    /// Call only if a server is already up: never starts or restarts one
    /// (status watchers must not wake a stopped sidecar). `None` = not running.
    pub fn peek(&self, method: &str, params: Value) -> Option<Result<Value, RcError>> {
        let r = self.lock().running.clone()?;
        Some(r.client().quick(Duration::from_secs(3)).call(method, params))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_entries_are_folded_filtered_and_limited() {
        let log = "2026/12/16 20:08:45 NOTICE: Serving remote control on http://127.0.0.1:39687/\n\
2026/12/16 20:11:27 ERROR : a: error listing: directory not found\n\
2026/12/16 20:12:00 ERROR : rc: \"config/create\": error: 401 : {\n  \"code\" : \"-20283\"\n}\n\
2026/12/16 20:13:00 NOTICE: b: retrying\n";
        let got = parse_log(log, 2);
        assert_eq!(
            got,
            vec![
                "2026/12/16 20:12:00 ERROR : rc: \"config/create\": error: 401 : { \"code\" : \"-20283\" }".to_owned(),
                "2026/12/16 20:13:00 NOTICE: b: retrying".to_owned(),
            ]
        );
        assert!(parse_log(log, 10).iter().all(|e| !e.contains("Serving remote control")));
        let long = format!("2026/12/16 20:13:00 ERROR : {}", "x".repeat(500));
        assert!(parse_log(&long, 1)[0].ends_with('…'));
    }

    #[test]
    fn log_since_reads_only_new_entries() {
        let d = tempfile::tempdir().unwrap();
        let dir = PrivateDir::new(d.path());
        dir.ensure().unwrap();
        std::fs::write(dir.log_file(), "2026/12/16 20:00:00 ERROR : old\n").unwrap();
        let mark = log_size(&dir);
        assert!(log_since(&dir, mark, 5).is_empty());
        let mut f = std::fs::OpenOptions::new().append(true).open(dir.log_file()).unwrap();
        std::io::Write::write_all(&mut f, b"2026/12/16 20:01:00 ERROR : new\n").unwrap();
        assert_eq!(
            log_since(&dir, mark, 5),
            vec!["2026/12/16 20:01:00 ERROR : new".to_owned()]
        );
        // A shorter file than the mark (log truncated at sidecar start): all of it.
        std::fs::write(dir.log_file(), "2026/12/16 20:02:00 NOTICE: x\n").unwrap();
        assert_eq!(log_since(&dir, 10_000, 5).len(), 1);
    }
}
