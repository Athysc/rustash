//! Open the system browser for sign-in.
//!
//! Debug builds honour `RUSTASH_TEST_BROWSER=fetch`: instead of a browser,
//! a background thread requests the URL and follows its redirects, which
//! completes the loopback flow against the fake cloud server (end-to-end
//! tests and the screenshot harness). Release builds always open the real
//! browser.

use std::process::{Command, Stdio};

/// Debug builds only: `fetch` = follow the sign-in URL without a browser.
pub const TEST_BROWSER_ENV: &str = "RUSTASH_TEST_BROWSER";

fn test_fetch() -> bool {
    cfg!(debug_assertions) && std::env::var(TEST_BROWSER_ENV).is_ok_and(|v| v == "fetch")
}

/// Open `url` in the user's browser. Returns an error message if no
/// browser could be started (the caller then shows the link to copy).
pub fn open_url(url: &str) -> Result<(), String> {
    if test_fetch() {
        let url = url.to_owned();
        std::thread::spawn(move || {
            let agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(5)
                .build()
                .new_agent();
            if let Err(e) = agent.get(&url).call() {
                tracing::warn!("test browser: {e}");
            }
        });
        return Ok(());
    }
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open a browser: {e}"))
}
