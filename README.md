# Acuta

> **Version `1.0.0`** · **Windows 10/11 x64** · **GPL-3.0-only** · **Tauri 2 · Rust · SolidJS · WebCodecs · WebGPU · wgpu**

**Acuta** is a lightweight, high-FPS Windows desktop screen recorder and non-destructive video editor engineered for **no-blur zoom** and bit-identical preview/export rendering.

---

## Interactive Walkthrough Demo

![Acuta Interactive Walkthrough Demo](./docs/media/acuta-demo.gif)

- **Full HD Demo Video (1280×720 H.264 MP4):** [Watch / Download `acuta-demo.mp4`](./docs/media/acuta-demo.mp4) (also attached to [GitHub Releases](https://github.com/matthewsardeng/acuta/releases)).

---

## Screenshots

### Floating Capture Bar
Frameless transparent monochrome dark precision-instrument HUD with display, window, and interactive region selection, split quick-mute + WASAPI device pickers for microphone and system audio, native refresh-rate selector, compact `⚙` Settings popover (countdown, Rust-backed Start/Stop & Pause/Resume global hotkeys, quality mode), and explicit Editor, Minimize, and Close controls. Framed windows (`Editor` and `Telemetry Debug Viewer`) retain native Windows 11 Mica backdrops.

![Acuta Floating Capture Bar](./docs/media/01-capture-bar.png)

### Region Selection Overlay & Capture-Excluded Recording Pill
Full-screen dimmed region crop with live physical-pixel dimensions and full keyboard control, collapsing during recording into a `WDA_EXCLUDEFROMCAPTURE`-excluded pill with pause/resume segments and toggleable live diagnostics (`Ctrl+Shift+D`).

| Region Selection Overlay | Active Recording Pill & Diagnostics |
|---|---|
| ![Acuta Region Selection Overlay](./docs/media/02-region-selection.png) | ![Acuta Active Recording Pill](./docs/media/03-recording-pill.png) |

### Non-Destructive Editor & Export Dialog
Single-row timeline with trim handles, non-shifting interior cuts, deterministic spring cursor smoothing, auto-zoom segments, 5 contextual inspector panels (`Clip`, `Zoom Segment`, `Cursor`, `Frame`, `Audio`), and an export modal with `Z_max` lossless zoom guardrails.

![Acuta Non-Destructive Editor Workspace](./docs/media/04-editor-workspace.png)

![Acuta Export Dialog and Delivery Presets](./docs/media/05-export-dialog.png)

### Telemetry Debug Viewer
Built-in alignment verification overlay rendering 1 kHz pointer samples, click rings, foreground window bounds, UI Automation focus rectangles, and text carets directly over recorded frames.

![Acuta Telemetry Debug Viewer](./docs/media/06-telemetry-debug-viewer.png)

---

## What's Included in the Software Package

### Release Artifacts (`v1.0.0`)

| Artifact | Purpose |
|---|---|
| `Acuta_1.0.0_x64-setup.exe` | Windows x64 **NSIS** per-user installer (recommended for single-user installs) |
| `Acuta_1.0.0_x64_en-US.msi` | Windows x64 **WiX MSI** standard Windows Installer package |
| `SHA256SUMS.txt` | SHA-256 verification checksums for all installer binaries |
| `acuta-demo.mp4` | Full HD (1280×720) H.264 product walkthrough video |

### Installed Application Contents

Every Windows installer bundles a self-contained runtime with full GPL-3.0 compliance materials:

- **Acuta Native Desktop Executable (`acuta.exe`, `Tauri 2` + `Rust`):**
  - Native Windows capture engine (`capture-win`) with Windows Graphics Capture (Win11 borderless, cursor excluded), DXGI Desktop Duplication (Win10 borderless), GPU-side single-monitor region crop, and Per-Monitor DPI Aware v2 enumeration.
  - Hardware video encoder (`encode`) with D3D11 VideoProcessor BGRA8 → NV12 / YUV444 conversion, explicit BT.709 limited-range VUI tags, LUID-bound probing (`HEVC HW → AV1 HW → H.264 HW → libx264`), Standard (4:2:0) & Pristine (HEVC 4:4:4) modes, and crash-safe VFR fragmented MP4 (`frag_keyframe+empty_moov`).
  - Dual-track QPC-anchored WASAPI loopback (system audio) + WASAPI shared-mode (microphone) 48 kHz Ogg Opus audio capture.
  - 1 kHz resilient input & focus telemetry (`telemetry-win`, `telemetry-format`) writing crash-safe append-only `"CTLM"` binary logs with 1 Hz heartbeats, `WH_MOUSE_LL` + lock-free SPSC ring + 10 Hz watchdog + `RIDEV_INPUTSINK` backup, SHA-256 cursor bitmap deduplication, and privacy-first UIA/WinEvent/caret bounding rectangles only (zero keystrokes, element labels, or clipboard text).
  - Deterministic motion & no-blur zoom renderer (`motion-core`, `render`, `export`) compiled natively (`wgpu 30` DX12) and to `wasm32` (WebGPU + WebCodecs preview), with shared WGSL shaders, `resvg 0.50` vector cursor atlases, `gifski 1.34` GIF encoding, and optional `nnnoiseless 0.5` RNNoise microphone denoising.
  - Built-in signed updater client (`tauri-plugin-updater`, `requireSignedVersion: true`) and silent Microsoft Edge WebView2 bootstrapper.
- **Bundled GPL-3.0 FFmpeg 8.0.1 Shared Libraries (`ffmpeg/bin/`):**
  - `avcodec-62.dll`, `avdevice-62.dll`, `avfilter-11.dll`, `avformat-62.dll`, `avutil-60.dll`, `swresample-6.dll`, `swscale-9.dll`, and `ffmpeg.exe` (pinned Gyan.dev GPL full-shared build with `libx264`, `libx265`, `libvpx`, `libaom`/`libsvtav1`, `libopus`, `libvmaf`, and NVENC/QSV/AMF/D3D11VA acceleration).
- **Bundled Vector Cursor Set (`assets/cursors/`):**
  - 11 resolution-independent SVG cursors (`arrow`, `crosshair`, `hand`, `ibeam`, `move`, `not_allowed`, `resize_ew`, `resize_nesw`, `resize_ns`, `resize_nwse`, `wait`).
- **GPL-3.0 Compliance Bundle (`licenses/`):**
  - `LICENSE-GPL-3.0.txt`, `THIRD_PARTY_NOTICES.md`, `SOURCE_OFFER.txt`, `FFMPEG-LICENSE.txt`, and `FFMPEG-README.txt`.

---

## Verified Performance & Quality Highlights

All measurements below are recorded in [M5.1 Benchmarks](./docs/perf/M5.1_BENCHMARKS.md) and [M5.2 Compatibility Report](./docs/qa/M5.2_COMPATIBILITY_REPORT.md):

- **1440p @ 144 Hz Zero-Copy Capture:** `1.28%` CPU usage and `117.1 MB` peak RAM (`43.56 MB` idle working set).
- **1 kHz Mouse Hook Latency:** `p99 = 0.50 µs` under 100% 12-core synthetic CPU load with `0` hook gaps.
- **Editor Preview & Motion Baking:** `72.5 fps` 1440p preview scrub; `3.34 ms/min` native / `0.58 ms/min` WASM `motion-core` rebake.
- **Preview ↔ Export Parity & Zoom Fidelity:** Max colour difference `ΔE 2000 = 0.6802` (`< 1.0` target); 4K → 1080p 2.0× zoom post-encode `SSIM = 0.9971`, `VMAF = 95.653`.
- **Native GPU Export & Long-Run Stability:** `1.46×–1.83×` realtime 1080p60 export; `0.0000 ms` A/V drift and `+0.35 MB` post-warmup Private Bytes across a 60-minute soak test.
- **Accessibility:** Full keyboard-only workflow (`record → edit → trim/cut → zoom → export`), WCAG 2.1 AA contrast, Windows High Contrast focus rings, and `prefers-reduced-motion` verified in [M5.3 Accessibility & Polish Audit](./docs/qa/M5.3_ACCESSIBILITY_POLISH_AUDIT.md).

---

## Release Status & Known Notes

Acuta `v1.0.0` is production-hardened and verified end-to-end against real Windows hardware (`node tools/verify-acuta.mjs --all --binary target\release\acuta.exe`). Two external release/hardware items remain tracked for official public distribution:

- **Code Signing & Auto-Updater Keys:** Official signed GitHub Releases require provisioning Authenticode (`ACUTA_SIGN_*`) and updater (`TAURI_SIGNING_PRIVATE_KEY`) signing secrets in GitHub Actions.
- **External Hardware Matrix:** Windows 10 2004+ DXGI Desktop Duplication, multi-monitor mixed-DPI, and physical AMD AMF GPU verification remain tracked for multi-machine hardware sign-off.

---

## Download

Prebuilt Windows x64 installers (`Acuta_1.0.0_x64-setup.exe` and `Acuta_1.0.0_x64_en-US.msi`) with `SHA256SUMS.txt` and `acuta-demo.mp4` are published on the [Releases](https://github.com/matthewsardeng/acuta/releases) page.

## System Requirements

- Windows 10 version 2004 (build 19041) or later, or Windows 11 (64-bit x64).
- Microsoft Edge WebView2 Runtime (installed automatically via silent bootstrapper if absent).
- Direct3D 11/12 capable GPU (NVIDIA NVENC, Intel QSV, or AMD AMF recommended; CPU `libx264` fallback included).

---

## Repository & Workspace Layout

| Path | Role |
|---|---|
| `crates/capture-win` | Windows Graphics Capture, DXGI Desktop Duplication, Per-Monitor DPI v2 display/window enumeration, GPU region crop |
| `crates/encode` | Vendored FFmpeg 8.0.1 hardware encoding (D3D11 VideoProcessor, HEVC/AV1/H.264/libx264), VFR fMP4, WASAPI Opus audio |
| `crates/telemetry-format` | Crash-safe append-only `"CTLM"` binary log format, CBOR records, `project.json` schema |
| `crates/telemetry-win` | 1 kHz `WH_MOUSE_LL` + SPSC ring + watchdog + Raw Input, SHA-256 cursor dedup, isolated MTA UIA/WinEvent/caret capture |
| `crates/motion-core` | Pure-Rust native + `wasm32` critically-damped spring cursor & deterministic auto-zoom camera engine |
| `crates/render` | Shared transform math, `resvg` vector cursor atlas generator (native + WASM), framing & zoom guardrails |
| `crates/export` | Native `wgpu 30` DX12 exporter, D3D11↔D3D12 interop + CPU-hop fallback, `gifski`, RNNoise audio mixdown |
| `crates/app` | Tauri 2 shell, tray, global hotkeys, preflight checks, media protocol, project store, NSIS/WiX packaging |
| `ui/` | SolidJS + TypeScript + Vite desktop UI, WebCodecs/WebGPU preview, Vitest unit tests, Playwright E2E UX suite |
| `shaders/` | Shared WGSL resampling, BT.709 dark-toe compensation, rounded-corner SDF framing, and opt-in FSR 1 shaders |
| `assets/cursors/` | 11 bundled resolution-independent SVG cursors |
| `tools/` | FFmpeg vendoring (`vendor-ffmpeg.ps1`), Authenticode signing (`sign-windows.ps1`), media capture (`capture-media.mjs`), spikes |

---

## Building from Source

Prerequisites: Rust toolchain with the `wasm32-unknown-unknown` target, MSVC Build Tools, Node.js 22+, `pnpm` 10+, and the Tauri 2 CLI.

```powershell
powershell -File tools/vendor-ffmpeg.ps1
cargo build -p motion-core --lib --target wasm32-unknown-unknown --release
cargo build -p render --lib --target wasm32-unknown-unknown --release
pnpm --dir ui install
pnpm --dir ui build
cargo test --workspace
Push-Location crates/app; pnpm dlx @tauri-apps/cli@2 build --bundles nsis msi; Pop-Location
```

To run the full real-binary Windows hardware verification suite against the compiled release executable:

```powershell
node tools/verify-acuta.mjs --all --binary target\release\acuta.exe
```

To regenerate the README screenshots and walkthrough demo video/GIF:

```powershell
node tools/capture-media.mjs
```

---

## Documentation

- [User Guide](./docs/USER_GUIDE.md)
- [Keyboard Shortcuts](./docs/KEYBOARD_SHORTCUTS.md)
- [Troubleshooting](./docs/TROUBLESHOOTING.md)
- [Architecture](./docs/ARCHITECTURE.md)
- [Roadmap](./docs/ROADMAP.md)
- [Benchmarks (M5.1)](./docs/perf/M5.1_BENCHMARKS.md)
- [Compatibility & Soak Report (M5.2)](./docs/qa/M5.2_COMPATIBILITY_REPORT.md)
- [Accessibility & Polish Audit (M5.3)](./docs/qa/M5.3_ACCESSIBILITY_POLISH_AUDIT.md)
- [Changelog](./CHANGELOG.md)
- [Contributing](./CONTRIBUTING.md)
- [Third-Party Notices](./THIRD_PARTY_NOTICES.md)

## License

Distributed under the GNU General Public License, Version 3 (`GPL-3.0-only`). See [LICENSE](./LICENSE) and [SOURCE_OFFER.txt](./SOURCE_OFFER.txt).
