//! `rustash run --notify`: a desktop notification when the run ends
//! (plan §10.3). Linux: the freedesktop notification service (D-Bus);
//! Windows: a toast. Failure to notify never changes the exit code.

use rustash_core::report::Notice;

/// Debug builds only: append notifications as JSON lines to this file
/// instead of showing them (integration tests).
#[cfg(debug_assertions)]
const TEST_ENV: &str = "RUSTASH_TEST_NOTIFY";

pub fn send(n: &Notice) {
    tracing::info!(title = %n.title, ok = n.ok, "notification");
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os(TEST_ENV) {
        use std::io::Write;
        let line = serde_json::to_string(n).unwrap_or_default();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(f, "{line}");
        }
        return;
    }
    let mut x = notify_rust::Notification::new();
    x.summary(&n.title).body(&n.body).appname("Rustash");
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        x.icon("rustash");
        if !n.ok {
            x.urgency(notify_rust::Urgency::Normal);
        } else {
            x.urgency(notify_rust::Urgency::Low);
        }
    }
    if let Err(e) = x.show() {
        tracing::warn!("desktop notification failed: {e}");
        eprintln!("rustash: could not show a desktop notification ({e})");
    }
}

/// A notification without a run report (the run could not start, reminders).
pub fn plain(title: &str, body: &str, ok: bool) {
    send(&Notice {
        title: title.into(),
        body: body.into(),
        ok,
    });
}
