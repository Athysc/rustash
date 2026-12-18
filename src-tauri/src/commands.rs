//! `#[tauri::command]` wrappers. Each one is a thin adapter over
//! [`crate::service`] or [`crate::runner`]; commands that touch the disk are
//! `async` so they run on Tauri's thread pool, never on the UI thread.

use crate::accounts::{self, AccountsView, SignInStarted, SignIns};
use crate::dto::*;
use crate::runner::{GuiEvent, RunManager};
use crate::service::{self, Ctx, GResult, GuiError};
use rustash_core::cancel::Cancel;
use rustash_core::model::TargetKind;
use rustash_core::preview::PreviewReport;
use rustash_core::state::{EventRow, RunRow};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

/// Process-wide GUI state.
pub struct AppState {
    ctx: Option<Ctx>,
    runs: RunManager,
    /// Cancels the previous live preview when a newer one starts.
    preview: Mutex<Option<Cancel>>,
    /// Vault, tokens and accounts (built on first use; stays unlocked
    /// while the app runs).
    cloud: Mutex<Option<Arc<rustash_backends::Cloud>>>,
    signins: Arc<SignIns>,
    icloud: Arc<accounts::ICloudFlows>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            ctx: Ctx::from_env(),
            runs: RunManager::default(),
            preview: Mutex::new(None),
            cloud: Mutex::new(None),
            signins: Arc::new(SignIns::default()),
            icloud: Arc::new(accounts::ICloudFlows::default()),
        }
    }

    fn cloud(&self) -> GResult<Arc<rustash_backends::Cloud>> {
        let ctx = self.ctx()?;
        let mut g = self.cloud.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(c) = g.as_ref() {
            return Ok(c.clone());
        }
        let c = accounts::cloud_for(&ctx, ctx.config().ok().as_ref());
        *g = Some(c.clone());
        Ok(c)
    }

    /// Current settings (defaults when the config cannot be read).
    pub fn settings(&self) -> rustash_core::config::Settings {
        self.ctx
            .as_ref()
            .and_then(|c| c.config().ok())
            .map(|c| c.settings)
            .unwrap_or_default()
    }

    /// Accounts that need attention (desktop notifications).
    pub fn sign_in_notices(&self) -> Vec<rustash_core::report::Notice> {
        self.ctx
            .as_ref()
            .map(crate::desktop::sign_in_notices)
            .unwrap_or_default()
    }

    fn ctx(&self) -> GResult<Ctx> {
        self.ctx.clone().ok_or_else(|| {
            GuiError(
                "Cannot determine where to keep the config (no home folder). Set RUSTASH_CONFIG and RUSTASH_DATA_DIR."
                    .into(),
            )
        })
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// Run blocking work off the async runtime's workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> GResult<T> + Send + 'static) -> GResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| GuiError(e.to_string()))?
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>, desktop: State<'_, crate::desktop::Desktop>) -> AppInfo {
    let mut info = service::app_info(state.ctx.as_ref());
    let logs = desktop.logs.lock().unwrap_or_else(|p| p.into_inner());
    info.log_dir = logs
        .dir
        .clone()
        .or_else(rustash_core::logging::log_dir)
        .map(|d| d.display().to_string());
    info.log_error = logs.error.clone();
    info
}

/// Re-apply desktop settings after the Settings page changed one (tray icon
/// on/off, tray glyph for the theme).
#[tauri::command]
pub fn apply_desktop_settings(app: AppHandle) {
    crate::desktop::apply_settings(&app);
}

#[tauri::command]
pub async fn snapshot(state: State<'_, AppState>) -> GResult<Snapshot> {
    let ctx = state.ctx()?;
    blocking(move || Ok(service::snapshot(&ctx))).await
}

#[tauri::command]
pub async fn poll(state: State<'_, AppState>) -> GResult<PollDto> {
    let ctx = state.ctx()?;
    let (run, sources) = state.runs.current();
    blocking(move || Ok(service::poll(&ctx, run, &sources))).await
}

#[tauri::command]
pub async fn init_config(state: State<'_, AppState>, providers: ProvidersDto) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::init_config(&ctx, providers)).await
}

#[tauri::command]
pub async fn set_provider_enabled(state: State<'_, AppState>, kind: TargetKind, enabled: bool) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::set_provider_enabled(&ctx, kind, enabled)).await
}

#[tauri::command]
pub async fn reorder_sources(state: State<'_, AppState>, ids: Vec<String>) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::reorder_sources(&ctx, &ids)).await
}

#[tauri::command]
pub async fn set_include(state: State<'_, AppState>, source_id: String, on: bool) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::set_include(&ctx, &source_id, on)).await
}

#[tauri::command]
pub async fn set_setting(state: State<'_, AppState>, key: String, value: serde_json::Value) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::set_setting(&ctx, &key, &value)).await
}

#[tauri::command]
pub async fn save_source(state: State<'_, AppState>, input: SourceInput) -> GResult<String> {
    let ctx = state.ctx()?;
    blocking(move || service::save_source(&ctx, &input)).await
}

#[tauri::command]
pub async fn delete_source(state: State<'_, AppState>, id: String) -> GResult<()> {
    let ctx = state.ctx()?;
    let (_, running) = state.runs.current();
    if running.contains(&id) {
        return Err(GuiError("This source is running. Wait for the run to finish.".into()));
    }
    blocking(move || service::delete_source(&ctx, &id)).await
}

#[tauri::command]
pub async fn preview_draft(state: State<'_, AppState>, input: SourceInput) -> GResult<PreviewReport> {
    let ctx = state.ctx()?;
    let cancel = Cancel::new();
    if let Some(old) = state
        .preview
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .replace(cancel.clone())
    {
        old.cancel();
    }
    blocking(move || service::preview_draft(&ctx, &input, &cancel)).await
}

#[tauri::command]
pub async fn list_entries(roots: Vec<String>, rel: String, depth: i64) -> GResult<Vec<TreeEntryDto>> {
    blocking(move || service::list_source_entries(&roots, &rel, depth)).await
}

#[tauri::command]
pub async fn path_info(path: String) -> GResult<PathInfo> {
    blocking(move || Ok(service::path_info(&path))).await
}

/// Native folder dialog.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String, start: Option<String>) -> GResult<Option<String>> {
    // Debug builds only: answer from a file instead of opening the dialog
    // (GUI harness, tools/gui-shots). First line = the picked folder.
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("RUSTASH_TEST_PICK_FOLDER") {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        return Ok(text
            .lines()
            .next()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut d = app.dialog().file().set_title(title);
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    d.pick_folder(move |p| {
        let _ = tx.send(p);
    });
    blocking(move || {
        let p = rx.recv().map_err(|e| GuiError(e.to_string()))?;
        Ok(p.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
    })
    .await
}

/// Native file dialog: a single file to back up (a file source).
#[tauri::command]
pub async fn pick_file(app: AppHandle, title: String, start: Option<String>) -> GResult<Option<String>> {
    // Debug builds only: answer from a file instead of opening the dialog
    // (GUI harness). First line = the picked file.
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("RUSTASH_TEST_PICK_FILE") {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        return Ok(text
            .lines()
            .next()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut d = app.dialog().file().set_title(title);
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    d.pick_file(move |p| {
        let _ = tx.send(p);
    });
    blocking(move || {
        let p = rx.recv().map_err(|e| GuiError(e.to_string()))?;
        Ok(p.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
    })
    .await
}

/// Native open/save dialog for a config file (import / export).
#[tauri::command]
pub async fn pick_config_file(app: AppHandle, save: bool) -> GResult<Option<String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let d = app.dialog().file().add_filter("Rustash config", &["toml"]);
    let send = move |p: Option<tauri_plugin_dialog::FilePath>| {
        let _ = tx.send(p);
    };
    if save {
        d.set_title("Export configuration")
            .set_file_name("rustash-config.toml")
            .save_file(send);
    } else {
        d.set_title("Import configuration").pick_file(send);
    }
    blocking(move || {
        let p = rx.recv().map_err(|e| GuiError(e.to_string()))?;
        Ok(p.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
    })
    .await
}

#[tauri::command]
pub async fn config_text(state: State<'_, AppState>) -> GResult<String> {
    let ctx = state.ctx()?;
    blocking(move || service::config_text(&ctx)).await
}

#[tauri::command]
pub async fn export_config(state: State<'_, AppState>, dest: String) -> GResult<()> {
    let ctx = state.ctx()?;
    blocking(move || service::export_config(&ctx, &PathBuf::from(dest))).await
}

#[tauri::command]
pub async fn inspect_import(state: State<'_, AppState>, file: String) -> GResult<ImportSummary> {
    let ctx = state.ctx()?;
    blocking(move || service::inspect_import(&ctx, &PathBuf::from(file))).await
}

#[tauri::command]
pub async fn install_import(state: State<'_, AppState>, file: String) -> GResult<()> {
    let ctx = state.ctx()?;
    if state.runs.current().0.is_some() {
        return Err(GuiError("Wait for the current run to finish before importing.".into()));
    }
    blocking(move || service::install_import(&ctx, &PathBuf::from(file))).await
}

/// Open a folder in the file manager.
#[tauri::command]
pub async fn open_path(path: String) -> GResult<()> {
    blocking(move || tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| GuiError(e.to_string()))).await
}

/// Show a file or folder selected in its parent folder.
#[tauri::command]
pub async fn reveal_path(path: String) -> GResult<()> {
    blocking(move || tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| GuiError(e.to_string()))).await
}

#[tauri::command]
pub async fn history(state: State<'_, AppState>, limit: u32, source_id: Option<String>) -> GResult<Vec<RunRow>> {
    let ctx = state.ctx()?;
    blocking(move || service::history(&ctx, limit, source_id.as_deref())).await
}

#[tauri::command]
pub async fn run_events(state: State<'_, AppState>, run_id: i64) -> GResult<Vec<EventRow>> {
    let ctx = state.ctx()?;
    blocking(move || service::run_events(&ctx, run_id)).await
}

/// Start a run; progress arrives on `channel`, ending with `finished` or `failed`.
#[tauri::command]
pub async fn start_run(
    app: AppHandle,
    state: State<'_, AppState>,
    selection: RunSelection,
    dry_run: bool,
    targets: Option<Vec<String>>,
    channel: Channel<GuiEvent>,
) -> GResult<()> {
    let ctx = state.ctx()?;
    let runs = state.runs.clone();
    let cloud = state.cloud().ok();
    let sink = Arc::new(move |e: GuiEvent| {
        crate::desktop::on_run_event(&app, &e);
        if let Err(err) = channel.send(e) {
            tracing::warn!("run event not delivered: {err}");
        }
    });
    let targets = targets.unwrap_or_default();
    blocking(move || runs.start_to(ctx, selection, targets, dry_run, sink, cloud).map(|_| ())).await
}

#[tauri::command]
pub fn answer_confirmation(state: State<'_, AppState>, confirmed: bool) -> GResult<()> {
    state.runs.answer(confirmed)
}

#[tauri::command]
pub fn cancel_run(state: State<'_, AppState>) -> bool {
    state.runs.cancel()
}

// ---------------------------------------------------------------- accounts & vault

#[tauri::command]
pub async fn accounts_view(state: State<'_, AppState>) -> GResult<AccountsView> {
    let ctx = state.ctx()?;
    let cloud = state.cloud()?;
    blocking(move || Ok(accounts::view(&ctx, &cloud, ctx.config().ok().as_ref()))).await
}

/// Open the browser for a sign-in; then call [`finish_sign_in`].
#[tauri::command]
pub async fn begin_sign_in(state: State<'_, AppState>, kind: TargetKind) -> GResult<SignInStarted> {
    let ctx = state.ctx()?;
    let cloud = state.cloud()?;
    let signins = state.signins.clone();
    blocking(move || {
        let (pending, started) = accounts::begin_sign_in(&cloud, kind, ctx.config().ok().as_ref())?;
        signins.put(pending);
        Ok(started)
    })
    .await
}

/// Wait (off the UI thread) until the browser comes back, then record the account.
#[tauri::command]
pub async fn finish_sign_in(state: State<'_, AppState>, kind: TargetKind) -> GResult<()> {
    let cloud = state.cloud()?;
    let pending = state.signins.take(kind)?;
    blocking(move || accounts::finish_sign_in(&cloud, pending, rustash_auth::SIGN_IN_TIMEOUT)).await
}

#[tauri::command]
pub fn cancel_sign_in(state: State<'_, AppState>) {
    state.signins.cancel();
}

#[tauri::command]
pub async fn sign_out(state: State<'_, AppState>, kind: TargetKind) -> GResult<()> {
    let cloud = state.cloud()?;
    blocking(move || accounts::sign_out(&cloud, kind)).await
}

#[tauri::command]
pub async fn refresh_account(state: State<'_, AppState>, kind: TargetKind) -> GResult<()> {
    let cloud = state.cloud()?;
    blocking(move || accounts::refresh(&cloud, kind)).await
}

/// iCloud step 1: Apple ID + password (straight to the local sidecar).
#[tauri::command]
pub async fn icloud_begin(
    state: State<'_, AppState>,
    apple_id: String,
    password: String,
) -> GResult<accounts::ICloudResult> {
    let ctx = state.ctx()?;
    let cloud = state.cloud()?;
    let flows = state.icloud.clone();
    blocking(move || {
        Ok(accounts::icloud_begin(
            &cloud,
            &flows,
            ctx.config().ok().as_ref(),
            &apple_id,
            password,
        ))
    })
    .await
}

/// iCloud *Re-verify*: the saved session, a new code.
#[tauri::command]
pub async fn icloud_reverify(state: State<'_, AppState>) -> GResult<accounts::ICloudResult> {
    let ctx = state.ctx()?;
    let cloud = state.cloud()?;
    let flows = state.icloud.clone();
    blocking(move || Ok(accounts::icloud_reverify(&cloud, &flows, ctx.config().ok().as_ref()))).await
}

/// iCloud: answer the current question (code, `sms`, phone).
#[tauri::command]
pub async fn icloud_answer(state: State<'_, AppState>, answer: String) -> GResult<accounts::ICloudResult> {
    let cloud = state.cloud()?;
    let flows = state.icloud.clone();
    blocking(move || Ok(accounts::icloud_answer(&cloud, &flows, &answer))).await
}

#[tauri::command]
pub async fn icloud_cancel(state: State<'_, AppState>) -> GResult<()> {
    let cloud = state.cloud()?;
    let flows = state.icloud.clone();
    blocking(move || {
        accounts::icloud_cancel(&cloud, &flows);
        Ok(())
    })
    .await
}

/// Reminder hook: iCloud re-verify soon / needed (dashboard banner, notification).
#[tauri::command]
pub async fn reminders(state: State<'_, AppState>) -> GResult<Vec<accounts::Reminder>> {
    let ctx = state.ctx()?;
    blocking(move || {
        Ok(accounts::icloud_reminder(&ctx, ctx.config().ok().as_ref())
            .into_iter()
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn unlock_vault(state: State<'_, AppState>, passphrase: String) -> GResult<()> {
    let cloud = state.cloud()?;
    blocking(move || accounts::unlock(&cloud, passphrase)).await
}

#[tauri::command]
pub async fn set_recovery_passphrase(state: State<'_, AppState>, passphrase: String) -> GResult<()> {
    let cloud = state.cloud()?;
    blocking(move || accounts::set_recovery_passphrase(&cloud, passphrase)).await
}

#[tauri::command]
pub async fn set_keyring_unlock(state: State<'_, AppState>, on: bool) -> GResult<()> {
    let cloud = state.cloud()?;
    blocking(move || accounts::set_keyring_unlock(&cloud, on)).await
}

/// Save dialog, then an encrypted vault backup. `Ok(None)` when cancelled.
#[tauri::command]
pub async fn export_vault(state: State<'_, AppState>, app: AppHandle, passphrase: String) -> GResult<Option<String>> {
    let cloud = state.cloud()?;
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .set_title("Save vault backup")
        .set_file_name("rustash-vault-backup.rstx")
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    blocking(move || {
        let p = rx.recv().map_err(|e| GuiError(e.to_string()))?;
        let Some(dest) = p.and_then(|p| p.into_path().ok()) else {
            return Ok(None);
        };
        accounts::export_vault(&cloud, &dest, passphrase)?;
        Ok(Some(dest.display().to_string()))
    })
    .await
}

/// Debug builds only: `RUSTASH_DEV_SCRIPT=<file.js>` evaluates a script in the
/// window after it loads. Used to drive the real UI for screenshots and
/// end-to-end checks without a WebDriver; it does not exist in release builds.
#[cfg(debug_assertions)]
pub fn dev_script(app: &AppHandle) {
    use tauri::Manager;
    let Some(file) = std::env::var_os("RUSTASH_DEV_SCRIPT") else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(js) = std::fs::read_to_string(&file) else {
            eprintln!("RUSTASH_DEV_SCRIPT: cannot read {}", PathBuf::from(&file).display());
            return;
        };
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.eval(&js);
        }
    });
}

/// Debug builds only: lets a `RUSTASH_DEV_SCRIPT` mark a step on stdout (the
/// screenshot harness waits for it). A no-op in release builds.
#[tauri::command]
pub fn dev_mark(name: String) {
    if cfg!(debug_assertions) {
        use std::io::Write;
        println!("RUSTASH_DEV_MARK {name}");
        let _ = std::io::stdout().flush();
    }
}

// ---------------------------------------------------------------- updates

/// Check for a newer release (Windows / AppImage builds with the `updater`
/// feature). Returns the new version, if any.
#[cfg(feature = "updater")]
#[tauri::command]
pub async fn check_update(app: AppHandle) -> GResult<Option<String>> {
    use tauri_plugin_updater::UpdaterExt;
    let u = app.updater().map_err(|e| GuiError(e.to_string()))?;
    let found = u.check().await.map_err(|e| GuiError(e.to_string()))?;
    Ok(found.map(|x| x.version))
}

/// Download, verify (minisign signature) and install the update, then restart.
#[cfg(feature = "updater")]
#[tauri::command]
pub async fn install_update(app: AppHandle) -> GResult<()> {
    use tauri_plugin_updater::UpdaterExt;
    let u = app.updater().map_err(|e| GuiError(e.to_string()))?;
    let Some(update) = u.check().await.map_err(|e| GuiError(e.to_string()))? else {
        return Err(GuiError("Rustash is up to date.".into()));
    };
    tracing::info!(version = %update.version, "installing update");
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| GuiError(e.to_string()))?;
    rustash_rclone::kill_all_sidecars();
    app.restart();
}

#[cfg(not(feature = "updater"))]
#[tauri::command]
pub async fn check_update() -> GResult<Option<String>> {
    Err(GuiError(
        "This build does not update itself. Update it with your package manager or download the new version.".into(),
    ))
}

#[cfg(not(feature = "updater"))]
#[tauri::command]
pub async fn install_update() -> GResult<()> {
    check_update().await.map(|_| ())
}
