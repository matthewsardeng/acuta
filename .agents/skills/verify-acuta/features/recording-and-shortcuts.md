# Recording Engine & Global Shortcuts

## Sub-features
- Start/Stop recording via Record button, System Tray, and Rust-backed global hotkey (default `Ctrl+Shift+R`, rebindable).
- Pause/Resume recording via Recording Pill, System Tray, and Rust-backed global hotkey (default `Ctrl+Shift+P`).
- Persisted `CapturePreferences` (`target`, `fps_cap`, `record_mic`, `record_system`) synced to `settings.json` so global shortcuts work reliably when the Capture Bar is focused, minimized, or hidden.
- Recording Pill excluded from capture (`WDA_EXCLUDEFROMCAPTURE` = `0x11`).
- Real hardware/fallback video encoding + telemetry + graceful non-fatal audio fallback (`DualAudioRecorder::start_best_effort`, surfacing warnings without aborting video).
- Saved recording folder with playable non-black `screen.mp4`, `recording.json`, and `telemetry.bin`, auto-opening in the Editor after Stop.

## How to get to it (user POV)
1. Open Acuta, choose Display/Window/Region, press Record (or Start/Stop global hotkey even when minimized).
2. Observe the compact floating Recording Pill appear and count elapsed time.
3. Click Pause then Resume (or press Pause/Resume global hotkey), then click Stop (or press Start/Stop global hotkey).
4. Verify a recording folder is saved under `%USERPROFILE%\Videos\Acuta` with playable `screen.mp4` and opens cleanly in the Editor.

## Driving it with verify-acuta
```powershell
node tools/verify-acuta.mjs --feature recording-and-shortcuts
```
Drives Record → WDA `0x11` check → Pause/Resume/Stop → `ffprobe` & `ffmpeg signalstats` non-black pixel check → Editor auto-open check → external Win32 `RegisterHotKey` kernel ownership probe (`ERROR_HOTKEY_ALREADY_REGISTERED` = `1409`) → minimized Capture Bar Start/Pause/Resume/Stop hotkey transitions (`SendInput`, or `PostThreadMessageW(WM_HOTKEY)` to `recorder-hotkey` when Windows UIPI blocks `SendInput`).

## Gotchas
- **Tauri v2 Windows command rule:** Any `#[tauri::command]` calling `WebviewWindowBuilder::build()` (`start_recording`, `stop_recording`, `open_region_overlay`, `open_editor_window`, `open_telemetry_debug_viewer`) MUST be `async fn` + `tauri::async_runtime::spawn_blocking`; synchronous commands run on the Win32 main thread and deadlock WebView2 creation.
- **Hotkey conflicts:** `GlobalHotkeyManager` registers Start/Stop and Pause/Resume independently and keeps the message loop alive on partial conflict so rebinding always works; conflicts surface in `SettingsResponse.hotkey_error`.
- **Non-fatal audio:** Missing/denied mic or speaker devices record warnings into `RecordingStatusPayload.warnings` / `CompletedRecording.warnings` rather than aborting video capture.
