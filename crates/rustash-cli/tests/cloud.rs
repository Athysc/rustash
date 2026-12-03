//! `rustash account …`, `rustash vault …` and cloud runs, against the local
//! fake cloud (`RUSTASH_TEST_CLOUD`), a plain-file test key store
//! (`RUSTASH_TEST_KEYRING_FILE`) and a scripted browser
//! (`RUSTASH_TEST_BROWSER=fetch`). These overrides exist in debug builds
//! only; no real account or keyring is touched.

use assert_cmd::Command;
use predicates::prelude::*;
use rustash_fakecloud::{FAKE_EMAIL, FakeCloud, GROOT};
use std::fs;
use std::path::PathBuf;

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    fake: FakeCloud,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("Documents/sub")).unwrap();
        fs::write(root.join("Documents/a.txt"), "alpha").unwrap();
        fs::write(root.join("Documents/sub/b.txt"), "beta").unwrap();
        Self {
            _dir: dir,
            root,
            fake: FakeCloud::start(),
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("rustash").unwrap();
        c.env("RUSTASH_CONFIG", self.root.join("config.toml"))
            .env("RUSTASH_DATA_DIR", self.root.join("data"))
            .env("RUSTASH_TEST_CLOUD", self.fake.base())
            .env("RUSTASH_TEST_BROWSER", "fetch")
            .env("RUSTASH_TEST_KEYRING_FILE", self.root.join("keyring.json"))
            .env("NO_COLOR", "1")
            .env_remove("RUSTASH_PASSPHRASE_COMMAND")
            .env_remove("RUSTASH_PASSPHRASE")
            .env_remove("RUSTASH_NO_KEYRING");
        c
    }

    fn setup(&self, kind: &str) {
        self.cmd().args(["config", "init"]).assert().success();
        self.cmd()
            .args(["config", "add-source", "Documents"])
            .arg(self.root.join("Documents"))
            .assert()
            .success();
        self.cmd()
            .args(["config", "add-target", "Documents", "Rustash/Documents", "--kind", kind])
            .assert()
            .success();
    }

    fn json(&self, args: &[&str]) -> (i32, serde_json::Value) {
        let out = self.cmd().args(args).output().unwrap();
        let v = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "{e}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        });
        (out.status.code().unwrap(), v)
    }
}

#[test]
fn login_run_status_logout_onedrive() {
    let e = Env::new();
    e.setup("onedrive");
    // Not signed in: exit 3 with a hint.
    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 3, "{rep}");
    assert_eq!(rep["targets"][0]["status"], "sign_in_needed");

    e.cmd()
        .args(["account", "login", "onedrive"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Signed in to OneDrive as {FAKE_EMAIL}"
        )));
    // The vault holds the tokens, unlocked by the (test) keyring.
    assert!(e.root.join("data/vault.bin").exists());
    let vault = fs::read(e.root.join("data/vault.bin")).unwrap();
    assert!(!String::from_utf8_lossy(&vault).contains("refresh_token"));

    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 0, "{rep}");
    assert_eq!(rep["targets"][0]["copied"], 2);
    assert_eq!(
        e.fake
            .world()
            .files_under(rustash_fakecloud::APPROOT)
            .iter()
            .filter(|(p, _)| p.starts_with("Rustash/Documents/") && !p.contains(".rustash"))
            .count(),
        2
    );

    let (code, st) = e.json(&["account", "status", "--check", "--output", "json"]);
    assert_eq!(code, 0);
    let od = st
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["provider"] == "onedrive")
        .unwrap();
    assert_eq!(od["state"], "signed_in");
    assert_eq!(od["account"]["account"], FAKE_EMAIL);
    assert_eq!(od["checked"], "ok");
    assert!(od["account"]["quotaTotal"].as_u64().unwrap() > 0);

    // Revoked: exit 3 and the account is marked.
    {
        let mut w = e.fake.world();
        w.faults.revoke_refresh = true;
        w.expire_access_tokens();
    }
    fs::write(e.root.join("Documents/c.txt"), "c").unwrap();
    let (code, _) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 3);
    let (_, st) = e.json(&["account", "status", "--output", "json"]);
    let od = st
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["provider"] == "onedrive")
        .unwrap();
    assert_eq!(od["state"], "needs_reauth");

    e.cmd()
        .args(["account", "logout", "onedrive"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Signed out"));
    let (_, st) = e.json(&["account", "status", "--output", "json"]);
    let od = st
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["provider"] == "onedrive")
        .unwrap();
    assert_eq!(od["state"], "signed_out");
}

#[test]
fn device_code_login_google_and_run() {
    let e = Env::new();
    e.setup("gdrive");
    e.fake.world().faults.device_pending_polls = 1;
    e.cmd()
        .args(["auth", "login", "gdrive", "--device-code"])
        .assert()
        .success()
        .stderr(predicate::str::contains("enter the code"));
    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 0, "{rep}");
    let w = e.fake.world();
    assert_eq!(w.find(GROOT, "Rustash/Documents/sub/b.txt").unwrap().data, b"beta");
}

#[test]
fn disabled_provider_is_skipped_and_login_refused() {
    let e = Env::new();
    e.setup("onedrive");
    e.cmd()
        .args(["config", "set", "providers.onedrive.enabled", "false"])
        .assert()
        .success();
    e.cmd()
        .args(["account", "login", "onedrive"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("disabled"));
    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(rep["targets"][0]["status"], "skipped_disabled", "{rep}");
    // Its only target skipped: nothing ran (as in Phase 1).
    assert_eq!(code, 6);
    assert!(e.fake.world().stats.requests.is_empty());
}

#[test]
fn vault_passphrase_lifecycle_and_headless_unlock() {
    let e = Env::new();
    e.setup("onedrive");
    let (_, st) = e.json(&["vault", "status", "--output", "json"]);
    assert_eq!(st["exists"], false);
    e.cmd().args(["account", "login", "onedrive"]).assert().success();

    // Add a recovery passphrase (non-interactive: a command prints it).
    e.cmd()
        .args([
            "vault",
            "set-passphrase",
            "--new-passphrase-command",
            "echo correct-horse-1",
        ])
        .assert()
        .success();
    let (_, st) = e.json(&["vault", "status", "--output", "json"]);
    assert_eq!(
        (st["keyring_slot"].clone(), st["passphrase_slot"].clone()),
        (true.into(), true.into())
    );

    // Too short: refused, nothing changes.
    e.cmd()
        .args(["vault", "change-passphrase", "--new-passphrase-command", "echo short"])
        .assert()
        .code(2);

    // Backup, then drop the keyring slot: the passphrase is now required.
    let backup = e.root.join("vault-backup.rstx");
    e.cmd()
        .args(["vault", "export"])
        .arg(&backup)
        .args(["--new-passphrase-command", "echo backup-pass-1"])
        .assert()
        .success();
    e.cmd().args(["vault", "remove-keyring-slot"]).assert().success();

    // Headless run without the passphrase: exit 3 (vault locked).
    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 3, "{rep}");
    // With --passphrase-command / env: unlocks and runs.
    let (code, rep) = e.json(&[
        "--passphrase-command",
        "echo correct-horse-1",
        "run",
        "--output",
        "json",
    ]);
    assert_eq!(code, 0, "{rep}");
    // Wrong passphrase: exit 3.
    fs::write(e.root.join("Documents/new.txt"), "n").unwrap();
    let out = e
        .cmd()
        .env("RUSTASH_PASSPHRASE_COMMAND", "echo wrong-passphrase")
        .args(["run", "--output", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));

    // Lose the vault entirely; restore from the backup into a new vault.
    fs::remove_file(e.root.join("data/vault.bin")).unwrap();
    e.cmd()
        .args(["vault", "import"])
        .arg(&backup)
        .args(["--backup-passphrase-command", "echo backup-pass-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("oauth.onedrive"));
    let (code, rep) = e.json(&["run", "--output", "json"]);
    assert_eq!(code, 0, "{rep}");
    assert_eq!(rep["targets"][0]["copied"], 1);

    // The keyring file (test stand-in) and the vault never hold tokens in clear.
    for f in ["keyring.json", "data/vault.bin", "data/state.db"] {
        let b = fs::read(e.root.join(f)).unwrap();
        assert!(!String::from_utf8_lossy(&b).contains("rt-"), "{f}");
    }
}

#[test]
fn doctor_reports_vault_and_accounts() {
    let e = Env::new();
    e.setup("onedrive");
    e.cmd().args(["account", "login", "onedrive"]).assert().success();
    let (_, checks) = e.json(&["doctor", "--output", "json"]);
    let v: Vec<_> = checks.as_array().unwrap().iter().collect();
    assert!(
        v.iter().any(|c| c["what"] == "vault" && c["level"] == "warn"),
        "{checks}"
    );
    assert!(v.iter().any(|c| c["what"] == "account onedrive" && c["level"] == "ok"));
    e.cmd()
        .args(["config", "export", "--with-secrets"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("vault export"));
}
