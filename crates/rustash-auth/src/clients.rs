//! OAuth clients shipped in Rustash (plan §9.1, D3; decisions 14 and 19).
//!
//! Installed apps are public clients (RFC 8252): the client IDs are not
//! secrets and ship in the binary. Users building from source can override
//! them with `[providers.gdrive] client_id = "..."` /
//! `[providers.onedrive] client_id = "..."`.
//!
//! The Google client ID must stay stable for the app's lifetime: with
//! `drive.file`, files uploaded under one client ID are invisible to another
//! (§9.3).
//!
//! **Google client secret.** Google's "Desktop app" clients still send a
//! `client_secret` to the token endpoint even with PKCE. Google documents it
//! as not confidential for installed apps, but it is still kept **out of
//! the repository**: it is embedded at build time from a git-ignored source
//! (see `build.rs`) or read at run time from `RUSTASH_GOOGLE_CLIENT_SECRET`.
//! Without it, Google sign-in reports "not configured in this build".

/// Google OAuth "Desktop app" client ID (Testing mode as of 2026-12-03).
pub const GOOGLE_CLIENT_ID: &str = "515114636516-1u77kafo88dsng89sg894b15ugncuqol.apps.googleusercontent.com";

/// Microsoft Entra application (client) ID: personal accounts, public client, no secret.
pub const MICROSOFT_CLIENT_ID: &str = "8a88e3e3-b789-4f23-886c-86db0a3d153d";

/// Google Drive scope: only files Rustash created (non-sensitive).
pub const GOOGLE_SCOPES: &[&str] = &["https://www.googleapis.com/auth/drive.file"];

/// Microsoft Graph scopes: the app folder only, plus refresh tokens and the account name.
pub const MICROSOFT_SCOPES: &[&str] = &["Files.ReadWrite.AppFolder", "offline_access", "User.Read"];

/// Run-time override of the Google client secret.
pub const GOOGLE_SECRET_ENV: &str = "RUSTASH_GOOGLE_CLIENT_SECRET";

/// The Google client secret: run-time variable first, then the value
/// embedded at build time. `None` = Google sign-in is not configured.
pub fn google_client_secret() -> Option<String> {
    std::env::var(GOOGLE_SECRET_ENV)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| option_env!("RUSTASH_GOOGLE_CLIENT_SECRET_EMBEDDED").map(str::to_owned))
}

/// Whether this build carries a Google client secret (without revealing it).
pub fn google_secret_embedded() -> bool {
    option_env!("RUSTASH_GOOGLE_CLIENT_SECRET_EMBEDDED").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_look_right() {
        assert!(GOOGLE_CLIENT_ID.ends_with(".apps.googleusercontent.com"));
        assert_eq!(MICROSOFT_CLIENT_ID.len(), 36);
        assert!(MICROSOFT_SCOPES.contains(&"offline_access"));
    }
}
