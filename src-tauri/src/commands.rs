//! `#[tauri::command]` wrappers. Each one is a thin adapter over
//! [`crate::service`] or [`crate::runner`]; commands that touch the disk are
//! `async` so they run on Tauri's thread pool, never on the UI thread.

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
}

impl AppState {
    pub fn new() -> Self {
        Self {
            ctx: Ctx::from_env(),
            runs: RunManager::default(),
            preview: Mutex::new(None),
        }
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
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    service::app_info(state.ctx.as_ref())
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
pub async fn list_dirs(root: String, rel: String) -> GResult<Vec<DirEntryDto>> {
    blocking(move || service::list_dirs(&root, &rel)).await
}

#[tauri::command]
pub async fn path_info(path: String) -> GResult<PathInfo> {
    blocking(move || Ok(service::path_info(&path))).await
}

/// Native folder dialog.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String, start: Option<String>) -> GResult<Option<String>> {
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
    state: State<'_, AppState>,
    selection: RunSelection,
    dry_run: bool,
    channel: Channel<GuiEvent>,
) -> GResult<()> {
    let ctx = state.ctx()?;
    let runs = state.runs.clone();
    let sink = Arc::new(move |e: GuiEvent| {
        if let Err(err) = channel.send(e) {
            tracing::warn!("run event not delivered: {err}");
        }
    });
    blocking(move || runs.start(ctx, selection, dry_run, sink).map(|_| ())).await
}

#[tauri::command]
pub fn answer_confirmation(state: State<'_, AppState>, confirmed: bool) -> GResult<()> {
    state.runs.answer(confirmed)
}

#[tauri::command]
pub fn cancel_run(state: State<'_, AppState>) -> bool {
    state.runs.cancel()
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
