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
use rustash_backends::cloud::icloud::{self, ICloudOptions};
use rustash_backends::cloud::{CloudOptions, Tuning, accounts, kind_of, provider_of};
use rustash_core::cancel::Cancel;
use rustash_core::config::Config;
use rustash_core::model::TargetKind;
use rustash_rclone::TrustStatus;
use rustash_rclone::signin::Step;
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
        tuning: config.map_or_else(Tuning::default, Tuning::for_config),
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
    /// iCloud: the ~30-day trust-token countdown.
    pub trust: Option<TrustStatus>,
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
                // iCloud needs the bundled helper (or a test rc server).
                None if cloud.opts.icloud.rc.is_some() || cloud.opts.icloud.binary.is_some() => (true, None),
                None => match rustash_rclone::locate::find_sidecar() {
                    Ok(_) => (true, None),
                    Err(s) => (false, Some(rustash_rclone::locate::missing_message(&s))),
                },
            };
            let state = match row {
                Some(r) if r.needs_reauth => "needs_reauth",
                Some(_) => "signed_in",
                None => "signed_out",
            };
            let trust = (kind == TargetKind::Icloud)
                .then(|| row.and_then(|r| icloud::trust_status(r, std::time::SystemTime::now())))
                .flatten();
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
                trust,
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
    provider_of(kind).ok_or_else(|| {
        GuiError(format!(
            "{} uses its own sign-in (Apple ID and a two-factor code)",
            kind.display_name()
        ))
    })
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
    if kind == TargetKind::Icloud {
        icloud::sign_out(cloud).map_err(GuiError)?;
        return Ok(());
    }
    accounts::sign_out(cloud, provider(kind)?).map_err(vault_message)?;
    Ok(())
}

/// Check the sign-in online and refresh the storage figures.
pub fn refresh(cloud: &Cloud, kind: TargetKind) -> GResult<()> {
    if kind == TargetKind::Icloud {
        let res = icloud::check(cloud);
        cloud.stop_icloud();
        return res.map_err(|e| GuiError(e.to_string()));
    }
    accounts::refresh(cloud, provider(kind)?).map_err(|e| GuiError(e.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------- iCloud

/// What the iCloud dialog shows next. Never carries a secret.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "step")]
pub enum ICloudStep {
    /// Enter a code (`sms`: sent by text message).
    Code {
        sms: bool,
        prompt: String,
        error: Option<String>,
    },
    /// Choose the phone for the SMS code.
    ChoosePhone {
        options: Vec<rustash_rclone::signin::PhoneOption>,
        prompt: String,
    },
    /// Anything rclone asks that this version does not know.
    Question { prompt: String },
    /// Signed in, and iCloud Drive answered.
    Connected {
        account: String,
        trust: Option<TrustStatus>,
    },
}

/// A failed step: a known problem gets its own code for the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ICloudFailure {
    /// `web_access_off`, `stale_session`, `trust_expired`, `advanced_data_protection`,
    /// `wrong_password`, `wrong_code`, `not_signed_in`, or `null`.
    pub problem: Option<rustash_rclone::Problem>,
    pub title: String,
    pub message: String,
    /// The flow can continue (wrong code: try again).
    pub retry: bool,
}

/// The window's iCloud sign-in in progress.
#[derive(Default)]
pub struct ICloudFlows(Mutex<Option<icloud::Flow>>);

fn to_step(o: icloud::Outcome, flows: &ICloudFlows) -> ICloudStep {
    let mut g = flows.0.lock().unwrap_or_else(|e| e.into_inner());
    match o {
        icloud::Outcome::Connected(row) => {
            *g = None;
            ICloudStep::Connected {
                trust: icloud::trust_status(&row, std::time::SystemTime::now()),
                account: row.account,
            }
        }
        icloud::Outcome::Ask(flow) => {
            let step = match flow.step().clone() {
                Step::Code { sms, prompt, error } => ICloudStep::Code { sms, prompt, error },
                Step::ChoosePhone { options, prompt, .. } => ICloudStep::ChoosePhone { options, prompt },
                Step::Question { prompt, .. } => ICloudStep::Question { prompt },
                Step::Done => ICloudStep::Question { prompt: String::new() },
            };
            *g = Some(flow);
            step
        }
    }
}

fn failure(e: &rustash_rclone::signin::SignInError) -> ICloudFailure {
    let problem = e.problem();
    ICloudFailure {
        problem,
        title: problem.map_or("iCloud sign-in failed", |p| p.summary()).to_owned(),
        message: e.explain(),
        retry: problem == Some(rustash_rclone::Problem::WrongCode),
    }
}

/// Result of an iCloud step for the UI (`Err` is a [`ICloudFailure`]).
pub type ICloudResult = Result<ICloudStep, ICloudFailure>;

fn icloud_enabled(config: Option<&Config>) -> Result<(), ICloudFailure> {
    if config.is_some_and(|c| !c.providers.is_enabled(TargetKind::Icloud)) {
        return Err(ICloudFailure {
            problem: None,
            title: "iCloud Drive is switched off".into(),
            message: "Turn iCloud Drive on in Settings first.".into(),
            retry: false,
        });
    }
    Ok(())
}

/// Step 1: Apple ID + password. The password goes straight to the local
/// sidecar and is not kept here.
pub fn icloud_begin(
    cloud: &Cloud,
    flows: &ICloudFlows,
    config: Option<&Config>,
    apple_id: &str,
    password: String,
) -> ICloudResult {
    icloud_enabled(config)?;
    let password = zeroize::Zeroizing::new(password);
    let res = icloud::begin_sign_in(cloud, apple_id, &password);
    finish_round(cloud, flows, res)
}

/// Re-verify with the saved session (Apple sends a new code).
pub fn icloud_reverify(cloud: &Cloud, flows: &ICloudFlows, config: Option<&Config>) -> ICloudResult {
    icloud_enabled(config)?;
    let res = icloud::begin_reverify(cloud);
    finish_round(cloud, flows, res)
}

/// Answer the pending question (code, `sms`, phone value).
pub fn icloud_answer(cloud: &Cloud, flows: &ICloudFlows, answer: &str) -> ICloudResult {
    let flow = flows
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or(ICloudFailure {
            problem: None,
            title: "No sign-in in progress".into(),
            message: "Start the iCloud sign-in again.".into(),
            retry: false,
        })?;
    let res = icloud::answer(cloud, &flow, answer);
    finish_round(cloud, flows, res)
}

fn finish_round(
    cloud: &Cloud,
    flows: &ICloudFlows,
    res: Result<icloud::Outcome, rustash_rclone::signin::SignInError>,
) -> ICloudResult {
    match res {
        Ok(o) => {
            let done = matches!(o, icloud::Outcome::Connected(_));
            let step = to_step(o, flows);
            if done {
                cloud.stop_icloud();
            }
            Ok(step)
        }
        Err(e) => {
            let f = failure(&e);
            if !f.retry {
                *flows.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
                cloud.stop_icloud();
            }
            Err(f)
        }
    }
}

/// Close the dialog: forget the pending step and stop the sidecar.
pub fn icloud_cancel(cloud: &Cloud, flows: &ICloudFlows) {
    *flows.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    cloud.stop_icloud();
}

/// The reminder hook (§9.4 step 5): the dashboard banner and the desktop
/// notification use it. `None` when nothing needs attention.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub kind: TargetKind,
    /// `reverify_needed` or `expires_soon` / `due`.
    pub level: &'static str,
    pub title: String,
    pub message: String,
}

pub fn icloud_reminder(ctx: &Ctx, config: Option<&Config>) -> Option<Reminder> {
    if config.is_some_and(|c| !c.providers.is_enabled(TargetKind::Icloud)) {
        return None;
    }
    let row = ctx.state().ok()?.account(icloud::PROVIDER).ok()??;
    if row.needs_reauth {
        return Some(Reminder {
            kind: TargetKind::Icloud,
            level: "reverify_needed",
            title: "iCloud needs you to re-verify".into(),
            message: format!(
                "{}. iCloud destinations are skipped until you re-verify with a two-factor code.",
                row.last_error.as_deref().unwrap_or("Apple asks for a new code")
            ),
        });
    }
    let t = icloud::trust_status(&row, std::time::SystemTime::now())?;
    t.should_remind().then(|| Reminder {
        kind: TargetKind::Icloud,
        level: match t.state {
            rustash_rclone::TrustState::Due => "due",
            _ => "expires_soon",
        },
        title: format!("iCloud sign-in: {}", t.describe()),
        message:
            "Apple asks for a new two-factor code about every 30 days. Re-verify now so scripted backups keep working."
                .into(),
    })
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
        assert_eq!(v.accounts[2].state, "signed_out");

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
    fn icloud_dialog_flow_reverify_reminder_and_sign_out() {
        use rustash_fakecloud::icloud::{FAKE_2FA_CODE, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD, FakeICloud};
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path());
        let fake = FakeCloud::start();
        let fi = FakeICloud::start(&d.path().join("drive"), None);
        let cl = {
            let mut o = cloud(&c, &fake, Arc::new(MemoryKeyStore::new())).opts.icloud.clone();
            o.rc = Some(fi.endpoint().clone());
            Cloud::new(CloudOptions {
                vault_path: c.vault_path(),
                state_db: c.state_db.clone(),
                keystore: Arc::new(MemoryKeyStore::new()),
                passphrase_command: None,
                env_passphrase: false,
                gdrive_client_id: None,
                onedrive_client_id: None,
                fake_base: Some(fake.base().to_owned()),
                tuning: Tuning::for_tests(),
                prompt: None,
                icloud: o,
            })
        };
        let flows = ICloudFlows::default();
        assert!(view(&c, &cl, None).accounts[2].configured);

        // Wrong password: a failure the dialog shows, not an error.
        let f = icloud_begin(&cl, &flows, None, FAKE_APPLE_ID, "nope".into()).unwrap_err();
        assert_eq!(f.problem, Some(rustash_rclone::Problem::WrongPassword));
        assert!(!f.retry);

        let s = icloud_begin(&cl, &flows, None, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD.into()).unwrap();
        assert!(matches!(s, ICloudStep::Code { sms: false, .. }));
        let f = icloud_answer(&cl, &flows, "111111").unwrap_err();
        assert!(f.retry, "a wrong code keeps the dialog on the code step");
        let s = icloud_answer(&cl, &flows, FAKE_2FA_CODE).unwrap();
        let ICloudStep::Connected { account, trust } = s else {
            panic!("{s:?}")
        };
        assert_eq!(account, FAKE_APPLE_ID);
        assert_eq!(trust.unwrap().days_left, 29);
        let v = view(&c, &cl, None);
        assert_eq!(v.accounts[2].state, "signed_in");
        assert_eq!(v.accounts[2].trust.as_ref().unwrap().days_left, 29);
        assert!(icloud_reminder(&c, None).is_none());
        // The view never carries the password.
        assert!(!serde_json::to_string(&v).unwrap().contains(FAKE_APPLE_PASSWORD));

        // Apple expires the trust token: Test fails, reminder + needs_reauth.
        fi.set(|f| f.trust_expired = true);
        assert!(refresh(&cl, TargetKind::Icloud).is_err());
        assert_eq!(view(&c, &cl, None).accounts[2].state, "needs_reauth");
        let r = icloud_reminder(&c, None).unwrap();
        assert_eq!(r.level, "reverify_needed");
        let off = rustash_core::config::parse_str("version = 1\n[providers.icloud]\nenabled = false\n").unwrap();
        assert!(icloud_reminder(&c, Some(&off)).is_none());
        assert!(icloud_reverify(&cl, &flows, Some(&off)).is_err());

        // Re-verify: code only.
        assert!(matches!(
            icloud_reverify(&cl, &flows, None).unwrap(),
            ICloudStep::Code { .. }
        ));
        assert!(matches!(
            icloud_answer(&cl, &flows, FAKE_2FA_CODE).unwrap(),
            ICloudStep::Connected { .. }
        ));
        assert_eq!(view(&c, &cl, None).accounts[2].state, "signed_in");

        // Re-verify while "Access iCloud Data on the Web" is off: the code is
        // accepted, Drive answers 412, and the card must not stay Connected.
        fi.set(|f| f.web_access_off = true);
        icloud_reverify(&cl, &flows, None).unwrap();
        let f = icloud_answer(&cl, &flows, FAKE_2FA_CODE).unwrap_err();
        assert_eq!(f.problem, Some(rustash_rclone::Problem::WebAccessOff));
        assert_eq!(view(&c, &cl, None).accounts[2].state, "needs_reauth");
        fi.turn_on_web_access();
        fi.set(|f| f.stale_session = false);

        // SMS path then cancel.
        icloud_begin(&cl, &flows, None, FAKE_APPLE_ID, FAKE_APPLE_PASSWORD.into()).unwrap();
        let ICloudStep::ChoosePhone { options, .. } = icloud_answer(&cl, &flows, "sms").unwrap() else {
            panic!()
        };
        assert!(matches!(
            icloud_answer(&cl, &flows, &options[0].value).unwrap(),
            ICloudStep::Code { sms: true, .. }
        ));
        icloud_cancel(&cl, &flows);
        assert!(icloud_answer(&cl, &flows, "1").is_err());

        sign_out(&cl, TargetKind::Icloud).unwrap();
        assert_eq!(view(&c, &cl, None).accounts[2].state, "signed_out");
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
                .contains("two-factor")
        );
        let v = view(&c, &cl, Some(&cfg));
        assert!(!v.accounts[1].enabled);
    }
}
