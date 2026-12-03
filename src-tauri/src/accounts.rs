//! Accounts and vault for the GUI (plan §6.5, §8, §9.4), without Tauri.
//!
//! Sign-in is two steps so the window can show the address and a Cancel
//! button while the browser is open: [`begin_sign_in`] starts the loopback
//! listener and opens the browser, [`finish_sign_in`] waits for the
//! redirect (on a worker thread) and records the account.
//!
//! Nothing here returns a token or a passphrase.

use crate::service::{Ctx, GResult, GuiError};
use rustash_auth::{AuthError, BrowserSignIn, Provider};
use rustash_backends::Cloud;
use rustash_backends::cloud::icloud::ICloudOptions;
use rustash_backends::cloud::{CloudOptions, Tuning, accounts, kind_of, provider_of};
use rustash_core::cancel::Cancel;
use rustash_core::config::Config;
use rustash_core::model::TargetKind;
use rustash_vault::{KdfParams, SecretString, VaultError};
use serde::Serialize;
use std::path::Path;
use std::sync::{Arc, Mutex};

impl From<AuthError> for GuiError {
    fn from(e: AuthError) -> Self {
        Self(e.to_string())
    }
}
impl From<VaultError> for GuiError {
    fn from(e: VaultError) -> Self {
        Self(e.to_string())
    }
}

/// Cloud context for the GUI's files (same locations as the CLI).
pub fn cloud_for(ctx: &Ctx, config: Option<&Config>) -> Arc<Cloud> {
    Cloud::new(CloudOptions {
        vault_path: ctx.vault_path(),
        state_db: ctx.state_db.clone(),
        keystore: Arc::from(rustash_vault::keystore::default_store()),
        passphrase_command: None,
        // The desktop app never reads passphrases from the environment.
        env_passphrase: false,
        gdrive_client_id: config.and_then(|c| c.providers.gdrive.client_id.clone()),
        onedrive_client_id: config.and_then(|c| c.providers.onedrive.client_id.clone()),
        fake_base: None,
        tuning: Tuning::default(),
        prompt: None,
        icloud: ICloudOptions::standard(&ctx.data_dir()),
    })
}

/// How the vault is unlocked.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultView {
    pub exists: bool,
    pub unlocked: bool,
    pub keyring_slot: bool,
    pub passphrase_slot: bool,
    pub keyring_available: bool,
    pub keyring_has_key: Option<bool>,
    pub keyring_name: String,
    pub error: Option<String>,
}

/// One provider on the Accounts screen.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub kind: TargetKind,
    pub name: &'static str,
    pub enabled: bool,
    /// `signed_in`, `needs_reauth`, `signed_out`, `not_available`
    pub state: &'static str,
    /// This build can sign in (Google needs its client secret at build time).
    pub configured: bool,
    pub not_configured_reason: Option<String>,
    pub account: Option<String>,
    pub display_name: Option<String>,
    pub signed_in_at: Option<String>,
    pub quota_used: Option<u64>,
    pub quota_total: Option<u64>,
    pub quota_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsView {
    pub vault: VaultView,
    pub accounts: Vec<AccountView>,
}

pub fn view(ctx: &Ctx, cloud: &Cloud, config: Option<&Config>) -> AccountsView {
    let st = rustash_vault::status(&cloud.opts.vault_path, &*cloud.opts.keystore);
    let rows = ctx.state().and_then(|s| Ok(s.accounts()?)).unwrap_or_default();
    let accounts = [TargetKind::Gdrive, TargetKind::Onedrive, TargetKind::Icloud]
        .into_iter()
        .map(|kind| {
            let enabled = config.is_none_or(|c| c.providers.is_enabled(kind));
            let row = rows.iter().find(|r| r.provider == kind.as_str());
            let (configured, reason) = match provider_of(kind) {
                Some(p) => match cloud.client(p) {
                    Ok(_) => (true, None),
                    Err(e) => (false, Some(e.to_string())),
                },
                None => (false, Some("iCloud Drive arrives in Phase 3".into())),
            };
            let state = match (kind, row) {
                (TargetKind::Icloud, _) => "not_available",
                (_, Some(r)) if r.needs_reauth => "needs_reauth",
                (_, Some(_)) => "signed_in",
                (_, None) => "signed_out",
            };
            AccountView {
                kind,
                name: kind.display_name(),
                enabled,
                state,
                configured,
                not_configured_reason: reason,
                account: row.map(|r| r.account.clone()),
                display_name: row.and_then(|r| r.display_name.clone()),
                signed_in_at: row.map(|r| r.signed_in_at.clone()),
                quota_used: row.and_then(|r| r.quota_used),
                quota_total: row.and_then(|r| r.quota_total),
                quota_at: row.and_then(|r| r.quota_at.clone()),
                last_error: row.and_then(|r| r.last_error.clone()),
            }
        })
        .collect();
    AccountsView {
        vault: VaultView {
            exists: st.exists,
            unlocked: cloud.is_unlocked(),
            keyring_slot: st.keyring_slot,
            passphrase_slot: st.passphrase_slot,
            keyring_available: st.keyring_available,
            keyring_has_key: st.keyring_has_key,
            keyring_name: st.keyring_name,
            error: st.error,
        },
        accounts,
    }
}

fn provider(kind: TargetKind) -> GResult<Provider> {
    provider_of(kind).ok_or_else(|| GuiError(format!("{} sign-in arrives in Phase 3", kind.display_name())))
}

/// A sign-in waiting for the browser.
pub struct PendingSignIn {
    pub kind: TargetKind,
    flow: BrowserSignIn,
    pub cancel: Cancel,
}

/// What the window shows while the browser is open.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStarted {
    pub kind: TargetKind,
    /// The address, in case the browser did not open (copy link).
    pub url: String,
    pub browser_opened: bool,
}

/// Unlock or create the vault, start the loopback listener and open the
/// browser. If the vault needs its recovery passphrase, the error says so.
pub fn begin_sign_in(
    cloud: &Cloud,
    kind: TargetKind,
    config: Option<&Config>,
) -> GResult<(PendingSignIn, SignInStarted)> {
    let p = provider(kind)?;
    if let Some(c) = config
        && !c.providers.is_enabled(kind)
    {
        return Err(GuiError(format!("{} is switched off in Settings", kind.display_name())));
    }
    let client = cloud.client(p)?;
    cloud.vault_or_create().map_err(vault_message)?;
    let flow = BrowserSignIn::start(client)?;
    let url = flow.url().to_owned();
    let browser_opened = rustash_auth::browser::open_url(&url).is_ok();
    Ok((
        PendingSignIn {
            kind,
            flow,
            cancel: Cancel::new(),
        },
        SignInStarted {
            kind,
            url,
            browser_opened,
        },
    ))
}

fn vault_message(e: AuthError) -> GuiError {
    match e {
        AuthError::Vault(VaultError::Locked(_) | VaultError::WrongPassphrase) => {
            GuiError("The vault is locked: enter your recovery passphrase on the Accounts screen first".into())
        }
        other => other.into(),
    }
}

/// Wait for the browser, store the tokens and record the account.
pub fn finish_sign_in(cloud: &Cloud, pending: PendingSignIn, timeout: std::time::Duration) -> GResult<()> {
    let p = provider(pending.kind)?;
    let cancel = pending.cancel.clone();
    let tokens = pending
        .flow
        .finish(timeout, &|| cancel.is_cancelled())
        .map_err(|e| match e {
            AuthError::Cancelled => GuiError("Sign-in cancelled".into()),
            AuthError::Timeout => GuiError("Sign-in timed out; try again".into()),
            other => other.into(),
        })?;
    accounts::complete_sign_in(cloud, p, &tokens)?;
    Ok(())
}

pub fn sign_out(cloud: &Cloud, kind: TargetKind) -> GResult<()> {
    accounts::sign_out(cloud, provider(kind)?).map_err(vault_message)?;
    Ok(())
}

/// Check the sign-in online and refresh the storage figures.
pub fn refresh(cloud: &Cloud, kind: TargetKind) -> GResult<()> {
    accounts::refresh(cloud, provider(kind)?).map_err(|e| GuiError(e.to_string()))?;
    Ok(())
}

/// Unlock with the recovery passphrase (the keyring did not).
pub fn unlock(cloud: &Cloud, passphrase: String) -> GResult<()> {
    cloud.lock();
    cloud.set_passphrase(SecretString::from(passphrase));
    match cloud.vault() {
        Ok(_) => Ok(()),
        Err(e) => {
            cloud.lock();
            Err(match e {
                AuthError::Vault(VaultError::WrongPassphrase) => GuiError("That passphrase is not right".into()),
                other => other.into(),
            })
        }
    }
}

/// Set or change the recovery passphrase (creates the vault if needed).
pub fn set_recovery_passphrase(cloud: &Cloud, passphrase: String) -> GResult<()> {
    let p = SecretString::from(passphrase);
    let v = match cloud.vault() {
        Ok(v) => v,
        Err(AuthError::NotSignedIn) => {
            cloud.set_passphrase(SecretString::from(
                rustash_vault::ExposeSecret::expose_secret(&p).to_owned(),
            ));
            cloud.vault_or_create().map_err(vault_message)?
        }
        Err(e) => return Err(vault_message(e)),
    };
    let mut v = v.lock().unwrap_or_else(|e| e.into_inner());
    v.set_passphrase(&p, KdfParams::default())?;
    Ok(())
}

/// Turn keyring unlocking on or off.
pub fn set_keyring_unlock(cloud: &Cloud, on: bool) -> GResult<()> {
    let v = cloud.vault().map_err(vault_message)?;
    let mut v = v.lock().unwrap_or_else(|e| e.into_inner());
    if on {
        v.add_keyring_slot(&*cloud.opts.keystore)?;
    } else {
        v.remove_keyring_slot(&*cloud.opts.keystore)?;
    }
    Ok(())
}

/// Encrypted backup of the vault, protected by its own passphrase.
pub fn export_vault(cloud: &Cloud, dest: &Path, passphrase: String) -> GResult<()> {
    let v = cloud.vault().map_err(vault_message)?;
    let v = v.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = v.export(&SecretString::from(passphrase), KdfParams::default())?;
    rustash_vault::write_private(dest, &bytes)?;
    Ok(())
}

/// The window's single pending sign-in.
#[derive(Default)]
pub struct SignIns {
    pending: Mutex<Option<PendingSignIn>>,
    cancel: Mutex<Option<Cancel>>,
}

impl SignIns {
    pub fn put(&self, p: PendingSignIn) {
        if let Some(old) = self
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(p.cancel.clone())
        {
            old.cancel();
        }
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }
    pub fn take(&self, kind: TargetKind) -> GResult<PendingSignIn> {
        let mut g = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        match g.take() {
            Some(p) if p.kind == kind => Ok(p),
            other => {
                *g = other;
                Err(GuiError("No sign-in in progress".into()))
            }
        }
    }
    pub fn cancel(&self) {
        if let Some(c) = self.cancel.lock().unwrap_or_else(|e| e.into_inner()).take() {
            c.cancel();
        }
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// The target kind for a provider (re-export for commands).
pub fn kind(p: Provider) -> TargetKind {
    kind_of(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::tests::ctx;
    use rustash_fakecloud::{FAKE_EMAIL, FakeCloud};
    use rustash_vault::keystore::MemoryKeyStore;
    use std::time::Duration;

    fn cloud(ctx: &Ctx, fake: &FakeCloud, store: Arc<MemoryKeyStore>) -> Arc<Cloud> {
        Cloud::new(CloudOptions {
            vault_path: ctx.vault_path(),
            state_db: ctx.state_db.clone(),
            keystore: store,
            passphrase_command: None,
            env_passphrase: false,
            gdrive_client_id: None,
            onedrive_client_id: None,
            fake_base: Some(fake.base().to_owned()),
            tuning: Tuning::for_tests(),
            prompt: None,
            icloud: ICloudOptions::standard(&ctx.data_dir()),
        })
    }

    fn fake_browser(url: String) {
        std::thread::spawn(move || {
            let agent = rustash_auth::oauth::agent();
            let _ = agent.get(&url).call();
        });
    }

    #[test]
    fn sign_in_view_refresh_sign_out() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let fake = FakeCloud::start();
        let cl = cloud(&c, &fake, Arc::new(MemoryKeyStore::new()));
        let v = view(&c, &cl, None);
        assert!(!v.vault.exists);
        assert!(v.accounts.iter().all(|a| a.state != "signed_in"));
        assert_eq!(v.accounts[2].state, "not_available");

        for kind in [TargetKind::Onedrive, TargetKind::Gdrive] {
            let (pending, started) = begin_sign_in(&cl, kind, None).unwrap();
            assert!(started.url.starts_with(fake.base()));
            fake_browser(started.url.clone());
            let signins = SignIns::default();
            signins.put(pending);
            finish_sign_in(&cl, signins.take(kind).unwrap(), Duration::from_secs(20)).unwrap();
        }
        let v = view(&c, &cl, None);
        assert!(v.vault.exists && v.vault.unlocked && v.vault.keyring_slot && !v.vault.passphrase_slot);
        for a in &v.accounts[..2] {
            assert_eq!(a.state, "signed_in");
            assert_eq!(a.account.as_deref(), Some(FAKE_EMAIL));
            assert!(a.quota_total.unwrap() > 0);
        }
        // The view never carries tokens.
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("rt-") && !json.contains("at-"));

        refresh(&cl, TargetKind::Onedrive).unwrap();
        sign_out(&cl, TargetKind::Onedrive).unwrap();
        assert_eq!(view(&c, &cl, None).accounts[1].state, "signed_out");
    }

    #[test]
    fn cancelled_sign_in() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let fake = FakeCloud::start();
        let cl = cloud(&c, &fake, Arc::new(MemoryKeyStore::new()));
        let (pending, _) = begin_sign_in(&cl, TargetKind::Onedrive, None).unwrap();
        let signins = SignIns::default();
        signins.put(pending);
        let p = signins.take(TargetKind::Onedrive).unwrap();
        p.cancel.cancel();
        let e = finish_sign_in(&cl, p, Duration::from_secs(20)).unwrap_err();
        assert!(e.0.contains("cancelled"), "{e}");
        assert!(signins.take(TargetKind::Onedrive).is_err());
    }

    #[test]
    fn vault_passphrase_unlock_keyring_and_export() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let fake = FakeCloud::start();
        let store = Arc::new(MemoryKeyStore::new());
        let cl = cloud(&c, &fake, store.clone());
        assert!(set_recovery_passphrase(&cl, "short".into()).is_err());
        set_recovery_passphrase(&cl, "a good passphrase".into()).unwrap();
        let v = view(&c, &cl, None).vault;
        assert!(v.exists && v.keyring_slot && v.passphrase_slot);

        // Keyring off: a new process needs the passphrase.
        set_keyring_unlock(&cl, false).unwrap();
        let cl2 = cloud(&c, &fake, store.clone());
        assert!(cl2.vault().is_err());
        assert!(unlock(&cl2, "wrong one!".into()).unwrap_err().0.contains("not right"));
        unlock(&cl2, "a good passphrase".into()).unwrap();
        assert!(view(&c, &cl2, None).vault.unlocked);
        set_keyring_unlock(&cl2, true).unwrap();
        assert!(cloud(&c, &fake, store).vault().is_ok());

        let backup = d.path().join("backup.rstx");
        export_vault(&cl2, &backup, "backup passphrase".into()).unwrap();
        assert!(backup.exists());
    }

    #[test]
    fn disabled_provider_and_icloud_refused() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let fake = FakeCloud::start();
        let cl = cloud(&c, &fake, Arc::new(MemoryKeyStore::new()));
        let cfg = rustash_core::config::parse_str("version = 1\n[providers.onedrive]\nenabled = false\n").unwrap();
        assert!(
            begin_sign_in(&cl, TargetKind::Onedrive, Some(&cfg))
                .err()
                .unwrap()
                .0
                .contains("switched off")
        );
        assert!(
            begin_sign_in(&cl, TargetKind::Icloud, None)
                .err()
                .unwrap()
                .0
                .contains("Phase 3")
        );
        let v = view(&c, &cl, Some(&cfg));
        assert!(!v.accounts[1].enabled);
    }
}
