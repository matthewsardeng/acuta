# Recorder — Master Roadmap

This roadmap is the execution blueprint for building **Recorder** from an empty repository to v1.0 and beyond. All technical specifications, schemas, and risk details live in [ARCHITECTURE.md](./ARCHITECTURE.md).

## How to Use This Roadmap

- **Status Legend:** Todo (`- [ ]`), Done (`- [x]`).
- **Definition of Done (per Milestone):**
  1. Code implemented cleanly with minimal diff and no clippy/ESLint/TypeScript warnings.
  2. Unit/integration tests added and passing; performance budgets ([ARCHITECTURE.md §10](./ARCHITECTURE.md#10-performance-budgets)) verified where applicable.
  3. Relevant docs updated; milestone checkboxes ticked in this file.
- **Branching & PR Gate:** Work on a dedicated feature branch per milestone (never push directly to `main`). Before merging, run lint, typecheck, production build, full test suite, and secret scan (`gitleaks`).

---

## Phase Dependency Overview

```mermaid
flowchart LR
  P0["Phase 0: Foundations & Spikes"] --> P1["Phase 1: Capture Engine"]
  P0 --> P2["Phase 2: Telemetry"]
  P1 --> P3["Phase 3: Editor & Motion"]
  P2 --> P3
  P3 --> P4["Phase 4: Export"]
  P4 --> P5["Phase 5: Hardening & 1.0"]
  P5 --> P6["Phase 6: Post-1.0 Backlog"]
```

## Phase Summary

| Phase | Goal | Key Deliverables | Exit Gate | Solo Dev Estimate |
|---|---|---|---|---|
| **0. Foundations & De-risking** | Repo setup, design tokens, prove risky OS/GPU/WASM assumptions | Workspace, CI, Mica shell, 8 icons, Spikes S1–S7, `RESULTS.md` | All S1–S7 pass or fallbacks ratified | 2–3 weeks (estimate) |
| **1. Capture Engine** | High-FPS native capture, HW encode, separate audio, recording UX | `capture-win`, `encode`, WASAPI tracks, capture bar, overlay, pill | 10-min native-Hz capture within budgets; crash recovery verified | 4–5 weeks (estimate) |
| **2. Telemetry** | Crash-safe 1 kHz input + cursor + window/focus/caret capture | `telemetry-format`, `telemetry-win`, vector cursors, debug viewer | ±1 frame alignment over 10 min; zero hook gaps under stress | 2–3 weeks (estimate) |
| **3. Editor & Motion** | Non-destructive timeline, spring cursor, auto-zoom, no-blur zoom | Editor UI, WebCodecs/WebGPU playback, `motion-core`, framing | 60 fps scrub on 1440p; <16 ms rebake; preview fidelity test passes | 6–8 weeks (estimate) |
| **4. Export** | Native `wgpu` parity renderer, MP4/WebM/GIF presets, RNNoise audio | `export` crate, presets, export dialog, parity & fidelity suite | >=1.0x realtime 1080p60 (target); parity & zoom fidelity green | 3–4 weeks (estimate) |
| **5. Hardening & 1.0** | Perf tuning, soak/matrix testing, installer, GPL notices, docs | NSIS/MSI installer, updater, docs, v1.0 tag | Budgets met; 60-min soak green; clean release preflight | 3–4 weeks (estimate) |
| **6. Post-1.0** | Platform expansion & power-user features | Light theme, macOS backend, speed ramps, overlays, HDR | Prioritized per post-1.0 feedback | Ongoing |

---

## Phase 0 — Foundations & De-risking (Estimate: 2–3 weeks)

### M0.1 — Repository, Workspace & Tooling
- [x] Initialize git repository and add GPL-3.0 `LICENSE`
- [x] Scaffold Cargo workspace crates (`capture-win`, `encode`, `telemetry-win`, `telemetry-format`, `motion-core`, `render`, `export`, `app`)
- [x] Scaffold Tauri 2 shell + `ui/` (SolidJS + TypeScript + Vite)
- [x] Configure `rustfmt`, `clippy`, Biome (or ESLint + Prettier), and Vitest
- [x] Add GitHub Actions CI (`windows-latest`: fmt, clippy, cargo test, UI typecheck/lint/test, build, `gitleaks`)
- [x] Add `tools/` FFmpeg GPL DLL vendoring script and `CONTRIBUTING.md`
- **Deliverables:** Building empty shell, green CI pipeline, vendored FFmpeg script.
- **Acceptance Criteria:** `cargo test`, UI tests, and `tauri build` succeed cleanly on CI with zero warnings.
- **Risks Addressed:** Infrastructure baseline.
- **Verification:** CI workflow run on PR.

### M0.2 — Design System Foundation
- [x] Define dark liquid glass CSS tokens (neutral grey ramp, single record/active accent, 4/8 px spacing, `Segoe UI Variable`)
- [x] Wire Windows 11 Mica/Acrylic via Tauri `window-vibrancy`
- [x] Build first 8 micro-animated inline SVG icons (`record`, `stop`, `pause`, `display`, `window`, `region`, `mic`, `speaker`) respecting `prefers-reduced-motion`
- [x] Run visual restraint review against [ARCHITECTURE.md §9](./ARCHITECTURE.md#9-ui--design-system)
- **Deliverables:** Token stylesheet, vibrant window shell, 8 animated icon components.
- **Acceptance Criteria:** Icons animate <= 200 ms; WCAG AA contrast verified on all text/control pairs.
- **Risks Addressed:** Visual quality baseline.
- **Verification:** Visual inspection + contrast audit.

### M0.3 — Technical De-risking Spikes (S1–S7) & Go/No-Go
- [x] **S1 (HW Zero-Copy Capture -> Encode):** WGC/DXGI D3D11 frame -> VideoProcessor -> HW HEVC at 1440p@144; pass: CPU < 5% target ([Risk 8](./ARCHITECTURE.md#risk-8-hardware-encoder-throughput-at-high-resolution-x-high-fps))
- [x] **S2 (High-Hz WGC Delivery):** Measure actual WGC delivered FPS at 144/240 Hz vs. DXGI Desktop Duplication ([Risk 7](./ARCHITECTURE.md#risk-7-wgc-delivered-frame-rate-at-144240-hz))
- [x] **S3 (WebCodecs Decode Matrix):** Probe HEVC Main, HEVC 4:4:4, AV1, H.264 High in WebView2 ([Risk 6](./ARCHITECTURE.md#risk-6-hevc-and-444-decode-support-varies-in-webview2))
- [x] **S4 (WebGPU Pass 0 & Filtering):** `importExternalTexture` -> `rgba16float` working texture + mip chain + Catmull-Rom shader ([§6](./ARCHITECTURE.md#6-rendering-pipeline-preview--export-parity), [§7](./ARCHITECTURE.md#7-zoom-fidelity--no-blur-zoom))
- [x] **S5 (`motion-core` WASM):** Compile spring baker to `wasm32`; pass: 10 min of 1 kHz track bakes in < 16 ms target
- [x] **S6 (D3D11 <-> D3D12 Shared Texture):** Prototype NT-handle texture import into `wgpu` + shared fence vs. pipelined CPU-hop ([Risk 2](./ARCHITECTURE.md#risk-2-zero-copy-export-interop-ffmpeg-d3d11---wgpu-d3d12))
- [x] **S7 (Mouse Hook Stress & Watchdog):** `WH_MOUSE_LL` + SPSC ring + watchdog under 100% synthetic CPU load and 1 kHz mouse; pass: zero gaps target ([Risk 4](./ARCHITECTURE.md#risk-4-mouse-hook-removed-silently-on-timeout))
- [x] Author `docs/spikes/RESULTS.md` and update `docs/ARCHITECTURE.md` if any fallback is activated
- **Deliverables:** `docs/spikes/RESULTS.md`, spike benchmarks, ratified architecture.
- **Acceptance Criteria:** Every spike S1–S7 has recorded pass/fail measurements and a clear Go/No-Go decision.
- **Risks Addressed:** Risks 2, 4, 6, 7, 8.
- **Verification:** Local hardware benchmark logs committed in `docs/spikes/RESULTS.md`.

---

## Phase 1 — Capture Engine (Estimate: 4–5 weeks)

### M1.1 — Display & Window Enumeration
- [x] Implement Per-Monitor DPI Aware v2 manifest and coordinate helpers
- [x] Query exact rational refresh rate (`QueryDisplayConfig`) and supported Hz list (`EnumDisplaySettingsEx` + DXGI cross-check)
- [x] Enumerate capturable top-level windows with thumbnails/titles/bounds
- **Deliverables:** Display/window listing API in `capture-win`.
- **Acceptance Criteria:** Reports exact fractional Hz (e.g., 143.98 Hz) and full supported Hz list on multi-monitor mixed-DPI setups.
- **Verification:** Unit tests + manual multi-monitor check.

### M1.2 — Capture Backends (`CaptureSource` Trait)
- [x] Define `CaptureSource` trait for future macOS portability
- [x] Implement WGC backend (Win11 borderless `IsBorderRequired = false`, `IsCursorCaptureEnabled = false`)
- [x] Implement DXGI Desktop Duplication backend for Win10 full-display capture
- [x] Implement GPU region crop (`CopySubresourceRegion`) enforcing single-monitor region constraint in MVP
- **Deliverables:** Working WGC and DXGI capture backends at native physical resolution.
- **Acceptance Criteria:** Captured frames match native physical pixels with no cursor and no border on Win11 / Win10 displays.
- **Risks Addressed:** Risk 7.
- **Verification:** Integration test inspecting captured texture dimensions and timestamps.

### M1.3 — Hardware Encoding Pipeline (`VideoEncoder` Trait)
- [x] Define `VideoEncoder` trait and integrate FFmpeg GPL DLLs
- [x] Implement D3D11 VideoProcessor BGRA -> NV12 / YUV444 with explicit BT.709 limited VUI tags
- [x] Implement startup capability probe + cached throughput profile and fallback chain (HEVC HW -> AV1 HW -> H.264 HW -> `x264`)
- [x] Support Standard (4:2:0) and Pristine (HEVC 4:4:4) modes, VFR QPC timestamps, short GOP (~0.5 s), and fMP4 output
- **Deliverables:** `encode` crate writing playable VFR fMP4 files.
- **Acceptance Criteria:** Zero-copy D3D11 encode succeeds; `ffprobe` confirms VUI BT.709 limited tags and ~0.5 s GOP.
- **Risks Addressed:** Risks 3, 6, 8.
- **Verification:** `ffprobe` automated metadata inspection + throughput test.

### M1.4 — Audio Capture
- [x] Implement WASAPI loopback (system) and WASAPI shared-mode (mic) capture on dedicated threads
- [x] Anchor audio timestamps to shared QPC clock via `pu64QPCPosition`
- [x] Write separate Opus tracks and record track metadata in `recording.json`
- **Deliverables:** Dual-track QPC-anchored audio recording.
- **Acceptance Criteria:** Audio/video sync drift < 1 frame over a 10-minute test recording.
- **Risks Addressed:** Risk 11.
- **Verification:** Clapper/beep A/V sync test at start and end of 10-minute clip.

### M1.5 — Recording UX Flow
- [x] Implement system tray icon and configurable global hotkey
- [x] Build floating capture bar (display/window/region, mic/system toggles, native-Hz FPS chip with probe warnings, record button, optional countdown)
- [x] Build full-screen dim region selection overlay with live pixel dimensions
- [x] Build recording pill (timer, pause/resume writing `segments[]`, stop) excluded via `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`
- [x] Add pre-flight disk free-space check, HDR SDR-tonemap notice, and elevated/DRM notices
- **Deliverables:** End-to-end recording UX from tray to saved recording folder.
- **Acceptance Criteria:** Recording pill never appears in captured video; pause/resume produces clean segments.
- **Risks Addressed:** Risks 9, 10.
- **Verification:** Manual UX walkthrough + frame check confirming pill exclusion.

### M1.6 — Crash Recovery & Diagnostics
- [x] Verify fMP4 fragment flushing so force-killed recordings remain playable
- [x] Record dropped-frame counts and encoder telemetry in `recording.json`
- [x] Add toggleable debug stats overlay (delivered FPS, encode latency, drops)
- **Deliverables:** Crash-resilient recording pipeline and diagnostics.
- **Acceptance Criteria:** Killing the process mid-recording leaves a valid, playable `screen.mp4` up to the last flushed fragment.
- **Risks Addressed:** Risks 7, 8, 9.
- **Verification:** Forced-termination test (`Stop-Process -Force`) followed by `ffprobe` + playback check.

**Phase 1 Exit Gate:** 10-minute recording at 1440p@native-Hz within CPU (<5% target) and RAM (<250 MB target) budgets, A/V drift <1 frame, and playable output after forced kill.

---

## Phase 2 — Telemetry (Estimate: 2–3 weeks)

### M2.1 — `telemetry-format` Crate
- [x] Implement `"CTLM"` binary log writer and streaming reader with 12-byte record headers and CBOR payload framing
- [x] Implement `recording.json` and `project.json` structs with `schema_version` and forward-compatible unknown-record skipping
- [x] Add round-trip unit tests and fuzz tests for truncated/corrupt logs
- **Deliverables:** `telemetry-format` crate.
- **Acceptance Criteria:** Fuzzing passes with zero panics; truncated logs recover cleanly up to the last complete record/`Heartbeat`.
- **Verification:** `cargo test` + fuzz target run.

### M2.2 — Hook Thread, SPSC Ring & Watchdog
- [x] Define `InputRecorder` trait in `telemetry-win`
- [x] Implement `THREAD_PRIORITY_TIME_CRITICAL` hook thread (`WH_MOUSE_LL`), lock-free SPSC ring, and writer thread emitting 1 Hz `Heartbeat`
- [x] Implement 10 Hz `GetCursorPos` watchdog with auto-reinstall + `hook_gap` `Marker`, plus Raw Input (`RIDEV_INPUTSINK`) button backup
- **Deliverables:** Resilient 1 kHz mouse telemetry recorder.
- **Acceptance Criteria:** Callback execution < 50 us target; zero dropped events under synthetic CPU load.
- **Risks Addressed:** Risk 4.
- **Verification:** Stress test harness + timing histogram.

### M2.3 — Cursor Shape Capture & Vector Set
- [x] Poll `GetCursorInfo` on change, extract bitmap/hotspot, SHA-256 deduplicate into `cursors/<hash>.png`, and emit `CursorShapeDef` + `CursorShape`
- [x] Map standard Windows cursor IDs to `system_kind` enums
- [x] Create bundled vector SVG cursor set (`arrow`, `ibeam`, `hand`, `wait`, `resize_ns/ew/nesw/nwse`, `crosshair`, `not_allowed`, `move`) in `assets/cursors/`
- **Deliverables:** Deduplicated bitmap capture + vector cursor asset pack.
- **Acceptance Criteria:** Cursor transitions (arrow -> I-beam -> hand) record accurately with no duplicate PNG files on disk.
- **Verification:** Integration test clicking across text fields, links, and resize borders.

### M2.4 — Window Bounds, Focus & Caret Telemetry
- [x] Track foreground window bounds/state via WinEvent hooks (`WindowBounds`)
- [x] Implement isolated UIA thread with `CacheRequest` (rect + control type only), 100–200 ms `IUIAutomation2` timeouts, 10 Hz throttle, bounded drop-oldest queue, and per-process circuit breaker (`FocusRect`)
- [x] Add WinEvent + MSAA fallback and `GetGUIThreadInfo` caret polling (`CaretRect`)
- **Deliverables:** Smart focus and window-tracking telemetry.
- **Acceptance Criteria:** Zero text/names written to log; capture frame pacing unaffected against heavy Electron/Office apps.
- **Risks Addressed:** Risk 5.
- **Verification:** Telemetry dump inspection (privacy audit) + frame-time variance comparison.

### M2.5 — Telemetry Debug Viewer
- [x] Build lightweight debug overlay mode that draws raw telemetry cursor, click markers, and focus/window rects over the recorded video
- **Deliverables:** Alignment verification tool.
- **Acceptance Criteria:** Visual alignment within ±1 frame across a 10-minute recording, including moving captured windows.
- **Verification:** Side-by-side capture with cursor temporarily enabled vs. telemetry overlay.

**Phase 2 Exit Gate:** Raw telemetry cursor stays within ±1 frame of video over 10 minutes, window-capture moves track accurately, and stress testing shows zero hook gaps.

---

## Phase 3 — Editor & Motion Engine (Estimate: 6–8 weeks)

### M3.1 — Editor Shell & Project Model
- [x] Build editor window shell (preview top, single-row timeline bottom, contextual inspector right)
- [x] Implement `project.json` load/save, debounced autosave, and undo/redo command stack
- **Deliverables:** Persistent non-destructive project workspace.
- **Acceptance Criteria:** All edits undo/redo cleanly and survive app restart without modifying the recording folder.
- **Verification:** Unit tests for command stack + project round-trip.

### M3.2 — Preview Playback Pipeline
- [x] Implement Rust fMP4 demuxer serving samples to WebView2
- [x] Wire WebCodecs `VideoDecoder` -> Pass 0 `prelude_web.wgsl` -> shared WGSL compositor -> WebGPU canvas
- [x] Implement frame-accurate seek/scrub and Web Audio synchronized multi-track playback
- [x] Add WebCodecs decode-capability check with automatic background H.264 preview proxy generation if unsupported
- **Deliverables:** Smooth hardware-decoded editor preview.
- **Acceptance Criteria:** 60 fps scrubbing on a 1440p source; proxy fallback triggers cleanly when forced.
- **Risks Addressed:** Risks 3, 6.
- **Verification:** Playback benchmark + forced-unsupported-codec proxy test.

### M3.3 — Minimal Single-Row Timeline
- [x] Build timeline canvas/SolidJS view with playhead, trim handles, cut/delete ranges (`edits[]`), and zoom segment lane
- [x] Add snapping (clicks, segment edges, playhead) and full keyboard navigation
- **Deliverables:** Responsive single-row timeline.
- **Acceptance Criteria:** Zero dropped UI frames during scrub; cuts skip deleted ranges without shifting zoom segment source timestamps.
- **Verification:** UI component tests + manual keyboard-only edit walkthrough.

### M3.4 — `motion-core` Cursor Smoothing & Baking
- [x] Implement critically-damped spring cursor smoothing, idle hide/fade, cursor scaling, click ripple state, and `hook_gap` interpolation
- [x] Pre-bake 1 kHz typed-array tracks in a Web Worker (WASM) and natively in Rust
- [x] Add property tests verifying bit-identical output between native and WASM builds
- **Deliverables:** Deterministic `motion-core` crate (native + WASM).
- **Acceptance Criteria:** 1 minute of footage rebakes in < 16 ms target; native == WASM bit-for-bit across fuzz seeds.
- **Verification:** `cargo test` + WASM parity test in Vitest.

### M3.5 — Auto-Zoom & Camera Engine
- [x] Implement deterministic auto-zoom segment generator driven by clicks, `FocusRect`, and `CaretRect`
- [x] Implement segment ownership (`origin: auto | manual`, `edited: bool`) so regenerating replaces only untouched `auto` segments
- [x] Implement in-segment camera follow (dead-zone + spring), easing curves, hold duration, and zoom-in/out speed
- **Deliverables:** Complete non-destructive zoom system.
- **Acceptance Criteria:** Modifying global auto-zoom settings preserves user-edited/manual segments and updates untouched auto segments deterministically.
- **Verification:** Golden telemetry fixture tests.

### M3.6 — Zoom Fidelity in Shared Compositor
- [x] Implement single composed source-to-output matrix and regime-based WGSL resampling (`s > 1` mip + Catmull-Rom, `s == 1` static pixel-snapped point sample, static hold grid-snap, `s < 1` opt-in FSR 1 EASU + RCAS)
- [x] Compute `Z_max = capture_px / output_px`; show `"Sharp up to N.Nx"` in zoom inspector
- [x] Clamp auto-zoom default to `Z_max` unless `"Allow upscaling"` is enabled; show timeline markers on segments exceeding `Z_max`
- **Deliverables:** No-blur zoom rendering and UX guardrails.
- **Acceptance Criteria:** Preview render-path test ([ARCHITECTURE.md §7](./ARCHITECTURE.md#zoom-fidelity-acceptance-tests)) achieves target PSNR >= 45 dB and bit-exact 1:1 static pixels at `s == 1`.
- **Verification:** Automated test-pattern capture + readback PSNR check.

### M3.7 — Framing & Vector Cursor Atlas
- [x] Implement analytic solid/gradient and mipmapped image backgrounds, padding, rounded-corner SDF mask, and analytic rounded-box shadow
- [x] Integrate `resvg` (native + WASM) to rasterize vector cursors into size-bucketed (`sqrt(2)`) atlases; support switching to captured bitmaps
- **Deliverables:** Complete framing and crisp cursor rendering.
- **Acceptance Criteria:** Vector cursor edges remain crisp at 3x zoom; native and WASM `resvg` atlases match.
- **Verification:** Visual and pixel-diff test at 1x, 2x, and 3x zoom.

### M3.8 — Contextual Inspector & Editor Icons
- [x] Build contextual inspector panels (Clip, Zoom Segment, Cursor, Frame, Audio) showing only selected item controls
- [x] Add remaining micro-animated inline SVG icons (`cut`, `trim`, `zoom-in`, `zoom-out`, `magnet`, `undo`, `redo`, `play`, `export`) with `prefers-reduced-motion` support
- **Deliverables:** Complete editor UI.
- **Acceptance Criteria:** Every control serves a clear functional purpose (passes visual restraint checklist); zero unused sidebars/cards.
- **Verification:** Manual UI/accessibility review.

**Phase 3 Exit Gate:** 60 fps scrub on 1440p source, parameter rebake < 16 ms/min, and preview zoom-fidelity render-path test passes.

---

## Phase 4 — Export (Estimate: 3–4 weeks)

### M4.1 — Native `export` Crate & Pipelined Render Loop
- [x] Implement FFmpeg `d3d11va` decode -> native Pass 0 (`prelude_native.wgsl`) -> shared `wgpu` compositor -> readback -> FFmpeg encode
- [x] Implement 3-deep pipelined ring overlapping decode, upload, render, readback, and encode
- [x] Render CFR output holding last source frame while evaluating `motion-core` every output frame across `edits[]`
- **Deliverables:** Working native GPU export pipeline.
- **Acceptance Criteria:** Exports trimmed/cut VFR recordings into smooth CFR video with zero frame-order glitches.
- **Risks Addressed:** Risk 2.
- **Verification:** Integration export test + frame count/timestamp verification via `ffprobe`.

### M4.2 — Export Presets & GIF Engine
- [x] Implement MP4 presets: Web (H.264 High 4:2:0), High (HEVC/AV1), Archive/Pristine (`x264` High 4:4:4 / HEVC 4:4:4 slow) with quality-based RC + lookahead/multipass
- [x] Implement WebM presets (VP9/AV1) and "Web Loop" muted looping preset
- [x] Implement GIF export via `gifski` (50 / 33 / 25 fps only, timestamp-based frame accumulation, default max width 1280)
- [x] Display lossless zoom limit (`Z_max`) per output resolution preset and recommend the lossless-preserving size
- **Deliverables:** Full delivery preset suite.
- **Acceptance Criteria:** GIF frame delays match chosen FPS and total duration stays within 1 frame; Pristine 4:4:4 preserves coloured UI text.
- **Risks Addressed:** Risk 1.
- **Verification:** Automated container/stream verification per preset.

### M4.3 — Audio Mixdown & RNNoise
- [x] Mix system and mic tracks with per-track volume, mute, edit-list cuts, and QPC drift-compensated resampling
- [x] Integrate optional RNNoise denoising on the microphone track during export
- **Deliverables:** Clean multi-track audio export.
- **Acceptance Criteria:** Audio cuts align with video cuts without clicks/pops; RNNoise visibly reduces stationary background noise.
- **Risks Addressed:** Risk 11.
- **Verification:** Waveform/SNR check on noisy mic fixture.

### M4.4 — Export Dialog & Background Execution
- [x] Build export dialog with preset picker, resolution/`Z_max` indicator, estimated file size, progress bar, ETA, cancel, background export, and "Open Folder" action
- **Deliverables:** Polished export UX.
- **Acceptance Criteria:** Cancelling an export stops cleanly and removes partial output files.
- **Verification:** Manual cancel and background-export test.

### M4.5 — Preview/Export Parity & Zoom Fidelity Suite
- [x] Run golden-frame parity test comparing preview canvas readback vs. decoded export frames (target max `Delta E 2000 < 1.0`)
- [x] Run full Zoom Fidelity suite ([ARCHITECTURE.md §7](./ARCHITECTURE.md#zoom-fidelity-acceptance-tests)): (a) pre-encode PSNR >= 45 dB, (b) post-encode SSIM >= 0.98 / VMAF >= 95 via `libvmaf`, (c) animated zoom shimmer check
- **Deliverables:** Automated parity and fidelity test suite.
- **Acceptance Criteria:** All parity and fidelity thresholds pass.
- **Risks Addressed:** Risk 3.
- **Verification:** Automated test suite run.

**Phase 4 Exit Gate:** 1080p60 exports at >= 1.0x realtime on a mid-range GPU (target), and parity + zoom fidelity suites are green.

---

## Phase 5 — Hardening & 1.0 Release (Estimate: 3–4 weeks)

### M5.1 — Performance Optimization Pass
- [x] Profile against all budgets in [ARCHITECTURE.md §10](./ARCHITECTURE.md#10-performance-budgets)
- [x] Enable zero-copy D3D11 <-> D3D12 shared-handle export path (from Spike S6) if proven stable, keeping CPU-hop as fallback
- **Deliverables:** Tuned release build meeting performance targets.
- **Acceptance Criteria:** All §10 targets verified and logged.
- **Risks Addressed:** Risk 2, Risk 8.
- **Verification:** Release-mode profiling suite.

### M5.2 — Reliability & Compatibility Matrix
- [x] Execute 60-minute continuous recording soak test (memory leak, CPU, A/V drift < 1 frame)
- [x] Execute manual matrix checklist: Win10 2004+ vs. Win11, multi-monitor mixed-DPI, NVIDIA / AMD / Intel GPUs
- **Deliverables:** Signed-off compatibility report.
- **Acceptance Criteria:** Zero crashes, zero memory leaks, < 1 frame drift over 60 minutes.
- **Risks Addressed:** Risks 6, 7, 11.
- **Verification:** Completed manual matrix checklist.

### M5.3 — Accessibility & Interface Design Audit
- [x] Audit full keyboard-only workflow (record -> edit -> trim/cut -> zoom -> export)
- [x] Verify focus rings, WCAG AA contrast, `prefers-reduced-motion`, and visual restraint standards
- **Deliverables:** Accessibility & UI sign-off.
- **Acceptance Criteria:** Zero critical/major UX or accessibility defects.
- **Verification:** Manual audit checklist.

### M5.4 — Packaging, Signing & Licensing Compliance
- [x] Configure Tauri NSIS/MSI Windows installer and Tauri auto-updater
- [x] Bundle GPL FFmpeg DLLs with required GPL-3.0 license text, source-offer notice, and `THIRD_PARTY_NOTICES.md`
- [x] Configure code signing and first-run guidance (microphone/elevated-app permissions)
- **Deliverables:** Signed Windows installer with compliant notices.
- **Acceptance Criteria:** Clean install, launch, record, export, and uninstall on a fresh Windows VM.
- **Verification:** Fresh VM install test.

### M5.5 — Documentation
- [x] Write user guide, keyboard shortcuts reference, and troubleshooting (HDR, DRM, elevated apps, codec support)
- [x] Finalize `THIRD_PARTY_NOTICES.md` and GPL-3.0 compliance notes
- **Deliverables:** End-user and compliance documentation.
- **Acceptance Criteria:** Every known OS constraint and license notice is documented accurately.
- **Risks Addressed:** Risk 10.
- **Verification:** Documentation review against feature set and bundled binaries.

### M5.6 — Release 1.0
- [x] Run security & secret-leak preflight (`gitleaks`, dependency audit `cargo audit` / `npm audit`)
- [x] Write `CHANGELOG.md`, verify clean working tree, and tag `v1.0.0`
- **Deliverables:** Public v1.0.0 release.
- **Acceptance Criteria:** All preflight checks pass with zero untracked files or high-severity vulnerabilities.
- **Verification:** Release checklist sign-off.

---

## Phase 6 — Post-1.0 Backlog (Unordered)

- [ ] Monochrome light theme (CSS token swap)
- [ ] macOS backend (`ScreenCaptureKit` + `CGEventTap` behind existing `CaptureSource` / `InputRecorder` traits)
- [ ] Speed ramps per range with synchronized telemetry and audio time-remapping
- [ ] Scroll wheel telemetry (`Scroll` record) and scroll-driven camera panning
- [ ] Keyboard shortcut overlay (modifier combos only; never plain typed text)
- [ ] Webcam overlay track (picture-in-picture with rounded/circular mask)
- [ ] Multi-clip projects (concatenating multiple recordings on one timeline)
- [ ] Text and callout annotation overlays
- [ ] Native HDR10 capture and tone-mapped/HDR export
- [ ] APNG and animated WebP export presets
- [ ] Multi-monitor spanning region capture

---

## Tracking Conventions

- Update task checkboxes (`- [x]`) in `docs/ROADMAP.md` as each task finishes.

## Re-Plan Triggers

Stop and re-plan architecture before proceeding if any of the following occur:
1. Any Phase 0 spike (S1–S7) fails its exit criterion and requires changing a core stack or codec choice.
2. WebCodecs in WebView2 cannot hardware-decode the chosen recording codec across target GPUs, making proxy generation the default instead of an edge case.
3. Preview vs. export colour parity cannot meet the `Delta E 2000 < 1.0` target under the defined colour contract.
4. Pipelined CPU-hop export runs slower than `0.5x` realtime at 1080p60 on a mid-range GPU and shared-handle interop (S6) is blocked.
