//! Rustash engine: configuration, sync model, planner, guards and state.
//!
//! All behaviour lives here and in the backend crates; the CLI (`rustash`)
//! and the GUI (`rustash-gui`) are thin adapters (implementation_plan.md §4.1).
//!
//! Phase 0 contents: the `config.toml` schema with validation, platform
//! paths, and the exit-code model shared by every front-end. The scanner,
//! exclusion matcher, planner, guards, executor and state DB arrive in
//! Phase 1 (TODO(phase-1)).

pub mod config;
pub mod exit;
pub mod model;
pub mod paths;

pub use config::{Config, ConfigError, ConfigIssue};
pub use exit::ExitCode;
pub use model::TargetKind;

/// Rustash version, shared by the CLI and the GUI.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
