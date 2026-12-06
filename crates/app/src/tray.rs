use crate::session::RecordingPhase;
use tauri::menu::{Menu, MenuBuilder, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime};

pub const TRAY_ID: &str = "recorder-tray";
pub const MENU_SHOW_BAR: &str = "show_bar";
pub const MENU_OPEN_EDITOR: &str = "open_editor";
pub const MENU_TOGGLE_RECORD: &str = "toggle_record";
pub const MENU_TOGGLE_PAUSE: &str = "toggle_pause";
pub const MENU_TOGGLE_DEBUG_STATS: &str = "toggle_debug_stats";
pub const MENU_CHECK_UPDATES: &str = "check_updates";
pub const MENU_QUIT: &str = "quit";

pub struct TrayHandles<R: Runtime> {
    pub tray: TrayIcon<R>,
    pub toggle_record_item: MenuItem<R>,
    pub toggle_pause_item: MenuItem<R>,
}

pub fn build_tray<R: Runtime>(
    app: &AppHandle<R>,
    hotkey_label: &str,
) -> Result<TrayHandles<R>, tauri::Error> {
    let show_item = MenuItem::with_id(app, MENU_SHOW_BAR, "Show Capture Bar", true, None::<&str>)?;
    let open_editor_item =
        MenuItem::with_id(app, MENU_OPEN_EDITOR, "Open Editor", true, None::<&str>)?;
    let toggle_record_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_RECORD,
        format!("Start Recording ({hotkey_label})"),
        true,
        None::<&str>,
    )?;
    let toggle_pause_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_PAUSE,
        "Pause Recording",
        false,
        None::<&str>,
    )?;
    let toggle_debug_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_DEBUG_STATS,
        "Toggle Debug Stats Overlay",
        true,
        None::<&str>,
    )?;
    let check_updates_item = MenuItem::with_id(
        app,
        MENU_CHECK_UPDATES,
        "Check for Updates…",
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit Recorder", true, None::<&str>)?;

    let menu: Menu<R> = MenuBuilder::new(app)
        .items(&[
            &show_item,
            &open_editor_item,
            &toggle_record_item,
            &toggle_pause_item,
            &toggle_debug_item,
            &check_updates_item,
            &sep,
            &quit_item,
        ])
        .build()?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Recorder — Ready")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW_BAR => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
            MENU_OPEN_EDITOR => {
                let _ = app.emit("recorder://open-editor", ());
            }
            MENU_TOGGLE_RECORD => {
                let _ = app.emit("recorder://hotkey-toggle", ());
            }
            MENU_TOGGLE_PAUSE => {
                let _ = app.emit("recorder://tray-toggle-pause", ());
            }
            MENU_TOGGLE_DEBUG_STATS => {
                let _ = app.emit("recorder://toggle-debug-stats", ());
            }
            MENU_CHECK_UPDATES => {
                let _ = app.emit("recorder://check-updates", ());
            }
            MENU_QUIT => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(pill) = app.get_webview_window("recording-pill") {
                    if pill.is_visible().unwrap_or(false) {
                        let _ = pill.set_focus();
                        return;
                    }
                }
                if let Some(win) = app.get_webview_window("main") {
                    if win.is_visible().unwrap_or(false) {
                        let _ = win.hide();
                    } else {
                        let _ = win.show();
                        let _ = win.unminimize();
                        let _ = win.set_focus();
                    }
                }
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let tray = builder.build(app)?;
    Ok(TrayHandles {
        tray,
        toggle_record_item,
        toggle_pause_item,
    })
}

pub fn sync_tray_state<R: Runtime>(
    handles: &TrayHandles<R>,
    phase: RecordingPhase,
    hotkey_label: &str,
) {
    match phase {
        RecordingPhase::Idle => {
            let _ = handles.tray.set_tooltip(Some("Recorder — Ready"));
            let _ = handles
                .toggle_record_item
                .set_text(format!("Start Recording ({hotkey_label})"));
            let _ = handles.toggle_pause_item.set_text("Pause Recording");
            let _ = handles.toggle_pause_item.set_enabled(false);
        }
        RecordingPhase::Recording => {
            let _ = handles.tray.set_tooltip(Some("Recorder — Recording"));
            let _ = handles
                .toggle_record_item
                .set_text(format!("Stop Recording ({hotkey_label})"));
            let _ = handles.toggle_pause_item.set_text("Pause Recording");
            let _ = handles.toggle_pause_item.set_enabled(true);
        }
        RecordingPhase::Paused => {
            let _ = handles.tray.set_tooltip(Some("Recorder — Paused"));
            let _ = handles
                .toggle_record_item
                .set_text(format!("Stop Recording ({hotkey_label})"));
            let _ = handles.toggle_pause_item.set_text("Resume Recording");
            let _ = handles.toggle_pause_item.set_enabled(true);
        }
    }
}
