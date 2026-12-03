//! Start the slim rclone as `rcd` with a private, encrypted config and talk to
//! its remote-control API. This is the shape `rustash-rclone` will take in
//! Phase 3 (plan §9.4); here it is deliberately small and blocking.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Env var used to hand the config key to `--password-command` (this binary's
/// hidden `print-config-pass` subcommand) when creating the encrypted config.
pub const CONFIG_PASS_ENV: &str = "RUSTASH_SPIKE_CONFIG_PASS";

/// Files the harness keeps in its private state directory (outside the repo).
pub struct StateDir {
    pub root: PathBuf,
}

impl StateDir {
    pub fn new(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        restrict_dir(&root)?;
        Ok(Self { root })
    }
    pub fn rclone_conf(&self) -> PathBuf {
        self.root.join("icloud.rclone.conf")
    }
    pub fn key_file(&self) -> PathBuf {
        self.root.join("config.key")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn log_file(&self) -> PathBuf {
        self.root.join("rclone.log")
    }
    pub fn session_file(&self) -> PathBuf {
        self.root.join("session.json")
    }

    /// Random 256-bit key for rclone's config encryption. In the product it
    /// lives in Rustash's vault (§9.4 step 4); the spike keeps it in a
    /// user-only file next to the encrypted config so sessions survive between
    /// runs (needed to observe trust-token expiry).
    pub fn config_key(&self) -> Result<String> {
        let path = self.key_file();
        if let Ok(k) = std::fs::read_to_string(&path) {
            return Ok(k.trim().to_owned());
        }
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| anyhow!("getrandom: {e}"))?;
        let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        write_private(&path, key.as_bytes())?;
        Ok(key)
    }
}

#[cfg(unix)]
fn restrict_dir(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}
#[cfg(not(unix))]
fn restrict_dir(_p: &Path) -> Result<()> {
    // %LOCALAPPDATA% is already per-user on Windows.
    Ok(())
}

pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(data)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)?;
        Ok(())
    }
}

fn random_token() -> Result<String> {
    let mut raw = [0u8; 18];
    getrandom::fill(&mut raw).map_err(|e| anyhow!("getrandom: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
}

/// Remove every `RCLONE_*` variable so the user's own rclone setup cannot leak in.
fn isolate_env(cmd: &mut Command) {
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("RCLONE_") {
            cmd.env_remove(k);
        }
    }
}

/// Create an empty, encrypted rclone config if none exists yet, so secrets
/// never touch disk unencrypted.
pub fn ensure_encrypted_config(rclone: &Path, state: &StateDir, key: &str) -> Result<()> {
    let conf = state.rclone_conf();
    if conf.exists() {
        return Ok(());
    }
    let me = std::env::current_exe().context("locating harness executable")?;
    // rclone splits --password-command on spaces, honouring double quotes.
    let pw_cmd = format!("\"{}\" print-config-pass", me.display());
    let mut cmd = Command::new(rclone);
    isolate_env(&mut cmd);
    let out = cmd
        .arg("--config")
        .arg(&conf)
        .arg("--password-command")
        .arg(&pw_cmd)
        .args(["config", "encryption", "set"])
        .env(CONFIG_PASS_ENV, key)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {}", rclone.display()))?;
    if !out.status.success() {
        bail!(
            "creating encrypted rclone config failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = std::fs::read_to_string(&conf).unwrap_or_default();
    if !text.contains("RCLONE_ENCRYPT_V0:") {
        bail!("rclone did not write an encrypted config at {}", conf.display());
    }
    Ok(())
}

/// A running `rclone rcd` child process.
pub struct Sidecar {
    child: Child,
    base: String,
    auth: String,
    agent: ureq::Agent,
    pub version: String,
}

impl Sidecar {
    pub fn start(rclone: &Path, state: &StateDir, key: &str, debug: bool) -> Result<Self> {
        ensure_encrypted_config(rclone, state, key)?;
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let user = random_token()?;
        let pass = random_token()?;
        let mut cmd = Command::new(rclone);
        isolate_env(&mut cmd);
        cmd.arg("rcd")
            .arg("--rc-addr")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--config")
            .arg(state.rclone_conf())
            .arg("--cache-dir")
            .arg(state.cache_dir())
            .arg("--log-file")
            .arg(state.log_file())
            .args(["--log-level", if debug { "DEBUG" } else { "NOTICE" }])
            // Secrets go through the environment, never argv (§9.4).
            .env("RCLONE_RC_USER", &user)
            .env("RCLONE_RC_PASS", &pass)
            .env("RCLONE_CONFIG_PASS", key)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = cmd
            .spawn()
            .with_context(|| format!("starting {} rcd", rclone.display()))?;

        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(900)))
            .build()
            .into();
        let auth = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
        );
        let mut sc = Self {
            child,
            base: format!("http://127.0.0.1:{port}"),
            auth,
            agent,
            version: String::new(),
        };

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = sc.child.try_wait()? {
                bail!("rclone rcd exited early ({status}); see {}", state.log_file().display());
            }
            if sc.call("rc/noop", json!({})).is_ok() {
                break;
            }
            if Instant::now() > deadline {
                bail!(
                    "rclone rcd did not become ready within 20 s; see {}",
                    state.log_file().display()
                );
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        sc.version = sc
            .call("core/version", json!({}))?
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned();
        Ok(sc)
    }

    /// POST an rc call. rc errors come back as `{"error": "..."}` with a non-2xx status.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let mut resp = self
            .agent
            .post(&format!("{}/{method}", self.base))
            .header("Authorization", &self.auth)
            .send_json(&params)
            .with_context(|| format!("rc {method}: request failed"))?;
        let status = resp.status();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if status.is_success() {
            Ok(body)
        } else {
            let msg = body
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| body.to_string());
            Err(anyhow!("rc {method} failed (HTTP {}): {msg}", status.as_u16()))
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        let _ = self.call("core/quit", json!({}));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
