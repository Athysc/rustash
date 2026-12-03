//! OAuth 2.0 sign-in for Google Drive and OneDrive (plan §9.1–9.3).
//!
//! Planned scope (TODO(phase-2)): authorization code + PKCE with a one-shot
//! loopback listener, device-code flow for the CLI, refresh-token rotation
//! persisted to the vault before use.

pub mod clients;
