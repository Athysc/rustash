//! Integration tests against the real slim sidecar
//! (`tools/rclone-build/build-slim-rclone.sh`), using rclone's `local`
//! backend. Skipped with a note when the binary is not built, unless
//! `RUSTASH_REQUIRE_RCLONE=1` (CI jobs that build the sidecar set it).

use rustash_rclone::conf::{decrypt_config, new_config_password};
use rustash_rclone::rc::run_job;
use rustash_rclone::{PrivateDir, Rc, Rcd, RcdSource, Sidecar, SidecarOptions, locate};
use serde_json::{Value, json};
use std::path::PathBuf;

fn binary() -> Option<PathBuf> {
    match locate::find_sidecar() {
        Ok(p) => Some(p),
        Err(searched) => {
            if std::env::var_os("RUSTASH_REQUIRE_RCLONE").is_some() {
                panic!("{}", locate::missing_message(&searched));
            }
            eprintln!(
                "skipping: slim rclone not built ({})",
                locate::missing_message(&searched)
            );
            None
        }
    }
}

fn opts(dir: &std::path::Path, bin: PathBuf, pass: &str) -> SidecarOptions {
    SidecarOptions {
        binary: bin,
        dir: PrivateDir::in_data_dir(dir),
        config_pass: zeroize::Zeroizing::new(pass.to_owned()),
        log_level: "NOTICE",
    }
}

#[test]
fn encrypted_config_is_shared_with_rclone() {
    let Some(bin) = binary() else { return };
    let d = tempfile::tempdir().unwrap();
    let pass = new_config_password();
    let o = opts(d.path(), bin.clone(), &pass);
    let sc = Sidecar::start(&o).unwrap();
    assert!(sc.version.contains("rustash-slim"), "{}", sc.version);
    // rclone writes through our encryption: the remote shows up only after decrypting.
    sc.call(
        "config/create",
        json!({ "name": "standin", "type": "local", "parameters": {}, "opt": { "nonInteractive": true } }),
    )
    .unwrap();
    let file = std::fs::read(o.dir.config()).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("standin"));
    let plain = decrypt_config(&pass, &file).expect("rclone re-encrypted with our key");
    assert!(String::from_utf8_lossy(&plain).contains("[standin]"));
    sc.stop();

    // Wrong key: rclone refuses to start (never asks, never reads plaintext).
    let bad = opts(d.path(), bin, "not-the-key");
    let e = Sidecar::start(&bad).unwrap_err();
    assert!(e.to_string().contains("cannot be opened"), "{e}");
}

#[test]
fn jobs_progress_moves_and_crash_restart() {
    let Some(bin) = binary() else { return };
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    let dst = d.path().join("dst");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    std::fs::write(src.join("big.bin"), vec![7u8; 6 * 1024 * 1024]).unwrap();
    let pass = new_config_password();
    let rcd = Rcd::new(RcdSource::Spawn(Box::new(opts(&d.path().join("state"), bin, &pass))));
    assert!(!rcd.is_started());

    let mut seen = Vec::new();
    run_job(
        &rcd,
        "operations/copyfile",
        json!({ "srcFs": src.to_string_lossy(), "srcRemote": "big.bin",
                "dstFs": dst.to_string_lossy(), "dstRemote": "a/big.bin" }),
        &mut |b| seen.push(b),
        &|| false,
    )
    .unwrap();
    assert_eq!(std::fs::metadata(dst.join("a/big.bin")).unwrap().len(), 6 * 1024 * 1024);
    assert_eq!(seen.last().copied(), Some(6 * 1024 * 1024), "{seen:?}");

    rcd.call(
        "operations/movefile",
        json!({ "srcFs": dst.to_string_lossy(), "srcRemote": "a/big.bin",
                "dstFs": dst.to_string_lossy(), "dstRemote": ".rustash/trash/t1/a/big.bin" }),
    )
    .unwrap();
    assert!(dst.join(".rustash/trash/t1/a/big.bin").exists());
    let st = rcd
        .call(
            "operations/stat",
            json!({ "fs": dst.to_string_lossy(), "remote": "a/big.bin" }),
        )
        .unwrap();
    assert_eq!(st["item"], Value::Null);

    // Crash: the next call starts a new sidecar and succeeds.
    let pid = rcd.pid().unwrap();
    rcd.kill_for_test();
    rcd.call("rc/noop", json!({})).unwrap();
    assert_ne!(rcd.pid().unwrap(), pid);

    // Cancel stops the job.
    let e = run_job(
        &rcd,
        "operations/copyfile",
        json!({ "srcFs": src.to_string_lossy(), "srcRemote": "big.bin",
                "dstFs": dst.to_string_lossy(), "dstRemote": "b.bin" }),
        &mut |_| {},
        &|| true,
    )
    .unwrap_err();
    assert_eq!(e, rustash_rclone::RcError::Cancelled);
    rcd.stop();
    assert!(!rcd.is_started());
}
