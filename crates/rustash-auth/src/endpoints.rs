//! Provider endpoints. Production values are fixed; tests point them at a
//! local fake server. The override is **not user-facing**: it is only read
//! in debug builds (`RUSTASH_TEST_CLOUD=http://127.0.0.1:<port>`), and unit
//! tests construct [`Endpoints`] directly.

use crate::Provider;

/// Debug builds only: base URL of the fake cloud server used by tests.
pub const TEST_CLOUD_ENV: &str = "RUSTASH_TEST_CLOUD";

/// Where a provider's OAuth and file APIs live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub device: String,
    /// File API base (Graph `…/v1.0`, Drive `…/drive/v3`).
    pub api: String,
    /// Upload base (Drive `…/upload/drive/v3`; Graph uses `api`).
    pub upload: String,
    /// Loopback redirect host: Microsoft registers `http://localhost`,
    /// Google desktop clients use `127.0.0.1`.
    pub redirect_host: &'static str,
}

impl Endpoints {
    /// Production endpoints.
    pub fn production(p: Provider) -> Self {
        match p {
            Provider::Microsoft => Self {
                authorize: "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize".into(),
                token: "https://login.microsoftonline.com/consumers/oauth2/v2.0/token".into(),
                device: "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode".into(),
                api: "https://graph.microsoft.com/v1.0".into(),
                upload: "https://graph.microsoft.com/v1.0".into(),
                redirect_host: "localhost",
            },
            Provider::Google => Self {
                authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
                token: "https://oauth2.googleapis.com/token".into(),
                device: "https://oauth2.googleapis.com/device/code".into(),
                api: "https://www.googleapis.com/drive/v3".into(),
                upload: "https://www.googleapis.com/upload/drive/v3".into(),
                redirect_host: "127.0.0.1",
            },
        }
    }

    /// Endpoints of the fake cloud server at `base` (tests).
    pub fn fake(p: Provider, base: &str) -> Self {
        let b = base.trim_end_matches('/');
        match p {
            Provider::Microsoft => Self {
                authorize: format!("{b}/ms/oauth2/v2.0/authorize"),
                token: format!("{b}/ms/oauth2/v2.0/token"),
                device: format!("{b}/ms/oauth2/v2.0/devicecode"),
                api: format!("{b}/graph/v1.0"),
                upload: format!("{b}/graph/v1.0"),
                redirect_host: "localhost",
            },
            Provider::Google => Self {
                authorize: format!("{b}/google/o/oauth2/v2/auth"),
                token: format!("{b}/google/token"),
                device: format!("{b}/google/device/code"),
                api: format!("{b}/drive/v3"),
                upload: format!("{b}/upload/drive/v3"),
                redirect_host: "127.0.0.1",
            },
        }
    }

    /// Production endpoints, or the fake server in debug builds when
    /// `RUSTASH_TEST_CLOUD` is set.
    pub fn for_provider(p: Provider) -> Self {
        match test_base() {
            Some(b) => Self::fake(p, &b),
            None => Self::production(p),
        }
    }
}

/// The fake-server base URL, debug builds only.
pub fn test_base() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var(TEST_CLOUD_ENV).ok().filter(|s| !s.is_empty())
    } else {
        None
    }
}
