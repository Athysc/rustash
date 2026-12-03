//! `rustash account …` and `rustash vault …` (plan §4.4, §8, §9.4).
//!
//! Secrets are never printed: not tokens, not passphrases, not the vault
//! key. Passphrases come from `--passphrase-command` /
//! `RUSTASH_PASSPHRASE_COMMAND`, `RUSTASH_PASSPHRASE`, or a hidden prompt
//! on a terminal.

use crate::style::{Style, pad};
use crate::{Output, resolve};
use rustash_auth::{AuthError, BrowserSignIn, Provider};
use rustash_backends::Cloud;
use rustash_backends::cloud::{CloudOptions, PassphrasePrompt, accounts, kind_of};
use rustash_core::cancel::Cancel;
use rustash_core::config::{self, Config};
use rustash_core::model::TargetKind;
use rustash_core::state::AccountRow;
use rustash_core::{ExitCode, paths};
use rustash_vault::unlock::run_passphrase_command;
use rustash_vault::{ExposeSecret, KdfParams, SecretString, VaultError};
use serde::Serialize;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// `--passphrase-command` (the env variable is read by the unlocker too).
static PASSPHRASE_COMMAND: OnceLock<Option<String>> = OnceLock::new();
static CLOUD: OnceLock<Option<Arc<Cloud>>> = OnceLock::new();

pub fn set_passphrase_command(c: Option<String>) {
    let _ = PASSPHRASE_COMMAND.set(c);
}

fn prompt_fn() -> Option<PassphrasePrompt> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return None;
    }
    Some(Arc::new(|q: &str| {
        rpassword::prompt_password(q)
            .ok()
            .filter(|s| !s.is_empty())
            .map(SecretString::from)
    }))
}

fn options(c: &Config) -> Option<CloudOptions> {
    let mut o = CloudOptions::standard(c)?;
    o.passphrase_command = PASSPHRASE_COMMAND.get().cloned().flatten();
    o.prompt = prompt_fn();
    Some(o)
}

/// The cloud context for this process (built once, from the config).
pub fn cloud(c: &Config) -> Option<Arc<Cloud>> {
    CLOUD.get_or_init(|| options(c).map(Cloud::new)).clone()
}

fn config_or_default(explicit: Option<PathBuf>) -> Result<Config, ExitCode> {
    let path = resolve(explicit)?;
    match config::load(&path) {
        Ok(c) => Ok(c),
        Err(config::ConfigError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(config::parse_str("version = 1\n").expect("minimal config"))
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            Err(ExitCode::UsageOrConfig)
        }
    }
}

fn cloud_or_exit(c: &Config) -> Result<Arc<Cloud>, ExitCode> {
    cloud(c).ok_or_else(|| {
        eprintln!("rustash: cannot determine a data directory (no home directory); set RUSTASH_DATA_DIR");
        ExitCode::UsageOrConfig
    })
}

fn auth_exit(e: &AuthError) -> ExitCode {
    match e {
        AuthError::NotConfigured(_) => ExitCode::UsageOrConfig,
        AuthError::Network(_) | AuthError::Timeout => ExitCode::NothingRan,
        AuthError::Cancelled => ExitCode::Interrupted,
        _ => ExitCode::SignInNeeded,
    }
}

fn vault_exit(e: &VaultError) -> ExitCode {
    match e {
        VaultError::WrongPassphrase
        | VaultError::Locked(_)
        | VaultError::KeyringKeyMissing(_)
        | VaultError::KeyringKeyWrong => ExitCode::SignInNeeded,
        VaultError::Io { .. } | VaultError::Tampered | VaultError::Format(_) => ExitCode::Partial,
        _ => ExitCode::UsageOrConfig,
    }
}

fn ctrl_c() -> Cancel {
    let cancel = Cancel::new();
    let c = cancel.clone();
    let _ = ctrlc::set_handler(move || {
        if c.is_cancelled() {
            std::process::exit(130);
        }
        c.cancel();
    });
    cancel
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum ProviderArg {
    Gdrive,
    Onedrive,
    Icloud,
}

fn provider(p: ProviderArg) -> Result<Provider, ExitCode> {
    match p {
        ProviderArg::Gdrive => Ok(Provider::Google),
        ProviderArg::Onedrive => Ok(Provider::Microsoft),
        ProviderArg::Icloud => {
            eprintln!("rustash: iCloud sign-in arrives in Phase 3.");
            Err(ExitCode::UsageOrConfig)
        }
    }
}

// ---------------------------------------------------------------- account

pub fn login(cfg: Option<PathBuf>, p: ProviderArg, device_code: bool, no_browser: bool) -> ExitCode {
    let p = match provider(p) {
        Ok(p) => p,
        Err(c) => return c,
    };
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let kind = kind_of(p);
    let s = Style::detect();
    if !c.providers.is_enabled(kind) {
        eprintln!(
            "rustash: {} is disabled in Settings. Enable it first: rustash config set providers.{}.enabled true",
            kind.display_name(),
            kind.as_str()
        );
        return ExitCode::UsageOrConfig;
    }
    let cloud = match cloud_or_exit(&c) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let client = match cloud.client(p) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("rustash: {e}");
            return auth_exit(&e);
        }
    };
    // Unlock (or create) the vault before the browser opens, so a passphrase
    // prompt does not interrupt the sign-in.
    if let Err(e) = cloud.vault_or_create() {
        eprintln!("rustash: cannot open the credential vault: {e}");
        return auth_exit(&e);
    }
    let cancel = ctrl_c();
    let cancelled = || cancel.is_cancelled();
    let tokens = if device_code {
        let dc = match client.device_start() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("rustash: {e}");
                return auth_exit(&e);
            }
        };
        eprintln!(
            "To sign in to {}, open {} and enter the code {}",
            p.display_name(),
            s.bold(&dc.verification_uri),
            s.bold(&dc.user_code)
        );
        eprintln!("Waiting for you to finish (Ctrl-C to cancel)…");
        client.device_poll(&dc, &cancelled)
    } else {
        let flow = match BrowserSignIn::start(client) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("rustash: {e}");
                return auth_exit(&e);
            }
        };
        let opened = !no_browser && rustash_auth::browser::open_url(flow.url()).is_ok();
        if opened {
            eprintln!("Opening your browser to sign in to {}…", p.display_name());
            eprintln!("If it does not open, visit:\n  {}", flow.url());
        } else {
            eprintln!(
                "To sign in to {}, open this address in a browser on this computer:",
                p.display_name()
            );
            eprintln!("  {}", flow.url());
            eprintln!("(No browser here? Use --device-code.)");
        }
        eprintln!("Waiting for you to finish (Ctrl-C to cancel)…");
        flow.finish(rustash_auth::SIGN_IN_TIMEOUT, &cancelled)
    };
    let tokens = match tokens {
        Ok(t) => t,
        Err(e) => {
            eprintln!("rustash: sign-in did not complete: {e}");
            return auth_exit(&e);
        }
    };
    match accounts::complete_sign_in(&cloud, p, &tokens) {
        Ok(row) => {
            println!(
                "{} Signed in to {} as {}",
                s.green("✔"),
                kind.display_name(),
                row.account
            );
            if let (Some(u), Some(t)) = (row.quota_used, row.quota_total) {
                println!("  Storage: {} of {} used", human_bytes(u), human_bytes(t));
            }
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: signed in, but could not finish: {e}");
            auth_exit(&e)
        }
    }
}

pub fn logout(cfg: Option<PathBuf>, p: ProviderArg) -> ExitCode {
    let p = match provider(p) {
        Ok(p) => p,
        Err(c) => return c,
    };
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let cloud = match cloud_or_exit(&c) {
        Ok(x) => x,
        Err(e) => return e,
    };
    match accounts::sign_out(&cloud, p) {
        Ok(true) => {
            println!(
                "Signed out of {}; its tokens were removed from the vault.",
                kind_of(p).display_name()
            );
            ExitCode::Ok
        }
        Ok(false) => {
            println!("Not signed in to {}.", kind_of(p).display_name());
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            auth_exit(&e)
        }
    }
}

#[derive(Serialize)]
struct AccountStatus {
    provider: &'static str,
    name: &'static str,
    enabled: bool,
    /// `signed_in`, `needs_reauth`, `signed_out`, `not_available`
    state: &'static str,
    account: Option<AccountRow>,
    /// Set by `--check`: the sign-in was confirmed online now.
    checked: Option<String>,
}

pub fn status(cfg: Option<PathBuf>, output: Output, check: bool) -> ExitCode {
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(db_path) = paths::state_db_path() else {
        eprintln!("rustash: cannot determine a data directory; set RUSTASH_DATA_DIR");
        return ExitCode::UsageOrConfig;
    };
    let rows = rustash_core::state::StateDb::open(&db_path)
        .and_then(|d| d.accounts())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut code = ExitCode::Ok;
    for kind in [TargetKind::Gdrive, TargetKind::Onedrive, TargetKind::Icloud] {
        let enabled = c.providers.is_enabled(kind);
        let mut row = rows.iter().find(|r| r.provider == kind.as_str()).cloned();
        let mut checked = None;
        if check
            && enabled
            && row.is_some()
            && let Some(p) = rustash_backends::cloud::provider_of(kind)
            && let Some(cl) = cloud(&c)
        {
            match accounts::refresh(&cl, p) {
                Ok(_) => checked = Some("ok".into()),
                Err(e) => {
                    if matches!(e, rustash_core::backend::BackendError::SignInNeeded(_)) {
                        code = ExitCode::SignInNeeded;
                    }
                    checked = Some(e.to_string());
                }
            }
            row = rustash_core::state::StateDb::open(&db_path)
                .ok()
                .and_then(|d| d.account(kind.as_str()).ok().flatten());
        }
        let state = match (&row, kind) {
            (_, TargetKind::Icloud) => "not_available",
            (Some(r), _) if r.needs_reauth => "needs_reauth",
            (Some(_), _) => "signed_in",
            (None, _) => "signed_out",
        };
        out.push(AccountStatus {
            provider: kind.as_str(),
            name: kind.display_name(),
            enabled,
            state,
            account: row,
            checked,
        });
    }
    if output != Output::Human {
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return code;
    }
    let s = Style::detect();
    for a in &out {
        let detail = match (a.state, &a.account) {
            ("not_available", _) => s.dim("arrives in Phase 3"),
            ("needs_reauth", Some(r)) => s.red(&format!(
                "{} · sign in again: rustash account login {}",
                r.account, a.provider
            )),
            ("signed_in", Some(r)) => {
                let quota = match (r.quota_used, r.quota_total) {
                    (Some(u), Some(t)) => format!(" · {} of {} used", human_bytes(u), human_bytes(t)),
                    (Some(u), None) => format!(" · {} used", human_bytes(u)),
                    _ => String::new(),
                };
                s.green(&format!("{}{quota}", r.account))
            }
            _ => s.dim(&format!("not signed in · rustash account login {}", a.provider)),
        };
        let en = if a.enabled { "" } else { " (disabled)" };
        println!("{}  {}{}", pad(a.name, 14), detail, s.yellow(en));
        if let Some(c) = &a.checked
            && c != "ok"
        {
            println!("{}  {}", pad("", 14), s.red(c));
        }
    }
    code
}

pub fn human_bytes(n: u64) -> String {
    bytesize::ByteSize::b(n).display().si().to_string()
}

// ---------------------------------------------------------------- vault

fn vault_path() -> Result<PathBuf, ExitCode> {
    paths::vault_path().ok_or_else(|| {
        eprintln!("rustash: cannot determine a data directory; set RUSTASH_DATA_DIR");
        ExitCode::UsageOrConfig
    })
}

/// A new passphrase: from a command, or asked twice on a terminal.
fn new_passphrase(command: Option<&str>, what: &str) -> Result<SecretString, ExitCode> {
    if let Some(cmd) = command {
        return run_passphrase_command(cmd).map_err(|e| {
            eprintln!("rustash: {e}");
            ExitCode::UsageOrConfig
        });
    }
    let Some(prompt) = prompt_fn() else {
        eprintln!("rustash: no terminal to ask for the {what}; pass --new-passphrase-command");
        return Err(ExitCode::UsageOrConfig);
    };
    let a = prompt(&format!("New {what} (at least 8 characters): ")).ok_or(ExitCode::UsageOrConfig)?;
    let b = prompt(&format!("Repeat the {what}: ")).ok_or(ExitCode::UsageOrConfig)?;
    if a.expose_secret() != b.expose_secret() {
        eprintln!("rustash: the two entries differ; nothing changed");
        return Err(ExitCode::UsageOrConfig);
    }
    Ok(a)
}

fn unlocked(c: &Config) -> Result<(Arc<Cloud>, Arc<std::sync::Mutex<rustash_vault::Vault>>), ExitCode> {
    let cloud = cloud_or_exit(c)?;
    match cloud.vault() {
        Ok(v) => Ok((cloud, v)),
        Err(AuthError::NotSignedIn) => {
            eprintln!("rustash: there is no vault yet; it is created at the first sign-in (rustash account login …)");
            Err(ExitCode::UsageOrConfig)
        }
        Err(AuthError::Vault(e)) => {
            eprintln!("rustash: cannot unlock the vault: {e}");
            Err(vault_exit(&e))
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            Err(auth_exit(&e))
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SlotChange {
    SetPassphrase,
    ChangePassphrase,
    RemovePassphrase,
    AddKeyring,
    RemoveKeyring,
}

pub fn vault_status(output: Output) -> ExitCode {
    let path = match vault_path() {
        Ok(p) => p,
        Err(e) => return e,
    };
    let store = rustash_vault::keystore::default_store();
    let st = rustash_vault::status(&path, &*store);
    if output != Output::Human {
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
        return ExitCode::Ok;
    }
    let s = Style::detect();
    println!("{}  {}", pad("Vault", 18), st.path);
    if !st.exists {
        println!(
            "{}  {}",
            pad("", 18),
            s.dim("not created yet (created at the first sign-in)")
        );
        return ExitCode::Ok;
    }
    if let Some(e) = &st.error {
        println!("{}  {}", pad("", 18), s.red(e));
        return ExitCode::Partial;
    }
    let keyring = match (st.keyring_slot, st.keyring_has_key) {
        (true, Some(true)) => s.green(&format!("on · {} holds the key", st.keyring_name)),
        (true, Some(false)) => s.red(&format!("on · the key is missing from {}", st.keyring_name)),
        (true, None) => s.yellow(&format!("on · {} is not reachable", st.keyring_name)),
        (false, _) if st.keyring_available => s.dim("off (rustash vault add-keyring-slot)"),
        (false, _) => s.dim("off · no system keyring"),
    };
    println!("{}  {}", pad("Keyring unlock", 18), keyring);
    println!(
        "{}  {}",
        pad("Recovery phrase", 18),
        if st.passphrase_slot {
            s.green("set")
        } else {
            s.yellow("not set (rustash vault set-passphrase) — without it, losing the keyring loses your sign-ins")
        }
    );
    ExitCode::Ok
}

pub fn vault_change(cfg: Option<PathBuf>, change: SlotChange, new_cmd: Option<&str>) -> ExitCode {
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let path = match vault_path() {
        Ok(p) => p,
        Err(e) => return e,
    };
    if matches!(change, SlotChange::ChangePassphrase)
        && let Ok(h) = rustash_vault::Vault::read_header(&path)
        && !h.has(rustash_vault::SlotKind::Passphrase)
    {
        eprintln!("rustash: the vault has no recovery passphrase yet; use `rustash vault set-passphrase`");
        return ExitCode::UsageOrConfig;
    }
    let (cloud, vault) = match unlocked(&c) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let mut v = vault.lock().unwrap_or_else(|e| e.into_inner());
    let store = &*cloud.opts.keystore;
    let res = match change {
        SlotChange::SetPassphrase | SlotChange::ChangePassphrase => {
            let p = match new_passphrase(new_cmd, "recovery passphrase") {
                Ok(p) => p,
                Err(e) => return e,
            };
            v.set_passphrase(&p, KdfParams::default())
        }
        SlotChange::RemovePassphrase => v.remove_passphrase(),
        SlotChange::AddKeyring => v.add_keyring_slot(store),
        SlotChange::RemoveKeyring => v.remove_keyring_slot(store),
    };
    match res {
        Ok(()) => {
            println!(
                "{}",
                match change {
                    SlotChange::SetPassphrase | SlotChange::ChangePassphrase =>
                        "Recovery passphrase set. Keep it somewhere safe: it unlocks the vault if the keyring is lost.",
                    SlotChange::RemovePassphrase => "Recovery passphrase removed.",
                    SlotChange::AddKeyring => "The system keyring now unlocks the vault.",
                    SlotChange::RemoveKeyring =>
                        "The system keyring no longer unlocks the vault; the recovery passphrase is needed from now on.",
                }
            );
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            vault_exit(&e)
        }
    }
}

pub fn vault_export(cfg: Option<PathBuf>, file: &Path, new_cmd: Option<&str>) -> ExitCode {
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if file.exists() {
        eprintln!("rustash: {} already exists; choose a new file name", file.display());
        return ExitCode::UsageOrConfig;
    }
    let (_cloud, vault) = match unlocked(&c) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let pass = match new_passphrase(new_cmd, "backup passphrase") {
        Ok(p) => p,
        Err(e) => return e,
    };
    let v = vault.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = match v.export(&pass, KdfParams::default()) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rustash: {e}");
            return vault_exit(&e);
        }
    };
    match rustash_vault::write_private(file, &bytes) {
        Ok(()) => {
            println!(
                "Saved an encrypted backup of {} sign-in(s) to {}. It opens only with the backup passphrase.",
                v.entries().keys().count(),
                file.display()
            );
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            ExitCode::Partial
        }
    }
}

pub fn vault_import(cfg: Option<PathBuf>, file: &Path, backup_cmd: Option<&str>) -> ExitCode {
    let c = match config_or_default(cfg) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rustash: {}: {e}", file.display());
            return ExitCode::UsageOrConfig;
        }
    };
    let pass = match backup_cmd {
        Some(cmd) => match run_passphrase_command(cmd) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("rustash: {e}");
                return ExitCode::UsageOrConfig;
            }
        },
        None => match prompt_fn().and_then(|p| p("Backup passphrase: ")) {
            Some(p) => p,
            None => {
                eprintln!("rustash: no terminal to ask for the backup passphrase; pass --backup-passphrase-command");
                return ExitCode::UsageOrConfig;
            }
        },
    };
    let cloud = match cloud_or_exit(&c) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let vault = match cloud.vault_or_create() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("rustash: cannot open the vault: {e}");
            return auth_exit(&e);
        }
    };
    let mut v = vault.lock().unwrap_or_else(|e| e.into_inner());
    match v.import(&bytes, &pass) {
        Ok(keys) => {
            println!(
                "Restored {} entr(y/ies) into the vault: {}",
                keys.len(),
                keys.join(", ")
            );
            println!("Run `rustash account status --check` to confirm the sign-ins still work.");
            ExitCode::Ok
        }
        Err(e) => {
            eprintln!("rustash: {e}");
            vault_exit(&e)
        }
    }
}
