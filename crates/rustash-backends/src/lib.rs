//! Storage backends behind the engine's [`Backend`] trait (plan §9.1).
//!
//! - [`local`]: local and mounted folders (Phase 1).
//! - `onedrive`: Microsoft Graph, app folder, upload sessions, quickXorHash. TODO(phase-2)
//! - `gdrive`: Drive API v3, `drive.file`, resumable uploads, md5. TODO(phase-2)
//! - `icloud`: iCloud Drive through the rclone sidecar (`rustash-rclone`),
//!   with [`rustash_core::backend::Capabilities::icloud`]. TODO(phase-3)

pub mod local;

use rustash_core::backend::Backend;
use rustash_core::config::Target;
use rustash_core::model::TargetKind;
use rustash_core::providers::delivered_in_phase;

pub use local::LocalBackend;

/// Open the backend for a target. Callers check
/// [`rustash_core::providers::Registry::availability`] first; kinds this
/// build does not ship return an error message.
pub fn open(target: &Target) -> Result<Box<dyn Backend>, String> {
    match target.kind {
        TargetKind::Local => Ok(Box::new(LocalBackend::new(&target.path))),
        kind => Err(format!(
            "{} targets are not supported yet (planned for Phase {})",
            kind.display_name(),
            delivered_in_phase(kind)
        )),
    }
}
