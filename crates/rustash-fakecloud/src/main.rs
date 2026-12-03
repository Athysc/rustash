//! `rustash-fakecloud [ADDR]`: run the fake Microsoft/Google services until
//! killed (used by `tools/gui-shots/run.sh`). Prints `FAKECLOUD <base url>`.
//!
//! `rustash-fakecloud icloud <ROOT> [ADDR]`: run the fake iCloud rc server
//! with `<ROOT>` standing in for iCloud Drive, forwarding file operations to
//! the slim rclone sidecar (found like Rustash finds it, e.g. via
//! `RUSTASH_RCLONE`). Prints `FAKEICLOUD http://user:pass@host:port` for
//! `RUSTASH_TEST_ICLOUD_RC`.

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("icloud") {
        let root = std::path::PathBuf::from(args.get(1).expect("usage: rustash-fakecloud icloud <ROOT> [ADDR]"));
        let addr = args.get(2).cloned().unwrap_or_else(|| "127.0.0.1:0".into());
        let rclone = rustash_rclone::locate::find_sidecar().ok();
        if rclone.is_none() {
            eprintln!("note: slim rclone not found; only sign-in works (set RUSTASH_RCLONE)");
        }
        let fake = rustash_fakecloud::icloud::FakeICloud::start_on(&addr, &root, rclone);
        println!("FAKEICLOUD {}", fake.endpoint().to_url());
        let _ = std::io::stdout().flush();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
    let addr = args.first().cloned().unwrap_or_else(|| "127.0.0.1:0".into());
    let cloud = rustash_fakecloud::FakeCloud::start_on(&addr);
    println!("FAKECLOUD {}", cloud.base());
    let _ = std::io::stdout().flush();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
