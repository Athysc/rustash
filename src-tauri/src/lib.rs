//! Rustash desktop app: thin Tauri commands over `rustash-core` (plan §4.1).
//!
//! - [`service`]: the command layer without Tauri (config, state, preview,
//!   import/export), unit-tested with temporary directories.
//! - [`runner`]: runs on a worker thread, events streamed over an
//!   `ipc::Channel`, the single deletion confirmation, cancellation.
//! - [`accounts`]: sign-in, accounts and the vault (no Tauri).
//! - [`commands`]: the `#[tauri::command]` wrappers the frontend invokes.
//!
//! Engine work never runs on the main thread: commands that touch the disk
//! are `async` (Tauri runs them on its thread pool) and runs get their own
//! thread. No command returns secrets; the config file holds none.

pub mod accounts;
pub mod commands;
pub mod desktop;
pub mod dto;
pub mod runner;
pub mod service;

use tauri::Manager;

/// Build and run the Tauri application.
pub fn run() {
    let logs = desktop::init_logging();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            desktop::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init());
    #[cfg(feature = "updater")]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    builder
        .manage(commands::AppState::new())
        .manage(desktop::Desktop::new(logs))
        .setup(|app| {
            #[cfg(debug_assertions)]
            commands::dev_script(app.handle());
            // The tray is optional (plan §10.3): without a tray host the app works as usual.
            if let Err(e) = desktop::build_tray(app.handle()) {
                tracing::warn!("no tray icon: {e}");
            }
            desktop::start_reminders(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && desktop::hide_on_close(window.app_handle())
            {
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::apply_desktop_settings,
            commands::snapshot,
            commands::poll,
            commands::init_config,
            commands::set_provider_enabled,
            commands::set_include,
            commands::reorder_sources,
            commands::set_setting,
            commands::save_source,
            commands::delete_source,
            commands::preview_draft,
            commands::list_entries,
            commands::pick_file,
            commands::path_info,
            commands::pick_folder,
            commands::pick_config_file,
            commands::config_text,
            commands::export_config,
            commands::inspect_import,
            commands::install_import,
            commands::open_path,
            commands::reveal_path,
            commands::history,
            commands::run_events,
            commands::start_run,
            commands::answer_confirmation,
            commands::cancel_run,
            commands::accounts_view,
            commands::begin_sign_in,
            commands::finish_sign_in,
            commands::cancel_sign_in,
            commands::sign_out,
            commands::refresh_account,
            commands::icloud_begin,
            commands::icloud_reverify,
            commands::icloud_answer,
            commands::icloud_cancel,
            commands::reminders,
            commands::unlock_vault,
            commands::set_recovery_passphrase,
            commands::set_keyring_unlock,
            commands::export_vault,
            commands::dev_mark,
            commands::check_update,
            commands::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Rustash")
        .run(|_, event| {
            // The process exits without running destructors: stop the
            // iCloud sidecar (if any) explicitly.
            if let tauri::RunEvent::Exit = event {
                rustash_rclone::kill_all_sidecars();
            }
        });
}
