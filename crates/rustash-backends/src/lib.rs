//! Storage backends behind the engine's [`Backend`] trait (plan §9.1).
//!
//! - [`local`]: local and mounted folders (Phase 1).
//! - [`cloud::onedrive`]: Microsoft Graph, app folder, upload sessions, quickXorHash.
//! - [`cloud::gdrive`]: Drive API v3, `drive.file`, resumable uploads, md5.
//! - `icloud`: iCloud Drive through the rclone sidecar (`rustash-rclone`),
//!   with [`rustash_core::backend::Capabilities::icloud`]. TODO(phase-3)

pub mod cloud;
pub mod local;

use rustash_core::backend::Backend;
use rustash_core::config::Target;
use rustash_core::model::TargetKind;
use rustash_core::providers::delivered_in_phase;

pub use cloud::{Cloud, CloudOptions};
pub use local::LocalBackend;
use std::sync::Arc;

/// Open the backend for a target. Callers check
/// [`rustash_core::providers::Registry::availability`] first; kinds this
/// build does not ship return an error message.
pub fn open(target: &Target) -> Result<Box<dyn Backend>, String> {
    open_with(target, None)
}

/// Like [`open`], with the cloud context that cloud targets need.
pub fn open_with(target: &Target, cloud: Option<&Arc<Cloud>>) -> Result<Box<dyn Backend>, String> {
    match (target.kind, cloud) {
        (TargetKind::Local, _) => Ok(Box::new(LocalBackend::new(&target.path))),
        (TargetKind::Onedrive, Some(c)) => Ok(Box::new(cloud::onedrive::OneDriveBackend::new(target, c.clone()))),
        (TargetKind::Gdrive, Some(c)) => Ok(Box::new(cloud::gdrive::GDriveBackend::new(target, c.clone()))),
        (TargetKind::Onedrive | TargetKind::Gdrive, None) => Err(format!(
            "{} needs the cloud context (internal error)",
            target.kind.display_name()
        )),
        (kind, _) => Err(format!(
            "{} targets are not supported yet (planned for Phase {})",
            kind.display_name(),
            delivered_in_phase(kind)
        )),
    }
}
