//! Small domain types shared across the engine.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Kind of backup destination (plan §2, §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    /// A local or mounted folder (external drive, NAS mount, ...).
    Local,
    /// iCloud Drive through the bundled rclone sidecar (§9.4).
    Icloud,
    /// Google Drive, native backend, `drive.file` scope (§9.3).
    Gdrive,
    /// OneDrive, native backend, app folder (§9.2).
    Onedrive,
}

impl TargetKind {
    /// All kinds, in UI order.
    pub const ALL: [TargetKind; 4] = [Self::Local, Self::Icloud, Self::Gdrive, Self::Onedrive];

    /// Cloud kinds have a global on/off switch and at most one target per source.
    pub fn is_cloud(self) -> bool {
        !matches!(self, Self::Local)
    }

    /// Name used in config files and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Icloud => "icloud",
            Self::Gdrive => "gdrive",
            Self::Onedrive => "onedrive",
        }
    }

    /// Human-readable name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Local => "Local folder",
            Self::Icloud => "iCloud Drive",
            Self::Gdrive => "Google Drive",
            Self::Onedrive => "OneDrive",
        }
    }
}

impl fmt::Display for TargetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
