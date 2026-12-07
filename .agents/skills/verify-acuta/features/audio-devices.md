# Mic & Speaker Device Selection + Settings Popover

## Sub-features
- Split Microphone control: quick mute/unmute toggle + chevron device-picker popover listing real WASAPI capture devices with Default badge and live refresh.
- Split Speaker / System Audio control: quick mute/unmute toggle + chevron device-picker popover listing real WASAPI render/loopback devices with Default badge and live refresh.
- Selected `mic_device_id` and `system_device_id` persisted in `settings.json` (`AppSettings`) and passed into `StartRecordingRequest` -> `DualAudioConfig` (and global-hotkey recordings).
- Compact Capture Bar layout `[Display | Window | Region] | [Mic ▾] [Speaker ▾] | [FPS ▾] [Record] | [⚙] [Editor] [—] [×]` with `⚙` Settings popover holding Countdown (`0s/3s/5s`), Quality (`Standard`/`Pristine`), and Start/Stop + Pause/Resume shortcut editors.
- Graceful fallback with visible notice when no mic/speaker is present or a selected device disconnects.

## How to get to it (user POV)
1. Click the Microphone chevron (`Select microphone`) on the Capture Bar to view real WASAPI microphones and pick one; click the mic icon to mute/unmute.
2. Click the Speaker chevron (`Select speaker`) to pick the system audio output device; click the speaker icon to mute/unmute.
3. Click `⚙` (`Capture settings`) to configure Countdown (`0s/3s/5s`), Quality (`Standard`/`Pristine`), or rebind Start/Stop and Pause/Resume global hotkeys.
4. Start a recording and confirm the chosen devices are used in `recording.json` (and persist in `settings.json` across restarts).

## Driving it with verify-acuta
```powershell
node tools/verify-acuta.mjs --feature audio-devices
```
Locates both split audio mute + device picker triggers, `Capture settings`, and `Open Editor` via ARIA labels, opens each device popover (capturing `audio-mic-popover-webview.png` and `audio-speaker-popover-webview.png`), selects real WASAPI devices and verifies persistence in `get_settings`, opens `⚙` Settings (capturing `settings-popover-webview.png`) and verifies Countdown/Quality/Hotkey controls, runs a real short recording (capturing `recording-pill-webview.png`) and verifies `recording.json` records `drift_diagnostics.device_name` matching the selected real WASAPI device names (then restores prior `settings.json`).

## Gotchas
- `update_settings` only rebinds OS global hotkeys when `global_hotkey` or `pause_hotkey` actually change, so selecting audio devices or countdown never flickers or fails on an unrelated hotkey conflict.
- When no active WASAPI devices are present, the device popover renders `.popover-empty` rather than a synthetic fallback item.
