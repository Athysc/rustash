//! The latest "why is nothing moving" note from deep inside a backend:
//! throttling waits, network retries. Backends retry silently (only a debug
//! log line), so a front-end that sees no progress for a while can show this
//! note instead of guessing. Process-wide: one run at a time per process.

use std::sync::Mutex;
use std::time::Instant;

static NOTE: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// Record what a backend is waiting for right now.
pub fn note(msg: impl Into<String>) {
    *NOTE.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), msg.into()));
}

/// The latest note recorded at or after `since`.
pub fn latest_since(since: Instant) -> Option<String> {
    match &*NOTE.lock().unwrap_or_else(|p| p.into_inner()) {
        Some((t, m)) if *t >= since => Some(m.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_notes_after_the_mark_are_returned() {
        let before = Instant::now();
        note("Google Drive is busy (HTTP 429); retrying in 4 s");
        assert_eq!(
            latest_since(before).as_deref(),
            Some("Google Drive is busy (HTTP 429); retrying in 4 s")
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(latest_since(Instant::now()), None);
    }
}
