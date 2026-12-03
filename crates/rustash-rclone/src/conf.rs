//! Rustash's private rclone files (plan §7.1, §8.1, §9.4 step 4).
//!
//! The sidecar never reads the user's own rclone setup. Everything it needs
//! lives in one private folder below Rustash's data directory:
//!
//! | File | What |
//! |---|---|
//! | `icloud.rclone.conf` | rclone config, **encrypted with rclone's config encryption**. Holds the iCloud remote: Apple ID, obscured password, session cookies, trust token |
//! | `cache/` | rclone `--cache-dir` (iCloud keeps the account's `webservices` map here) |
//! | `rclone.log` | sidecar log (NOTICE level; no cookie values) |
//!
//! The config password is a random 256-bit value kept in Rustash's vault and
//! handed to the sidecar only through `RCLONE_CONFIG_PASS` in the child's
//! environment. Rustash writes the first, empty encrypted config itself
//! (same format as `rclone config encryption set`), so no plaintext config
//! ever exists on disk and no helper `--password-command` is needed.

use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::{Key, Nonce, XSalsa20Poly1305};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// First line rclone looks for in an encrypted config.
pub const ENCRYPT_MARKER: &str = "RCLONE_ENCRYPT_V0:";

/// The private folder holding the sidecar's config, cache and log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateDir {
    pub root: PathBuf,
}

impl PrivateDir {
    /// `<data dir>/rclone`.
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("rclone"),
        }
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn config(&self) -> PathBuf {
        self.root.join("icloud.rclone.conf")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn log_file(&self) -> PathBuf {
        self.root.join("rclone.log")
    }

    /// Create the folder (user-only on Linux).
    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        restrict_dir(&self.root)
    }

    /// Remove rclone's cache. Needed after any Apple account-setting change:
    /// rclone reuses the cached `webservices` map (incl. `pcsRequired`)
    /// without revalidating, which fails with `requestPCS ... 421` (§9.4 step 6).
    pub fn clear_cache(&self) -> std::io::Result<()> {
        match std::fs::remove_dir_all(self.cache_dir()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Remove everything (sign-out / disconnect).
    pub fn remove_all(&self) -> std::io::Result<()> {
        match std::fs::remove_dir_all(&self.root) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Whether an encrypted config exists.
    pub fn has_encrypted_config(&self) -> bool {
        is_encrypted_config(&self.config())
    }

    /// Make sure an encrypted config protected by `password` exists. An
    /// existing **plaintext** config is never accepted (it is replaced by an
    /// empty encrypted one, since it cannot have come from Rustash).
    pub fn ensure_encrypted_config(&self, password: &str) -> std::io::Result<()> {
        self.ensure()?;
        let path = self.config();
        if is_encrypted_config(&path) {
            return Ok(());
        }
        write_private(&path, &encrypt_config(password, b"")?)
    }
}

/// A new random config password: 256 bits, hex.
pub fn new_config_password() -> Zeroizing<String> {
    let mut raw = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *raw).expect("OS random number generator");
    Zeroizing::new(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// rclone's key derivation: SHA-256 of `[<password>][rclone-config]`
/// (fs/config/crypt.go `SetConfigPassword`; the password is NFKC-normalised
/// and trimmed there, which leaves our hex passwords unchanged).
fn config_key(password: &str) -> Zeroizing<[u8; 32]> {
    let mut h = Sha256::new();
    h.update(format!("[{}][rclone-config]", password.trim()).as_bytes());
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(&h.finalize());
    k
}

/// Encrypt `plaintext` into rclone's config format:
/// a header, then base64(nonce ‖ NaCl secretbox(plaintext)).
pub fn encrypt_config(password: &str, plaintext: &[u8]) -> std::io::Result<Vec<u8>> {
    use base64::Engine;
    let key = config_key(password);
    let cipher = XSalsa20Poly1305::new(Key::from_slice(&key[..]));
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|e| std::io::Error::other(e.to_string()))?;
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|_| std::io::Error::other("encryption failed"))?;
    let mut body = nonce.to_vec();
    body.extend_from_slice(&sealed);
    let mut out = format!("# Encrypted rclone configuration File\n\n{ENCRYPT_MARKER}\n").into_bytes();
    out.extend_from_slice(base64::engine::general_purpose::STANDARD.encode(body).as_bytes());
    out.push(b'\n');
    Ok(out)
}

/// Decrypt an rclone-encrypted config (tests and diagnostics; Rustash never
/// needs the plaintext at runtime).
pub fn decrypt_config(password: &str, file: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use base64::Engine;
    let text = std::str::from_utf8(file).ok()?;
    let mut lines = text.lines().map(str::trim);
    lines.by_ref().find(|l| *l == ENCRYPT_MARKER)?;
    let b64: String = lines.collect();
    let body = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if body.len() < 24 + 16 {
        return None;
    }
    let key = config_key(password);
    let cipher = XSalsa20Poly1305::new(Key::from_slice(&key[..]));
    cipher
        .decrypt(Nonce::from_slice(&body[..24]), &body[24..])
        .ok()
        .map(Zeroizing::new)
}

/// `true` if `path` holds an rclone-encrypted config.
pub fn is_encrypted_config(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with(';'))
            == Some(ENCRYPT_MARKER)
    })
}

#[cfg(unix)]
fn restrict_dir(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn restrict_dir(_p: &Path) -> std::io::Result<()> {
    // %LOCALAPPDATA% is per-user on Windows.
    Ok(())
}

/// Write a file readable by the user only (atomic: temp file + rename).
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp-rustash");
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_wrong_password() {
        let pw = new_config_password();
        assert_eq!(pw.len(), 64);
        let enc = encrypt_config(&pw, b"[icloud]\ntype = iclouddrive\n").unwrap();
        let text = String::from_utf8(enc.clone()).unwrap();
        assert!(text.contains(ENCRYPT_MARKER));
        assert!(!text.contains("iclouddrive"));
        let dec = decrypt_config(&pw, &enc).unwrap();
        assert_eq!(&dec[..], b"[icloud]\ntype = iclouddrive\n");
        assert!(decrypt_config("wrong", &enc).is_none());
    }

    #[test]
    fn private_dir_layout_and_config() {
        let d = tempfile::tempdir().unwrap();
        let p = PrivateDir::in_data_dir(d.path());
        assert!(!p.has_encrypted_config());
        // A plaintext config (not ours) is replaced, never used.
        p.ensure().unwrap();
        std::fs::write(p.config(), "[x]\ntype = local\n").unwrap();
        p.ensure_encrypted_config("secret").unwrap();
        assert!(p.has_encrypted_config());
        let before = std::fs::read(p.config()).unwrap();
        p.ensure_encrypted_config("secret").unwrap();
        assert_eq!(before, std::fs::read(p.config()).unwrap(), "kept when present");
        assert_eq!(&decrypt_config("secret", &before).unwrap()[..], b"");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(p.config()).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600);
            let m = std::fs::metadata(&p.root).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o700);
        }
        std::fs::create_dir_all(p.cache_dir().join("icloud")).unwrap();
        p.clear_cache().unwrap();
        assert!(!p.cache_dir().exists());
        p.clear_cache().unwrap();
        p.remove_all().unwrap();
        assert!(!p.root.exists());
    }
}
