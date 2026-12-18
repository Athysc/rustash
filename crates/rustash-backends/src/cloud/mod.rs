//! Shared plumbing for the native cloud backends (plan §9.2, §9.3): the
//! unlocked vault, OAuth clients and token sources, the state DB for
//! resumable uploads and folder ids, and account bookkeeping.
//!
//! The vault is unlocked **lazily**: a run that only touches local folders
//! never asks for it. If it cannot be unlocked, cloud targets report
//! [`Health::SignInNeeded`](rustash_core::backend::Health) (exit 3).

pub mod accounts;
pub mod gdrive;
pub mod http;
pub mod icloud;
pub mod onedrive;

use http::{Api, RetryPolicy, WritePacer};
use rustash_auth::{AuthError, Endpoints, OAuthClient, Provider, TokenSource, session};
use rustash_core::model::TargetKind;
use rustash_core::state::StateDb;
use rustash_vault::unlock::Unlocker;
use rustash_vault::{KeyStore, SecretString, Vault, VaultError};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Provider of a cloud target kind (`None` for local / iCloud).
pub fn provider_of(kind: TargetKind) -> Option<Provider> {
    match kind {
        TargetKind::Gdrive => Some(Provider::Google),
        TargetKind::Onedrive => Some(Provider::Microsoft),
        _ => None,
    }
}

/// Target kind of a provider.
pub fn kind_of(p: Provider) -> TargetKind {
    match p {
        Provider::Google => TargetKind::Gdrive,
        Provider::Microsoft => TargetKind::Onedrive,
    }
}

/// Upload sizes and retry behaviour.
#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    /// OneDrive: simple `PUT` up to this size, upload sessions above (Graph limit 4 MiB).
    pub ms_simple_max: u64,
    /// OneDrive fragment size, a multiple of 320 KiB.
    pub ms_chunk: usize,
    /// Google Drive: multipart up to this size, resumable above.
    pub g_simple_max: u64,
    /// Google Drive chunk size, a multiple of 256 KiB.
    pub g_chunk: usize,
    pub retry: RetryPolicy,
    pub page_size: u32,
    /// Google Drive: write requests per second, on average, for all Drive
    /// destinations together (Google throttles sustained writes beyond
    /// about 3/s per user). 0 = no pacing.
    pub g_writes_per_s: f64,
    /// Google Drive: writes sent at once after a pause.
    pub g_write_burst: u32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            ms_simple_max: 4 * 1024 * 1024,
            ms_chunk: 32 * 320 * 1024,
            g_simple_max: 5 * 1024 * 1024,
            g_chunk: 128 * 256 * 1024,
            retry: RetryPolicy::default(),
            page_size: 1000,
            g_writes_per_s: rustash_core::config::GDRIVE_WRITES_PER_S_DEFAULT,
            g_write_burst: 10,
        }
    }
}

impl Tuning {
    /// Defaults, with the values the config may change
    /// (`[providers.gdrive] writes_per_second`).
    pub fn for_config(config: &rustash_core::Config) -> Self {
        Self {
            g_writes_per_s: config.providers.gdrive.gdrive_writes_per_second(),
            ..Self::default()
        }
    }

    /// Small chunks and fast retries for tests.
    pub fn for_tests() -> Self {
        Self {
            ms_simple_max: 600 * 1024,
            ms_chunk: 320 * 1024,
            g_simple_max: 300 * 1024,
            g_chunk: 256 * 1024,
            retry: RetryPolicy::fast(),
            page_size: 3,
            // No pacing: the fake does not throttle (tests that check pacing set it).
            g_writes_per_s: 0.0,
            g_write_burst: 10,
        }
    }
}

/// Where things live and how to unlock.
pub struct CloudOptions {
    pub vault_path: PathBuf,
    pub state_db: PathBuf,
    pub keystore: Arc<dyn KeyStore>,
    /// `--passphrase-command` (else `RUSTASH_PASSPHRASE_COMMAND`).
    pub passphrase_command: Option<String>,
    /// Read `RUSTASH_PASSPHRASE`.
    pub env_passphrase: bool,
    /// `[providers.gdrive] client_id` / `[providers.onedrive] client_id` overrides.
    pub gdrive_client_id: Option<String>,
    pub onedrive_client_id: Option<String>,
    /// Fake cloud server base URL (tests). `None` = production, or
    /// `RUSTASH_TEST_CLOUD` in debug builds.
    pub fake_base: Option<String>,
    pub tuning: Tuning,
    /// Ask for the recovery passphrase interactively (CLI on a terminal).
    pub prompt: Option<PassphrasePrompt>,
    /// iCloud Drive through the rclone sidecar.
    pub icloud: icloud::ICloudOptions,
}

/// Interactive passphrase prompt: question → answer (`None` = give up).
pub type PassphrasePrompt = Arc<dyn Fn(&str) -> Option<SecretString> + Send + Sync>;

impl CloudOptions {
    /// The app's standard locations (`RUSTASH_DATA_DIR` aware) and key store.
    pub fn standard(config: &rustash_core::Config) -> Option<Self> {
        let data_dir = rustash_core::paths::data_dir()?;
        Some(Self {
            icloud: icloud::ICloudOptions::standard(&data_dir),
            vault_path: rustash_core::paths::vault_path()?,
            state_db: rustash_core::paths::state_db_path()?,
            keystore: Arc::from(rustash_vault::keystore::default_store()),
            passphrase_command: None,
            env_passphrase: true,
            gdrive_client_id: config.providers.gdrive.client_id.clone(),
            onedrive_client_id: config.providers.onedrive.client_id.clone(),
            fake_base: None,
            tuning: Tuning::for_config(config),
            prompt: None,
        })
    }
}

/// Cloud context shared by all cloud backends of a run (and the GUI).
pub struct Cloud {
    pub opts: CloudOptions,
    vault: Mutex<Option<Arc<Mutex<Vault>>>>,
    /// A passphrase typed in the GUI's unlock dialog.
    given: Mutex<Option<SecretString>>,
    tokens: Mutex<HashMap<Provider, Arc<TokenSource>>>,
    /// The shared rclone sidecar for iCloud targets.
    icloud: icloud::Runtime,
    /// Paces Google Drive writes across all Drive destinations.
    g_pacer: Option<Arc<WritePacer>>,
}

impl std::fmt::Debug for Cloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cloud")
            .field("vault", &self.opts.vault_path)
            .finish_non_exhaustive()
    }
}

impl Cloud {
    pub fn new(opts: CloudOptions) -> Arc<Self> {
        let g_pacer = WritePacer::new(opts.tuning.g_writes_per_s, opts.tuning.g_write_burst);
        Arc::new(Self {
            g_pacer,
            opts,
            vault: Mutex::new(None),
            given: Mutex::new(None),
            tokens: Mutex::new(HashMap::new()),
            icloud: icloud::Runtime::default(),
        })
    }

    pub fn endpoints(&self, p: Provider) -> Endpoints {
        match &self.opts.fake_base {
            Some(b) => Endpoints::fake(p, b),
            None => Endpoints::for_provider(p),
        }
    }

    /// The OAuth client for a provider (Google: needs its client secret).
    pub fn client(&self, p: Provider) -> Result<OAuthClient, AuthError> {
        let over = match p {
            Provider::Google => self.opts.gdrive_client_id.as_deref(),
            Provider::Microsoft => self.opts.onedrive_client_id.as_deref(),
        };
        OAuthClient::shipped(p, over, self.endpoints(p))
    }

    /// The OAuth client for device-code sign-in (Google: the separate
    /// "TVs and Limited Input" client, decision 21).
    pub fn device_client(&self, p: Provider) -> Result<OAuthClient, AuthError> {
        OAuthClient::shipped_device(p, self.endpoints(p))
    }

    fn unlocker(&self) -> Unlocker<'_> {
        let mut u = Unlocker::from_env(&*self.opts.keystore, self.opts.passphrase_command.clone());
        u.env_passphrase = self.opts.env_passphrase;
        u.prompt = self
            .opts
            .prompt
            .as_deref()
            .map(|p| p as &dyn Fn(&str) -> Option<SecretString>);
        u.given = self
            .given
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|s| SecretString::from(rustash_vault::ExposeSecret::expose_secret(s).to_owned()));
        u
    }

    /// Remember a passphrase typed by the user (GUI unlock dialog).
    pub fn set_passphrase(&self, p: SecretString) {
        *self.given.lock().unwrap_or_else(|p| p.into_inner()) = Some(p);
    }

    /// Use an already unlocked vault (the CLI unlocks interactively first).
    pub fn set_vault(&self, v: Vault) {
        *self.vault.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(Mutex::new(v)));
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// Forget the unlocked vault (lock now).
    pub fn lock(&self) {
        *self.vault.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.given.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    pub fn is_unlocked(&self) -> bool {
        self.vault.lock().unwrap_or_else(|p| p.into_inner()).is_some()
    }

    /// The unlocked vault (keyring, given passphrase, command, env).
    pub fn vault(&self) -> Result<Arc<Mutex<Vault>>, AuthError> {
        let mut g = self.vault.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = g.as_ref() {
            return Ok(v.clone());
        }
        let v = match self.unlocker().open(&self.opts.vault_path) {
            Ok(v) => v,
            Err(VaultError::NotFound(_)) => {
                return Err(AuthError::NotSignedIn);
            }
            Err(e) => return Err(AuthError::Vault(e)),
        };
        let v = Arc::new(Mutex::new(v));
        *g = Some(v.clone());
        Ok(v)
    }

    /// Like [`Self::vault`], but creates the vault on first sign-in.
    pub fn vault_or_create(&self) -> Result<Arc<Mutex<Vault>>, AuthError> {
        match self.vault() {
            Err(AuthError::NotSignedIn) => {}
            other => return other,
        }
        let v = self.unlocker().open_or_create(&self.opts.vault_path)?;
        let v = Arc::new(Mutex::new(v));
        *self.vault.lock().unwrap_or_else(|p| p.into_inner()) = Some(v.clone());
        Ok(v)
    }

    /// Token source for a signed-in provider.
    pub fn token_source(&self, p: Provider) -> Result<Arc<TokenSource>, AuthError> {
        if let Some(t) = self.tokens.lock().unwrap_or_else(|p| p.into_inner()).get(&p) {
            return Ok(t.clone());
        }
        let vault = self.vault()?;
        {
            let mut v = vault.lock().unwrap_or_else(|p| p.into_inner());
            v.reload().map_err(AuthError::Vault)?;
            if !session::has_tokens(&v, p) {
                return Err(AuthError::NotSignedIn);
            }
        }
        let mut src = TokenSource::new(self.client(p)?, vault);
        // Tokens from a device-code sign-in are refreshed with the device client.
        if let Ok(d) = self.device_client(p) {
            src = src.with_other_client(d);
        }
        let t = Arc::new(src);
        self.tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(p, t.clone());
        Ok(t)
    }

    /// Drop a cached token source (after sign-in / sign-out).
    pub fn forget_tokens(&self, p: Provider) {
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).remove(&p);
    }

    /// A fresh connection to the state DB.
    pub fn state(&self) -> Result<StateDb, String> {
        StateDb::open(&self.opts.state_db).map_err(|e| e.to_string())
    }

    /// Authenticated API client for a provider.
    pub fn api(&self, p: Provider) -> Result<Api, AuthError> {
        let tokens = self.token_source(p)?;
        let db = self.opts.state_db.clone();
        let name = kind_of(p).as_str();
        let on_expired: http::OnExpired = Arc::new(move |msg: &str| {
            if let Ok(s) = StateDb::open(&db) {
                let _ = s.set_account_reauth(name, true, Some(msg));
            }
        });
        // Keep-alive only against the real services (see `Api::new`).
        let production = self.endpoints(p) == Endpoints::production(p);
        Ok(Api::new(
            tokens,
            self.opts.tuning.retry,
            on_expired,
            p == Provider::Google,
            production,
        )
        .with_pacer(if p == Provider::Google {
            self.g_pacer.clone()
        } else {
            None
        }))
    }
}
