//! Tokens in the vault, refreshed on demand (plan §9.2: rotating refresh
//! tokens are persisted **before** the new access token is used).

use crate::{AuthError, OAuthClient, Provider, TokenSet};
use rustash_vault::Vault;
use std::sync::{Arc, Mutex};

/// Seconds before expiry at which an access token is refreshed.
pub const REFRESH_MARGIN_S: u64 = 120;

/// Vault key holding a provider's [`TokenSet`].
pub fn vault_key(p: Provider) -> &'static str {
    match p {
        Provider::Google => "oauth.gdrive",
        Provider::Microsoft => "oauth.onedrive",
    }
}

/// Store a fresh sign-in (replaces any previous account: one per provider, D6).
pub fn save_tokens(vault: &mut Vault, p: Provider, t: &TokenSet) -> Result<(), AuthError> {
    vault.set(vault_key(p), t.to_secret()).map_err(AuthError::Vault)
}

/// Forget a provider's tokens. `true` if there were any.
pub fn remove_tokens(vault: &mut Vault, p: Provider) -> Result<bool, AuthError> {
    vault.remove(vault_key(p)).map_err(AuthError::Vault)
}

/// Whether the vault holds tokens for a provider.
pub fn has_tokens(vault: &Vault, p: Provider) -> bool {
    vault.get(vault_key(p)).is_some()
}

/// Access tokens for one provider, shared by a run's worker threads.
pub struct TokenSource {
    client: OAuthClient,
    vault: Arc<Mutex<Vault>>,
    cache: Mutex<Option<TokenSet>>,
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSource")
            .field("provider", &self.client.provider)
            .finish()
    }
}

impl TokenSource {
    pub fn new(client: OAuthClient, vault: Arc<Mutex<Vault>>) -> Self {
        Self {
            client,
            vault,
            cache: Mutex::new(None),
        }
    }

    pub fn provider(&self) -> Provider {
        self.client.provider
    }

    pub fn client(&self) -> &OAuthClient {
        &self.client
    }

    /// A valid access token, refreshing if it expires within two minutes.
    pub fn access_token(&self) -> Result<String, AuthError> {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = cache.as_ref().filter(|t| t.fresh(REFRESH_MARGIN_S)) {
            return Ok(t.access_token.clone());
        }
        let t = self.refresh(None)?;
        let at = t.access_token.clone();
        *cache = Some(t);
        Ok(at)
    }

    /// The API rejected `rejected` (HTTP 401): refresh unless another thread
    /// or process already did.
    pub fn after_unauthorized(&self, rejected: &str) -> Result<String, AuthError> {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = cache
            .as_ref()
            .filter(|t| t.access_token != rejected && t.fresh(REFRESH_MARGIN_S))
        {
            return Ok(t.access_token.clone());
        }
        let t = self.refresh(Some(rejected))?;
        let at = t.access_token.clone();
        *cache = Some(t);
        Ok(at)
    }

    /// Under the vault lock: re-read the stored tokens (another process may
    /// have refreshed them), refresh if needed, and persist before returning.
    fn refresh(&self, rejected: Option<&str>) -> Result<TokenSet, AuthError> {
        let key = vault_key(self.client.provider);
        let mut vault = self.vault.lock().unwrap_or_else(|p| p.into_inner());
        vault
            .update(|entries| {
                let stored = entries
                    .get(key)
                    .and_then(TokenSet::from_secret)
                    .ok_or(AuthError::NotSignedIn)?;
                if stored.fresh(REFRESH_MARGIN_S) && rejected != Some(stored.access_token.as_str()) {
                    return Ok(stored);
                }
                let new = self.client.refresh(&stored)?;
                entries.set(key, new.to_secret());
                Ok(new)
            })
            .map_err(AuthError::Vault)?
    }
}
