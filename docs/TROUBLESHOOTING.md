# Recorder — Troubleshooting & OS Constraints

This guide explains known Windows platform constraints (HDR, DRM, elevated apps, capture borders) and how to diagnose codec, audio, disk, and updater issues.

---

## 1. HDR Displays

**Symptom:** The Capture Bar shows *"HDR display active — Windows DWM will tone-map capture to SDR (BT.709)"*, or captured colours look slightly brighter/flatter than on an HDR monitor.

- **Why:** In v1.0, Recorder captures BGRA8 SDR frames and encodes them with explicit BT.709 limited-range VUI metadata. Windows Desktop Window Manager (DWM) automatically tone-maps HDR monitors down to SDR during capture. Native HDR10 capture and HDR export are planned for post-1.0.
- **What to do:**
  - In **Windows Settings → System → Display → HDR**, adjust the **SDR content brightness** slider to a comfortable level (often 30–50%) so desktop UI elements do not clip during DWM tone-mapping.
  - For colour-critical SDR UI demos, toggle HDR off temporarily (`Win+Alt+B`) before recording.

---

## 2. DRM & Display-Protected Windows (Black Frames)

**Symptom:** A browser tab playing streaming video (Netflix, Disney+, Prime Video, etc.) or a protected desktop application appears black in the recording, and Recorder shows *"Target window is display-protected / DRM-restricted and may appear black"* (or logs a `drm_protected` marker in `telemetry.bin`).

- **Why:** Windows Graphics Capture (WGC) and DXGI Desktop Duplication enforce OS display-affinity and hardware DRM policies (`WDA_EXCLUDEFROMCAPTURE` / protected content surfaces). Recorder cannot—and will not—bypass DRM protection.
- **Note on Recorder's own UI:** Recorder intentionally sets `WDA_EXCLUDEFROMCAPTURE` on the floating **Recording Pill** so the timer and Stop/Pause controls never appear in your captured video.
- **What to do:**
  - Do not attempt to record DRM-protected streaming content.
  - If a normal non-DRM browser window appears black due to an unrelated protected tab open in the same browser window, move the non-DRM tab into its own browser window before capturing.

---

## 3. Elevated / Administrator Applications (UIPI)

**Symptom:** Mouse movement, clicks, or Auto-Zoom focus tracking stop responding while interacting with an elevated application (such as Task Manager, an Administrator PowerShell/Terminal, Registry Editor, or a software installer), and Recorder displays *"Target window is running as Administrator (UIPI active)"* (logging a `uipi_elevated` marker).

- **Why:** Windows User Interface Privilege Isolation (UIPI) prevents non-elevated processes from receiving low-level mouse hook (`WH_MOUSE_LL`) or UI Automation events when an Administrator window has foreground focus. Video capture continues uninterrupted, but cursor and focus telemetry cannot cross the privilege boundary.
- **What to do:**
  - Close Recorder from the system tray (**Quit Recorder**), then right-click **Recorder** and choose **Run as administrator** when you need to record interactions with elevated apps.
  - **UAC Secure Desktop prompts:** Windows dims the screen on a separate Secure Desktop for UAC confirmation dialogs. No standard user-mode recorder can capture the Secure Desktop; video resumes automatically once the prompt closes.

---

## 4. Codec Support, Hardware Encoders & Preview Proxies

### Hardware Encoder Fallback Chain

At startup (and automatically whenever your GPU driver or bundled FFmpeg version changes), Recorder probes available hardware encoders bound to each adapter's DXGI LUID and caches the profile at:

```text
%LOCALAPPDATA%\Recorder\encoder_profile.json
```

- **Standard Mode (4:2:0 8-bit):** `hevc_nvenc` / `hevc_amf` / `hevc_qsv` → `av1_nvenc` / `av1_amf` / `av1_qsv` → `h264_nvenc` / `h264_amf` / `h264_qsv` → `libx264` (CPU fallback).
- **Pristine Mode (4:4:4):** `hevc_nvenc` → `libx265`.

If you upgrade GPU drivers or swap displays and want to force a fresh probe, delete `%LOCALAPPDATA%\Recorder\encoder_profile.json` and relaunch Recorder.

### Editor Preview Codecs & Automatic H.264 Proxies

The editor preview uses Edge WebView2's hardware **WebCodecs `VideoDecoder`**:

| Source Codec | WebView2 WebCodecs HW Decode | Editor Behavior |
|---|---|---|
| **H.264 High (4:2:0)** | Supported (HW + SW) | Direct playback, zero proxy |
| **HEVC Main (4:2:0)** | Supported (HW on compatible GPUs/drivers) | Direct playback when supported; automatic H.264 proxy otherwise |
| **AV1 Main (4:2:0)** | Supported (HW + SW) | Direct playback, zero proxy |
| **HEVC Rext (4:4:4 Pristine)** | **Not supported** by Edge/WebView2 (`hw: false, sw: false`) | **Automatic background H.264 4:2:0 preview proxy** generated in `<recordings_root>/proxies/` |

- **Export quality is unaffected:** Even when the editor uses a background H.264 proxy for smooth 60 fps scrubbing, native `wgpu` export **always reads the original high-quality `screen.mp4`** (including Pristine 4:4:4) directly without modifying your recording folder.
- **Missing Windows HEVC hardware decode:** On PCs without Windows HEVC Video Extensions or hardware HEVC decode, Recorder automatically falls back to the background H.264 preview proxy when opening HEVC clips.

### Dropped Frames or Throughput Warnings at High Resolution × High Hz

- Extreme combinations (such as 4K at 240 Hz on a single hardware encode engine) can exceed GPU pixel throughput.
- Click the **Cap to N Hz** action on the Capture Bar notice (or choose the **Recommended cap** entry in the FPS chip).
- Press `Ctrl+Shift+D` on the Recording Pill to inspect live delivered VFR FPS, `p95` encode latency, and capture vs. encoder drops.

### Missing FFmpeg DLLs (Developer / Portable Builds)

Installed builds bundle all required FFmpeg 8.0.1 DLLs under `ffmpeg/bin/`. If running from source or a portable folder and Recorder reports missing FFmpeg libraries (`avcodec-62.dll`, `avformat-62.dll`, `avutil-60.dll`, `swresample-6.dll`):

- Run `powershell -File tools/vendor-ffmpeg.ps1` from the repository root, **or**
- Set the `RECORDER_FFMPEG_DIR` environment variable to a directory containing the FFmpeg 8.0.1 shared DLLs.

---

## 5. Windows 10 Yellow Capture Border

- **Windows 11:** Recorder sets `IsBorderRequired = false` on WGC, so Display, Window, and Region captures are completely borderless.
- **Windows 10 (build 19041+):** Display and single-monitor Region captures use DXGI Desktop Duplication (no yellow border). Window capture on Windows 10 uses WGC, where Windows 10 enforces a yellow border around the captured window.
- **Workaround on Windows 10:** Use **Display** or **Region** capture to avoid the OS window border.

---

## 6. Microphone, Audio Sync & Hotkey Conflicts

- **No microphone detected / silent mic:** Click **Mic Settings** in the first-run banner (or open `ms-settings:privacy-microphone`) and ensure **Microphone access** and **Let desktop apps access your microphone** are enabled.
- **Exclusive-mode audio apps:** If a DAW or communication app holds an audio device in WASAPI exclusive mode, shared-mode mic capture or loopback may fail to open. Disable exclusive mode in Windows Sound Control Panel (**Properties → Advanced → Allow applications to take exclusive control of this device**) or switch to a shared-mode device.
- **Audio/video sync on long recordings:** Recorder anchors both video frames and WASAPI audio buffers to the system QPC clock and applies drift-compensated resampling during export.
- **Global hotkey conflict:** If another app already registered `Ctrl+Shift+R`, Recorder displays a warning banner in the Capture Bar. Click the hotkey chip and press a different chord (at least one modifier + `A–Z`, `0–9`, `F1–F12`, or `Space`).

---

## 7. Low Disk Space & Crash Recovery

- **Thresholds:** Recorder warns below **2 GiB** (or **10 min** estimated recording time) and blocks start / stops gracefully below **512 MiB** (or **2 min**).
- **Recovering after a crash or power loss:** Open `%USERPROFILE%\Videos\Recorder\` and locate the latest `rec_*` folder. Because `screen.mp4` is written as fragmented MP4 (~0.5 s GOP) and `telemetry.bin` writes 1 Hz `Heartbeat` records, all flushed video fragments and completed telemetry records remain intact and can be opened directly in the editor.

---

## 8. Auto-Updater & Signing Notices

- On local source builds or unsigned test packages, **Check for Updates…** reports *"Auto-updater signing key is configured on official signed releases."* This is expected; signed public releases embed the updater public key and enforce `requireSignedVersion: true`.
