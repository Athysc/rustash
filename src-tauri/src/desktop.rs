//! Desktop integration (plan §10.2–10.3): log files, system notifications,
//! the tray icon and close-to-tray.
//!
//! - Notifications (`tauri-plugin-notification`) for: run finished / failed,
//!   deletion confirmation needed, sign-in expired, iCloud re-verify. They
//!   are only shown while the window is not focused (the window shows the
//!   same thing itself), and only when `settings.notifications` is on.
//! - Tray (optional, plan §10.3): Open, last run status, Run all, Dry run
//!   all, Quit. Tray actions that start runs are forwarded to the window
//!   (`tray-action` event) so the normal run view and the single deletion
//!   confirmation are used. Linux needs a StatusNotifierItem host (e.g.
//!   Waybar's tray); the app works fully without one.

use crate::commands::AppState;
use crate::runner::GuiEvent;
use rustash_core::config::Settings;
use rustash_core::logging::{self, FileLog, LogInfo, LogSetup};
use rustash_core::model::TargetKind;
use rustash_core::report::{Event, Notice};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime, Theme};

/// Tray id.
const TRAY: &str = "main";

/// Start file logging for the GUI (daily files, 14 kept, redacted).
pub fn init_logging() -> LogInfo {
    let file = logging::log_dir().map_or(FileLog::Off, FileLog::Daily);
    let info = logging::init(&LogSetup {
        app: "gui",
        stderr_default: Some("warn"),
        file,
    });
    tracing::info!(version = rustash_core::VERSION, "Rustash desktop app starting");
    if let Some(e) = &info.error {
        tracing::warn!("{e}");
    }
    info
}

/// Desktop state kept by the app.
#[derive(Default)]
pub struct Desktop {
    pub logs: Mutex<LogInfo>,
    status: Mutex<Option<MenuItem<tauri::Wry>>>,
    /// Reminder texts already notified in this session.
    notified: Mutex<HashSet<String>>,
}

impl Desktop {
    pub fn new(logs: LogInfo) -> Self {
        Self {
            logs: Mutex::new(logs),
            ..Self::default()
        }
    }
}

fn settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    app.state::<AppState>().settings()
}

/// The main window is focused (then the window itself shows the news).
fn window_focused<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
}

/// Show a system notification if enabled and the window is not in front.
/// Returns whether it was shown.
pub fn notify<R: Runtime>(app: &AppHandle<R>, n: &Notice) -> bool {
    if !settings(app).notifications || window_focused(app) {
        return false;
    }
    tracing::info!(title = %n.title, ok = n.ok, "notification");
    // Debug builds only: record instead of showing (screenshot/E2E harness).
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("RUSTASH_TEST_NOTIFY") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(f, "{}", serde_json::to_string(n).unwrap_or_default());
        }
        return true;
    }
    use tauri_plugin_notification::NotificationExt;
    if let Err(e) = app.notification().builder().title(&n.title).body(&n.body).show() {
        tracing::warn!("notification failed: {e}");
        return false;
    }
    true
}

/// Called for every run event before it goes to the window.
pub fn on_run_event<R: Runtime>(app: &AppHandle<R>, e: &GuiEvent) {
    match e {
        GuiEvent::Engine {
            event: Event::ConfirmationRequired { jobs },
        } => {
            notify(
                app,
                &Notice {
                    title: "Confirm deletions".into(),
                    body: format!(
                        "{} over the deletion limit. Rustash waits for your answer: open it to choose \
                         Move to trash or Skip deletions.",
                        if jobs.len() == 1 {
                            "1 destination is".to_owned()
                        } else {
                            format!("{} destinations are", jobs.len())
                        }
                    ),
                    ok: false,
                },
            );
        }
        GuiEvent::Finished { report } => {
            let n = report.notice();
            set_status(app, &format!("Last run: {}", n.title));
            notify(app, &n);
        }
        GuiEvent::Failed { message } => {
            set_status(app, "Last run: could not start");
            notify(
                app,
                &Notice {
                    title: "Backup could not start".into(),
                    body: message.clone(),
                    ok: false,
                },
            );
        }
        _ => {}
    }
}

fn set_status<R: Runtime>(app: &AppHandle<R>, text: &str) {
    if let Some(d) = app.try_state::<Desktop>()
        && let Some(item) = d.status.lock().unwrap_or_else(|p| p.into_inner()).as_ref()
    {
        let _ = item.set_text(text);
    }
}

/// Bring the main window to the front.
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn tray_image(dark: bool) -> tauri::image::Image<'static> {
    // White glyph on dark panels, #16181d on light ones (design/logo/README.md).
    let bytes: &[u8] = if dark {
        include_bytes!("../icons/tray/tray-dark-32.png")
    } else {
        include_bytes!("../icons/tray/tray-light-32.png")
    };
    tauri::image::Image::from_bytes(bytes).expect("tray icon is a valid PNG")
}

/// Is the panel probably dark? Follows the app theme setting, else the
/// window's (OS) theme; dark when unknown (Windows 11 taskbar, Waybar).
fn dark_panel(app: &AppHandle) -> bool {
    match settings(app).theme {
        rustash_core::config::Theme::Light => false,
        rustash_core::config::Theme::Dark => true,
        rustash_core::config::Theme::System => app
            .get_webview_window("main")
            .and_then(|w| w.theme().ok())
            .is_none_or(|t| t == Theme::Dark),
    }
}

/// Create the tray icon (hidden when `settings.tray` is off).
pub fn build_tray(app: &AppHandle) -> tauri::Result<TrayIcon> {
    let open = MenuItem::with_id(app, "open", "Open Rustash", true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", "No run yet", false, None::<&str>)?;
    let run_all = MenuItem::with_id(app, "run-all", "Run all", true, None::<&str>)?;
    let dry_all = MenuItem::with_id(app, "dry-run-all", "Dry run all", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Rustash", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &status,
            &run_all,
            &dry_all,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    if let Some(d) = app.try_state::<Desktop>() {
        *d.status.lock().unwrap_or_else(|p| p.into_inner()) = Some(status);
    }
    let tray = TrayIconBuilder::with_id(TRAY)
        .icon(tray_image(dark_panel(app)))
        .tooltip("Rustash")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_main(app),
            "run-all" | "dry-run-all" => {
                show_main(app);
                let _ = app.emit("tray-action", ev.id().as_ref());
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    let _ = tray.set_visible(settings(app).tray);
    Ok(tray)
}

/// Apply changed desktop settings (tray on/off, tray glyph for the theme).
pub fn apply_settings(app: &AppHandle) {
    if let Some(t) = app.tray_by_id(TRAY) {
        let _ = t.set_visible(settings(app).tray);
        let _ = t.set_icon(Some(tray_image(dark_panel(app))));
    }
}

/// Close-to-tray: hide instead of quitting when the setting is on and the
/// tray icon is shown. Returns `true` when the close was turned into a hide.
pub fn hide_on_close(app: &AppHandle) -> bool {
    let s = settings(app);
    if !(s.tray && s.close_to_tray && app.tray_by_id(TRAY).is_some()) {
        return false;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    true
}

/// Background check for sign-in problems: iCloud re-verify (soon / now) and
/// Google Drive / OneDrive sign-ins that need renewing. Each distinct
/// message is notified once per session, when the window is not in front.
pub fn start_reminders(app: AppHandle) {
    std::thread::Builder::new()
        .name("rustash-reminders".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            loop {
                for n in app.state::<AppState>().sign_in_notices() {
                    let key = format!("{}\u{1f}{}", n.title, n.body);
                    let d = app.state::<Desktop>();
                    if d.notified.lock().unwrap_or_else(|p| p.into_inner()).contains(&key) {
                        continue;
                    }
                    if notify(&app, &n) {
                        d.notified.lock().unwrap_or_else(|p| p.into_inner()).insert(key);
                    }
                }
                std::thread::sleep(Duration::from_secs(15 * 60));
            }
        })
        .ok();
}

/// Notices for accounts that need attention (no network: state DB only).
pub fn sign_in_notices(ctx: &crate::service::Ctx) -> Vec<Notice> {
    let cfg = ctx.config().ok();
    let mut out = Vec::new();
    if let Some(r) = crate::accounts::icloud_reminder(ctx, cfg.as_ref()) {
        out.push(Notice {
            title: r.title,
            body: r.message,
            ok: false,
        });
    }
    let rows = ctx.state().and_then(|s| Ok(s.accounts()?)).unwrap_or_default();
    for kind in [TargetKind::Gdrive, TargetKind::Onedrive] {
        if cfg.as_ref().is_some_and(|c| !c.providers.is_enabled(kind)) {
            continue;
        }
        if rows.iter().any(|r| r.provider == kind.as_str() && r.needs_reauth) {
            out.push(Notice {
                title: format!("{}: sign in again", kind.display_name()),
                body: format!(
                    "Your {} sign-in has expired or was revoked. Backups to it are skipped until you sign in \
                     again in Rustash → Accounts.",
                    kind.display_name()
                ),
                ok: false,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_notices_from_state() {
        let d = tempfile::tempdir().unwrap();
        let ctx = crate::service::tests::ctx(d.path());
        crate::service::init_config(
            &ctx,
            crate::dto::ProvidersDto {
                icloud: false,
                gdrive: true,
                onedrive: true,
            },
        )
        .unwrap();
        assert!(sign_in_notices(&ctx).is_empty());
        let st = ctx.state().unwrap();
        st.put_account(&rustash_core::state::AccountRow {
            provider: "onedrive".into(),
            account: "me@example.com".into(),
            display_name: None,
            signed_in_at: "2026-12-03T00:00:00Z".into(),
            quota_used: None,
            quota_total: None,
            quota_at: None,
            needs_reauth: false,
            last_error: None,
        })
        .unwrap();
        st.set_account_reauth("onedrive", true, Some("revoked")).unwrap();
        let n = sign_in_notices(&ctx);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].title, "OneDrive: sign in again");
    }
}
