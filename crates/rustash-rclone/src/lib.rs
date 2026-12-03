//! Lifecycle and remote-control client for the bundled slim rclone sidecar
//! used for iCloud Drive (plan §9.4).
//!
//! Planned scope (TODO(phase-3)):
//! - spawn `rustash-rclone rcd` on `127.0.0.1:<random port>` with per-launch
//!   rc credentials passed through the environment, never argv;
//! - Rustash's private, rclone-encrypted config (`--config`), key from the vault
//!   handed over via `RCLONE_CONFIG_PASS`;
//! - typed rc calls: `config/create|update` (non-interactive iCloud sign-in with
//!   2FA), `operations/*`, `job/status`, `core/stats`;
//! - trust-token age tracking for the ~30-day re-verify reminder.
//!
//! Phase 0 status: the behaviour is being validated by the spike harness in
//! `spike/icloud/harness`; this crate stays empty until the spike's go/no-go.
//! The pinned sidecar build lives in `tools/rclone-build/`.
