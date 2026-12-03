//! Encrypted credential vault (plan §8, D4).
//!
//! `vault.bin` holds Rustash's secrets (OAuth refresh tokens today, the
//! iCloud rclone-config key in Phase 3), encrypted with **XChaCha20-Poly1305**
//! under a random 256-bit data key (DEK). The DEK is wrapped by one or more
//! **keyslots**, LUKS style:
//!
//! - `keyring`: a random 256-bit key-encryption key kept in the OS keyring
//!   (Windows Credential Manager / Secret Service), the default (D4);
//! - `passphrase`: a key derived from the recovery passphrase with
//!   **Argon2id** (parameters stored in the header).
//!
//! # File format (version 1)
//!
//! ```text
//! "RSTV" | version u8 = 1 | header_len u32 LE | header (JSON) | nonce (24 B) | ciphertext
//! ```
//!
//! The header is plaintext (no secrets: vault id, slots with their wrapped
//! DEKs) and is **authenticated**: the payload's associated data is
//! `magic ‖ version ‖ header`, so a flipped header byte fails decryption.
//! Each slot's wrapped DEK is bound to the vault id and slot type. Every
//! save uses a fresh random nonce, is atomic (temp file + rename) and sets
//! mode `0600` on Unix. Changes go through [`Vault::update`], which holds an
//! exclusive lock on `vault.bin.lock` and re-reads the file first, so the
//! CLI and the GUI can both refresh tokens without losing each other's writes.
//!
//! In memory, keys are [`Zeroizing`] and values are [`SecretString`]; neither
//! implements `Debug` output of the secret.

pub mod keystore;
pub mod unlock;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
pub use keystore::{KeyStore, KeyStoreError};
pub use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"RSTV";
const EXPORT_MAGIC: &[u8; 4] = b"RSTX";
const FORMAT_VERSION: u8 = 1;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const SALT_LEN: usize = 16;
/// Shortest recovery passphrase accepted.
pub const MIN_PASSPHRASE_CHARS: usize = 8;

/// Vault errors. Messages never contain secret material.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("no vault at {0}")]
    NotFound(PathBuf),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0} is not a Rustash vault, or it is damaged")]
    Format(PathBuf),
    #[error("this vault was written by a newer Rustash (format {0})")]
    NewerFormat(u8),
    /// AEAD failure on the payload: the file was modified or is corrupt.
    #[error("the vault failed its integrity check (modified or damaged)")]
    Tampered,
    #[error("wrong recovery passphrase")]
    WrongPassphrase,
    #[error("this vault has no recovery passphrase")]
    NoPassphraseSlot,
    #[error("this vault has no keyring slot")]
    NoKeyringSlot,
    /// The keyring has no key for this vault (reset keyring, other machine).
    #[error("{0} has no key for this vault (was the keyring reset, or is this another computer?)")]
    KeyringKeyMissing(&'static str),
    #[error("the key in the keyring does not open this vault")]
    KeyringKeyWrong,
    #[error(transparent)]
    KeyStore(#[from] KeyStoreError),
    #[error("the recovery passphrase must have at least {MIN_PASSPHRASE_CHARS} characters")]
    WeakPassphrase,
    #[error("cannot remove the last way to unlock the vault")]
    LastSlot,
    #[error("the vault is locked: {0}")]
    Locked(String),
    #[error("{0}")]
    Other(String),
}

pub type VResult<T> = Result<T, VaultError>;

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> VaultError + '_ {
    move |source| VaultError::Io {
        path: path.to_owned(),
        source,
    }
}

fn random<const N: usize>() -> Zeroizing<[u8; N]> {
    let mut b = Zeroizing::new([0u8; N]);
    getrandom::fill(b.as_mut()).expect("operating system random number generator");
    b
}

/// Argon2id parameters for the passphrase slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Iterations.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl Default for KdfParams {
    /// About 0.5 s on a modest machine (plan §8.3): 64 MiB, 3 passes.
    fn default() -> Self {
        Self {
            m_kib: 64 * 1024,
            t: 3,
            p: 1,
        }
    }
}

impl KdfParams {
    /// Cheap parameters for unit tests only. Never use for real vaults.
    pub fn insecure_for_tests() -> Self {
        Self { m_kib: 64, t: 1, p: 1 }
    }

    fn derive(&self, passphrase: &str, salt: &[u8]) -> VResult<Zeroizing<[u8; KEY_LEN]>> {
        let params = Params::new(self.m_kib, self.t, self.p, Some(KEY_LEN))
            .map_err(|e| VaultError::Other(format!("invalid key-derivation parameters: {e}")))?;
        let mut out = Zeroizing::new([0u8; KEY_LEN]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
            .map_err(|e| VaultError::Other(format!("key derivation failed: {e}")))?;
        Ok(out)
    }
}

/// One way to unlock the DEK.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Slot {
    Keyring {
        /// Keyring account name (`kek-<vault id>`).
        account: String,
        nonce: String,
        wrapped: String,
    },
    Passphrase {
        kdf: KdfParams,
        salt: String,
        nonce: String,
        wrapped: String,
    },
}

impl Slot {
    fn kind(&self) -> SlotKind {
        match self {
            Self::Keyring { .. } => SlotKind::Keyring,
            Self::Passphrase { .. } => SlotKind::Passphrase,
        }
    }
}

/// Slot type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Keyring,
    Passphrase,
}

impl SlotKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::Passphrase => "passphrase",
        }
    }
}

/// Plaintext, authenticated header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub id: String,
    pub created: u64,
    pub slots: Vec<Slot>,
}

impl Header {
    pub fn has(&self, k: SlotKind) -> bool {
        self.slots.iter().any(|s| s.kind() == k)
    }
}

fn slot_aad(vault_id: &str, kind: SlotKind) -> Vec<u8> {
    format!("RSTV-slot|{vault_id}|{}", kind.as_str()).into_bytes()
}

fn wrap(kek: &[u8; KEY_LEN], dek: &[u8; KEY_LEN], aad: &[u8]) -> (String, String) {
    let nonce = random::<NONCE_LEN>();
    let cipher = XChaCha20Poly1305::new(&(*kek).into());
    let ct = cipher
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: dek.as_slice(),
                aad,
            },
        )
        .expect("XChaCha20-Poly1305 encryption cannot fail for small inputs");
    (B64.encode(nonce.as_slice()), B64.encode(ct))
}

fn unwrap_dek(kek: &[u8; KEY_LEN], nonce: &str, wrapped: &str, aad: &[u8]) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    let nonce: [u8; NONCE_LEN] = B64.decode(nonce).ok()?.try_into().ok()?;
    let ct = B64.decode(wrapped).ok()?;
    let cipher = XChaCha20Poly1305::new(&(*kek).into());
    let pt = Zeroizing::new(cipher.decrypt(&XNonce::from(nonce), Payload { msg: &ct, aad }).ok()?);
    let mut dek = Zeroizing::new([0u8; KEY_LEN]);
    if pt.len() != KEY_LEN {
        return None;
    }
    dek.copy_from_slice(&pt);
    Some(dek)
}

fn keyring_account(vault_id: &str) -> String {
    format!("kek-{vault_id}")
}

/// Write a file atomically, readable only by the owner on Unix.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("vault");
    let tmp = dir.join(format!(".{name}.rustash-part-{}", std::process::id()));
    let res = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Parsed file: header bytes (as authenticated) + payload.
struct RawFile {
    header_bytes: Vec<u8>,
    header: Header,
    nonce: [u8; NONCE_LEN],
    ciphertext: Vec<u8>,
}

fn parse_file(path: &Path, bytes: &[u8]) -> VResult<RawFile> {
    let bad = || VaultError::Format(path.to_owned());
    if bytes.len() < 9 || &bytes[..4] != MAGIC {
        return Err(bad());
    }
    if bytes[4] != FORMAT_VERSION {
        return Err(if bytes[4] > FORMAT_VERSION {
            VaultError::NewerFormat(bytes[4])
        } else {
            bad()
        });
    }
    let hlen = u32::from_le_bytes(bytes[5..9].try_into().map_err(|_| bad())?) as usize;
    let rest = &bytes[9..];
    if rest.len() < hlen + NONCE_LEN + 16 {
        return Err(bad());
    }
    let header_bytes = rest[..hlen].to_vec();
    // A header that does not parse was modified: report it as tampering.
    let header: Header = serde_json::from_slice(&header_bytes).map_err(|_| VaultError::Tampered)?;
    let nonce: [u8; NONCE_LEN] = rest[hlen..hlen + NONCE_LEN].try_into().map_err(|_| bad())?;
    Ok(RawFile {
        header_bytes,
        header,
        nonce,
        ciphertext: rest[hlen + NONCE_LEN..].to_vec(),
    })
}

fn payload_aad(header_bytes: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(5 + header_bytes.len());
    aad.extend_from_slice(MAGIC);
    aad.push(FORMAT_VERSION);
    aad.extend_from_slice(header_bytes);
    aad
}

fn read_file(path: &Path) -> VResult<RawFile> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(VaultError::NotFound(path.to_owned())),
        Err(e) => return Err(io_err(path)(e)),
    };
    parse_file(path, &bytes)
}

/// Decrypted entries. Values are only exposed through [`ExposeSecret`].
#[derive(Default)]
pub struct Entries(BTreeMap<String, SecretString>);

impl fmt::Debug for Entries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Entries {
    pub fn get(&self, key: &str) -> Option<&SecretString> {
        self.0.get(key)
    }
    pub fn set(&mut self, key: &str, value: SecretString) {
        self.0.insert(key.to_owned(), value);
    }
    pub fn remove(&mut self, key: &str) -> bool {
        self.0.remove(key).is_some()
    }
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn to_plaintext(&self) -> Zeroizing<Vec<u8>> {
        let map: BTreeMap<&str, &str> = self.0.iter().map(|(k, v)| (k.as_str(), v.expose_secret())).collect();
        Zeroizing::new(serde_json::to_vec(&map).expect("string map serializes"))
    }

    fn from_plaintext(pt: &[u8]) -> Option<Self> {
        let map: BTreeMap<String, String> = serde_json::from_slice(pt).ok()?;
        Some(Self(map.into_iter().map(|(k, v)| (k, SecretString::from(v))).collect()))
    }
}

/// What can be said about a vault without unlocking it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultStatus {
    pub path: String,
    pub exists: bool,
    pub keyring_slot: bool,
    pub passphrase_slot: bool,
    /// The keyring service is reachable.
    pub keyring_available: bool,
    /// The keyring holds this vault's key (`None` if unknown / no slot).
    pub keyring_has_key: Option<bool>,
    pub keyring_name: String,
    /// Problem reading the vault file, if any.
    pub error: Option<String>,
}

/// Status of the vault at `path`.
pub fn status(path: &Path, store: &dyn KeyStore) -> VaultStatus {
    let keyring_available = store.available().is_ok();
    let mut st = VaultStatus {
        path: path.display().to_string(),
        exists: false,
        keyring_slot: false,
        passphrase_slot: false,
        keyring_available,
        keyring_has_key: None,
        keyring_name: store.name().to_owned(),
        error: None,
    };
    match read_file(path) {
        Ok(raw) => {
            st.exists = true;
            st.keyring_slot = raw.header.has(SlotKind::Keyring);
            st.passphrase_slot = raw.header.has(SlotKind::Passphrase);
            if st.keyring_slot && keyring_available {
                st.keyring_has_key = store.get(&keyring_account(&raw.header.id)).ok().map(|k| k.is_some());
            }
        }
        Err(VaultError::NotFound(_)) => {}
        Err(e) => {
            st.exists = true;
            st.error = Some(e.to_string());
        }
    }
    st
}

/// An unlocked vault.
pub struct Vault {
    path: PathBuf,
    header: Header,
    dek: Zeroizing<[u8; KEY_LEN]>,
    entries: Entries,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("id", &self.header.id)
            .field("slots", &self.header.slots.iter().map(Slot::kind).collect::<Vec<_>>())
            .field("entries", &self.entries)
            .finish()
    }
}

/// How a new vault is protected.
pub struct CreateOptions<'a> {
    /// Add a keyring slot (the default, D4). Needs an available key store.
    pub keyring: Option<&'a dyn KeyStore>,
    /// Add a recovery-passphrase slot.
    pub passphrase: Option<&'a SecretString>,
    pub kdf: KdfParams,
}

fn check_passphrase(p: &SecretString) -> VResult<()> {
    if p.expose_secret().chars().count() < MIN_PASSPHRASE_CHARS {
        Err(VaultError::WeakPassphrase)
    } else {
        Ok(())
    }
}

/// Exclusive lock next to the vault, held for a read-modify-write.
struct FileLock(File);

impl FileLock {
    fn acquire(vault: &Path) -> VResult<Self> {
        let p = lock_path(vault);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(io_err(d))?;
        }
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&p)
            .map_err(io_err(&p))?;
        f.lock().map_err(io_err(&p))?;
        Ok(Self(f))
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock_path(vault: &Path) -> PathBuf {
    let mut s = vault.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

impl Vault {
    /// Create a new, empty vault. Fails if one exists.
    pub fn create(path: &Path, opts: CreateOptions<'_>) -> VResult<Self> {
        let _lock = FileLock::acquire(path)?;
        if path.exists() {
            return Err(VaultError::Other(format!("{} already exists", path.display())));
        }
        if opts.keyring.is_none() && opts.passphrase.is_none() {
            return Err(VaultError::Other(
                "a vault needs the system keyring or a recovery passphrase".into(),
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut v = Self {
            path: path.to_owned(),
            header: Header {
                id,
                created: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                slots: Vec::new(),
            },
            dek: random::<KEY_LEN>(),
            entries: Entries::default(),
        };
        if let Some(p) = opts.passphrase {
            check_passphrase(p)?;
            v.put_passphrase_slot(p, opts.kdf)?;
        }
        if let Some(store) = opts.keyring {
            v.put_keyring_slot(store)?;
        }
        v.write()?;
        Ok(v)
    }

    /// Read the header without unlocking.
    pub fn read_header(path: &Path) -> VResult<Header> {
        Ok(read_file(path)?.header)
    }

    /// Unlock with the key in the OS keyring.
    pub fn unlock_with_keyring(path: &Path, store: &dyn KeyStore) -> VResult<Self> {
        let raw = read_file(path)?;
        let Some(Slot::Keyring {
            account,
            nonce,
            wrapped,
        }) = raw.header.slots.iter().find(|s| s.kind() == SlotKind::Keyring)
        else {
            return Err(VaultError::NoKeyringSlot);
        };
        let kek = store.get(account)?.ok_or(VaultError::KeyringKeyMissing(store.name()))?;
        let kek: [u8; KEY_LEN] = kek.as_slice().try_into().map_err(|_| VaultError::KeyringKeyWrong)?;
        let kek = Zeroizing::new(kek);
        let dek = unwrap_dek(&kek, nonce, wrapped, &slot_aad(&raw.header.id, SlotKind::Keyring))
            .ok_or(VaultError::KeyringKeyWrong)?;
        Self::open_payload(path, raw, dek)
    }

    /// Unlock with the recovery passphrase.
    pub fn unlock_with_passphrase(path: &Path, passphrase: &SecretString) -> VResult<Self> {
        let raw = read_file(path)?;
        let Some(Slot::Passphrase {
            kdf,
            salt,
            nonce,
            wrapped,
        }) = raw.header.slots.iter().find(|s| s.kind() == SlotKind::Passphrase)
        else {
            return Err(VaultError::NoPassphraseSlot);
        };
        let salt = B64.decode(salt).map_err(|_| VaultError::Tampered)?;
        let kek = kdf.derive(passphrase.expose_secret(), &salt)?;
        let dek = unwrap_dek(&kek, nonce, wrapped, &slot_aad(&raw.header.id, SlotKind::Passphrase))
            .ok_or(VaultError::WrongPassphrase)?;
        Self::open_payload(path, raw, dek)
    }

    fn decrypt(raw: &RawFile, dek: &[u8; KEY_LEN]) -> VResult<Entries> {
        let cipher = XChaCha20Poly1305::new(&(*dek).into());
        let pt = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(raw.nonce),
                    Payload {
                        msg: &raw.ciphertext,
                        aad: &payload_aad(&raw.header_bytes),
                    },
                )
                .map_err(|_| VaultError::Tampered)?,
        );
        Entries::from_plaintext(&pt).ok_or(VaultError::Tampered)
    }

    fn open_payload(path: &Path, raw: RawFile, dek: Zeroizing<[u8; KEY_LEN]>) -> VResult<Self> {
        let entries = Self::decrypt(&raw, &dek)?;
        Ok(Self {
            path: path.to_owned(),
            header: raw.header,
            dek,
            entries,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Entries as of the last read or write. Call [`Self::reload`] for the latest.
    pub fn entries(&self) -> &Entries {
        &self.entries
    }

    pub fn get(&self, key: &str) -> Option<&SecretString> {
        self.entries.get(key)
    }

    /// Re-read the file (another process may have refreshed a token).
    pub fn reload(&mut self) -> VResult<()> {
        let raw = read_file(&self.path)?;
        if raw.header.id != self.header.id {
            return Err(VaultError::Other("the vault file was replaced; unlock it again".into()));
        }
        self.entries = Self::decrypt(&raw, &self.dek)?;
        self.header = raw.header;
        Ok(())
    }

    /// Read-modify-write under the vault lock: reload, apply `f`, save.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut Entries) -> R) -> VResult<R> {
        let _lock = FileLock::acquire(&self.path)?;
        self.reload()?;
        let r = f(&mut self.entries);
        self.write()?;
        Ok(r)
    }

    /// Set one entry (locked read-modify-write).
    pub fn set(&mut self, key: &str, value: SecretString) -> VResult<()> {
        self.update(|e| e.set(key, value))
    }

    /// Remove one entry; `true` if it existed.
    pub fn remove(&mut self, key: &str) -> VResult<bool> {
        self.update(|e| e.remove(key))
    }

    fn write(&self) -> VResult<()> {
        let header_bytes = serde_json::to_vec(&self.header).expect("header serializes");
        let nonce = random::<NONCE_LEN>();
        let cipher = XChaCha20Poly1305::new(&(*self.dek).into());
        let pt = self.entries.to_plaintext();
        let ct = cipher
            .encrypt(
                &XNonce::from(*nonce),
                Payload {
                    msg: &pt,
                    aad: &payload_aad(&header_bytes),
                },
            )
            .map_err(|_| VaultError::Other("encryption failed".into()))?;
        let mut out = Vec::with_capacity(9 + header_bytes.len() + NONCE_LEN + ct.len());
        out.extend_from_slice(MAGIC);
        out.push(FORMAT_VERSION);
        out.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ct);
        write_private(&self.path, &out).map_err(io_err(&self.path))
    }

    fn put_passphrase_slot(&mut self, passphrase: &SecretString, kdf: KdfParams) -> VResult<()> {
        let salt = random::<SALT_LEN>();
        let kek = kdf.derive(passphrase.expose_secret(), salt.as_slice())?;
        let (nonce, wrapped) = wrap(&kek, &self.dek, &slot_aad(&self.header.id, SlotKind::Passphrase));
        self.header.slots.retain(|s| s.kind() != SlotKind::Passphrase);
        self.header.slots.push(Slot::Passphrase {
            kdf,
            salt: B64.encode(salt.as_slice()),
            nonce,
            wrapped,
        });
        Ok(())
    }

    fn put_keyring_slot(&mut self, store: &dyn KeyStore) -> VResult<()> {
        store.available()?;
        let account = keyring_account(&self.header.id);
        let kek = random::<KEY_LEN>();
        store.set(&account, kek.as_slice())?;
        let (nonce, wrapped) = wrap(&kek, &self.dek, &slot_aad(&self.header.id, SlotKind::Keyring));
        self.header.slots.retain(|s| s.kind() != SlotKind::Keyring);
        self.header.slots.push(Slot::Keyring {
            account,
            nonce,
            wrapped,
        });
        Ok(())
    }

    fn change_slots(&mut self, f: impl FnOnce(&mut Self) -> VResult<()>) -> VResult<()> {
        let _lock = FileLock::acquire(&self.path)?;
        self.reload()?;
        f(self)?;
        self.write()
    }

    /// Add or replace the recovery passphrase.
    pub fn set_passphrase(&mut self, passphrase: &SecretString, kdf: KdfParams) -> VResult<()> {
        check_passphrase(passphrase)?;
        self.change_slots(|v| v.put_passphrase_slot(passphrase, kdf))
    }

    /// Remove the recovery passphrase (only if a keyring slot remains).
    pub fn remove_passphrase(&mut self) -> VResult<()> {
        self.change_slots(|v| {
            if !v.header.has(SlotKind::Passphrase) {
                return Err(VaultError::NoPassphraseSlot);
            }
            if !v.header.has(SlotKind::Keyring) {
                return Err(VaultError::LastSlot);
            }
            v.header.slots.retain(|s| s.kind() != SlotKind::Passphrase);
            Ok(())
        })
    }

    /// Add (or re-create) the keyring slot with a fresh key.
    pub fn add_keyring_slot(&mut self, store: &dyn KeyStore) -> VResult<()> {
        self.change_slots(|v| v.put_keyring_slot(store))
    }

    /// Remove the keyring slot and its key (only if a passphrase slot remains).
    pub fn remove_keyring_slot(&mut self, store: &dyn KeyStore) -> VResult<()> {
        let account = keyring_account(&self.header.id);
        self.change_slots(|v| {
            if !v.header.has(SlotKind::Keyring) {
                return Err(VaultError::NoKeyringSlot);
            }
            if !v.header.has(SlotKind::Passphrase) {
                return Err(VaultError::LastSlot);
            }
            v.header.slots.retain(|s| s.kind() != SlotKind::Keyring);
            Ok(())
        })?;
        // The slot is gone from the file; a leftover key is harmless, but tidy up.
        let _ = store.delete(&account);
        Ok(())
    }

    /// Encrypted backup of every entry under a separate export passphrase
    /// (Argon2id + XChaCha20-Poly1305; plan §7.6). Independent of keyslots,
    /// so it opens on another computer.
    pub fn export(&self, passphrase: &SecretString, kdf: KdfParams) -> VResult<Vec<u8>> {
        check_passphrase(passphrase)?;
        let salt = random::<SALT_LEN>();
        let key = kdf.derive(passphrase.expose_secret(), salt.as_slice())?;
        let header = serde_json::to_vec(&ExportHeader {
            kdf,
            salt: B64.encode(salt.as_slice()),
            vault_id: self.header.id.clone(),
        })
        .expect("header serializes");
        let nonce = random::<NONCE_LEN>();
        let mut aad = EXPORT_MAGIC.to_vec();
        aad.extend_from_slice(&header);
        let ct = XChaCha20Poly1305::new(&(*key).into())
            .encrypt(
                &XNonce::from(*nonce),
                Payload {
                    msg: &self.entries.to_plaintext(),
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::Other("encryption failed".into()))?;
        let mut out = EXPORT_MAGIC.to_vec();
        out.push(FORMAT_VERSION);
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Merge entries from a backup made by [`Self::export`]. Returns the
    /// imported keys. Existing entries with the same key are replaced.
    pub fn import(&mut self, backup: &[u8], passphrase: &SecretString) -> VResult<Vec<String>> {
        let entries = open_export(backup, passphrase)?;
        self.update(|e| {
            let keys: Vec<String> = entries.0.keys().cloned().collect();
            for (k, v) in entries.0 {
                e.0.insert(k, v);
            }
            keys
        })
    }
}

#[derive(Serialize, Deserialize)]
struct ExportHeader {
    kdf: KdfParams,
    salt: String,
    vault_id: String,
}

/// Decrypt a vault backup.
pub fn open_export(backup: &[u8], passphrase: &SecretString) -> VResult<Entries> {
    let bad = || VaultError::Format(PathBuf::from("the backup file"));
    if backup.len() < 9 || &backup[..4] != EXPORT_MAGIC || backup[4] != FORMAT_VERSION {
        return Err(bad());
    }
    let hlen = u32::from_le_bytes(backup[5..9].try_into().map_err(|_| bad())?) as usize;
    let rest = &backup[9..];
    if rest.len() < hlen + NONCE_LEN + 16 {
        return Err(bad());
    }
    let header_bytes = &rest[..hlen];
    let h: ExportHeader = serde_json::from_slice(header_bytes).map_err(|_| VaultError::Tampered)?;
    let salt = B64.decode(&h.salt).map_err(|_| VaultError::Tampered)?;
    let key = h.kdf.derive(passphrase.expose_secret(), &salt)?;
    let nonce: [u8; NONCE_LEN] = rest[hlen..hlen + NONCE_LEN].try_into().map_err(|_| bad())?;
    let mut aad = EXPORT_MAGIC.to_vec();
    aad.extend_from_slice(header_bytes);
    let pt = Zeroizing::new(
        XChaCha20Poly1305::new(&(*key).into())
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &rest[hlen + NONCE_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::WrongPassphrase)?,
    );
    Entries::from_plaintext(&pt).ok_or(VaultError::Tampered)
}

#[cfg(test)]
mod tests;
