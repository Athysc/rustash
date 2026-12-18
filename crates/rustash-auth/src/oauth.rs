//! OAuth 2.0 for native apps (RFC 8252): authorization code + PKCE (RFC 7636)
//! with a loopback redirect, the device authorization grant (RFC 8628), and
//! token refresh. Synchronous (ureq), like the rest of the engine.

use crate::{AuthError, Endpoints, Provider, clients};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_url_token(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).expect("operating system random number generator");
    URL_SAFE_NO_PAD.encode(b)
}

/// PKCE verifier + S256 challenge.
pub struct Pkce {
    pub verifier: SecretString,
    pub challenge: String,
}

impl Pkce {
    pub fn new() -> Self {
        // 48 random bytes -> 64 URL-safe characters (RFC 7636: 43..128).
        let verifier = random_url_token(48);
        let challenge = challenge_s256(&verifier);
        Self {
            verifier: SecretString::from(verifier),
            challenge,
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// `BASE64URL(SHA256(verifier))`.
pub fn challenge_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Random `state` value for CSRF protection.
pub fn new_state() -> String {
    random_url_token(24)
}

/// Tokens of one signed-in account, stored as JSON in the vault.
#[derive(Clone, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds when the access token expires.
    pub expires_at: u64,
    #[serde(default)]
    pub scope: String,
    /// The OAuth client that issued these tokens. A refresh token only
    /// works with its own client (Google: Desktop vs device client).
    /// `None` for tokens saved before Phase 4 (= the provider's main client).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSet")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("client_id", &self.client_id)
            .finish()
    }
}

impl TokenSet {
    /// Access token still valid for at least `margin` seconds.
    pub fn fresh(&self, margin: u64) -> bool {
        self.expires_at > now_secs() + margin
    }

    pub fn to_secret(&self) -> SecretString {
        SecretString::from(serde_json::to_string(self).expect("token set serializes"))
    }

    pub fn from_secret(s: &SecretString) -> Option<Self> {
        serde_json::from_str(s.expose_secret()).ok()
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize, Default)]
struct ErrorResponse {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

/// Device-code sign-in: what to show the user.
#[derive(Clone, Deserialize)]
pub struct DeviceCode {
    device_code: String,
    pub user_code: String,
    /// Microsoft: `verification_uri`; Google: `verification_url`.
    #[serde(alias = "verification_url")]
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
    /// Microsoft's ready-made instruction text.
    #[serde(default)]
    pub message: Option<String>,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

fn default_interval() -> u64 {
    5
}

/// One provider's OAuth client.
#[derive(Clone)]
pub struct OAuthClient {
    pub provider: Provider,
    pub client_id: String,
    client_secret: Option<SecretString>,
    pub endpoints: Endpoints,
    agent: ureq::Agent,
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClient")
            .field("provider", &self.provider)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "[redacted]"))
            .field("endpoints", &self.endpoints)
            .finish()
    }
}

/// HTTP agent for OAuth and API calls: status codes are returned, not
/// turned into errors, so error bodies can be read.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .timeout_send_body(Some(Duration::from_secs(600)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .user_agent(format!("Rustash/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

impl OAuthClient {
    /// The shipped client for a provider (with an optional client-ID override
    /// from config). Google needs its client secret: without one this is
    /// [`AuthError::NotConfigured`].
    pub fn for_provider(provider: Provider, client_id_override: Option<&str>) -> Result<Self, AuthError> {
        Self::shipped(provider, client_id_override, Endpoints::for_provider(provider))
    }

    /// The shipped client for **device-code** sign-in. Microsoft uses its one
    /// public client; Google needs the separate "TVs and Limited Input
    /// devices" client and its secret (decision 21). A config client-ID
    /// override does not apply here: it is for the browser flow.
    pub fn shipped_device(provider: Provider, endpoints: Endpoints) -> Result<Self, AuthError> {
        match provider {
            Provider::Microsoft => Self::shipped(provider, None, endpoints),
            Provider::Google => {
                let fake = endpoints != Endpoints::production(provider);
                let secret =
                    clients::google_device_client_secret().or_else(|| fake.then(|| "fake-device-secret".to_owned()));
                let Some(secret) = secret else {
                    return Err(AuthError::NotConfigured(
                        "Google Drive device-code sign-in is not configured in this build (no secret for the \
                         \"TVs and Limited Input\" client). Sign in with the browser instead, or see \
                         docs/oauth-runbook.md §2.7 (RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET)."
                            .into(),
                    ));
                };
                Ok(Self::new(
                    provider,
                    clients::GOOGLE_DEVICE_CLIENT_ID.to_owned(),
                    Some(SecretString::from(secret)),
                    endpoints,
                ))
            }
        }
    }

    /// The shipped client against given endpoints. Against a fake server
    /// (anything but production), Google gets a placeholder secret.
    pub fn shipped(
        provider: Provider,
        client_id_override: Option<&str>,
        endpoints: Endpoints,
    ) -> Result<Self, AuthError> {
        let fake = endpoints != Endpoints::production(provider);
        let (id, secret) = match provider {
            Provider::Microsoft => (clients::MICROSOFT_CLIENT_ID.to_owned(), None),
            Provider::Google => {
                let secret = clients::google_client_secret().or_else(|| fake.then(|| "fake-secret".to_owned()));
                let Some(secret) = secret else {
                    return Err(AuthError::NotConfigured(
                        "Google Drive sign-in is not configured in this build (no Google client secret). \
                         See docs/oauth-runbook.md §2.7 to build with one, or set RUSTASH_GOOGLE_CLIENT_SECRET."
                            .into(),
                    ));
                };
                (clients::GOOGLE_CLIENT_ID.to_owned(), Some(SecretString::from(secret)))
            }
        };
        let id = client_id_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or(id);
        Ok(Self::new(provider, id, secret, endpoints))
    }

    pub fn new(
        provider: Provider,
        client_id: String,
        client_secret: Option<SecretString>,
        endpoints: Endpoints,
    ) -> Self {
        Self {
            provider,
            client_id,
            client_secret,
            endpoints,
            agent: agent(),
        }
    }

    pub fn scopes(&self) -> String {
        match self.provider {
            Provider::Microsoft => clients::MICROSOFT_SCOPES.join(" "),
            Provider::Google => clients::GOOGLE_SCOPES.join(" "),
        }
    }

    /// Browser URL for the authorization-code flow.
    pub fn authorize_url(&self, redirect_uri: &str, pkce: &Pkce, state: &str) -> String {
        let scopes = self.scopes();
        let mut params: Vec<(&str, &str)> = vec![
            ("client_id", &self.client_id),
            ("response_type", "code"),
            ("redirect_uri", redirect_uri),
            ("scope", &scopes),
            ("state", state),
            ("code_challenge", &pkce.challenge),
            ("code_challenge_method", "S256"),
        ];
        match self.provider {
            // Offline access + always return a refresh token.
            Provider::Google => params.extend([("access_type", "offline"), ("prompt", "consent")]),
            Provider::Microsoft => params.push(("prompt", "select_account")),
        }
        url::Url::parse_with_params(&self.endpoints.authorize, &params)
            .map(String::from)
            .unwrap_or_else(|_| self.endpoints.authorize.clone())
    }

    fn post_token(&self, form: &[(&str, &str)]) -> Result<TokenResponse, AuthError> {
        let mut form: Vec<(&str, &str)> = form.to_vec();
        form.push(("client_id", &self.client_id));
        let secret;
        if let Some(s) = &self.client_secret {
            secret = s.expose_secret().to_owned();
            form.push(("client_secret", &secret));
        }
        let mut resp = self
            .agent
            .post(&self.endpoints.token)
            .header("Accept", "application/json")
            .send_form(form)
            .map_err(|e| AuthError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| AuthError::Network(e.to_string()))?;
        if (200..300).contains(&status) {
            serde_json::from_str(&body).map_err(|_| AuthError::Protocol("unexpected token response".into()))
        } else {
            let e: ErrorResponse = serde_json::from_str(&body).unwrap_or_default();
            Err(classify(status, &e))
        }
    }

    fn to_set(&self, r: TokenResponse, old_refresh: Option<&str>) -> Result<TokenSet, AuthError> {
        let refresh_token = r
            .refresh_token
            .or_else(|| old_refresh.map(str::to_owned))
            .ok_or_else(|| AuthError::Protocol("the provider did not return a refresh token".into()))?;
        Ok(TokenSet {
            access_token: r.access_token,
            refresh_token,
            expires_at: now_secs() + r.expires_in.unwrap_or(3600),
            scope: r.scope.unwrap_or_default(),
            client_id: Some(self.client_id.clone()),
        })
    }

    /// Exchange an authorization code.
    pub fn exchange_code(&self, code: &str, redirect_uri: &str, pkce: &Pkce) -> Result<TokenSet, AuthError> {
        let r = self.post_token(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", pkce.verifier.expose_secret()),
        ])?;
        self.to_set(r, None)
    }

    /// Refresh. Microsoft rotates refresh tokens; Google usually keeps the old one.
    pub fn refresh(&self, tokens: &TokenSet) -> Result<TokenSet, AuthError> {
        let scopes = self.scopes();
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens.refresh_token.as_str()),
        ];
        if self.provider == Provider::Microsoft {
            form.push(("scope", &scopes));
        }
        let r = self.post_token(&form)?;
        self.to_set(r, Some(&tokens.refresh_token))
    }

    /// Start the device authorization grant.
    pub fn device_start(&self) -> Result<DeviceCode, AuthError> {
        let scopes = self.scopes();
        let mut resp = self
            .agent
            .post(&self.endpoints.device)
            .header("Accept", "application/json")
            .send_form([("client_id", self.client_id.as_str()), ("scope", scopes.as_str())])
            .map_err(|e| AuthError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| AuthError::Network(e.to_string()))?;
        if (200..300).contains(&status) {
            serde_json::from_str(&body).map_err(|_| AuthError::Protocol("unexpected device-code response".into()))
        } else {
            let e: ErrorResponse = serde_json::from_str(&body).unwrap_or_default();
            if self.provider == Provider::Google && matches!(e.error.as_str(), "invalid_client" | "unauthorized_client")
            {
                return Err(AuthError::NotConfigured(
                    "Google rejected device sign-in for this client (it must be a \
                     \"TVs and Limited Input devices\" client with its secret). Sign in with the browser instead."
                        .into(),
                ));
            }
            Err(classify(status, &e))
        }
    }

    /// Poll until the user approves (or the code expires). `cancelled` is
    /// checked between polls.
    pub fn device_poll(&self, dc: &DeviceCode, cancelled: &dyn Fn() -> bool) -> Result<TokenSet, AuthError> {
        let deadline = std::time::Instant::now() + Duration::from_secs(dc.expires_in.max(1));
        let mut interval = dc.interval.max(1);
        loop {
            if cancelled() {
                return Err(AuthError::Cancelled);
            }
            if std::time::Instant::now() >= deadline {
                return Err(AuthError::Timeout);
            }
            match self.post_token(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", &dc.device_code),
            ]) {
                Ok(r) => return self.to_set(r, None),
                Err(AuthError::Pending) => {}
                Err(AuthError::SlowDown) => interval += 5,
                Err(e) => return Err(e),
            }
            sleep_checked(Duration::from_secs(interval), cancelled)?;
        }
    }
}

/// Sleep in small steps so cancellation is prompt.
pub fn sleep_checked(d: Duration, cancelled: &dyn Fn() -> bool) -> Result<(), AuthError> {
    let end = std::time::Instant::now() + d;
    while std::time::Instant::now() < end {
        if cancelled() {
            return Err(AuthError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100).min(end - std::time::Instant::now()));
    }
    Ok(())
}

fn classify(status: u16, e: &ErrorResponse) -> AuthError {
    let desc = e
        .error_description
        .as_deref()
        .map(|d| d.lines().next().unwrap_or(d).to_owned())
        .unwrap_or_default();
    match e.error.as_str() {
        "invalid_grant" => AuthError::Expired(if desc.is_empty() {
            "the sign-in expired or was revoked".into()
        } else {
            desc
        }),
        "authorization_pending" => AuthError::Pending,
        "slow_down" => AuthError::SlowDown,
        "access_denied" | "authorization_declined" => AuthError::Denied("sign-in was declined".into()),
        "expired_token" => AuthError::Timeout,
        "" => AuthError::Protocol(format!("token endpoint returned HTTP {status}")),
        other => AuthError::Protocol(if desc.is_empty() {
            other.to_owned()
        } else {
            format!("{other}: {desc}")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636_appendix_b() {
        assert_eq!(
            challenge_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let p = Pkce::new();
        assert_eq!(p.verifier.expose_secret().len(), 64);
        assert_ne!(new_state(), new_state());
    }

    #[test]
    fn token_set_debug_is_redacted() {
        let t = TokenSet {
            access_token: "AT-secret".into(),
            refresh_token: "RT-secret".into(),
            expires_at: 1,
            scope: String::new(),
            client_id: None,
        };
        let s = format!("{t:?}");
        assert!(!s.contains("secret"), "{s}");
        assert!(!t.fresh(0));
        let back = TokenSet::from_secret(&t.to_secret()).unwrap();
        assert_eq!(back.refresh_token, "RT-secret");
        // Tokens saved before Phase 4 have no client_id and still load.
        let old = r#"{"access_token":"a","refresh_token":"r","expires_at":5,"scope":""}"#;
        let old = TokenSet::from_secret(&SecretString::from(old.to_owned())).unwrap();
        assert_eq!(old.client_id, None);
    }

    #[test]
    fn device_client_is_separate_for_google() {
        let fake = Endpoints::fake(Provider::Google, "http://127.0.0.1:1");
        let d = OAuthClient::shipped_device(Provider::Google, fake.clone()).unwrap();
        assert_eq!(d.client_id, clients::GOOGLE_DEVICE_CLIENT_ID);
        let b = OAuthClient::shipped(Provider::Google, None, fake).unwrap();
        assert_eq!(b.client_id, clients::GOOGLE_CLIENT_ID);
        let m = OAuthClient::shipped_device(
            Provider::Microsoft,
            Endpoints::fake(Provider::Microsoft, "http://127.0.0.1:1"),
        )
        .unwrap();
        assert_eq!(m.client_id, clients::MICROSOFT_CLIENT_ID);
    }

    /// The authorize URL carries exactly the expected parameters, correctly
    /// encoded, and never the client secret (it is only sent to the token
    /// endpoint). Checked by parameter, not by substring: the secret used to
    /// be `"s"` and the check `!contains("s&")`, which failed whenever the
    /// random PKCE challenge ended in `s` (1 run in 64).
    fn check_authorize_url(c: &OAuthClient, p: &Pkce, secret: &str) -> String {
        let u = c.authorize_url("http://127.0.0.1:5555/", p, "st");
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"), "{u}");
        // Encoded as expected on the wire.
        for needle in [
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A5555%2F",
            "code_challenge_method=S256",
            "access_type=offline",
        ] {
            assert!(u.contains(needle), "{needle} missing in {u}");
        }
        let parsed = url::Url::parse(&u).unwrap();
        let mut params: Vec<(String, String)> = parsed.query_pairs().into_owned().collect();
        params.sort();
        let scope = c.scopes();
        let mut want: Vec<(String, String)> = [
            ("access_type", "offline"),
            ("client_id", "cid"),
            ("code_challenge", p.challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("prompt", "consent"),
            ("redirect_uri", "http://127.0.0.1:5555/"),
            ("response_type", "code"),
            ("scope", scope.as_str()),
            ("state", "st"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        want.sort();
        assert_eq!(params, want, "{u}");
        assert!(scope.contains("drive.file"), "{scope}");
        // No secret: no such parameter, no parameter carrying it, nowhere in
        // the URL (the secret is distinctive enough for a substring check).
        assert!(!params.iter().any(|(k, _)| k.contains("secret")), "{u}");
        assert!(!params.iter().any(|(_, v)| v.contains(secret)), "{u}");
        assert!(!u.contains(secret), "{u}");
        u
    }

    #[test]
    fn authorize_url_has_pkce_and_offline_access() {
        const SECRET: &str = "GOCSPX-test-secret-9f3c";
        let c = OAuthClient::new(
            Provider::Google,
            "cid".into(),
            Some(SecretString::from(SECRET.to_owned())),
            Endpoints::production(Provider::Google),
        );
        assert!(format!("{c:?}").contains("[redacted]"));
        assert!(!format!("{c:?}").contains(SECRET));
        // Many random challenges (every final character turns up).
        for _ in 0..2000 {
            check_authorize_url(&c, &Pkce::new(), SECRET);
        }
        // The case that made the old check flaky: a challenge ending in `s`,
        // so the URL holds `…s&code_challenge_method=…`.
        let p = (0..)
            .map(|i| {
                let verifier = format!("verifier-{i}");
                Pkce {
                    challenge: challenge_s256(&verifier),
                    verifier: SecretString::from(verifier),
                }
            })
            .find(|p| p.challenge.ends_with('s'))
            .unwrap();
        let u = check_authorize_url(&c, &p, SECRET);
        assert!(u.contains("s&"), "the old `!contains(\"s&\")` check fails here: {u}");
    }

    #[test]
    fn error_classification() {
        let e = |s: &str| ErrorResponse {
            error: s.into(),
            error_description: Some("AADSTS70000: details\nTrace ID: x".into()),
        };
        assert!(matches!(classify(400, &e("invalid_grant")), AuthError::Expired(m) if m == "AADSTS70000: details"));
        assert!(matches!(classify(400, &e("authorization_pending")), AuthError::Pending));
        assert!(matches!(classify(400, &e("access_denied")), AuthError::Denied(_)));
        assert!(matches!(
            classify(500, &ErrorResponse::default()),
            AuthError::Protocol(_)
        ));
    }
}
