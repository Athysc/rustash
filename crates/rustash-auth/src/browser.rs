//! Open the system browser for sign-in.
//!
//! Debug builds honour `RUSTASH_TEST_BROWSER=fetch`: instead of a browser,
//! a background thread requests the URL and follows its redirects, which
//! completes the loopback flow against the fake cloud server (end-to-end
//! tests and the screenshot harness).
//!
//! Guard: a sign-in URL on a loopback host (`127.0.0.1`, `localhost`,
//! `[::1]`) can only be the fake cloud server (real providers never
//! authorize on loopback), so it is **never** handed to the system browser:
//! debug builds follow it without a browser, release builds refuse it (the
//! caller then shows the link). Test binaries never start a browser at all.

use std::process::{Command, Stdio};

/// Debug builds only: `fetch` = follow the sign-in URL without a browser.
pub const TEST_BROWSER_ENV: &str = "RUSTASH_TEST_BROWSER";

fn test_fetch() -> bool {
    cfg!(debug_assertions) && std::env::var(TEST_BROWSER_ENV).is_ok_and(|v| v == "fetch")
}

/// The URL's host is a loopback address (the fake cloud server).
pub fn is_loopback_url(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Open `url` in the user's browser. Returns an error message if no
/// browser could be started (the caller then shows the link to copy).
pub fn open_url(url: &str) -> Result<(), String> {
    let loopback = is_loopback_url(url);
    if loopback && !cfg!(debug_assertions) {
        return Err("refusing to open a loopback sign-in URL in the system browser".into());
    }
    if test_fetch() || loopback {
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
    if cfg!(test) {
        return Err("tests never open the system browser".into());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_detection() {
        for u in [
            "http://127.0.0.1:44025/authorize?x=1",
            "http://localhost:8080/o",
            "http://LOCALHOST/o",
            "http://[::1]:9/o",
            "http://user@127.0.0.2/o",
            "http://fake.localhost:1/",
        ] {
            assert!(is_loopback_url(u), "{u}");
        }
        for u in [
            "https://accounts.google.com/o/oauth2/v2/auth?redirect_uri=http://127.0.0.1:5/",
            "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize",
            "https://www.google.com/device",
            "https://127.example.com/",
        ] {
            assert!(!is_loopback_url(u), "{u}");
        }
    }

    #[test]
    fn fake_cloud_urls_never_reach_the_system_browser() {
        // Nothing listens there; the fetch thread just fails quietly.
        assert!(open_url("http://127.0.0.1:9/authorize?state=x").is_ok());
        assert!(open_url("https://accounts.google.com/o/oauth2/v2/auth").is_err());
    }
}
