//! Trust-token age tracking (plan §9.4 step 5).
//!
//! Apple trusts a web sign-in for **about 30 days** (rclone documents it as
//! roughly a month; Apple publishes no guarantee). Rustash records when the
//! last two-factor verification happened and counts down from there. The
//! estimate drives reminders only: whether the session still works is
//! decided by Apple's answer (`trust token expired` ⇒ *Re-verify needed*).

use serde::Serialize;
use std::time::{Duration, SystemTime};

/// Expected lifetime of Apple's trust token.
pub const TRUST_DAYS: u64 = 30;
/// Remind this many days before the estimated expiry.
pub const REMIND_DAYS: u64 = 5;

const DAY: u64 = 24 * 3600;

/// Where the countdown stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustState {
    /// More than [`REMIND_DAYS`] left.
    Ok,
    /// Within the reminder window: re-verify soon.
    ExpiresSoon,
    /// Past the estimate: Apple may ask for a new code at any time.
    Due,
}

/// Countdown for display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustStatus {
    pub state: TrustState,
    /// Whole days left until the estimated expiry (negative when past).
    pub days_left: i64,
    /// RFC 3339 time of the last verification.
    pub verified_at: String,
    /// RFC 3339 estimated expiry.
    pub expires_at: String,
}

impl TrustStatus {
    /// From the last verification time (RFC 3339) and now. `None` if the
    /// time cannot be read.
    pub fn compute(verified_at: &str, now: SystemTime) -> Option<Self> {
        let at = humantime::parse_rfc3339_weak(verified_at)
            .or_else(|_| humantime::parse_rfc3339(verified_at))
            .ok()?;
        let expires = at + Duration::from_secs(TRUST_DAYS * DAY);
        let secs_left: i64 = match expires.duration_since(now) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        // Round towards "fewer days left" so reminders are never late.
        let days_left = secs_left.div_euclid(DAY as i64);
        let state = if secs_left <= 0 {
            TrustState::Due
        } else if secs_left <= (REMIND_DAYS * DAY) as i64 {
            TrustState::ExpiresSoon
        } else {
            TrustState::Ok
        };
        Some(Self {
            state,
            days_left,
            verified_at: humantime::format_rfc3339_seconds(at).to_string(),
            expires_at: humantime::format_rfc3339_seconds(expires).to_string(),
        })
    }

    /// "expires in 5 days", "expires today", "re-verify due (2 days over)".
    pub fn describe(&self) -> String {
        match self.state {
            TrustState::Due if self.days_left >= -1 => "re-verification due".into(),
            TrustState::Due => format!("re-verification due ({} days over)", -self.days_left - 1),
            _ if self.days_left == 0 => "re-verify today".into(),
            _ if self.days_left == 1 => "re-verify within 1 day".into(),
            _ => format!("re-verify in {} days", self.days_left),
        }
    }

    /// A reminder should be shown (and notified).
    pub fn should_remind(&self) -> bool {
        self.state != TrustState::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(days_ago: f64) -> (String, SystemTime) {
        let now = humantime::parse_rfc3339("2026-12-31T12:00:00Z").unwrap();
        let v = now - Duration::from_secs_f64(days_ago * DAY as f64);
        (humantime::format_rfc3339_seconds(v).to_string(), now)
    }

    #[test]
    fn countdown_states() {
        let (v, now) = at(0.0);
        let s = TrustStatus::compute(&v, now).unwrap();
        assert_eq!((s.state, s.days_left), (TrustState::Ok, 30));
        assert_eq!(s.describe(), "re-verify in 30 days");
        assert!(!s.should_remind());

        let (v, now) = at(24.5);
        let s = TrustStatus::compute(&v, now).unwrap();
        assert_eq!((s.state, s.days_left), (TrustState::Ok, 5));

        let (v, now) = at(25.5);
        let s = TrustStatus::compute(&v, now).unwrap();
        assert_eq!((s.state, s.days_left), (TrustState::ExpiresSoon, 4));
        assert!(s.should_remind());

        let (v, now) = at(29.9);
        let s = TrustStatus::compute(&v, now).unwrap();
        assert_eq!((s.state, s.days_left), (TrustState::ExpiresSoon, 0));
        assert_eq!(s.describe(), "re-verify today");

        let (v, now) = at(30.0);
        assert_eq!(TrustStatus::compute(&v, now).unwrap().state, TrustState::Due);

        let (v, now) = at(33.5);
        let s = TrustStatus::compute(&v, now).unwrap();
        assert_eq!((s.state, s.days_left), (TrustState::Due, -4));
        assert_eq!(s.describe(), "re-verification due (3 days over)");
        assert!(s.expires_at.starts_with("2026-12-28"));
        assert!(TrustStatus::compute("yesterday", now).is_none());
    }
}
