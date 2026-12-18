//! HTTP for the cloud backends: bearer tokens with refresh on `401`,
//! retries with exponential backoff + jitter, `Retry-After` on `429`/`503`,
//! Google's `403 userRateLimitExceeded` (plan §5.8). Synchronous (ureq).
//!
//! Nothing here logs URLs, headers or bodies: upload-session URLs are
//! pre-authenticated and request headers carry tokens.

use rustash_auth::{AuthError, TokenSource};
use rustash_core::backend::BackendError;
use rustash_core::cancel::Cancel;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use ureq::http;

/// Retry behaviour.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Attempts per request (first try included).
    pub attempts: u32,
    pub base: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 7,
            base: Duration::from_millis(500),
            max_delay: Duration::from_secs(64),
        }
    }
}

impl RetryPolicy {
    /// Fast retries for tests.
    pub fn fast() -> Self {
        Self {
            attempts: 8,
            base: Duration::from_millis(5),
            max_delay: Duration::from_millis(50),
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let exp = self.base.saturating_mul(1u32 << attempt.min(16));
        let jitter_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::from(d.subsec_nanos()))
            .unwrap_or(0)
            % (self.base.as_nanos() as u64).max(1);
        (exp + Duration::from_nanos(jitter_ns)).min(self.max_delay)
    }
}

/// Client-side pacing of write requests (a token bucket): Google Drive
/// answers `403 rateLimitExceeded` / `userRateLimitExceeded` to sustained
/// writes beyond about 3 per second per user, and a burst of those costs
/// long backoffs. Shared by every Drive destination of a run (one account).
#[derive(Debug)]
pub struct WritePacer {
    per_s: f64,
    burst: f64,
    /// (tokens, last refill). Tokens go negative: each caller reserves its
    /// slot, then waits for it outside the lock (first come, first served).
    state: std::sync::Mutex<(f64, std::time::Instant)>,
}

impl WritePacer {
    /// `per_s` writes per second on average, `burst` at once after a pause.
    /// `None` (no pacing) if `per_s` is not positive.
    pub fn new(per_s: f64, burst: u32) -> Option<Arc<Self>> {
        if per_s.is_nan() || per_s <= 0.0 {
            return None;
        }
        let burst = f64::from(burst.max(1));
        Some(Arc::new(Self {
            per_s,
            burst,
            state: std::sync::Mutex::new((burst, std::time::Instant::now())),
        }))
    }

    /// Reserve one write; the time to wait before sending it.
    fn reserve(&self) -> Duration {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let now = std::time::Instant::now();
        let refill = now.saturating_duration_since(g.1).as_secs_f64() * self.per_s;
        g.0 = (g.0 + refill).min(self.burst) - 1.0;
        g.1 = now;
        if g.0 >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-g.0 / self.per_s)
        }
    }

    /// Wait for a write slot (stops on Cancel).
    pub fn acquire(&self, cancel: &Cancel) -> Result<(), BackendError> {
        let wait = self.reserve();
        if wait.is_zero() {
            return Ok(());
        }
        sleep_cancellable(wait, cancel)
    }
}

/// Requests that count against Google's write quota: authenticated calls
/// that change something. Upload chunks to a session URL (no bearer token)
/// carry data of a write already counted when the session was opened.
fn is_write(c: &Call<'_>) -> bool {
    c.auth && !matches!(c.method, "GET" | "HEAD")
}

/// A finished HTTP exchange.
pub struct Resp {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    /// A response with this status and JSON body (unit tests).
    #[cfg(test)]
    pub fn for_tests(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// The provider's error code/reason and message, for messages and decisions.
    pub fn error_reason(&self) -> (String, String) {
        let v = self.json();
        let e = &v["error"];
        // Graph: {"error":{"code":"...","message":"..."}}; Drive: {"error":{"errors":[{"reason":"..."}],"message":"..."}}
        let reason = e["errors"][0]["reason"]
            .as_str()
            .or_else(|| e["code"].as_str())
            .or_else(|| e.as_str())
            .unwrap_or("")
            .to_owned();
        let msg = e["message"]
            .as_str()
            .or_else(|| v["error_description"].as_str())
            .unwrap_or("")
            .to_owned();
        (reason, msg)
    }
}

/// Request body.
pub enum Body<'a> {
    Empty,
    Json(Value),
    Bytes(&'a [u8], &'a str),
}

/// One request.
pub struct Call<'a> {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body<'a>,
    /// Send the bearer token (not for pre-authenticated upload/download URLs).
    pub auth: bool,
    /// Retry throttling and server errors here (off for upload chunks, whose
    /// caller resumes from the server's state instead).
    pub retry: bool,
}

impl<'a> Call<'a> {
    pub fn new(method: &'static str, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Body::Empty,
            auth: true,
            retry: true,
        }
    }
    pub fn json(mut self, v: Value) -> Self {
        self.body = Body::Json(v);
        self
    }
    pub fn bytes(mut self, b: &'a [u8], content_type: &'a str) -> Self {
        self.body = Body::Bytes(b, content_type);
        self
    }
    pub fn header(mut self, k: &'static str, v: impl Into<String>) -> Self {
        self.headers.push((k, v.into()));
        self
    }
    pub fn no_auth(mut self) -> Self {
        self.auth = false;
        self
    }
    pub fn no_retry(mut self) -> Self {
        self.retry = false;
        self
    }
}

/// Called when a refresh token is rejected (marks "sign in again").
pub type OnExpired = Arc<dyn Fn(&str) + Send + Sync>;

/// Authenticated client for one provider.
#[derive(Clone)]
pub struct Api {
    agent: ureq::Agent,
    tokens: Arc<TokenSource>,
    pub retry: RetryPolicy,
    on_expired: OnExpired,
    /// Google signals throttling with 403 + reason.
    google: bool,
    /// Paces write requests ([`WritePacer`]); `None` = no pacing.
    pacer: Option<Arc<WritePacer>>,
}

/// Map an [`AuthError`] to a backend error (sign-in problems are exit 3).
pub fn auth_to_backend(e: AuthError) -> BackendError {
    match e {
        e if e.needs_sign_in() => BackendError::SignInNeeded(e.to_string()),
        AuthError::Network(m) => BackendError::Unavailable(format!("cannot reach the sign-in service: {m}")),
        AuthError::NotConfigured(m) => BackendError::Unavailable(m),
        other => BackendError::Other(other.to_string()),
    }
}

fn is_throttle(google: bool, r: &Resp) -> bool {
    match r.status {
        429 | 500 | 502 | 503 | 504 => true,
        403 if google => {
            let (reason, _) = r.error_reason();
            matches!(reason.as_str(), "userRateLimitExceeded" | "rateLimitExceeded")
        }
        _ => false,
    }
}

fn retry_after(r: &Resp) -> Option<Duration> {
    r.header("Retry-After")?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// Sleep, waking up for cancellation.
pub fn sleep_cancellable(d: Duration, cancel: &Cancel) -> Result<(), BackendError> {
    let end = std::time::Instant::now() + d;
    loop {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let now = std::time::Instant::now();
        if now >= end {
            return Ok(());
        }
        std::thread::sleep((end - now).min(Duration::from_millis(100)));
    }
}

impl Api {
    /// `keep_alive: false` opens a connection per request. Only used
    /// against the test fake: its HTTP server (tiny_http) can starve a new
    /// connection while idle keep-alive connections hold its worker threads.
    pub fn new(
        tokens: Arc<TokenSource>,
        retry: RetryPolicy,
        on_expired: OnExpired,
        google: bool,
        keep_alive: bool,
    ) -> Self {
        let idle = if keep_alive { 10 } else { 0 };
        let agent = ureq::Agent::config_builder()
            .max_idle_connections(idle)
            .max_idle_connections_per_host(idle)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(300)))
            .timeout_send_body(Some(Duration::from_secs(900)))
            .timeout_recv_body(Some(Duration::from_secs(900)))
            .user_agent(format!("Rustash/{}", rustash_core::VERSION))
            .build()
            .new_agent();
        Self {
            agent,
            tokens,
            retry,
            on_expired,
            google,
            pacer: None,
        }
    }

    /// Pace this client's write requests (Google Drive).
    pub fn with_pacer(mut self, pacer: Option<Arc<WritePacer>>) -> Self {
        self.pacer = pacer;
        self
    }

    fn provider_label(&self) -> &'static str {
        if self.google { "Google Drive" } else { "OneDrive" }
    }

    pub fn tokens(&self) -> &TokenSource {
        &self.tokens
    }

    /// A current access token (refreshing if needed).
    pub fn access_token(&self) -> Result<String, BackendError> {
        self.tokens.access_token().map_err(|e| self.auth_err(e))
    }

    fn auth_err(&self, e: AuthError) -> BackendError {
        if let AuthError::Expired(m) = &e {
            (self.on_expired)(m);
        }
        auth_to_backend(e)
    }

    fn once(&self, c: &Call<'_>, token: Option<&str>) -> Result<Resp, ureq::Error> {
        let mut b = http::Request::builder().method(c.method).uri(&c.url);
        if let Some(t) = token {
            b = b.header("Authorization", format!("Bearer {t}"));
        }
        for (k, v) in &c.headers {
            b = b.header(*k, v);
        }
        let mut resp = match &c.body {
            Body::Empty => {
                if matches!(c.method, "POST" | "PUT" | "PATCH") {
                    self.agent.run(
                        b.header("Content-Length", "0")
                            .body(&[][..])
                            .map_err(ureq::Error::from)?,
                    )?
                } else {
                    self.agent.run(b.body(()).map_err(ureq::Error::from)?)?
                }
            }
            Body::Json(v) => {
                let bytes = serde_json::to_vec(v).unwrap_or_default();
                self.agent.run(
                    b.header("Content-Type", "application/json")
                        .body(bytes)
                        .map_err(ureq::Error::from)?,
                )?
            }
            Body::Bytes(bytes, ct) => self
                .agent
                .run(b.header("Content-Type", *ct).body(*bytes).map_err(ureq::Error::from)?)?,
        };
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec()?;
        Ok(Resp { status, headers, body })
    }

    /// Send with token refresh and retries. Returns the final response
    /// (callers map non-2xx); transport failures after all retries are
    /// [`BackendError::Unavailable`] (the job stops: offline).
    pub fn send(&self, c: &Call<'_>, cancel: &Cancel) -> Result<Resp, BackendError> {
        let mut attempt = 0u32;
        let mut refreshed = false;
        let mut token = if c.auth { Some(self.access_token()?) } else { None };
        loop {
            if cancel.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            attempt += 1;
            let last = !c.retry || attempt >= self.retry.attempts;
            // Every attempt counts against the quota, retries included.
            if let Some(p) = &self.pacer
                && is_write(c)
            {
                p.acquire(cancel)?;
            }
            match self.once(c, token.as_deref()) {
                Err(e) => {
                    if last {
                        return Err(BackendError::Unavailable(format!("network error: {e}")));
                    }
                    tracing::debug!("network error, retrying (attempt {attempt}): {e}");
                    let wait = self.retry.backoff(attempt);
                    rustash_core::activity::note(format!(
                        "{}: network error ({e}); retry {attempt} of {} in {} s",
                        self.provider_label(),
                        self.retry.attempts - 1,
                        wait.as_secs().max(1)
                    ));
                    sleep_cancellable(wait, cancel)?;
                }
                Ok(r) if r.status == 401 && c.auth => {
                    if refreshed {
                        return Err(BackendError::SignInNeeded(
                            "the provider rejected the sign-in; sign in again".into(),
                        ));
                    }
                    refreshed = true;
                    let rejected = token.take().unwrap_or_default();
                    token = Some(
                        self.tokens
                            .after_unauthorized(&rejected)
                            .map_err(|e| self.auth_err(e))?,
                    );
                }
                Ok(r) if is_throttle(self.google, &r) && !last => {
                    let wait = retry_after(&r)
                        .map(|d| d.min(Duration::from_secs(300)))
                        .unwrap_or_else(|| self.retry.backoff(attempt));
                    tracing::debug!("HTTP {} from the provider, waiting {:?}", r.status, wait);
                    rustash_core::activity::note(format!(
                        "{} is throttling requests (HTTP {}); waiting {} s before retrying",
                        self.provider_label(),
                        r.status,
                        wait.as_secs().max(1)
                    ));
                    sleep_cancellable(wait, cancel)?;
                }
                Ok(r) => return Ok(r),
            }
        }
    }
}

/// Turn a failed response into a backend error.
pub fn http_error(op: &'static str, path: &str, r: &Resp) -> BackendError {
    let (reason, msg) = r.error_reason();
    let detail = if msg.is_empty() { reason.clone() } else { msg };
    match (r.status, reason.as_str()) {
        (404, _) => BackendError::io(op, path, std::io::Error::new(std::io::ErrorKind::NotFound, "not found")),
        (409, _) => BackendError::io(
            op,
            path,
            std::io::Error::new(std::io::ErrorKind::AlreadyExists, "already exists"),
        ),
        (507, _) | (_, "quotaLimitReached" | "storageQuotaExceeded" | "insufficientStorage") => {
            BackendError::Unavailable("the cloud storage is full".into())
        }
        (403, "uploadLimitExceeded" | "dailyLimitExceeded" | "dailyLimitExceededUnreg") => BackendError::Unavailable(
            "the provider's daily upload limit is reached; the rest is uploaded on the next run".into(),
        ),
        (401, _) => BackendError::SignInNeeded("the provider rejected the sign-in; sign in again".into()),
        (s, _) => BackendError::Other(format!(
            "{op} {path}: HTTP {s}{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        )),
    }
}

/// Percent-encode one path segment (keeps RFC 3986 unreserved characters).
pub fn enc_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-encode a `/`-separated path.
pub fn enc_path(p: &str) -> String {
    p.split('/').map(enc_segment).collect::<Vec<_>>().join("/")
}

/// Nanoseconds since the epoch → RFC 3339 (`Z`), milliseconds.
pub fn rfc3339_millis(ns: i64) -> String {
    humantime::format_rfc3339_millis(rustash_core::scan::ns_to_system_time(ns)).to_string()
}

/// Nanoseconds since the epoch → RFC 3339 (`Z`), whole seconds.
pub fn rfc3339_seconds(ns: i64) -> String {
    humantime::format_rfc3339_seconds(rustash_core::scan::ns_to_system_time(ns)).to_string()
}

/// RFC 3339 → nanoseconds since the epoch (0 if unparsable).
pub fn parse_time_ns(s: &str) -> i64 {
    humantime::parse_rfc3339_weak(s)
        .ok()
        .map(rustash_core::scan::system_time_ns)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_and_times() {
        assert_eq!(enc_path("a b/c#d/ü"), "a%20b/c%23d/%C3%BC");
        let ns = 1_764_736_867_123_456_789;
        assert_eq!(parse_time_ns(&rfc3339_millis(ns)), 1_764_736_867_123_000_000);
        assert_eq!(parse_time_ns(&rfc3339_seconds(ns)), 1_764_736_867_000_000_000);
        assert_eq!(
            parse_time_ns("2026-12-03T04:41:07Z"),
            parse_time_ns("2026-12-03T04:41:07.000Z")
        );
        let p = RetryPolicy::default();
        assert!(p.backoff(20) <= p.max_delay);
    }

    #[test]
    fn write_pacer_allows_a_burst_then_paces() {
        assert!(WritePacer::new(0.0, 10).is_none());
        let p = WritePacer::new(50.0, 3).unwrap();
        let cancel = Cancel::new();
        let t0 = std::time::Instant::now();
        // 3 at once (the burst), then 10 more at 50/s: about 200 ms.
        for _ in 0..13 {
            p.acquire(&cancel).unwrap();
        }
        let took = t0.elapsed();
        assert!(took >= Duration::from_millis(180), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn write_pacer_is_shared_and_cancellable() {
        let p = WritePacer::new(20.0, 1).unwrap();
        let cancel = Cancel::new();
        let t0 = std::time::Instant::now();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..3 {
                        p.acquire(&cancel).unwrap();
                    }
                });
            }
        });
        // 12 writes from 4 threads at 20/s (burst 1): at least 11 × 50 ms.
        assert!(t0.elapsed() >= Duration::from_millis(500), "{:?}", t0.elapsed());
        // A long queue: Cancel stops the wait at once.
        let slow = WritePacer::new(0.1, 1).unwrap();
        slow.acquire(&cancel).unwrap();
        cancel.cancel();
        let t1 = std::time::Instant::now();
        assert!(matches!(slow.acquire(&cancel), Err(BackendError::Cancelled)));
        assert!(t1.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn only_authenticated_changes_are_paced_writes() {
        assert!(is_write(&Call::new("POST", "x")));
        assert!(is_write(&Call::new("PATCH", "x")));
        assert!(is_write(&Call::new("DELETE", "x")));
        assert!(!is_write(&Call::new("GET", "x")));
        assert!(!is_write(&Call::new("PUT", "x").no_auth()));
    }
}
