use super::keystore::MemoryKeyStore;
use super::unlock::Unlocker;
#[cfg(unix)]
use super::unlock::run_passphrase_command;
use super::*;
use proptest::prelude::*;

fn kdf() -> KdfParams {
    KdfParams::insecure_for_tests()
}

fn pass(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

fn new_vault(dir: &Path, store: &MemoryKeyStore, p: Option<&str>) -> Vault {
    let pp = p.map(pass);
    Vault::create(
        &dir.join("vault.bin"),
        CreateOptions {
            keyring: Some(store),
            passphrase: pp.as_ref(),
            kdf: kdf(),
        },
    )
    .unwrap()
}

#[test]
fn roundtrip_with_keyring_and_passphrase() {
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, Some("correct horse"));
    v.set("oauth.onedrive", pass("refresh-token-1")).unwrap();
    v.set("oauth.gdrive", pass("refresh-token-2")).unwrap();
    let path = d.path().join("vault.bin");

    let a = Vault::unlock_with_keyring(&path, &store).unwrap();
    assert_eq!(a.get("oauth.onedrive").unwrap().expose_secret(), "refresh-token-1");
    let b = Vault::unlock_with_passphrase(&path, &pass("correct horse")).unwrap();
    assert_eq!(b.get("oauth.gdrive").unwrap().expose_secret(), "refresh-token-2");
    assert_eq!(b.entries().len(), 2);
}

#[test]
fn file_never_contains_plaintext_and_is_private() {
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, None);
    v.set("k", pass("SUPER-SECRET-VALUE-123")).unwrap();
    let bytes = std::fs::read(d.path().join("vault.bin")).unwrap();
    assert!(!bytes.windows(22).any(|w| w == b"SUPER-SECRET-VALUE-123"));
    assert!(!format!("{v:?}").contains("SUPER-SECRET"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.path().join("vault.bin"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn wrong_passphrase_is_a_clean_error() {
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    new_vault(d.path(), &store, Some("correct horse"));
    let e = Vault::unlock_with_passphrase(&d.path().join("vault.bin"), &pass("wrong horse")).unwrap_err();
    assert!(matches!(e, VaultError::WrongPassphrase), "{e}");
}

#[test]
fn every_tampered_byte_is_detected() {
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, Some("correct horse"));
    v.set("k", pass("v")).unwrap();
    let path = d.path().join("vault.bin");
    let orig = std::fs::read(&path).unwrap();
    // Flip one byte at a time, after the magic/version/length prefix.
    let step = (orig.len() / 60).max(1);
    for i in (9..orig.len()).step_by(step) {
        let mut b = orig.clone();
        b[i] ^= 0x01;
        std::fs::write(&path, &b).unwrap();
        let k = Vault::unlock_with_keyring(&path, &store);
        let p = Vault::unlock_with_passphrase(&path, &pass("correct horse"));
        assert!(k.is_err() && p.is_err(), "flip at byte {i} was not detected");
    }
    std::fs::write(&path, &orig).unwrap();
    assert!(Vault::unlock_with_keyring(&path, &store).is_ok());
}

#[test]
fn header_tamper_fails_payload_even_with_correct_key() {
    // Rewrite the header (valid JSON, same slots) with a different created time:
    // the payload's associated data no longer matches.
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    new_vault(d.path(), &store, None);
    let path = d.path().join("vault.bin");
    let raw = std::fs::read(&path).unwrap();
    let hlen = u32::from_le_bytes(raw[5..9].try_into().unwrap()) as usize;
    let mut h: Header = serde_json::from_slice(&raw[9..9 + hlen]).unwrap();
    h.created += 1;
    let hb = serde_json::to_vec(&h).unwrap();
    let mut out = raw[..5].to_vec();
    out.extend_from_slice(&(hb.len() as u32).to_le_bytes());
    out.extend_from_slice(&hb);
    out.extend_from_slice(&raw[9 + hlen..]);
    std::fs::write(&path, out).unwrap();
    assert!(matches!(
        Vault::unlock_with_keyring(&path, &store),
        Err(VaultError::Tampered)
    ));
}

#[test]
fn keyslot_rotation() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, None);
    v.set("a", pass("1")).unwrap();
    assert!(matches!(v.remove_keyring_slot(&store), Err(VaultError::LastSlot)));
    assert!(matches!(v.remove_passphrase(), Err(VaultError::NoPassphraseSlot)));

    // Add a passphrase, then change it.
    v.set_passphrase(&pass("first passphrase"), kdf()).unwrap();
    v.set_passphrase(&pass("second passphrase"), kdf()).unwrap();
    assert!(matches!(
        Vault::unlock_with_passphrase(&path, &pass("first passphrase")),
        Err(VaultError::WrongPassphrase)
    ));
    let mut w = Vault::unlock_with_passphrase(&path, &pass("second passphrase")).unwrap();
    assert_eq!(w.get("a").unwrap().expose_secret(), "1");

    // Drop the keyring slot: the keyring key is removed, passphrase still works.
    w.remove_keyring_slot(&store).unwrap();
    assert!(store.is_empty());
    assert!(matches!(
        Vault::unlock_with_keyring(&path, &store),
        Err(VaultError::NoKeyringSlot)
    ));
    assert!(matches!(w.remove_passphrase(), Err(VaultError::LastSlot)));

    // Re-add a keyring slot with a fresh key; old payload still readable.
    w.add_keyring_slot(&store).unwrap();
    let x = Vault::unlock_with_keyring(&path, &store).unwrap();
    assert_eq!(x.get("a").unwrap().expose_secret(), "1");
    w.remove_passphrase().unwrap();
    assert!(!Vault::read_header(&path).unwrap().has(SlotKind::Passphrase));
}

#[test]
fn keyring_reset_falls_back_to_passphrase() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, Some("recovery words"));
    v.set("t", pass("x")).unwrap();
    store.clear();
    assert!(matches!(
        Vault::unlock_with_keyring(&path, &store),
        Err(VaultError::KeyringKeyMissing(_))
    ));
    let u = Unlocker {
        given: Some(pass("recovery words")),
        ..Unlocker::keyring_only(&store)
    };
    assert_eq!(u.open(&path).unwrap().get("t").unwrap().expose_secret(), "x");
    let locked = Unlocker::keyring_only(&store).open(&path).unwrap_err();
    assert!(matches!(locked, VaultError::Locked(_)), "{locked}");
}

#[test]
fn concurrent_handles_do_not_lose_updates() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    new_vault(d.path(), &store, None);
    let mut a = Vault::unlock_with_keyring(&path, &store).unwrap();
    let mut b = Vault::unlock_with_keyring(&path, &store).unwrap();
    a.set("from-a", pass("1")).unwrap();
    b.set("from-b", pass("2")).unwrap();
    let c = Vault::unlock_with_keyring(&path, &store).unwrap();
    assert!(c.get("from-a").is_some() && c.get("from-b").is_some());
}

#[test]
fn export_import_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let store = MemoryKeyStore::new();
    let mut v = new_vault(d.path(), &store, None);
    v.set("oauth.gdrive", pass("tok")).unwrap();
    let blob = v.export(&pass("export passphrase"), kdf()).unwrap();
    assert!(!blob.windows(3).any(|w| w == b"tok"));
    assert!(matches!(
        open_export(&blob, &pass("not the passphrase")),
        Err(VaultError::WrongPassphrase)
    ));
    // Into a different vault on "another computer".
    let d2 = tempfile::tempdir().unwrap();
    let store2 = MemoryKeyStore::new();
    let mut w = new_vault(d2.path(), &store2, None);
    let keys = w.import(&blob, &pass("export passphrase")).unwrap();
    assert_eq!(keys, ["oauth.gdrive"]);
    assert_eq!(w.get("oauth.gdrive").unwrap().expose_secret(), "tok");
    assert!(matches!(
        v.export(&pass("short"), kdf()),
        Err(VaultError::WeakPassphrase)
    ));
}

#[test]
fn unlocker_creates_with_keyring_or_requires_passphrase() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    let u = Unlocker {
        kdf: kdf(),
        ..Unlocker::keyring_only(&store)
    };
    let v = u.open_or_create(&path).unwrap();
    assert!(v.header().has(SlotKind::Keyring) && !v.header().has(SlotKind::Passphrase));

    let d2 = tempfile::tempdir().unwrap();
    let path2 = d2.path().join("vault.bin");
    let none = MemoryKeyStore::unavailable();
    let u2 = Unlocker {
        kdf: kdf(),
        ..Unlocker::keyring_only(&none)
    };
    assert!(matches!(u2.open_or_create(&path2), Err(VaultError::Locked(_))));
    let u3 = Unlocker {
        given: Some(pass("headless passphrase")),
        kdf: kdf(),
        ..Unlocker::keyring_only(&none)
    };
    let v3 = u3.open_or_create(&path2).unwrap();
    assert!(v3.header().has(SlotKind::Passphrase) && !v3.header().has(SlotKind::Keyring));
    assert!(u3.open(&path2).is_ok());
    let st = status(&path2, &none);
    assert!(st.exists && st.passphrase_slot && !st.keyring_slot && !st.keyring_available);
}

#[cfg(unix)]
#[test]
fn passphrase_command_and_prompt() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    new_vault(d.path(), &store, Some("from the command"));
    store.clear();
    let u = Unlocker {
        command: Some("printf 'from the command\\nignored'".into()),
        ..Unlocker::keyring_only(&store)
    };
    assert!(u.open(&path).is_ok());
    assert!(run_passphrase_command("exit 3").is_err());
    assert!(run_passphrase_command("true").is_err());

    let tries = std::cell::Cell::new(0);
    let prompt = |_: &str| {
        tries.set(tries.get() + 1);
        Some(pass(if tries.get() < 2 {
            "nope nope"
        } else {
            "from the command"
        }))
    };
    let u = Unlocker {
        prompt: Some(&prompt),
        ..Unlocker::keyring_only(&store)
    };
    assert!(u.open(&path).is_ok());
    assert_eq!(tries.get(), 2);
}

#[test]
fn garbage_and_missing_files() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("vault.bin");
    let store = MemoryKeyStore::new();
    assert!(matches!(
        Vault::unlock_with_keyring(&path, &store),
        Err(VaultError::NotFound(_))
    ));
    std::fs::write(&path, b"hello world, not a vault").unwrap();
    assert!(matches!(
        Vault::unlock_with_keyring(&path, &store),
        Err(VaultError::Format(_))
    ));
    let st = status(&path, &store);
    assert!(st.exists && st.error.is_some());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn prop_roundtrip(entries in proptest::collection::btree_map("[a-z.]{1,12}", ".{0,64}", 0..6)) {
        let d = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::new();
        let mut v = new_vault(d.path(), &store, None);
        v.update(|e| for (k, val) in &entries { e.set(k, pass(val)); }).unwrap();
        let w = Vault::unlock_with_keyring(&d.path().join("vault.bin"), &store).unwrap();
        prop_assert_eq!(w.entries().len(), entries.len());
        for (k, val) in &entries {
            prop_assert_eq!(w.get(k).unwrap().expose_secret(), val.as_str());
        }
    }
}
