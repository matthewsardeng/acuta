# Recorder — User Guide

This guide covers installing, recording, editing, and exporting with **Recorder** on Windows. For exact keybindings, see [Keyboard Shortcuts](./KEYBOARD_SHORTCUTS.md). For OS constraints and codec diagnostics, see [Troubleshooting](./TROUBLESHOOTING.md).

---

## 1. Installation & Updates

Recorder ships as Windows x64 **NSIS** (per-user `currentUser` installer) and **WiX MSI** packages.

- **WebView2 Runtime:** Both installers bundle the silent WebView2 bootstrapper so the UI runtime is installed automatically if absent.
- **Bundled Media & License Files:** Each installation includes the vendored FFmpeg 8.0.1 GPL shared libraries (`ffmpeg/bin/`) and full GPL-3.0 compliance notices (`licenses/`).
- **Checking for Updates:** Right-click the Recorder system tray icon and choose **Check for Updates…**. Official signed releases verify update signatures (`requireSignedVersion: true`) before downloading and applying updates.

### First-Run Permissions & Guidance

On first launch, the floating Capture Bar displays a concise setup banner summarizing:

- **Microphone availability:** Shows detected microphone count and provides a **Mic Settings** button that opens Windows Microphone Privacy (`ms-settings:privacy-microphone`).
- **Elevated apps (UIPI):** Reminds you that recording cursor/click input over Administrator windows requires running Recorder as Administrator.
- **Privacy & License:** Confirms local-only operation and `GPL-3.0-only` licensing.

Select **Got it** to dismiss the banner permanently (persisted in `%LOCALAPPDATA%\Recorder\settings.json`).

---

## 2. Recording Workflow

### System Tray

Recorder stays accessible from the Windows notification area:

- **Left-click tray icon:** Toggles the floating Capture Bar (or focuses the Recording Pill if a recording is active).
- **Right-click tray menu:**
  - **Show Capture Bar**
  - **Start Recording (`<hotkey>`)** / **Stop Recording (`<hotkey>`)**
  - **Pause Recording** / **Resume Recording** (enabled during active recordings)
  - **Toggle Debug Stats Overlay**
  - **Check for Updates…**
  - **Quit Recorder**

### Floating Capture Bar

The Capture Bar lets you configure every capture parameter before pressing **Record**:

1. **Capture Source:**
   - **Display:** Captures a full monitor at its native physical resolution (Windows 11 uses borderless WGC; Windows 10 2004+ uses borderless DXGI Desktop Duplication).
   - **Window:** Captures a specific top-level window (Win11 borderless WGC; Win10 WGC with the OS yellow border).
   - **Region:** Opens the full-screen dimmed Region Selection Overlay to drag or keyboard-select a custom crop area on a single monitor (multi-monitor spanning regions are post-1.0). Selections snap to even physical dimensions (`>= 16×16` physical px; `>= 32×32` CSS px when resizing by keyboard).
2. **Audio Toggles:**
   - **Microphone:** Captures your default microphone via WASAPI shared mode into `audio_mic.opus`.
   - **System Audio:** Captures desktop audio via WASAPI loopback into `audio_system.opus`.
   - Both tracks are anchored to the same QPC clock as video frames and remain independently mixable in the editor.
3. **FPS Chip:** Defaults to your monitor's exact native refresh rate (e.g., `144 Hz`, `165 Hz`). If the startup hardware encoder probe determines your selection exceeds sustainable GPU throughput, the chip displays a warning dot and offers a one-click **Cap to N Hz** suggestion.
4. **Countdown Timer:** Cycles between `0s`, `3s`, and `5s` pre-record countdowns.
5. **Global Hotkey Chip:** Defaults to `Ctrl+Shift+R`. Click the chip and press a new chord (requires at least one modifier—`Ctrl`, `Alt`, `Shift`, or `Win`—plus `A–Z`, `0–9`, `F1–F12`, or `Space`) to rebind globally.
6. **Status Readout:** Below the bar, Recorder displays the active capture dimensions, lossless zoom headroom at 1080p (`Sharp up to N.Nx at 1080p`), free disk space, and any pre-flight notices (HDR SDR tone-mapping, elevated/DRM windows, low disk space, or encoder throughput).

### Active Recording Pill & Diagnostics

When recording starts, the Capture Bar collapses into the floating **Recording Pill**:

- **Invisible to Capture:** Excluded from recorded video via `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.
- **Timer & Segments:** Displays tabular elapsed time and a `Seg N` badge whenever you pause and resume (each active span is recorded cleanly in `recording.json`'s `segments[]`).
- **Stats (`Ctrl+Shift+D`):** Toggles the live diagnostics strip showing delivered VFR FPS, current and `p95` encode latency, dropped frame counts, active encoder backend, and flushed fMP4 fragment count.
- **Pause / Resume & Stop:** Pause/resume mid-session or stop to save and open the recording in the editor.

### Disk Safety & Crash Recovery

- **Pre-flight Disk Checks:** Warns when free space is below **2 GiB** or **10 minutes** estimated capacity, and blocks start (or stops gracefully mid-recording) below **512 MiB** or **2 minutes**.
- **Crash-Safe Storage:** Video writes as fragmented MP4 (`frag_keyframe+empty_moov`) with ~0.5 s keyframes, and `telemetry.bin` appends 1 Hz `Heartbeat` records. If power is lost or the process is terminated, all flushed fragments and completed telemetry records remain recoverable.

---

## 3. Storage Layout & Non-Destructive Projects

Recorder never modifies your raw recordings. By default, files are organized under `%USERPROFILE%\Videos\Recorder\`:

```text
%USERPROFILE%\Videos\Recorder\
├── rec_YYYY-MM-DD_HHMMSS\        # Immutable recording folder
│   ├── recording.json            # Manifest (clock, display/window, segments, media metadata)
│   ├── screen.mp4                # Native-resolution VFR fragmented MP4 (BT.709 limited)
│   ├── audio_system.opus         # Optional WASAPI loopback track
│   ├── audio_mic.opus            # Optional microphone track
│   ├── telemetry.bin             # Append-only "CTLM" 1 kHz pointer/cursor/focus log
│   └── cursors\                  # SHA-256 deduplicated raw cursor PNG bitmaps
├── projects\                     # Non-destructive *.project.json edit states
├── proxies\                      # Automatic H.264 preview proxies (e.g., for Pristine 4:4:4)
└── exports\                      # Final exported MP4, WebM, and GIF files
```

Application settings and the cached hardware encoder profile live in `%LOCALAPPDATA%\Recorder\settings.json` and `%LOCALAPPDATA%\Recorder\encoder_profile.json`.

---

## 4. Non-Destructive Editing

When you open a recording (from the post-recording **Open in Editor** action or the project dropdown in the Editor toolbar), Recorder loads the immutable recording folder and pairs it with a `*.project.json` file that autosaves after 600 ms of inactivity (or immediately with `Ctrl+S`) and supports full undo/redo (`Ctrl+Z` / `Ctrl+Y`).

### Editor Layout

- **Preview Canvas (Top):** Hardware-decoded WebCodecs + WebGPU preview sharing the exact same `motion-core` physics and WGSL compositor passes as native export.
- **Single-Row Timeline (Bottom):**
  - **Playhead & Scrubbing:** Click or drag the ruler/playhead, or navigate by keyboard.
  - **Trim In / Trim Out:** Drag the start/end handles (or press `[` / `]` at the playhead) to trim the clip.
  - **Non-Destructive Cuts:** Mark a range with `I` / `O` (or toggle Cut mode with `X`) and delete it (`X` or `Delete`). Playback and export seamlessly skip deleted gaps without shifting zoom segment source timestamps. Use **Restore** on any deleted range (or **Reset trim & cuts** in the Clip inspector) to recover it.
  - **Zoom Segment Lane:** Displays auto-generated and manual zoom segments. Any segment exceeding the lossless zoom limit (`Z_max`) displays a subtle threshold dot.
  - **Magnetic Snapping (`S`):** Snaps scrubbing, trims, cuts, and zoom moves to clicks, zoom edges, edit edges, clip bounds, and the playhead.
- **Contextual Inspector (Right):** Shows only the controls for the currently selected item across five panels:

| Inspector Panel | Controls |
|---|---|
| **Clip** | Trim In/Out (ms), Reset trim & cuts, and **Auto-Zoom** settings (enable toggle, triggers for **Clicks**, **UI focus**, and **Text caret**, Scale clamped to `Z_max`, **Allow upscaling beyond sharp limit**, Hold ms, and Min gap ms). |
| **Zoom Segment** | Segment ownership (`auto` vs. `manual`), scale, start/end timing, target mode (**Follow cursor** with dead-zone or **Fixed rect**), ease-in / ease-out curves, and delete. Regenerating Auto-Zoom replaces only untouched `auto` segments; manual and user-edited segments are preserved. |
| **Cursor** | Renderer (**Vector** SVG via `resvg` or **Bitmap** captured PNGs), cursor size, **Smoothness** slider (with **Advanced** spring stiffness/damping), idle hide & fade timing, and click ripple (radius, duration, opacity). |
| **Frame** | Background (**Solid** neutral swatches, **Gradient**, or **Image**), canvas padding, rounded corner radius, and analytic drop shadow. |
| **Audio** | Independent volume and mute controls for **System** and **Microphone** tracks, plus optional **RNNoise** microphone denoising applied during export. |

### Understanding No-Blur Zoom (`Z_max`)

Recorder renders zoomed exports directly from your full-resolution source capture in a single GPU resample pass. Along the limiting axis, the lossless zoom limit is:

```text
Z_max = capture_px / output_px
```

| Capture Resolution | Export Resolution | Lossless Zoom Limit (`Z_max`) |
|---|---|---|
| `3840×2160` (4K) | `1920×1080` (1080p) | **2.00x** |
| `2560×1440` (1440p) | `1920×1080` (1080p) | **1.33x** |
| `1920×1080` (1080p) | `1920×1080` (1080p) | **1.00x** |

- **At or below `Z_max` (`s >= 1`):** Every output pixel is backed by real captured source pixels (`s > 1` uses mipmapped 16-tap Catmull-Rom filtering to prevent text shimmer; static `s == 1` holds snap to the exact source pixel grid for bit-exact 1:1 clarity).
- **Above `Z_max` (`s < 1`, opt-in):** Auto-Zoom clamps to `Z_max` by default. If you enable **Allow upscaling beyond sharp limit**, Recorder activates AMD FidelityFX FSR 1 (EASU + RCAS) edge-adaptive upscaling.

### Telemetry Debug Viewer

Select **Inspect telemetry** after a recording (or from the editor toolbar) to open the **Telemetry Debug Viewer**. Toggle **Cursor**, **Clicks**, **Window**, **Focus**, and **Caret** overlays, step frame-by-frame, or play at `0.25x` / `0.5x` / `1x` to inspect raw telemetry alignment against the recorded video.

---

## 5. Exporting

Press `Ctrl+E` or click **Export** in the editor toolbar to open the **Export Dialog**.

### Delivery Presets

| Preset | Format / Codec | Audio | Best For |
|---|---|---|---|
| **Web (MP4 H.264)** | MP4 · H.264 High 4:2:0 | Yes | Broadest browser, chat, and device compatibility |
| **High (MP4 HEVC / AV1)** | MP4 · HEVC / AV1 4:2:0 | Yes | Compact high-detail video sharing |
| **Archive / Pristine (MP4 4:4:4)** | MP4 · 4:4:4 slow | Yes | Razor-sharp ClearType and syntax-highlighted UI text |
| **WebM (VP9)** | WebM · VP9 + Opus | Yes | Open web video delivery |
| **WebM (AV1)** | WebM · AV1 + Opus | Yes | Smallest web file size |
| **Web Loop (Muted MP4)** | MP4 · H.264 (muted, looping) | Muted | Full-FPS crisp alternative to GIF for docs and social feeds |
| **Web Loop (Muted WebM)** | WebM · AV1 (muted, looping) | Muted | Full-FPS open web looping clip |
| **Animated GIF (`gifski`)** | GIF · per-frame palettes (`50` / `33` / `25` fps, default max width `1280 px`) | Muted | Legacy platforms requiring `.gif` files |

### Export Workflow

- **Lossless Resolution Recommendation:** The dialog shows `Z_max` for each output resolution and highlights the resolution that keeps all zoom segments lossless.
- **Background Execution:** Exports run natively on a background `wgpu` DX12 + FFmpeg/`gifski` worker thread so you can close the dialog and keep editing while progress updates in real time.
- **Cancel & Cleanup:** Cancelling an active export stops the worker cooperatively and automatically removes the partial output file.
- **Open Folder:** When complete, click **Open Folder** to reveal the finished file in Windows Explorer under `<recordings_root>/exports/`.

---

## 6. Privacy & Local-Only Design

- **No Keystroke Logging:** Plain typed characters are never recorded or written to disk.
- **Minimal Focus Metadata:** UI Automation captures only element bounding rectangles and control type enums—never element names, labels, window text, or clipboard contents.
- **No Cloud or Telemetry:** Recorder makes zero analytics or telemetry network calls. The only optional network request is an explicit update check triggered by the user.
