//! Where keyring-slot keys (KEKs) live (plan §8.3, D4).
//!
//! - [`OsKeyring`]: Windows Credential Manager / Linux Secret Service through
//!   the `keyring` crate, service [`KEYRING_SERVICE`]. The kernel keyutils
//!   store is not used because it does not survive a reboot.
//! - [`MemoryKeyStore`]: in-process, for tests.
//! - [`FileKeyStore`]: a plain JSON file, **debug builds only** (CLI/GUI
//!   end-to-end tests and the screenshot harness set
//!   `RUSTASH_TEST_KEYRING_FILE`). Never compiled into a release decision path.
//!
//! Values are 32-byte keys, stored base64-encoded. They are wrapped in
//! [`Zeroizing`] as soon as they are read.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

/// Keyring service name for vault keys.
pub const KEYRING_SERVICE: &str = "dev.rustash.vault";
/// Debug builds: use a plain file instead of the OS keyring (tests only).
pub const TEST_KEYRING_ENV: &str = "RUSTASH_TEST_KEYRING_FILE";
/// Set to `1` to never use the OS keyring (passphrase-only, e.g. SSH sessions).
pub const NO_KEYRING_ENV: &str = "RUSTASH_NO_KEYRING";

/// Errors from a key store.
#[derive(Debug, thiserror::Error)]
pub enum KeyStoreError {
    /// No keyring service is reachable (no Secret Service on D-Bus, …).
    #[error("the system keyring is not available: {0}")]
    Unavailable(String),
    #[error("keyring: {0}")]
    Other(String),
}

/// A place to keep 32-byte keys by account name.
pub trait KeyStore: Send + Sync {
    /// Human name for messages ("Secret Service", "Windows Credential Manager").
    fn name(&self) -> &'static str;
    /// Whether the store can be used right now.
    fn available(&self) -> Result<(), KeyStoreError>;
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyStoreError>;
    fn set(&self, account: &str, key: &[u8]) -> Result<(), KeyStoreError>;
    /// Delete; a missing entry is not an error.
    fn delete(&self, account: &str) -> Result<(), KeyStoreError>;
}

/// The OS keyring.
#[derive(Debug, Clone)]
pub struct OsKeyring {
    service: String,
}

impl OsKeyring {
    pub fn new() -> Self {
        Self::with_service(KEYRING_SERVICE)
    }

    /// A different service name (the opt-in real-keyring test uses
    /// `dev.rustash.vault-test` and removes its entry afterwards).
    pub fn with_service(service: &str) -> Self {
        Self {
            service: service.to_owned(),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring::Entry, KeyStoreError> {
        keyring::Entry::new(&self.service, account).map_err(map_err)
    }
}

impl Default for OsKeyring {
    fn default() -> Self {
        Self::new()
    }
}

fn map_err(e: keyring::Error) -> KeyStoreError {
    match e {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) | keyring::Error::NoDefaultStore => {
            KeyStoreError::Unavailable(e.to_string())
        }
        other => KeyStoreError::Other(other.to_string()),
    }
}

impl KeyStore for OsKeyring {
    fn name(&self) -> &'static str {
        if cfg!(windows) {
            "Windows Credential Manager"
        } else {
            "the system keyring (Secret Service)"
        }
    }

    fn available(&self) -> Result<(), KeyStoreError> {
        keyring::Entry::store_status()
            .as_ref()
            .map(|_| ())
            .map_err(|e| KeyStoreError::Unavailable(e.to_string()))
    }

    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyStoreError> {
        self.available()?;
        match self.entry(account)?.get_password() {
            Ok(s) => {
                let s = Zeroizing::new(s);
                B64.decode(s.as_bytes())
                    .map(|v| Some(Zeroizing::new(v)))
                    .map_err(|_| KeyStoreError::Other("the stored vault key is damaged".into()))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_err(e)),
        }
    }

    fn set(&self, account: &str, key: &[u8]) -> Result<(), KeyStoreError> {
        self.available()?;
        let s = Zeroizing::new(B64.encode(key));
        self.entry(account)?.set_password(&s).map_err(map_err)
    }

    fn delete(&self, account: &str) -> Result<(), KeyStoreError> {
        self.available()?;
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_err(e)),
        }
    }
}

/// In-memory store for tests. `unavailable()` simulates a machine without keyring.
#[derive(Debug, Default)]
pub struct MemoryKeyStore {
    map: Mutex<BTreeMap<String, Vec<u8>>>,
    unavailable: bool,
}

impl MemoryKeyStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }

    /// Forget every key (simulates a reset keyring).
    pub fn clear(&self) {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    pub fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl KeyStore for MemoryKeyStore {
    fn name(&self) -> &'static str {
        "test keyring"
    }
    fn available(&self) -> Result<(), KeyStoreError> {
        if self.unavailable {
            Err(KeyStoreError::Unavailable("no keyring in this test".into()))
        } else {
            Ok(())
        }
    }
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyStoreError> {
        self.available()?;
        Ok(self
            .map
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(account)
            .map(|v| Zeroizing::new(v.clone())))
    }
    fn set(&self, account: &str, key: &[u8]) -> Result<(), KeyStoreError> {
        self.available()?;
        self.map
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(account.to_owned(), key.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), KeyStoreError> {
        self.available()?;
        self.map.lock().unwrap_or_else(|p| p.into_inner()).remove(account);
        Ok(())
    }
}

/// Plain-file key store for end-to-end tests (debug builds only, see
/// [`default_store`]). The file holds base64 keys in JSON: **not secure**.
#[derive(Debug)]
pub struct FileKeyStore {
    path: PathBuf,
}

impl FileKeyStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn read(&self) -> BTreeMap<String, String> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write(&self, m: &BTreeMap<String, String>) -> Result<(), KeyStoreError> {
        let bytes = serde_json::to_vec_pretty(m).map_err(|e| KeyStoreError::Other(e.to_string()))?;
        crate::write_private(&self.path, &bytes).map_err(|e| KeyStoreError::Other(e.to_string()))
    }
}

impl KeyStore for FileKeyStore {
    fn name(&self) -> &'static str {
        "test keyring file"
    }
    fn available(&self) -> Result<(), KeyStoreError> {
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyStoreError> {
        Ok(self
            .read()
            .get(account)
            .and_then(|s| B64.decode(s).ok())
            .map(Zeroizing::new))
    }
    fn set(&self, account: &str, key: &[u8]) -> Result<(), KeyStoreError> {
        let mut m = self.read();
        m.insert(account.to_owned(), B64.encode(key));
        self.write(&m)
    }
    fn delete(&self, account: &str) -> Result<(), KeyStoreError> {
        let mut m = self.read();
        if m.remove(account).is_some() {
            self.write(&m)?;
        }
        Ok(())
    }
}

/// A store that is never available (`RUSTASH_NO_KEYRING=1`).
#[derive(Debug, Default)]
pub struct NoKeyring;

impl KeyStore for NoKeyring {
    fn name(&self) -> &'static str {
        "the system keyring"
    }
    fn available(&self) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Unavailable(format!("disabled by {NO_KEYRING_ENV}")))
    }
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyStoreError> {
        Err(self.available().unwrap_err())
    }
    fn set(&self, _: &str, _: &[u8]) -> Result<(), KeyStoreError> {
        Err(self.available().unwrap_err())
    }
    fn delete(&self, _: &str) -> Result<(), KeyStoreError> {
        Err(self.available().unwrap_err())
    }
}

/// The key store the CLI and the GUI use: the OS keyring, unless
/// `RUSTASH_NO_KEYRING=1`. Debug builds honour `RUSTASH_TEST_KEYRING_FILE`
/// so end-to-end tests never touch the real keyring.
pub fn default_store() -> Box<dyn KeyStore> {
    if cfg!(debug_assertions)
        && let Some(p) = std::env::var_os(TEST_KEYRING_ENV).filter(|v| !v.is_empty())
    {
        return Box::new(FileKeyStore::new(p));
    }
    if std::env::var(NO_KEYRING_ENV).is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return Box::new(NoKeyring);
    }
    Box::new(OsKeyring::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip_and_unavailable() {
        let m = MemoryKeyStore::new();
        m.set("a", &[1, 2, 3]).unwrap();
        assert_eq!(m.get("a").unwrap().unwrap().as_slice(), &[1, 2, 3]);
        m.delete("a").unwrap();
        m.delete("a").unwrap();
        assert!(m.get("a").unwrap().is_none());
        let u = MemoryKeyStore::unavailable();
        assert!(matches!(u.get("a"), Err(KeyStoreError::Unavailable(_))));
    }

    #[test]
    fn file_store_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let f = FileKeyStore::new(d.path().join("k.json"));
        f.set("x", &[9; 32]).unwrap();
        assert_eq!(f.get("x").unwrap().unwrap().len(), 32);
        f.delete("x").unwrap();
        assert!(f.get("x").unwrap().is_none());
    }

    /// Opt-in: talks to the real OS keyring with a clearly named test
    /// service and removes its entry. `cargo test -p rustash-vault -- --ignored`.
    #[test]
    #[ignore = "uses the real OS keyring"]
    fn real_os_keyring_roundtrip() {
        let k = OsKeyring::with_service("dev.rustash.vault-test");
        if let Err(e) = k.available() {
            eprintln!("skipped: {e}");
            return;
        }
        let acct = "kek-selftest";
        k.set(acct, &[7; 32]).unwrap();
        assert_eq!(k.get(acct).unwrap().unwrap().as_slice(), &[7; 32]);
        k.delete(acct).unwrap();
        assert!(k.get(acct).unwrap().is_none());
    }
}
