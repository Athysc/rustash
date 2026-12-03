//! Lifecycle and remote-control client for the bundled slim rclone sidecar
//! used for iCloud Drive (plan §9.4).
//!
//! - [`locate`]: find the bundled `rustash-rclone` binary;
//! - [`conf`]: Rustash's private folder and its **encrypted** rclone config
//!   (password from the vault, handed over via `RCLONE_CONFIG_PASS` only);
//! - [`sidecar`]: `rclone rcd` on `127.0.0.1:<random port>` with per-launch
//!   rc credentials in the environment, health check, graceful stop, crash
//!   restart; user `RCLONE_*` variables are stripped;
//! - [`rc`]: the rc client and async-job polling with `core/stats` progress;
//! - [`signin`]: non-interactive Apple ID + 2FA (and SMS) sign-in, with the
//!   iCloud Drive probe before success is reported;
//! - [`problems`]: rclone's iCloud errors as plain-language problems
//!   (412 DRS, 421 stale session, expired trust token, ADP, ...);
//! - [`trust`]: the ~30-day trust-token countdown.
//!
//! Rustash never calls `rclone sync`: its own engine plans and drives
//! single-file operations (see `rustash-backends`' iCloud backend).

pub mod conf;
pub mod locate;
pub mod problems;
pub mod rc;
pub mod sidecar;
pub mod signin;
pub mod trust;

pub use conf::PrivateDir;
pub use problems::{Problem, classify};
pub use rc::{Rc, RcClient, RcEndpoint, RcError};
pub use sidecar::{Rcd, RcdSource, Sidecar, SidecarOptions, kill_all as kill_all_sidecars};
pub use trust::{TrustState, TrustStatus};

/// Vault entry holding the rclone config password.
pub const VAULT_KEY: &str = "icloud.rclone_config_pass";
