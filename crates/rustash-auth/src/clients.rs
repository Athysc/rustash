//! OAuth client IDs shipped in Rustash (plan §9.1, D3).
//!
//! Installed apps are public clients (RFC 8252): these IDs are not secrets.
//! They are registered by the distributor following `docs/oauth-runbook.md`.
//! Users building from source can override them with
//! `[providers.gdrive] client_id = "..."` / `[providers.onedrive] client_id = "..."`.
//!
//! TODO(phase-2): fill in once the registrations exist. The Google client ID
//! must then stay stable for the app's lifetime, because `drive.file`
//! visibility is tied to it (§9.3).

/// Google OAuth "Desktop app" client ID. `None` until registered.
pub const GOOGLE_CLIENT_ID: Option<&str> = None;

/// Microsoft Entra application (client) ID. `None` until registered.
pub const MICROSOFT_CLIENT_ID: Option<&str> = None;

/// Google Drive scope: only files Rustash created (non-sensitive).
pub const GOOGLE_SCOPES: &[&str] = &["https://www.googleapis.com/auth/drive.file"];

/// Microsoft Graph scopes: the app folder only, plus refresh tokens and the account name.
pub const MICROSOFT_SCOPES: &[&str] = &["Files.ReadWrite.AppFolder", "offline_access", "User.Read"];
