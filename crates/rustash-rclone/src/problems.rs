//! Turning rclone's iCloud errors into plain-language problems (plan §9.4
//! step 6, spike/icloud/README.md "Troubleshooting").
//!
//! The patterns are rclone v1.76.0's own messages (backend/iclouddrive),
//! plus the verbatim errors seen on Athy's account during the Phase 0 spike.

use serde::Serialize;

/// A known iCloud problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// `requestPCS ... 412 "User has not disabled iCloud DRS."`: "Access
    /// iCloud Data on the Web" is off (ADP off, Data Recovery Service on).
    WebAccessOff,
    /// `requestPCS ... 421`: the saved session predates an account change or
    /// expired; discard it (re-sign-in + clear the cache).
    StaleSession,
    /// The ~30-day trust token expired: a new 2FA code is needed.
    TrustExpired,
    /// Advanced Data Protection: Apple wants an approval on a trusted device
    /// for every web sign-in, and it did not come (or ADP blocks web access).
    AdvancedDataProtection,
    /// Wrong Apple ID or password.
    WrongPassword,
    /// The 2FA / SMS code was rejected.
    WrongCode,
    /// No iCloud session saved (never signed in, or signed out).
    NotSignedIn,
}

impl Problem {
    /// Problems that mean "sign in again" (exit 3, *Re-verify*).
    pub fn needs_sign_in(self) -> bool {
        !matches!(self, Self::WrongCode)
    }

    /// The session must be discarded and rclone's cache cleared before the
    /// next sign-in (§9.4 step 6).
    pub fn discard_session(self) -> bool {
        matches!(
            self,
            Self::WebAccessOff | Self::StaleSession | Self::AdvancedDataProtection
        )
    }

    /// One-line summary for status lines and the account card.
    pub fn summary(self) -> &'static str {
        match self {
            Self::WebAccessOff => "Turn on Access iCloud Data on the Web",
            Self::StaleSession => "The saved iCloud session is stale: re-verify",
            Self::TrustExpired => "Apple asks for a new verification code: re-verify",
            Self::AdvancedDataProtection => "Advanced Data Protection blocks web access to iCloud Drive",
            Self::WrongPassword => "Apple ID or password is not right",
            Self::WrongCode => "That verification code is not right",
            Self::NotSignedIn => "iCloud Drive isn't signed in",
        }
    }

    /// Full guidance.
    pub fn help(self) -> &'static str {
        match self {
            Self::WebAccessOff => {
                "Apple is blocking web access to iCloud Drive for this Apple ID. Turn ON \"Access iCloud Data on \
                 the Web\" (iPhone/iPad: Settings > [your name] > iCloud; Mac: System Settings > [your name] > \
                 iCloud), then sign in again so the new setting applies."
            }
            Self::StaleSession => {
                "The saved iCloud session is stale: it predates an Apple account change (such as turning on \
                 \"Access iCloud Data on the Web\") or it expired. Re-verify to discard it and sign in again."
            }
            Self::TrustExpired => {
                "Apple's trust for this computer expired (it lasts about 30 days). Re-verify with a new \
                 two-factor code from your iPhone, iPad or Mac."
            }
            Self::AdvancedDataProtection => {
                "This Apple ID seems to use Advanced Data Protection, which end-to-end encrypts iCloud Drive and \
                 needs an approval on a trusted device for every web sign-in. Approve the prompt on your iPhone, \
                 iPad or Mac and try again. If it keeps failing, Rustash cannot reach iCloud Drive while Advanced \
                 Data Protection is on; that is your choice to make, and Local folders still work."
            }
            Self::WrongPassword => "Apple did not accept the Apple ID or password. Check them and try again.",
            Self::WrongCode => "Apple did not accept the code. Enter the newest code, or ask for a new one.",
            Self::NotSignedIn => {
                "Sign in to iCloud Drive on the Accounts screen or with `rustash account login icloud`."
            }
        }
    }
}

/// Recognise a known problem in an rclone error message.
pub fn classify(msg: &str) -> Option<Problem> {
    let m = msg;
    if m.contains("has not disabled iCloud DRS") {
        Some(Problem::WebAccessOff)
    } else if m.contains("requestPCS") && m.contains("421") {
        Some(Problem::StaleSession)
    } else if m.contains("requestPCS")
        || m.contains("Missing PCS cookies")
        || m.contains("Advanced Data Protection")
        || m.contains("waiting for device approval")
    {
        Some(Problem::AdvancedDataProtection)
    } else if m.contains("trust token expired")
        || m.contains("missing icloud trust token")
        || m.contains("please reauth")
        || (m.contains("HTTP error 421") || m.contains("HTTP error 401"))
    {
        Some(Problem::TrustExpired)
    } else if m.contains("incorrect username or password") || m.contains("an Apple ID is required") {
        Some(Problem::WrongPassword)
    } else if m.contains("validate2FACode failed")
        || m.contains("validateSMSCode")
        || m.contains("codes can't be blank")
        || m.contains("code can't be blank")
    {
        Some(Problem::WrongCode)
    } else if m.contains("didn't find section in config file") || m.contains("couldn't find type field") {
        Some(Problem::NotSignedIn)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verbatim errors from Athy's Arch run, 2026-12-02 (rclone v1.76.0-rustash-slim).
    const DRS_412: &str = r#"requestPCS(iclouddrive): HTTP error 412 (412 Precondition Failed) returned body: "{\"message\":\"User has not disabled iCloud DRS.\",\"status\":\"failure\"}""#;
    const STALE_421: &str = r#"requestPCS(iclouddrive): HTTP error 421 (421 Misdirected Request) returned body: "{\"success\":false,\"error\":1}""#;

    #[test]
    fn spike_errors() {
        assert_eq!(classify(DRS_412), Some(Problem::WebAccessOff));
        assert_eq!(classify(STALE_421), Some(Problem::StaleSession));
        assert!(
            Problem::WebAccessOff
                .summary()
                .contains("Access iCloud Data on the Web")
        );
        assert!(Problem::WebAccessOff.discard_session() && Problem::StaleSession.discard_session());
    }

    #[test]
    fn rclone_messages() {
        assert_eq!(
            classify("trust token expired, please reauth"),
            Some(Problem::TrustExpired)
        );
        assert_eq!(
            classify("missing icloud trust token: try refreshing it with \"rclone config reconnect icloud:\""),
            Some(Problem::TrustExpired)
        );
        assert_eq!(
            classify("requestPCS(iclouddrive): timed out waiting for device approval after 5 minutes"),
            Some(Problem::AdvancedDataProtection)
        );
        assert_eq!(
            classify("sign in failed: incorrect username or password"),
            Some(Problem::WrongPassword)
        );
        assert_eq!(
            classify("validate2FACode failed: HTTP error 400 (400 Bad Request)"),
            Some(Problem::WrongCode)
        );
        assert_eq!(classify("2FA codes can't be blank"), Some(Problem::WrongCode));
        assert_eq!(classify("directory not found"), None);
        assert!(!Problem::WrongCode.needs_sign_in());
        assert!(Problem::TrustExpired.needs_sign_in() && !Problem::TrustExpired.discard_session());
    }
}
