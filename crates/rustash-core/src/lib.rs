//! Rustash engine: configuration, sync model, planner, guards and state.
//!
//! All behaviour lives here and in the backend crates; the CLI (`rustash`)
//! and the GUI (`rustash-gui`) are thin adapters (implementation_plan.md §4.1).
//!
//! Pipeline (plan §5.2): [`scan`] → [`plan`] → guards ([`guard`]) → one
//! confirmation per run → [`exec`], orchestrated by [`engine`], recorded in
//! [`state`]. Destinations implement [`backend::Backend`].

pub mod activity;
pub mod backend;
pub mod cancel;
pub mod config;
pub mod config_edit;
pub mod engine;
pub mod exclude;
pub mod exec;
pub mod exit;
pub mod hash;
pub mod lock;
pub mod logging;
pub mod marker;
pub mod model;
pub mod names;
pub mod paths;
pub mod plan;
pub mod preview;
pub mod providers;
pub mod report;
pub mod scan;
pub mod state;
pub mod trash;

pub use config::{Config, ConfigError, ConfigIssue};
pub use exit::ExitCode;
pub use model::TargetKind;

/// Rustash version, shared by the CLI and the GUI.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
