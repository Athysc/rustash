//! `rustash account … icloud` and iCloud runs against the fake iCloud rc
//! server (`RUSTASH_TEST_ICLOUD_RC`, debug builds only). File operations go
//! through the real slim sidecar when it is built; no Apple account is used.

use assert_cmd::Command;
use predicates::prelude::*;
use rustash_fakecloud::icloud::{FAKE_APPLE_ID, FakeICloud};
use std::fs;
use std::path::PathBuf;

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    fake: FakeICloud,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("Documents/sub")).unwrap();
        fs::write(root.join("Documents/a.txt"), "alpha").unwrap();
        fs::write(root.join("Documents/sub/b.txt"), "beta").unwrap();
        let fake = FakeICloud::start(&root.join("drive"), rustash_rclone::locate::find_sidecar().ok());
        Self { _dir: dir, root, fake }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("rustash").unwrap();
        c.env("RUSTASH_CONFIG", self.root.join("config.toml"))
            .env("RUSTASH_DATA_DIR", self.root.join("data"))
            .env("RUSTASH_TEST_ICLOUD_RC", self.fake.endpoint().to_url())
            .env("RUSTASH_TEST_KEYRING_FILE", self.root.join("keyring.json"))
            .env("NO_COLOR", "1")
            .env_remove("RUSTASH_PASSPHRASE_COMMAND")
            .env_remove("RUSTASH_PASSPHRASE")
            .env_remove("RUSTASH_NO_KEYRING");
        c
    }

    fn login(&self, codes: &str) -> assert_cmd::assert::Assert {
        self.cmd()
            .args([
                "account",
                "login",
                "icloud",
                "--password-command",
                "echo correct horse battery",
            ])
            .write_stdin(codes)
            .assert()
    }

    fn status(&self) -> (i32, serde_json::Value) {
        let out = self
            .cmd()
            .args(["account", "status", "--output", "json"])
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let ic = v
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["provider"] == "icloud")
            .unwrap()
            .clone();
        (out.status.code().unwrap(), ic)
    }
}

#[test]
fn icloud_sign_in_run_expiry_reverify_sign_out() {
    let e = Env::new();
    e.cmd().args(["config", "init"]).assert().success();
    e.cmd()
        .args(["config", "add-source", "Documents"])
        .arg(e.root.join("Documents"))
        .assert()
        .success();
    e.cmd()
        .args([
            "config",
            "add-target",
            "Documents",
            "Rustash/Documents",
            "--kind",
            "icloud",
        ])
        .assert()
        .success();
    assert_eq!(e.status().1["state"], "signed_out");
    // Not signed in ⇒ exit 3.
    e.cmd().args(["run", "--yes", "--no-progress"]).assert().code(3);

    // Apple ID + password + a wrong code, then the right one.
    e.cmd()
        .args([
            "account",
            "login",
            "icloud",
            "--apple-id",
            FAKE_APPLE_ID,
            "--password-command",
            "echo wrong",
        ])
        .write_stdin("")
        .assert()
        .code(3)
        .stderr(predicate::str::contains("Apple ID or password"));
    e.cmd()
        .args([
            "account",
            "login",
            "icloud",
            "--apple-id",
            FAKE_APPLE_ID,
            "--password-command",
            "echo correct horse battery",
        ])
        .write_stdin("000000\n123456\n")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Signed in to iCloud Drive as tester@icloud.example",
        ))
        .stderr(predicate::str::contains("did not accept the code"));
    let (code, st) = e.status();
    assert_eq!((code, st["state"].as_str()), (0, Some("signed_in")));
    assert_eq!(st["trust"]["daysLeft"], 29);
    let human = e.cmd().args(["account", "status"]).output().unwrap();
    assert!(String::from_utf8_lossy(&human.stdout).contains("re-verify in 29 days"));

    if e.fake.has_upstream() {
        e.cmd().args(["run", "--yes", "--no-progress"]).assert().success();
        let jr = e.fake.root().join("Rustash/Documents");
        assert_eq!(fs::read_to_string(jr.join("sub/b.txt")).unwrap(), "beta");
    }

    // Apple expires the trust token ⇒ run exit 3, status exit 3 + reminder.
    e.fake.set(|f| f.trust_expired = true);
    e.cmd()
        .args(["run", "--yes", "--no-progress"])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("re-verify").or(predicate::str::contains("verification")));
    let (code, st) = e.status();
    assert_eq!((code, st["state"].as_str()), (3, Some("needs_reauth")));
    e.cmd()
        .args(["run", "--dry-run", "--no-progress"])
        .assert()
        .stderr(predicate::str::contains("needs re-verification"));

    // Re-verify reuses the saved session: only a new code.
    e.login("123456\n")
        .success()
        .stderr(predicate::str::contains("Re-verifying"));
    assert_eq!(e.status().1["state"], "signed_in");

    e.cmd()
        .args(["account", "logout", "icloud"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Signed out of iCloud Drive"));
    assert_eq!(e.status().1["state"], "signed_out");
    assert!(!e.root.join("data/rclone").exists());
}

#[test]
fn icloud_web_access_off_is_explained() {
    let e = Env::new();
    e.cmd().args(["config", "init"]).assert().success();
    e.fake.set(|f| f.web_access_off = true);
    e.cmd()
        .args([
            "account",
            "login",
            "icloud",
            "--apple-id",
            FAKE_APPLE_ID,
            "--password-command",
            "echo correct horse battery",
        ])
        .write_stdin("123456\n")
        .assert()
        .code(3)
        .stderr(predicate::str::contains("Access iCloud Data on the Web"));
    assert_eq!(e.status().1["state"], "signed_out");
}
