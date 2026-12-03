//! `kill_all_sidecars` stops sidecars whose owner never ran its destructor
//! (hard exit). Own test binary: it kills every sidecar of the process.

use rustash_rclone::conf::new_config_password;
use rustash_rclone::{PrivateDir, Rc, RcClient, Sidecar, SidecarOptions, locate};
use serde_json::json;

#[test]
fn kill_all_stops_leaked_sidecars() {
    let bin = match locate::find_sidecar() {
        Ok(p) => p,
        Err(s) if std::env::var_os("RUSTASH_REQUIRE_RCLONE").is_some() => panic!("{}", locate::missing_message(&s)),
        Err(_) => return eprintln!("skipping: slim rclone not built"),
    };
    let d = tempfile::tempdir().unwrap();
    let sc = Sidecar::start(&SidecarOptions {
        binary: bin,
        dir: PrivateDir::in_data_dir(d.path()),
        config_pass: new_config_password(),
        log_level: "NOTICE",
    })
    .unwrap();
    let client = RcClient::new(sc.endpoint());
    client.call("rc/noop", json!({})).unwrap();
    // As if the process exited without destructors.
    std::mem::forget(sc);
    rustash_rclone::kill_all_sidecars();
    assert!(client.call("rc/noop", json!({})).is_err(), "the sidecar is gone");
}
