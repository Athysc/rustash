//! OAuth clients shipped in Rustash (plan §9.1, D3; decisions 19, 21 and 22).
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
//!
//! **Two Google clients.** Google does not allow the device authorization
//! grant for "Desktop app" clients, so device-code sign-in
//! (`rustash account login gdrive --device-code`) uses a separate
//! "TVs and Limited Input devices" client in the same Google Cloud project.
//! Its secret is handled exactly like the Desktop one, from
//! `RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET` or the git-ignored
//! `secrets/google-device-client-secret.txt`. A refresh token only works
//! with the client that issued it, so stored tokens remember their client
//! ([`crate::TokenSet::client_id`]).

/// Google OAuth "Desktop app" client ID (browser PKCE sign-in; Testing mode
/// as of 2026-12-03). Replaced the first Desktop client on 2026-12-03
/// (decision 22) before any real Drive upload was made.
pub const GOOGLE_CLIENT_ID: &str = "515114636516-douq9b1usk4ene3ick2b0vuti95j4ovr.apps.googleusercontent.com";

/// Google OAuth "TVs and Limited Input devices" client ID (device-code
/// sign-in, decision 21).
pub const GOOGLE_DEVICE_CLIENT_ID: &str = "515114636516-qsklua0f4hgejhlbigdrrps6kfjfk5un.apps.googleusercontent.com";

/// Microsoft Entra application (client) ID: personal accounts, public client, no secret.
pub const MICROSOFT_CLIENT_ID: &str = "8a88e3e3-b789-4f23-886c-86db0a3d153d";

/// Google Drive scope: only files Rustash created (non-sensitive).
pub const GOOGLE_SCOPES: &[&str] = &["https://www.googleapis.com/auth/drive.file"];

/// Microsoft Graph scopes: the app folder only, plus refresh tokens and the account name.
pub const MICROSOFT_SCOPES: &[&str] = &["Files.ReadWrite.AppFolder", "offline_access", "User.Read"];

/// Run-time override of the Google Desktop client secret.
pub const GOOGLE_SECRET_ENV: &str = "RUSTASH_GOOGLE_CLIENT_SECRET";

/// Run-time override of the Google device ("TVs and Limited Input") client secret.
pub const GOOGLE_DEVICE_SECRET_ENV: &str = "RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET";

const EMBEDDED_SECRET: Option<&str> = option_env!("RUSTASH_GOOGLE_CLIENT_SECRET_EMBEDDED");
const EMBEDDED_DEVICE_SECRET: Option<&str> = option_env!("RUSTASH_GOOGLE_DEVICE_CLIENT_SECRET_EMBEDDED");

fn secret_from(env: &str, embedded: Option<&str>) -> Option<String> {
    std::env::var(env)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| embedded.map(str::to_owned))
}

/// The Google Desktop client secret: run-time variable first, then the value
/// embedded at build time. `None` = browser sign-in to Google is not configured.
pub fn google_client_secret() -> Option<String> {
    secret_from(GOOGLE_SECRET_ENV, EMBEDDED_SECRET)
}

/// The Google device client secret (same rules). `None` = device-code
/// sign-in to Google is not configured.
pub fn google_device_client_secret() -> Option<String> {
    secret_from(GOOGLE_DEVICE_SECRET_ENV, EMBEDDED_DEVICE_SECRET)
}

/// Whether this build carries a Google Desktop client secret (without revealing it).
pub fn google_secret_embedded() -> bool {
    EMBEDDED_SECRET.is_some()
}

/// Whether this build carries a Google device client secret (without revealing it).
pub fn google_device_secret_embedded() -> bool {
    EMBEDDED_DEVICE_SECRET.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_look_right() {
        assert!(GOOGLE_CLIENT_ID.ends_with(".apps.googleusercontent.com"));
        assert!(GOOGLE_DEVICE_CLIENT_ID.ends_with(".apps.googleusercontent.com"));
        assert_ne!(GOOGLE_CLIENT_ID, GOOGLE_DEVICE_CLIENT_ID);
        // Both clients live in the same Cloud project (drive.file visibility, §9.3).
        assert_eq!(
            GOOGLE_CLIENT_ID.split('-').next(),
            GOOGLE_DEVICE_CLIENT_ID.split('-').next()
        );
        assert_eq!(MICROSOFT_CLIENT_ID.len(), 36);
        assert!(MICROSOFT_SCOPES.contains(&"offline_access"));
    }
}
