pub mod debug_viewer;
pub mod demux;
pub mod export_manager;
pub mod hotkey;
pub mod preflight;
pub mod project_store;
pub mod proxy;
pub mod session;
pub mod tray;

use capture_win::{
    enumerate_audio_devices, enumerate_displays, enumerate_windows, get_window_display_affinity,
    inspect_window_security, is_current_process_elevated, monitor_for_single_monitor_region,
    set_window_exclude_from_capture, AudioCaptureKind, AudioDeviceInfo, DisplayInfo, RectPx,
    WindowInfo, DISPLAY_AFFINITY_EXCLUDE_FROM_CAPTURE,
};
use encode::{
    default_profile_cache_path, probe_or_load_profile, EncoderCapabilityProfile, ProbeOptions,
    QualityMode,
};
use hotkey::{default_settings_path, parse_hotkey, AppSettings, GlobalHotkeyManager};
use preflight::{build_preflight_report, query_available_disk_bytes, PreflightReport};
use serde::{Deserialize, Serialize};
use session::{
    CompletedRecording, RecordingManager, RecordingPhase, RecordingStatusPayload,
    StartRecordingRequest, StartTargetRequest,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Emitter, Listener, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_updater::UpdaterExt;

#[cfg(target_os = "windows")]
const ACRYLIC_DARK_TINT: (u8, u8, u8, u8) = (18, 18, 20, 215);

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const REGION_OVERLAY_LABEL: &str = "region-overlay";
pub const RECORDING_PILL_LABEL: &str = "recording-pill";
pub const DEBUG_VIEWER_LABEL: &str = "debug-viewer";
pub const EDITOR_WINDOW_LABEL: &str = "editor";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VibrancyMode {
    Mica,
    Acrylic,
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureSourcesSnapshot {
    pub displays: Vec<DisplayInfo>,
    pub windows: Vec<WindowInfo>,
    pub mic_devices: Vec<AudioDeviceInfo>,
    pub system_devices: Vec<AudioDeviceInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EncoderProfileSummary {
    pub ready: bool,
    pub best_standard_backend: Option<String>,
    pub best_standard_fps_1080p: Option<f64>,
    pub pristine_available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsResponse {
    pub settings: AppSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FirstRunGuidance {
    pub mic_device_count: usize,
    pub is_elevated: bool,
    pub ffmpeg_ready: bool,
    pub updater_configured: bool,
    pub license_spdx: String,
    pub app_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateCheckResult {
    pub configured: bool,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreflightRequest {
    pub target: StartTargetRequest,
    pub fps_cap: Option<f64>,
    pub record_mic: bool,
    pub record_system: bool,
    #[serde(default)]
    pub quality_mode: QualityMode,
}

struct AppState {
    vibrancy: VibrancyMode,
    settings_path: PathBuf,
    settings: Mutex<AppSettings>,
    hotkey: Mutex<Option<GlobalHotkeyManager>>,
    hotkey_error: Mutex<Option<String>>,
    encoder_profile: Arc<Mutex<Option<EncoderCapabilityProfile>>>,
    recorder: RecordingManager,
    media_registry: Arc<debug_viewer::MediaRegistry>,
    proxy_manager: Arc<proxy::ProxyManager>,
    export_manager: Arc<export_manager::ExportManager>,
    tray: Mutex<Option<tray::TrayHandles<tauri::Wry>>>,
}

fn select_vibrancy<E1, E2>(
    try_mica: impl FnOnce() -> Result<(), E1>,
    try_acrylic: impl FnOnce() -> Result<(), E2>,
) -> VibrancyMode {
    if try_mica().is_ok() {
        VibrancyMode::Mica
    } else if try_acrylic().is_ok() {
        VibrancyMode::Acrylic
    } else {
        VibrancyMode::None
    }
}

#[cfg(target_os = "windows")]
fn apply_window_vibrancy(window: &WebviewWindow) -> VibrancyMode {
    select_vibrancy(
        || window_vibrancy::apply_mica(window, Some(true)),
        || window_vibrancy::apply_acrylic(window, Some(ACRYLIC_DARK_TINT)),
    )
}

#[cfg(not(target_os = "windows"))]
fn apply_window_vibrancy(_window: &WebviewWindow) -> VibrancyMode {
    VibrancyMode::None
}

#[cfg(target_os = "windows")]
fn apply_capture_exclusion(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = window
        .hwnd()
        .map_err(|e| format!("failed to read window HWND: {e}"))?;
    let raw = hwnd.0 as isize;
    set_window_exclude_from_capture(raw, true)?;
    let actual = get_window_display_affinity(raw)?;
    if actual != DISPLAY_AFFINITY_EXCLUDE_FROM_CAPTURE {
        return Err(format!(
            "WDA_EXCLUDEFROMCAPTURE verification mismatch: got 0x{actual:X}"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn apply_capture_exclusion(_window: &WebviewWindow) -> Result<(), String> {
    Ok(())
}

fn sync_tray(app: &AppHandle, state: &AppState, phase: RecordingPhase) {
    let hk = state
        .settings
        .lock()
        .map(|s| s.global_hotkey.clone())
        .unwrap_or_else(|_| hotkey::DEFAULT_HOTKEY.to_string());
    if let Ok(guard) = state.tray.lock() {
        if let Some(ref handles) = *guard {
            tray::sync_tray_state(handles, phase, &hk);
        }
    }
    let _ = app.emit("recorder://state-changed", state.recorder.status());
}

const PILL_WIDTH_COLLAPSED: f64 = 384.0;
const PILL_HEIGHT_COLLAPSED: f64 = 56.0;
const PILL_WIDTH_DEBUG: f64 = 468.0;
const PILL_HEIGHT_DEBUG: f64 = 96.0;

fn pill_logical_dimensions(show_debug_stats: bool) -> (f64, f64) {
    if show_debug_stats {
        (PILL_WIDTH_DEBUG, PILL_HEIGHT_DEBUG)
    } else {
        (PILL_WIDTH_COLLAPSED, PILL_HEIGHT_COLLAPSED)
    }
}

fn layout_recording_pill(pill: &WebviewWindow, show_debug_stats: bool) {
    let (logical_w, logical_h) = pill_logical_dimensions(show_debug_stats);
    if let Ok(displays) = enumerate_displays() {
        if let Some(primary) = displays.first() {
            let pill_w = (logical_w * primary.dpi_scale).round() as u32;
            let pill_h = (logical_h * primary.dpi_scale).round() as u32;
            let margin = (24.0 * primary.dpi_scale).round() as i32;
            let x =
                primary.work_area_px.x + ((primary.work_area_px.width as i32 - pill_w as i32) / 2);
            let y = primary.work_area_px.y + primary.work_area_px.height as i32
                - pill_h as i32
                - margin;
            let _ = pill.set_size(PhysicalSize::new(pill_w, pill_h));
            let _ = pill.set_position(PhysicalPosition::new(x, y));
            return;
        }
    }
    let _ = pill.set_size(tauri::LogicalSize::new(logical_w, logical_h));
}

fn show_recording_pill(app: &AppHandle, show_debug_stats: bool) -> Result<(), String> {
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.hide();
    }

    if let Some(existing) = app.get_webview_window(RECORDING_PILL_LABEL) {
        layout_recording_pill(&existing, show_debug_stats);
        apply_capture_exclusion(&existing)?;
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    let (init_w, init_h) = pill_logical_dimensions(show_debug_stats);
    let pill = WebviewWindowBuilder::new(
        app,
        RECORDING_PILL_LABEL,
        WebviewUrl::App("index.html?view=pill".into()),
    )
    .title("Recorder — Recording")
    .inner_size(init_w, init_h)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .shadow(false)
    .visible(false)
    .build()
    .map_err(|e| format!("failed to create recording pill window: {e}"))?;

    layout_recording_pill(&pill, show_debug_stats);
    let _ = apply_window_vibrancy(&pill);

    apply_capture_exclusion(&pill)?;
    let _ = pill.show();
    Ok(())
}

fn hide_recording_pill_and_restore_bar(app: &AppHandle) {
    if let Some(pill) = app.get_webview_window(RECORDING_PILL_LABEL) {
        let _ = pill.close();
    }
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.show();
        let _ = main_win.unminimize();
        let _ = main_win.set_focus();
    }
}

pub fn validate_reveal_folder_path(dir: &Path, recordings_root: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err("recording folder does not exist".to_string());
    }
    let canonical_dir = dir
        .canonicalize()
        .map_err(|e| format!("invalid folder path: {e}"))?;
    let has_manifest = canonical_dir.join("recording.json").is_file();
    let inside_root = recordings_root
        .canonicalize()
        .map(|root| canonical_dir.starts_with(root))
        .unwrap_or(false);
    if !has_manifest && !inside_root {
        return Err("refusing to open path outside recordings directory".to_string());
    }
    Ok(canonical_dir)
}

#[tauri::command]
fn health_check() -> &'static str {
    "ok"
}

#[tauri::command]
fn vibrancy_mode(state: tauri::State<'_, AppState>) -> VibrancyMode {
    state.vibrancy
}

#[tauri::command]
fn list_capture_sources() -> Result<CaptureSourcesSnapshot, String> {
    let displays = enumerate_displays()?;
    let windows = enumerate_windows().unwrap_or_default();
    let mic_devices = enumerate_audio_devices(AudioCaptureKind::Microphone).unwrap_or_default();
    let system_devices =
        enumerate_audio_devices(AudioCaptureKind::SystemLoopback).unwrap_or_default();
    Ok(CaptureSourcesSnapshot {
        displays,
        windows,
        mic_devices,
        system_devices,
    })
}

#[tauri::command]
fn get_encoder_profile(state: tauri::State<'_, AppState>) -> EncoderProfileSummary {
    let guard = state
        .encoder_profile
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        None => EncoderProfileSummary {
            ready: false,
            best_standard_backend: None,
            best_standard_fps_1080p: None,
            pristine_available: false,
        },
        Some(profile) => {
            let best = profile.best_standard();
            EncoderProfileSummary {
                ready: true,
                best_standard_backend: best.map(|b| b.backend.ffmpeg_name().to_string()),
                best_standard_fps_1080p: best.map(|b| b.measured_fps),
                pristine_available: profile.best_pristine().is_some(),
            }
        }
    }
}

#[tauri::command]
fn check_preflight(
    req: PreflightRequest,
    state: tauri::State<'_, AppState>,
) -> Result<PreflightReport, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    let free_bytes = query_available_disk_bytes(&recordings_dir).unwrap_or(u64::MAX);

    let displays = enumerate_displays().unwrap_or_default();
    let windows = if matches!(req.target, StartTargetRequest::Window { .. }) {
        enumerate_windows().unwrap_or_default()
    } else {
        Vec::new()
    };

    let (target_display, width, height, window_sec) = match &req.target {
        StartTargetRequest::Display { display_id } => {
            let d = displays
                .iter()
                .find(|d| d.id.eq_ignore_ascii_case(display_id))
                .or_else(|| displays.first());
            let (w, h) = d
                .map(|d| (d.bounds_px.width, d.bounds_px.height))
                .unwrap_or((1920, 1080));
            (d, w, h, None)
        }
        StartTargetRequest::Window { hwnd } => {
            let win = windows.iter().find(|w| w.hwnd == *hwnd);
            let d = win
                .and_then(|w| w.monitor_id.as_deref())
                .and_then(|mid| displays.iter().find(|d| d.id.eq_ignore_ascii_case(mid)))
                .or_else(|| displays.first());
            let (w, h) = win
                .map(|w| (w.bounds_px.width, w.bounds_px.height))
                .unwrap_or((1920, 1080));
            (d, w, h, Some(inspect_window_security(*hwnd)))
        }
        StartTargetRequest::Region { rect_px } => {
            let d =
                monitor_for_single_monitor_region(&displays, *rect_px).or_else(|| displays.first());
            (d, rect_px.width.max(16), rect_px.height.max(16), None)
        }
    };

    let native_fps = target_display
        .map(|d| d.refresh_hz.as_hz().max(60.0))
        .unwrap_or(60.0);
    let target_fps = req.fps_cap.unwrap_or(native_fps).max(1.0);

    let profile_guard = state
        .encoder_profile
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let report = build_preflight_report(
        free_bytes,
        width,
        height,
        target_fps,
        req.quality_mode,
        req.record_mic || req.record_system,
        target_display,
        window_sec,
        profile_guard.as_ref(),
    );
    Ok(report)
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> SettingsResponse {
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let hotkey_error = state.hotkey_error.lock().ok().and_then(|e| e.clone());
    SettingsResponse {
        settings,
        hotkey_error,
    }
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    next: AppSettings,
    state: tauri::State<'_, AppState>,
) -> Result<SettingsResponse, String> {
    let clean = next.sanitize()?;
    let spec = parse_hotkey(&clean.global_hotkey)?;

    let hotkey_res = {
        let mut hk_guard = state
            .hotkey
            .lock()
            .map_err(|_| "hotkey lock poisoned".to_string())?;
        if let Some(ref mgr) = *hk_guard {
            mgr.rebind(spec)
        } else {
            let app_c = app.clone();
            match GlobalHotkeyManager::start(spec, move || {
                let _ = app_c.emit("recorder://hotkey-toggle", ());
            }) {
                Ok(mgr) => {
                    *hk_guard = Some(mgr);
                    Ok(())
                }
                Err(err) => Err(err),
            }
        }
    };

    if let Err(err) = hotkey_res {
        if let Ok(mut e) = state.hotkey_error.lock() {
            *e = Some(err.clone());
        }
        return Err(err);
    }

    if let Ok(mut e) = state.hotkey_error.lock() {
        *e = None;
    }

    clean.save(&state.settings_path)?;
    if let Ok(mut guard) = state.settings.lock() {
        *guard = clean.clone();
    }
    sync_tray(&app, &state, state.recorder.phase());

    Ok(SettingsResponse {
        settings: clean,
        hotkey_error: None,
    })
}

#[tauri::command]
fn open_region_overlay(app: AppHandle, display_id: Option<String>) -> Result<(), String> {
    let displays = enumerate_displays()?;
    let display = display_id
        .as_deref()
        .and_then(|id| displays.iter().find(|d| d.id.eq_ignore_ascii_case(id)))
        .or_else(|| displays.first())
        .ok_or_else(|| "no active display found for region selection".to_string())?;

    if let Some(existing) = app.get_webview_window(REGION_OVERLAY_LABEL) {
        let _ = existing.close();
    }
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.hide();
    }

    let b = display.bounds_px;
    let url = format!(
        "index.html?view=region&x={}&y={}&w={}&h={}&dpi={:.4}",
        b.x, b.y, b.width, b.height, display.dpi_scale
    );

    let overlay =
        WebviewWindowBuilder::new(&app, REGION_OVERLAY_LABEL, WebviewUrl::App(url.into()))
            .title("Select Capture Region")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .build()
            .map_err(|e| format!("failed to open region overlay: {e}"))?;

    let _ = overlay.set_position(PhysicalPosition::new(b.x, b.y));
    let _ = overlay.set_size(PhysicalSize::new(b.width, b.height));
    let _ = apply_capture_exclusion(&overlay);
    let _ = overlay.show();
    let _ = overlay.set_focus();
    Ok(())
}

#[tauri::command]
fn confirm_region_selection(app: AppHandle, rect_px: RectPx) -> Result<(), String> {
    if let Some(overlay) = app.get_webview_window(REGION_OVERLAY_LABEL) {
        let _ = overlay.close();
    }
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.show();
        let _ = main_win.unminimize();
        let _ = main_win.set_focus();
    }
    let _ = app.emit("recorder://region-selected", Some(rect_px));
    Ok(())
}

#[tauri::command]
fn cancel_region_selection(app: AppHandle) -> Result<(), String> {
    if let Some(overlay) = app.get_webview_window(REGION_OVERLAY_LABEL) {
        let _ = overlay.close();
    }
    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main_win.show();
        let _ = main_win.unminimize();
        let _ = main_win.set_focus();
    }
    let _ = app.emit("recorder://region-selected", None::<RectPx>);
    Ok(())
}

#[tauri::command]
fn start_recording(
    app: AppHandle,
    req: StartRecordingRequest,
    state: tauri::State<'_, AppState>,
) -> Result<RecordingStatusPayload, String> {
    let (recordings_dir, show_debug_stats) = state
        .settings
        .lock()
        .map(|s| (PathBuf::from(&s.recordings_dir), s.show_debug_stats))
        .unwrap_or_else(|_| (hotkey::default_recordings_dir(), false));

    show_recording_pill(&app, show_debug_stats)?;

    match state.recorder.start(req, &recordings_dir) {
        Ok(status) => {
            sync_tray(&app, &state, status.phase);
            Ok(status)
        }
        Err(err) => {
            hide_recording_pill_and_restore_bar(&app);
            sync_tray(&app, &state, RecordingPhase::Idle);
            Err(err)
        }
    }
}

#[tauri::command]
fn pause_recording(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<RecordingStatusPayload, String> {
    let status = state.recorder.pause()?;
    sync_tray(&app, &state, status.phase);
    Ok(status)
}

#[tauri::command]
fn resume_recording(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<RecordingStatusPayload, String> {
    let status = state.recorder.resume()?;
    sync_tray(&app, &state, status.phase);
    Ok(status)
}

#[tauri::command]
fn stop_recording(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<CompletedRecording, String> {
    let res = state.recorder.stop();
    hide_recording_pill_and_restore_bar(&app);
    sync_tray(&app, &state, RecordingPhase::Idle);
    if let Ok(ref completed) = res {
        let _ = app.emit("recorder://recording-completed", completed);
        let _ = open_editor_window(app.clone(), Some(completed.folder.clone()));
    }
    res
}

#[tauri::command]
fn get_recording_status(state: tauri::State<'_, AppState>) -> RecordingStatusPayload {
    state.recorder.status()
}

#[tauri::command]
fn set_debug_stats_overlay(
    app: AppHandle,
    visible: bool,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let updated = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        guard.show_debug_stats = visible;
        guard.clone()
    };
    let _ = updated.save(&state.settings_path);
    if let Some(pill) = app.get_webview_window(RECORDING_PILL_LABEL) {
        layout_recording_pill(&pill, visible);
        let _ = apply_capture_exclusion(&pill);
    }
    let _ = app.emit("recorder://debug-stats-changed", visible);
    Ok(visible)
}

#[tauri::command]
fn list_recordings(state: tauri::State<'_, AppState>) -> Vec<debug_viewer::RecordingFolderSummary> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    debug_viewer::list_recent_recordings(&recordings_dir, 30)
}

#[tauri::command]
fn load_telemetry_debug_session(
    folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<debug_viewer::TelemetryDebugSession, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    debug_viewer::load_debug_session(Path::new(&folder), &recordings_dir, &state.media_registry)
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

#[tauri::command]
fn open_telemetry_debug_viewer(app: AppHandle, folder: Option<String>) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(DEBUG_VIEWER_LABEL) {
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        if let Some(path) = folder {
            let _ = app.emit("recorder://debug-viewer-open-folder", path);
        }
        return Ok(());
    }

    let url = match folder {
        Some(path) if !path.trim().is_empty() => format!(
            "index.html?view=debug-viewer&folder={}",
            percent_encode_query(path.trim())
        ),
        _ => "index.html?view=debug-viewer".to_string(),
    };

    let viewer = WebviewWindowBuilder::new(&app, DEBUG_VIEWER_LABEL, WebviewUrl::App(url.into()))
        .title("Recorder — Telemetry Debug Viewer")
        .inner_size(1160.0, 760.0)
        .min_inner_size(820.0, 560.0)
        .center()
        .decorations(true)
        .resizable(true)
        .visible(true)
        .build()
        .map_err(|e| format!("failed to open telemetry debug viewer: {e}"))?;

    let _ = apply_window_vibrancy(&viewer);
    let _ = viewer.set_focus();
    Ok(())
}

#[tauri::command]
fn list_projects(state: tauri::State<'_, AppState>) -> Vec<project_store::ProjectSummary> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    project_store::list_projects(&recordings_dir, 30)
}

#[tauri::command]
fn load_editor_project(
    recording_folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<project_store::EditorProjectWorkspace, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    project_store::open_or_create_project(
        Path::new(&recording_folder),
        &recordings_dir,
        &state.media_registry,
    )
}

#[tauri::command]
fn save_editor_project(
    project_path: String,
    project: telemetry_format::ProjectFile,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    project_store::save_project_file(Path::new(&project_path), &project, &recordings_dir)
}

#[tauri::command]
fn open_editor_window(app: AppHandle, recording_folder: Option<String>) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(EDITOR_WINDOW_LABEL) {
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        if let Some(path) = recording_folder {
            let _ = app.emit("recorder://editor-open-recording", path);
        }
        return Ok(());
    }

    let url = match recording_folder {
        Some(path) if !path.trim().is_empty() => format!(
            "index.html?view=editor&folder={}",
            percent_encode_query(path.trim())
        ),
        _ => "index.html?view=editor".to_string(),
    };

    let editor = WebviewWindowBuilder::new(&app, EDITOR_WINDOW_LABEL, WebviewUrl::App(url.into()))
        .title("Recorder — Editor")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .decorations(true)
        .resizable(true)
        .visible(true)
        .build()
        .map_err(|e| format!("failed to open editor window: {e}"))?;

    let _ = apply_window_vibrancy(&editor);
    let _ = editor.set_focus();
    Ok(())
}

#[tauri::command]
fn load_preview_index(
    recording_folder: String,
    use_proxy: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<debug_viewer::PreviewIndexPayload, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    debug_viewer::load_preview_index(
        Path::new(&recording_folder),
        &recordings_dir,
        use_proxy.unwrap_or(false),
        &state.media_registry,
        &state.proxy_manager,
    )
}

#[tauri::command]
fn ensure_preview_proxy(
    app: AppHandle,
    recording_folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<proxy::ProxyStatus, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    let app_clone = app.clone();
    state.proxy_manager.ensure_background(
        Path::new(&recording_folder),
        &recordings_dir,
        move |ev| {
            let _ = app_clone.emit("recorder://proxy-status", ev);
        },
    )
}

#[tauri::command]
fn get_preview_proxy_status(
    recording_folder: String,
    state: tauri::State<'_, AppState>,
) -> proxy::ProxyStatus {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    state
        .proxy_manager
        .status(Path::new(&recording_folder), &recordings_dir)
}

#[tauri::command]
fn register_background_image(
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    debug_viewer::register_background_image_file(Path::new(&path), &state.media_registry)
}

#[tauri::command]
fn start_export(
    app: AppHandle,
    req: export_manager::StartExportRequest,
    state: tauri::State<'_, AppState>,
) -> Result<export_manager::ExportJobStatus, String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    let app_clone = app.clone();
    state
        .export_manager
        .start(req, &recordings_dir, move |status| {
            let _ = app_clone.emit("recorder://export-status", status);
        })
}

#[tauri::command]
fn cancel_export(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<export_manager::ExportJobStatus, String> {
    let app_clone = app.clone();
    state.export_manager.cancel(move |status| {
        let _ = app_clone.emit("recorder://export-status", status);
    })
}

#[tauri::command]
fn get_export_status(state: tauri::State<'_, AppState>) -> export_manager::ExportJobStatus {
    state.export_manager.status()
}

#[tauri::command]
fn reveal_export_output(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    let valid = state
        .export_manager
        .validate_reveal_path(Path::new(&path), &recordings_dir)?;
    #[cfg(target_os = "windows")]
    {
        let display_path = export_manager::format_path_for_explorer(&valid);
        let mut cmd = std::process::Command::new("explorer.exe");
        if valid.is_file() {
            cmd.arg(format!("/select,{display_path}"));
        } else {
            cmd.arg(&display_path);
        }
        cmd.spawn()
            .map_err(|e| format!("failed to launch Explorer: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = valid;
    }
    Ok(())
}

fn updater_pubkey_configured(config: &tauri::Config) -> bool {
    config
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .is_some_and(|key| !key.trim().is_empty())
}

fn build_first_run_guidance(updater_configured: bool) -> FirstRunGuidance {
    let mic_device_count = enumerate_audio_devices(AudioCaptureKind::Microphone)
        .map(|d| d.len())
        .unwrap_or(0);
    #[cfg(target_os = "windows")]
    let ffmpeg_ready = encode::discover_ffmpeg_bin_dir().is_ok();
    #[cfg(not(target_os = "windows"))]
    let ffmpeg_ready = true;

    FirstRunGuidance {
        mic_device_count,
        is_elevated: is_current_process_elevated(),
        ffmpeg_ready,
        updater_configured,
        license_spdx: "GPL-3.0-only".to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[tauri::command]
fn get_first_run_guidance(app: AppHandle) -> FirstRunGuidance {
    build_first_run_guidance(updater_pubkey_configured(app.config()))
}

#[tauri::command]
fn dismiss_first_run_guidance(state: tauri::State<'_, AppState>) -> Result<AppSettings, String> {
    let updated = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        guard.first_run_completed = true;
        guard.clone()
    };
    updated.save(&state.settings_path)?;
    Ok(updated)
}

#[tauri::command]
fn open_windows_mic_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:privacy-microphone")
            .spawn()
            .map_err(|e| format!("failed to open Windows Microphone settings: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Result<UpdateCheckResult, String> {
    if !updater_pubkey_configured(app.config()) {
        return Ok(UpdateCheckResult {
            configured: false,
            available: false,
            version: None,
            message: "Auto-updater signing key is configured on official signed releases."
                .to_string(),
        });
    }
    let updater = app
        .updater()
        .map_err(|e| format!("failed to initialize updater: {e}"))?;
    match updater.check().await {
        Ok(Some(update)) => Ok(UpdateCheckResult {
            configured: true,
            available: true,
            version: Some(update.version.clone()),
            message: format!("Recorder {} is available.", update.version),
        }),
        Ok(None) => Ok(UpdateCheckResult {
            configured: true,
            available: false,
            version: None,
            message: format!("Recorder {} is up to date.", env!("CARGO_PKG_VERSION")),
        }),
        Err(err) => Err(format!("update check failed: {err}")),
    }
}

#[tauri::command]
fn reveal_recording_folder(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let recordings_dir = state
        .settings
        .lock()
        .map(|s| PathBuf::from(&s.recordings_dir))
        .unwrap_or_else(|_| hotkey::default_recordings_dir());
    let valid = validate_reveal_folder_path(Path::new(&path), &recordings_dir)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&valid)
            .spawn()
            .map_err(|e| format!("failed to launch Explorer: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = valid;
    }
    Ok(())
}

pub fn run() {
    let media_registry = Arc::new(debug_viewer::MediaRegistry::default());
    let media_for_protocol = Arc::clone(&media_registry);

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_uri_scheme_protocol("recorder-media", move |_ctx, request| {
            debug_viewer::handle_media_request(&media_for_protocol, &request)
        })
        .setup(move |app| {
            let mode = app
                .get_webview_window(MAIN_WINDOW_LABEL)
                .map(|win| apply_window_vibrancy(&win))
                .unwrap_or(VibrancyMode::None);

            let settings_path = default_settings_path();
            let settings = AppSettings::load(&settings_path);

            let handle = app.handle().clone();
            let (hotkey_mgr, hotkey_err) = match parse_hotkey(&settings.global_hotkey) {
                Ok(spec) => {
                    let h = handle.clone();
                    match GlobalHotkeyManager::start(spec, move || {
                        let _ = h.emit("recorder://hotkey-toggle", ());
                    }) {
                        Ok(mgr) => (Some(mgr), None),
                        Err(err) => (None, Some(err)),
                    }
                }
                Err(err) => (None, Some(err)),
            };

            let tray_handles = tray::build_tray(&handle, &settings.global_hotkey).ok();
            let editor_handle = handle.clone();
            app.listen("recorder://open-editor", move |_| {
                let _ = open_editor_window(editor_handle.clone(), None);
            });

            let encoder_profile = Arc::new(Mutex::new(None::<EncoderCapabilityProfile>));
            let profile_slot = Arc::clone(&encoder_profile);
            let app_for_probe = handle.clone();
            std::thread::Builder::new()
                .name("recorder-encoder-probe".to_string())
                .spawn(move || {
                    let cache_path = default_profile_cache_path();
                    let opts = ProbeOptions {
                        stop_after_first_hw_standard: true,
                        ..ProbeOptions::default()
                    };
                    if let Ok(profile) = probe_or_load_profile(&cache_path, opts) {
                        if let Ok(mut guard) = profile_slot.lock() {
                            *guard = Some(profile);
                        }
                        let _ = app_for_probe.emit("recorder://encoder-profile-ready", ());
                    }
                })
                .ok();

            app.manage(AppState {
                vibrancy: mode,
                settings_path,
                settings: Mutex::new(settings),
                hotkey: Mutex::new(hotkey_mgr),
                hotkey_error: Mutex::new(hotkey_err),
                encoder_profile,
                recorder: RecordingManager::new(),
                media_registry,
                proxy_manager: Arc::new(proxy::ProxyManager::default()),
                export_manager: Arc::new(export_manager::ExportManager::default()),
                tray: Mutex::new(tray_handles),
            });

            if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                let win_clone = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            health_check,
            vibrancy_mode,
            list_capture_sources,
            get_encoder_profile,
            check_preflight,
            get_settings,
            update_settings,
            open_region_overlay,
            confirm_region_selection,
            cancel_region_selection,
            start_recording,
            pause_recording,
            resume_recording,
            stop_recording,
            get_recording_status,
            set_debug_stats_overlay,
            list_recordings,
            load_telemetry_debug_session,
            open_telemetry_debug_viewer,
            list_projects,
            load_editor_project,
            save_editor_project,
            open_editor_window,
            load_preview_index,
            ensure_preview_proxy,
            get_preview_proxy_status,
            register_background_image,
            start_export,
            cancel_export,
            get_export_status,
            reveal_export_output,
            reveal_recording_folder,
            get_first_run_guidance,
            dismiss_first_run_guidance,
            open_windows_mic_settings,
            check_for_updates,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Recorder");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_check_returns_ok() {
        assert_eq!(health_check(), "ok");
    }

    #[test]
    fn vibrancy_prefers_mica_then_acrylic_then_none() {
        assert_eq!(
            select_vibrancy(|| Ok::<(), &str>(()), || Ok::<(), &str>(())),
            VibrancyMode::Mica
        );
        assert_eq!(
            select_vibrancy(|| Err("win10"), || Ok::<(), &str>(())),
            VibrancyMode::Acrylic
        );
        assert_eq!(
            select_vibrancy(|| Err("win10"), || Err("unsupported")),
            VibrancyMode::None
        );
    }

    #[test]
    fn windows_manifest_declares_per_monitor_dpi_aware_v2() {
        let manifest = include_str!("../windows-app-manifest.xml");
        assert!(manifest.contains("Microsoft.Windows.Common-Controls"));
        assert!(manifest.contains("true/pm"));
        assert!(manifest.contains("PerMonitorV2"));
    }

    #[test]
    fn reveal_folder_validation_rejects_outside_paths_and_accepts_manifest_dirs() {
        let base =
            std::env::temp_dir().join(format!("recorder_reveal_test_{}", std::process::id()));
        let rec_dir = base.join("rec_2026-12-04_120000");
        let outside = std::env::temp_dir();
        std::fs::create_dir_all(&rec_dir).expect("create rec_dir");
        std::fs::write(rec_dir.join("recording.json"), "{}").expect("write manifest");

        assert!(validate_reveal_folder_path(&rec_dir, &base).is_ok());
        assert!(validate_reveal_folder_path(&outside, &base).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tauri_bundle_config_enforces_nsis_msi_gpl_notices_signing_and_updater() {
        let raw = include_str!("../tauri.conf.json");
        let cfg: serde_json::Value = serde_json::from_str(raw).expect("parse tauri.conf.json");

        let bundle = cfg.get("bundle").expect("bundle section");
        assert_eq!(
            bundle.get("license").and_then(|v| v.as_str()),
            Some("GPL-3.0-only")
        );
        let targets: Vec<&str> = bundle
            .get("targets")
            .and_then(|v| v.as_array())
            .expect("bundle.targets array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(targets.contains(&"nsis"), "must configure NSIS installer");
        assert!(targets.contains(&"msi"), "must configure MSI installer");

        let resources = bundle
            .get("resources")
            .and_then(|v| v.as_object())
            .expect("bundle.resources object");
        for required_dst in [
            "ffmpeg/bin/avcodec-62.dll",
            "ffmpeg/bin/avformat-62.dll",
            "ffmpeg/bin/avutil-60.dll",
            "ffmpeg/bin/swresample-6.dll",
            "ffmpeg/bin/swscale-9.dll",
            "ffmpeg/bin/avfilter-11.dll",
            "ffmpeg/bin/avdevice-62.dll",
            "ffmpeg/bin/ffmpeg.exe",
            "licenses/LICENSE-GPL-3.0.txt",
            "licenses/THIRD_PARTY_NOTICES.md",
            "licenses/SOURCE_OFFER.txt",
            "licenses/FFMPEG-LICENSE.txt",
            "licenses/FFMPEG-README.txt",
        ] {
            assert!(
                resources.values().any(|v| v.as_str() == Some(required_dst)),
                "missing bundled resource destination: {required_dst}"
            );
        }

        let windows = bundle.get("windows").expect("bundle.windows");
        assert_eq!(
            windows.get("digestAlgorithm").and_then(|v| v.as_str()),
            Some("sha256")
        );
        assert!(
            windows
                .get("signCommand")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.contains("sign-windows.ps1") && s.contains("%1")),
            "must wire sign-windows.ps1 hook"
        );
        assert_eq!(
            windows
                .pointer("/nsis/installMode")
                .and_then(|v| v.as_str()),
            Some("currentUser")
        );
        assert!(
            windows
                .pointer("/wix/upgradeCode")
                .and_then(|v| v.as_str())
                .is_some_and(|u| u.len() == 36),
            "must pin stable WiX upgradeCode GUID"
        );

        let updater = cfg.pointer("/plugins/updater").expect("plugins.updater");
        assert_eq!(
            updater
                .get("requireSignedVersion")
                .and_then(|v| v.as_bool()),
            Some(true)
        );
        let endpoints = updater
            .get("endpoints")
            .and_then(|v| v.as_array())
            .expect("updater endpoints");
        assert!(
            endpoints
                .iter()
                .all(|e| e.as_str().is_some_and(|u| u.starts_with("https://"))),
            "all updater endpoints must use HTTPS"
        );

        let app_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        for rel in [
            "../../LICENSE",
            "../../THIRD_PARTY_NOTICES.md",
            "../../SOURCE_OFFER.txt",
            "../../tools/sign-windows.ps1",
        ] {
            assert!(
                app_dir.join(rel).is_file(),
                "referenced compliance/signing file missing: {rel}"
            );
        }
    }

    #[test]
    fn first_run_guidance_reports_gpl_license_and_version() {
        let guidance = build_first_run_guidance(false);
        assert_eq!(guidance.license_spdx, "GPL-3.0-only");
        assert_eq!(guidance.app_version, env!("CARGO_PKG_VERSION"));
        assert!(!guidance.updater_configured);
    }
}
