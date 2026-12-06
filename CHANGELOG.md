# Changelog

All notable changes to **Acuta** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0-rc.1] - 2026-12-06 (Pre-release)

Official Windows x64 pre-release of **Acuta** — a lightweight, high-FPS Windows desktop screen recorder and non-destructive video editor with no-blur zoom, distributed under **GPL-3.0-only**.

### Pre-release Highlights (`1.0.0-rc.1`)
- **Official Rebrand to Acuta:** Updated product name, Tauri bundle identifier (`dev.acuta.desktop`), NSIS/WiX Windows installers (`Acuta_1.0.0_x64-setup.exe`, `Acuta_1.0.0_x64_en-US.msi`), window titles, system tray tooltips/menus, default paths (`%LOCALAPPDATA%\Acuta\`, `%USERPROFILE%\Videos\Acuta\`), and GPL-3.0 compliance notices (`SOURCE_OFFER.txt`, `THIRD_PARTY_NOTICES.md`).
- **Pre-release Media & Documentation:** Added high-DPI screenshots of all 6 core UI surfaces, an interactive walkthrough demo video (`docs/media/acuta-demo.mp4`) and inline README preview GIF (`docs/media/acuta-demo.gif`), plus a complete software package manifest in `README.md`.
- **Automated Pre-release Publishing & E2E UX Suite:** Added Playwright UX/UI E2E test suite (`ui/e2e/`) in CI and updated `.github/workflows/release.yml` to automatically flag SemVer pre-release tags (`--prerelease`) and attach the demo video alongside installers and `SHA256SUMS.txt`.

### Added

#### Capture Engine & Recording UX
- **Display, Window & Region Capture (`capture-win`):** Per-Monitor DPI Aware v2 enumeration with exact rational refresh rates (`QueryDisplayConfig`), supported Hz listing (`EnumDisplaySettingsEx` + DXGI cross-check), Windows Graphics Capture (Win11 borderless, cursor excluded), DXGI Desktop Duplication (Win10 borderless full-display capture), and GPU-side single-monitor region crop (`CopySubresourceRegion`) behind a portable `CaptureSource` trait.
- **Zero-Copy Hardware Encoding (`encode`):** `VideoEncoder` trait backed by vendored GPL-3.0 FFmpeg 8.0.1 DLLs, D3D11 VideoProcessor BGRA8 -> NV12 / YUV444 conversion with explicit BT.709 limited-range VUI tags, LUID-bound startup capability probing with fallback chain (`HEVC HW -> AV1 HW -> H.264 HW -> libx264`), Standard (4:2:0) and Pristine (HEVC 4:4:4) modes, ~0.5 s short GOP, and crash-safe VFR fragmented MP4 (`frag_keyframe+empty_moov`) output.
- **Dual-Track QPC-Anchored Audio:** Dedicated WASAPI loopback (system audio) and WASAPI shared-mode (microphone) capture threads writing separate 48 kHz Ogg Opus tracks anchored to the shared QPC clock (`pu64QPCPosition`).
- **Recording UX & Diagnostics:** System tray icon, configurable global hotkey, floating dark liquid glass capture bar (Windows 11 Mica/Acrylic via `window-vibrancy`), full-screen dim region overlay with live physical-pixel readout and keyboard controls, `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`-excluded recording pill with pause/resume segments, pre-flight disk-space/HDR/UIPI/DRM notices, and toggleable live debug stats overlay.

#### Telemetry & Motion Engine
- **`"CTLM"` Crash-Safe Binary Telemetry (`telemetry-format`, `telemetry-win`):** Append-only binary log with 12-byte record headers, CBOR payload framing, 1 Hz `Heartbeat` truncation bounds, forward-compatible unknown-record skipping, and fuzz-verified corrupt-log recovery.
- **1 kHz Resilient Input & Focus Capture:** Dedicated `THREAD_PRIORITY_TIME_CRITICAL` `WH_MOUSE_LL` hook thread + lock-free SPSC ring + 10 Hz `GetCursorPos` watchdog with auto-reinstall and Raw Input (`RIDEV_INPUTSINK`) backup; SHA-256 deduplicated cursor bitmaps + 11 bundled vector SVG cursors (`assets/cursors/`); isolated COM MTA UIA/WinEvent/MSAA/caret thread recording bounding rectangles and control types only (zero keystrokes, element names, labels, or clipboard text).
- **Deterministic Motion & Auto-Zoom (`motion-core`):** Pure-Rust crate compiled natively and to `wasm32` (Web Worker) with critically-damped cursor spring smoothing, idle hide/fade, click ripples, `hook_gap` interpolation, deterministic auto-zoom segment generation from clicks/focus/caret, `origin: auto | manual` + `edited` ownership preservation, and bit-identical native vs. WASM 1 kHz track baking (`32/32` cursor + `4/4` camera parity vectors).
- **Telemetry Debug Viewer:** Built-in alignment verification overlay drawing raw cursor positions, clicks, window bounds, focus rects, and caret rects over recorded video.

#### Non-Destructive Editor & Preview/Export Parity
- **Editor Workspace & Timeline (`ui/`, `crates/app`):** Non-destructive `project.json` persistence in `<recordings_root>/projects/` (keeping recording folders strictly immutable), debounced autosave, undo/redo command stack, single-row timeline with playhead, trim handles, interior cut/delete ranges (`edits[]`) that never shift zoom source timestamps, magnetic snapping, and 5 contextual inspector panels (`Clip`, `Zoom Segment`, `Cursor`, `Frame`, `Audio`) plus 17 micro-animated inline SVG icons respecting `prefers-reduced-motion`.
- **WebCodecs + WebGPU Preview:** Rust fMP4 demuxer over token-scoped `recorder-media` custom URI scheme, hardware WebCodecs `VideoDecoder`, `prelude_web.wgsl` BT.709 dark-toe compensation, synchronized Web Audio multi-track playback, and automatic background H.264 preview proxy generation for recordings unsupported by WebView2 WebCodecs (including Pristine HEVC 4:4:4).
- **No-Blur Zoom & Framing (`render`, `shaders/`):** Single composed source-to-output transform matrix and regime-based shared WGSL resampling (`s > 1` mip + 16-tap Catmull-Rom, `s == 1` pixel-snapped static point sample, static hold grid-snap, opt-in `s < 1` AMD FidelityFX FSR 1 EASU + RCAS), dynamic `Z_max = capture_px / output_px` guardrails (`"Sharp up to N.Nx"`), analytic solid/gradient and mipmapped image backgrounds, rounded-corner SDF mask + analytic rounded-box shadow, and `resvg 0.50` native+WASM `sqrt(2)` bucketed vector cursor atlases (`9/9` parity).

#### Native GPU Export, Packaging & Documentation
- **Native `wgpu 30` DX12 Exporter (`export`):** Zero-copy D3D11 <-> D3D12 shared NT-handle decode/render/encode interop with automatic 3-deep pipelined CPU-hop fallback, CFR output holding last source frame while evaluating `motion-core` every output frame across `edits[]`.
- **Delivery Presets & Audio Mixdown:** MP4 (`Web` H.264 High 4:2:0, `High` HEVC/AV1, `Archive/Pristine` 4:4:4), WebM (`VP9`/`AV1`), muted full-FPS `Web Loop`, and `gifski` GIF (50 / 33 / 25 fps, timestamp-based frame accumulation, max width 1280); multi-track audio mixdown with QPC drift-compensated resampling and optional `nnnoiseless` RNNoise microphone denoising; export dialog with `Z_max` resolution recommendation, ETA, background execution, clean cancel/partial-file cleanup, and `Open Folder`.
- **Installers, Auto-Updater & Compliance:** Tauri 2 Windows NSIS & WiX MSI installer configuration, `tauri-plugin-updater` (`requireSignedVersion: true`), Authenticode signing hook (`tools/sign-windows.ps1`), first-run microphone/elevation/GPL guidance, bundled GPL-3.0 FFmpeg 8.0.1 DLLs and `licenses/` compliance artifacts (`LICENSE`, `THIRD_PARTY_NOTICES.md`, `SOURCE_OFFER.txt`, `FFMPEG-LICENSE.txt`, `FFMPEG-README.txt`).
- **End-User Documentation:** `README.md`, `docs/USER_GUIDE.md`, `docs/KEYBOARD_SHORTCUTS.md`, and `docs/TROUBLESHOOTING.md`.

### Verified Quality, Performance & Security (v1.0.0 Preflight)
- **Performance Budgets (`docs/perf/M5.1_BENCHMARKS.md`):** `1.28%` CPU and `117.1 MB` peak RAM @ 1440p@144 zero-copy capture; `43.56 MB` WS idle app RAM; `p99 = 0.50 us` `WH_MOUSE_LL` hook callback under 100% 12-core load; `72.5 fps` 1440p editor scrub; `3.34 ms/min` native / `0.58 ms/min` WASM `motion-core` rebake; `1.46x–1.83x` realtime 1080p60 export; `0.0000 ms` A/V drift over 60-minute soak (`+0.35 MB` post-warmup Private Bytes in `docs/qa/M5.2_COMPATIBILITY_REPORT.md`).
- **Colour Parity & Zoom Fidelity:** Preview vs. export max `Delta E 2000 = 0.6802` (`< 1.0` target); 4K -> 1080p 2.0x zoom pre-encode `PSNR = 46.78 dB` vs. 4K RGB (bit-exact `Infinity` vs. 1:1 crop), post-encode `SSIM = 0.9971`, `VMAF = 95.653`.
- **Accessibility & Interface Design Review (`docs/qa/M5.3_ACCESSIBILITY_POLISH_AUDIT.md`):** Full keyboard-only workflow (`record -> edit -> trim/cut -> zoom -> export`), WCAG 2.1 AA contrast, Windows High Contrast focus rings, and `prefers-reduced-motion` verified with zero critical/major defects.
- **Security & Secret-Leak Preflight (M5.6):**
  - `gitleaks detect` passed with `0` leaks across repository history.
  - `cargo audit` passed with `0` vulnerabilities across 563 workspace crate dependencies (and `0` across 125 spike dependencies; 1 non-Windows informational `unmaintained` warning on transitive `chrono 0.4.45`).
  - Upgraded UI devDependency `vitest` (`3.2.7 -> 4.1.12`) to remediate 5 advisories (`tinypool` / `@vitest/mocker`), bringing `pnpm audit` to `0` vulnerabilities.

### Known Release Notes
- **Signing & Updater Keys:** Official signed stable builds require populating `ACUTA_SIGN_*` (or legacy `RECORDER_SIGN_*`) Authenticode certificate and `TAURI_SIGNING_PRIVATE_KEY` updater signing secrets in GitHub Actions before publishing final stable installer binaries.
- **Hardware Matrix Follow-Ups:** Interactive fresh Windows VM install/uninstall smoke test, live native DWM Mica check, Windows 10 2004+ DXGI DD, multi-monitor mixed-DPI, and physical AMD AMF GPU runs are tracked for interactive hardware sign-off.
