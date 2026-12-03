//! Unlock policy shared by the CLI and the GUI (plan §8.4).
//!
//! Order: the **keyring slot** first (no prompt, D4), then the recovery
//! passphrase from, in order, a value given directly (GUI dialog), the
//! **passphrase command** (`--passphrase-command` / `RUSTASH_PASSPHRASE_COMMAND`,
//! e.g. `pass show rustash`), the `RUSTASH_PASSPHRASE` environment variable
//! (documented as weaker), and finally an interactive prompt if the caller
//! has a terminal.

use crate::{CreateOptions, KdfParams, KeyStore, SlotKind, VResult, Vault, VaultError};
use secrecy::{ExposeSecret, SecretString};
use std::path::Path;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

/// Command that prints the recovery passphrase on stdout.
pub const PASSPHRASE_COMMAND_ENV: &str = "RUSTASH_PASSPHRASE_COMMAND";
/// The recovery passphrase itself (weaker: visible to the process environment).
pub const PASSPHRASE_ENV: &str = "RUSTASH_PASSPHRASE";

/// Prompt callback: receives a question, returns the typed passphrase.
pub type Prompt<'a> = &'a dyn Fn(&str) -> Option<SecretString>;

/// Run a passphrase command through the shell and read its first line.
pub fn run_passphrase_command(cmd: &str) -> VResult<SecretString> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    let out = c
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| VaultError::Locked(format!("cannot run the passphrase command: {e}")))?;
    let stdout = Zeroizing::new(out.stdout);
    if !out.status.success() {
        return Err(VaultError::Locked(format!(
            "the passphrase command failed ({})",
            out.status
        )));
    }
    let text = std::str::from_utf8(&stdout)
        .map_err(|_| VaultError::Locked("the passphrase command printed invalid UTF-8".into()))?;
    let line = text.lines().next().unwrap_or("");
    if line.is_empty() {
        return Err(VaultError::Locked("the passphrase command printed nothing".into()));
    }
    Ok(SecretString::from(line.to_owned()))
}

/// Where a passphrase may come from, and the key store to try first.
pub struct Unlocker<'a> {
    pub store: &'a dyn KeyStore,
    /// Passphrase typed in the GUI.
    pub given: Option<SecretString>,
    /// `--passphrase-command` (falls back to `RUSTASH_PASSPHRASE_COMMAND` in [`Self::from_env`]).
    pub command: Option<String>,
    /// Read `RUSTASH_PASSPHRASE`.
    pub env_passphrase: bool,
    /// Interactive prompt (CLI on a terminal).
    pub prompt: Option<Prompt<'a>>,
    pub kdf: KdfParams,
}

impl<'a> Unlocker<'a> {
    /// Keyring first; passphrase command / variable from the environment.
    pub fn from_env(store: &'a dyn KeyStore, command: Option<String>) -> Self {
        Self {
            store,
            given: None,
            command: command.or_else(|| std::env::var(PASSPHRASE_COMMAND_ENV).ok().filter(|s| !s.is_empty())),
            env_passphrase: true,
            prompt: None,
            kdf: KdfParams::default(),
        }
    }

    /// Only the keyring (GUI background work, tests).
    pub fn keyring_only(store: &'a dyn KeyStore) -> Self {
        Self {
            store,
            given: None,
            command: None,
            env_passphrase: false,
            prompt: None,
            kdf: KdfParams::default(),
        }
    }

    /// A non-interactive passphrase, if one is configured.
    fn passphrase_noninteractive(&self) -> VResult<Option<SecretString>> {
        if let Some(p) = &self.given {
            return Ok(Some(SecretString::from(p.expose_secret().to_owned())));
        }
        if let Some(cmd) = &self.command {
            return run_passphrase_command(cmd).map(Some);
        }
        if self.env_passphrase
            && let Ok(p) = std::env::var(PASSPHRASE_ENV)
            && !p.is_empty()
        {
            return Ok(Some(SecretString::from(p)));
        }
        Ok(None)
    }

    /// Unlock an existing vault.
    pub fn open(&self, path: &Path) -> VResult<Vault> {
        let header = Vault::read_header(path)?;
        let mut why = Vec::new();
        if header.has(SlotKind::Keyring) {
            match Vault::unlock_with_keyring(path, self.store) {
                Ok(v) => return Ok(v),
                Err(e @ (VaultError::Tampered | VaultError::Format(_) | VaultError::NewerFormat(_))) => return Err(e),
                Err(e) => why.push(e.to_string()),
            }
        } else {
            why.push("the vault has no keyring slot".into());
        }
        if !header.has(SlotKind::Passphrase) {
            return Err(VaultError::Locked(format!(
                "{}; no recovery passphrase is set, so sign in again after resetting the vault",
                why.join("; ")
            )));
        }
        if let Some(p) = self.passphrase_noninteractive()? {
            return Vault::unlock_with_passphrase(path, &p);
        }
        if let Some(prompt) = self.prompt {
            for attempt in 0..3 {
                let q = if attempt == 0 {
                    "Rustash vault recovery passphrase: "
                } else {
                    "Wrong passphrase, try again: "
                };
                let Some(p) = prompt(q) else { break };
                match Vault::unlock_with_passphrase(path, &p) {
                    Err(VaultError::WrongPassphrase) => continue,
                    other => return other,
                }
            }
            return Err(VaultError::WrongPassphrase);
        }
        Err(VaultError::Locked(format!(
            "{}. Unlock with the recovery passphrase: --passphrase-command, {PASSPHRASE_COMMAND_ENV} or {PASSPHRASE_ENV}",
            why.join("; ")
        )))
    }

    /// Unlock, or create the vault on first use: with a keyring slot when the
    /// keyring is available (D4), else with a recovery passphrase (which must
    /// then be configured or typed).
    pub fn open_or_create(&self, path: &Path) -> VResult<Vault> {
        match self.open(path) {
            Err(VaultError::NotFound(_)) => {}
            other => return other,
        }
        if self.store.available().is_ok() {
            let given = self.passphrase_noninteractive().ok().flatten();
            return Vault::create(
                path,
                CreateOptions {
                    keyring: Some(self.store),
                    passphrase: given.as_ref(),
                    kdf: self.kdf,
                },
            );
        }
        let pass = match self.passphrase_noninteractive()? {
            Some(p) => p,
            None => match self.prompt {
                Some(prompt) => {
                    let a = prompt("No system keyring is available. Choose a recovery passphrase for the vault: ")
                        .ok_or_else(|| VaultError::Locked("no passphrase entered".into()))?;
                    let b = prompt("Repeat the passphrase: ")
                        .ok_or_else(|| VaultError::Locked("no passphrase entered".into()))?;
                    if a.expose_secret() != b.expose_secret() {
                        return Err(VaultError::Locked("the passphrases do not match".into()));
                    }
                    a
                }
                None => {
                    return Err(VaultError::Locked(format!(
                        "no system keyring is available; set a recovery passphrase with {PASSPHRASE_COMMAND_ENV} or {PASSPHRASE_ENV}"
                    )));
                }
            },
        };
        Vault::create(
            path,
            CreateOptions {
                keyring: None,
                passphrase: Some(&pass),
                kdf: self.kdf,
            },
        )
    }
}
