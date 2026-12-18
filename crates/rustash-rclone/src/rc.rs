//! Client for rclone's remote-control API (`rclone rcd`).
//!
//! Every call is a `POST /<method>` with a JSON body and HTTP basic auth.
//! Errors come back as `{"error": "...", "status": N, ...}` with a non-2xx
//! status. Calls are blocking, like the rest of Rustash's backends.

use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::Zeroizing;

/// Something that answers rc calls: a running sidecar, or a test fake.
pub trait Rc: Send + Sync {
    fn call(&self, method: &str, params: Value) -> Result<Value, RcError>;
}

/// Why an rc call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RcError {
    /// The sidecar answered with an error. `message` is rclone's text.
    #[error("{message}")]
    Failed {
        method: String,
        status: u16,
        message: String,
    },
    /// The sidecar could not be reached (not running, crashed, refused).
    #[error("the rclone sidecar is not reachable ({0})")]
    Transport(String),
    /// The sidecar could not be started or found.
    #[error("{0}")]
    Sidecar(String),
    /// The call was cancelled by the user.
    #[error("cancelled")]
    Cancelled,
}

impl RcError {
    /// rclone's own message (or ours).
    pub fn message(&self) -> String {
        match self {
            Self::Failed { message, .. } => message.clone(),
            other => other.to_string(),
        }
    }

    /// The entry does not exist.
    pub fn is_not_found(&self) -> bool {
        match self {
            Self::Failed { message, status, .. } => {
                *status == 404
                    || message.contains("object not found")
                    || message.contains("directory not found")
                    || message.contains("file not found")
            }
            _ => false,
        }
    }
}

/// Connection details of an rc server. The password is kept out of `Debug`.
#[derive(Clone)]
pub struct RcEndpoint {
    pub base: String,
    pub user: String,
    pub pass: Zeroizing<String>,
}

impl std::fmt::Debug for RcEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RcEndpoint")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl RcEndpoint {
    /// Parse `http://user:pass@127.0.0.1:port` (test fakes print this form).
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("http://")?;
        let (cred, host) = rest.rsplit_once('@')?;
        let (user, pass) = cred.split_once(':')?;
        Some(Self {
            base: format!("http://{}", host.trim_end_matches('/')),
            user: user.to_owned(),
            pass: Zeroizing::new(pass.to_owned()),
        })
    }

    /// The `http://user:pass@host` form (never log it).
    pub fn to_url(&self) -> String {
        format!(
            "http://{}:{}@{}",
            self.user,
            self.pass.as_str(),
            self.base.trim_start_matches("http://")
        )
    }
}

/// HTTP client for one rc server.
pub struct RcClient {
    base: String,
    auth: Zeroizing<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for RcClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RcClient")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl RcClient {
    /// A client for quick status calls (`core/stats`): gives up after
    /// `timeout`, so a busy or wedged server cannot block the caller.
    pub fn quick(&self, timeout: Duration) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build()
            .into();
        Self {
            base: self.base.clone(),
            auth: self.auth.clone(),
            agent,
        }
    }

    pub fn new(ep: &RcEndpoint) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            // Sign-in can wait up to 5 min for a trusted-device approval
            // (ADP accounts); listings of large trees take a while too.
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .build()
            .into();
        let auth = Zeroizing::new(format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", ep.user, ep.pass.as_str()))
        ));
        Self {
            base: ep.base.clone(),
            auth,
            agent,
        }
    }
}

impl Rc for RcClient {
    fn call(&self, method: &str, params: Value) -> Result<Value, RcError> {
        let body = serde_json::to_string(&params).unwrap_or_else(|_| "{}".into());
        let mut resp = self
            .agent
            .post(&format!("{}/{method}", self.base))
            .header("Authorization", &*self.auth)
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|e| RcError::Transport(e.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .with_config()
            .limit(256 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| RcError::Transport(e.to_string()))?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if (200..300).contains(&status) {
            Ok(body)
        } else {
            let message = body
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| body.to_string());
            Err(RcError::Failed {
                method: method.to_owned(),
                status,
                message,
            })
        }
    }
}

/// rclone's rc output uses Go field names (`State`, `Option`, ...); accept
/// either case.
pub fn field<'a>(v: &'a Value, name: &str) -> &'a Value {
    let lower = name.to_ascii_lowercase();
    v.get(name).or_else(|| v.get(&lower)).unwrap_or(&Value::Null)
}

/// String field (empty if missing).
pub fn str_field(v: &Value, name: &str) -> String {
    field(v, name).as_str().unwrap_or_default().to_owned()
}

/// Run an rc method as an async job, report transferred bytes, and wait for
/// it. `cancel` is polled; when it returns `true` the job is stopped.
pub fn run_job(
    rc: &dyn Rc,
    method: &str,
    params: Value,
    progress: &mut dyn FnMut(u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, RcError> {
    run_job_with(rc, method, params, Some(progress), cancelled, SLOW_POLL_MAX)
}

/// [`run_job`] for a short job with no bytes to report (a folder creation,
/// a stat): polled often, so its end is noticed within [`QUICK_POLL_MAX`]
/// instead of up to [`SLOW_POLL_MAX`] late (a folder on iCloud takes about a
/// second; with one such call per new folder, that wait added up), and
/// without the `core/stats` query per poll.
pub fn run_quick_job(rc: &dyn Rc, method: &str, params: Value, cancelled: &dyn Fn() -> bool) -> Result<Value, RcError> {
    run_job_with(rc, method, params, None, cancelled, QUICK_POLL_MAX)
}

/// Longest wait between two status polls of a transfer.
pub const SLOW_POLL_MAX: Duration = Duration::from_millis(400);
/// Longest wait between two status polls of a short job.
pub const QUICK_POLL_MAX: Duration = Duration::from_millis(40);

/// [`run_job`] polling at most every `max_wait` (shorter for small uploads,
/// which finish in about a second).
pub fn run_job_with(
    rc: &dyn Rc,
    method: &str,
    mut params: Value,
    mut progress: Option<&mut dyn FnMut(u64)>,
    cancelled: &dyn Fn() -> bool,
    max_wait: Duration,
) -> Result<Value, RcError> {
    params["_async"] = json!(true);
    let job = rc.call(method, params)?;
    let Some(id) = job.get("jobid").and_then(Value::as_i64) else {
        // An rc server that ignores `_async` (test fakes for some methods)
        // answers with the result itself.
        return match job {
            Value::Object(_) => Ok(job),
            _ => Err(RcError::Transport(format!("no jobid in the answer to {method}"))),
        };
    };
    let group = format!("job/{id}");
    let mut last = 0u64;
    // Short first waits: most jobs (stat, mkdir on fast remotes) finish at once.
    let mut wait = Duration::from_millis(if max_wait < SLOW_POLL_MAX { 5 } else { 10 });
    loop {
        if cancelled() {
            let _ = rc.call("job/stop", json!({ "jobid": id }));
            let _ = rc.call("core/stats-delete", json!({ "group": group }));
            return Err(RcError::Cancelled);
        }
        let st = rc.call("job/status", json!({ "jobid": id }))?;
        if let Some(progress) = progress.as_deref_mut()
            && let Ok(stats) = rc.call("core/stats", json!({ "group": group }))
            && let Some(b) = stats.get("bytes").and_then(Value::as_u64)
            && b > last
        {
            last = b;
            progress(b);
        }
        if st.get("finished").and_then(Value::as_bool) == Some(true) {
            let _ = rc.call("core/stats-delete", json!({ "group": group }));
            if st.get("success").and_then(Value::as_bool) == Some(true) {
                return Ok(st.get("output").cloned().unwrap_or(Value::Null));
            }
            let message = st
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the rclone job failed")
                .to_owned();
            return Err(RcError::Failed {
                method: method.to_owned(),
                status: 500,
                message,
            });
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(max_wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_url_round_trip_and_debug_hides_password() {
        let ep = RcEndpoint::parse("http://u1:p%2@127.0.0.1:5572/").unwrap();
        assert_eq!(ep.base, "http://127.0.0.1:5572");
        assert_eq!((ep.user.as_str(), ep.pass.as_str()), ("u1", "p%2"));
        assert_eq!(ep.to_url(), "http://u1:p%2@127.0.0.1:5572");
        assert!(!format!("{ep:?}").contains("p%2"));
        assert!(RcEndpoint::parse("https://x").is_none());
    }

    #[test]
    fn not_found_detection() {
        let e = |m: &str| RcError::Failed {
            method: "operations/stat".into(),
            status: 500,
            message: m.into(),
        };
        assert!(e("object not found").is_not_found());
        assert!(e("error listing: directory not found").is_not_found());
        assert!(!e("trust token expired, please reauth").is_not_found());
        assert!(!RcError::Transport("x".into()).is_not_found());
    }
}
