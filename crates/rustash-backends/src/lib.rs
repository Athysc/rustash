//! Storage backends behind the engine's `Backend` trait (plan §9.1).
//!
//! Planned modules:
//! - `local`: local and mounted folders. TODO(phase-1)
//! - `onedrive`: Microsoft Graph, app folder, upload sessions, quickXorHash. TODO(phase-2)
//! - `gdrive`: Drive API v3, `drive.file`, resumable uploads, md5. TODO(phase-2)
//! - `icloud`: iCloud Drive through the rclone sidecar (`rustash-rclone`). TODO(phase-3)
//!
//! Intentionally empty in Phase 0: the trait lands together with the planner
//! in `rustash-core`, so its shape is driven by real callers.
