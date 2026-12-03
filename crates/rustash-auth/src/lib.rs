//! OAuth 2.0 sign-in for Google Drive and OneDrive (plan §9.1–9.3).
//!
//! - [`BrowserSignIn`]: authorization code + PKCE through the system browser
//!   and a one-shot loopback listener (the default, GUI and CLI).
//! - Device code ([`OAuthClient::device_start`] / [`OAuthClient::device_poll`]):
//!   for headless machines (`rustash account login onedrive --device-code`).
//! - [`TokenSource`]: access tokens refreshed on demand; tokens live **only
//!   in the vault**, and a rotated refresh token is saved before use.
//!
//! Nothing here logs tokens: [`TokenSet`] and [`OAuthClient`] have redacted
//! `Debug` output.

pub mod browser;
pub mod clients;
pub mod endpoints;
pub mod loopback;
pub mod oauth;
pub mod session;

pub use endpoints::Endpoints;
pub use oauth::{DeviceCode, OAuthClient, Pkce, TokenSet};
pub use session::TokenSource;

use rustash_vault::VaultError;
use std::time::Duration;

/// An OAuth provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    /// Google Drive.
    Google,
    /// OneDrive (Microsoft Graph, personal accounts).
    Microsoft,
}

impl Provider {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Google => "Google Drive",
            Self::Microsoft => "OneDrive",
        }
    }
}

/// Sign-in and token errors.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// This build cannot sign in to the provider (e.g. no Google client secret).
    #[error("{0}")]
    NotConfigured(String),
    #[error("not signed in")]
    NotSignedIn,
    /// Refresh token expired or revoked (`invalid_grant`): sign in again (exit 3).
    #[error("sign-in expired: {0}")]
    Expired(String),
    #[error("{0}")]
    Denied(String),
    #[error("network: {0}")]
    Network(String),
    #[error("unexpected answer from the provider: {0}")]
    Protocol(String),
    #[error("the sign-in timed out")]
    Timeout,
    #[error("sign-in cancelled")]
    Cancelled,
    #[error(transparent)]
    Vault(#[from] VaultError),
    /// Device flow: not approved yet (internal).
    #[error("authorization pending")]
    Pending,
    /// Device flow: poll slower (internal).
    #[error("slow down")]
    SlowDown,
}

impl AuthError {
    /// The user must sign in again (or unlock the vault): exit code 3.
    pub fn needs_sign_in(&self) -> bool {
        matches!(
            self,
            Self::NotSignedIn
                | Self::Expired(_)
                | Self::Vault(
                    VaultError::Locked(_)
                        | VaultError::KeyringKeyMissing(_)
                        | VaultError::KeyringKeyWrong
                        | VaultError::WrongPassphrase
                        | VaultError::NotFound(_)
                        | VaultError::KeyStore(_)
                )
        )
    }
}

/// A browser sign-in in progress: show [`Self::url`], then [`Self::finish`].
pub struct BrowserSignIn {
    client: OAuthClient,
    loopback: loopback::Loopback,
    pkce: Pkce,
    state: String,
    url: String,
}

impl BrowserSignIn {
    /// Bind the loopback port and build the authorization URL.
    pub fn start(client: OAuthClient) -> Result<Self, AuthError> {
        let loopback = loopback::Loopback::bind(client.endpoints.redirect_host)?;
        let pkce = Pkce::new();
        let state = oauth::new_state();
        let url = client.authorize_url(&loopback.redirect_uri(), &pkce, &state);
        Ok(Self {
            client,
            loopback,
            pkce,
            state,
            url,
        })
    }

    /// The URL to open (or copy, if the browser did not open).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Wait for the browser redirect and exchange the code for tokens.
    pub fn finish(self, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<TokenSet, AuthError> {
        let r = self.loopback.wait(&self.state, timeout, cancelled)?;
        self.client
            .exchange_code(&r.code, &self.loopback.redirect_uri(), &self.pkce)
    }
}

/// Default time a user gets to finish in the browser.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
