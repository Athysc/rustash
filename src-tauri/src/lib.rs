//! Rustash desktop app: thin Tauri commands over `rustash-core` (plan §4.1).
//!
//! Phase 0 exposes one read-only command so the frontend shell can show real
//! app info. Feature commands (sources, runs with an `ipc::Channel` progress
//! stream, settings, sign-in) arrive in Phase 1b. TODO(phase-1b)

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: &'static str,
    platform: &'static str,
    config_path: Option<String>,
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        version: rustash_core::VERSION,
        platform: std::env::consts::OS,
        config_path: rustash_core::paths::resolve_config_path(None).map(|p| p.display().to_string()),
    }
}

/// Build and run the Tauri application.
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_info])
        .run(tauri::generate_context!())
        .expect("error while running Rustash");
}
