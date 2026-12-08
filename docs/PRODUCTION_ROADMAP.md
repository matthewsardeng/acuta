# Acuta - Production-Readiness Hardening Roadmap (v1.0)

This roadmap drives Acuta from buggy RC1 to a verified, slop-free v1.0 production release on branch `hardening/v1.0-prod`. Every milestone follows `sardine-mode` and **cannot** be ticked `- [x]` until the real compiled `acuta.exe` passes its mapped `verify-acuta` gate (never Vite browser mocks).

## Rules of Execution
- **Branch:** `hardening/v1.0-prod` only (never commit directly to `main`).
- **Status Legend:** `- [ ]` Todo, `- [x]` Verified Done.
- **Checkpoint Cadence:** Interactive milestone-by-milestone execution on Windows; pause after every verified milestone for hands-on testing before advancing.
- **Mandatory Proof:** Desktop/hardware milestones cannot be marked `- [x]` until `node tools/verify-acuta.mjs --feature <name>` returns `"verdict": "VERIFIED"` against the real compiled `acuta.exe` (never Vite browser mocks).
- **Anti-Slop Gate:** Run `deslop` on every diff before committing; keep changes minimal (`ponytail`) without cutting tests or invariants.

---

## Phase P1 - Core Product & OS Fixes (Blockers)

### P1.1 - Binary Identity (`acuta.exe`), Zero-Box Transparent HUD & Taskbar Close/Minimize
- [x] Rename compiled binary to `acuta.exe` (`[[bin]] name = "acuta"` in `crates/app/Cargo.toml`, update bundle/updater/scripts/tests/docs so Task Manager shows `acuta.exe`).
- [x] Remove `apply_window_vibrancy` from frameless `main` and `recording-pill` windows (keep native Mica only on full framed windows `editor` and `debug-viewer`).
- [x] Enforce transparent `html, body, #root` for `capture`, `pill`, and `region` views, and implement dynamic `main` window sizing that tightly hugs the pill (`<= 140px` logical height idle) and expands only while a popover or notice is open.
- [x] Add explicit Minimize and Close buttons (plus quick Editor button) to `CaptureBar.tsx` and grant required Tauri window permissions in `crates/app/capabilities/default.json`.
- [x] Remove `WindowEvent::CloseRequested` `api.prevent_close()` in `crates/app/src/lib.rs` so Taskbar "Close window" (`WM_CLOSE`), Alt+F4, and the bar Close button cleanly stop any active session and exit `acuta.exe` with exit code 0.
- **Required Skills:** `sardine-mode`, `verify-acuta`, `deslop`, `ponytail`.
- **Exit Gate:** `node tools/verify-acuta.mjs --feature capture-bar-and-lifecycle` returns `VERIFIED` + desktop screenshot confirms zero grey box.

### P1.2 - Reliable Recording Pipeline, IPC Hardening & Rust-Backed Global Shortcuts
- [x] Audit and harden `ui/src/ipc.ts` and `crates/app/capabilities/default.json` (adopt `@tauri-apps/api` or verify full Tauri v2 invoke/event reliability so commands and events never silently drop).
- [x] Handle Start/Stop AND Pause/Resume global hotkeys directly in Rust (`crates/app/src/hotkey.rs` + `crates/app/src/lib.rs`) using persisted target/audio preferences so shortcuts work reliably whether Capture Bar is focused, minimized, or hidden; surface registration conflicts clearly.
- [x] Fix `crates/app/src/session.rs` audio initialization so missing/denied mic or speaker degrades gracefully with a clear notice instead of aborting video capture.
- [x] Diagnose and fix any real-hardware WGC/DXGI/FFmpeg/WDA recording defects surfaced by `verify-acuta` until Display recording reliably writes `screen.mp4`, `recording.json`, and `telemetry.bin` and opens cleanly in Editor.
- **Required Skills:** `sardine-mode`, `diagnosing-bugs`, `verify-acuta`, `deslop`.
- **Exit Gate:** `node tools/verify-acuta.mjs --feature recording-and-shortcuts` returns `VERIFIED` (`ffprobe`-valid non-black `screen.mp4`, WDA exclusion `0x11` verified, real hotkey toggle verified).

### P1.2b - Region Lifecycle, Alert Contrast & `verify-acuta` Reliability
- [x] Replace async `overlay.close()` with immediate `overlay.destroy()` + teardown wait in `crates/app/src/lib.rs` (`open_region_overlay_blocking`, `confirm_region_selection`, `cancel_region_selection`) to eliminate the `region-overlay` duplicate-label race.
- [x] Revert `targetKind` to the previous non-region source in `ui/src/components/CaptureBar.tsx` when cancelling the Region overlay with no region selected.
- [x] Fix `.notice-row--critical` contrast on transparent capture surfaces in `ui/src/App.css` (dark obsidian surface + crimson border/accent bar so text stays high-contrast over light and dark wallpapers).
- [x] Fix `tools/verify-acuta.mjs` cross-feature isolation (reset Display before recording, close Editor window cleanly after checks, match exact `/^Acuta$/i` Capture Bar window), add locked-workstation detection (`INCONCLUSIVE` when locked), and harden `captureWindowRegionScreenshot` (`$ErrorActionPreference = 'Stop'` + `PrintWindow(PW_RENDERFULLCONTENT)` fallback).
- **Required Skills:** `sardine-mode`, `verify-acuta`, `deslop`, `ponytail`.
- **Exit Gate:** Combined single run `node tools/verify-acuta.mjs --doctor --feature region-and-window --feature recording-and-shortcuts --feature editor-and-export --feature capture-bar-and-lifecycle` returns `VERIFIED`.

### P1.3 - Split Mic & Speaker Device Selection + Settings Popover
- [x] Add `mic_device_id: Option<String>` and `system_device_id: Option<String>` to `StartRecordingRequest` and `AppSettings` (persisted in `settings.json`), and wire both into `DualAudioConfig` in `crates/app/src/session.rs` (replacing hardcoded `None`).
- [x] Upgrade Capture Bar audio controls to split quick-mute button + chevron device-picker popover listing real WASAPI capture/render devices with default badge and live refresh.
- [x] Organize the primary Capture Bar into the compact layout `[Display | Window | Region] | [Mic ▾] [Speaker ▾] | [FPS ▾] [Record] | [⚙] [Editor] [-] [×]`, moving Countdown (`0s/3s/5s`), Start/Stop & Pause/Resume shortcut editors, and Quality mode into one crisp `⚙` Settings popover.
- **Required Skills:** `sardine-mode`, `tdd`, `verify-acuta`, `deslop`.
- **Exit Gate:** `node tools/verify-acuta.mjs --feature audio-devices` returns `VERIFIED` + real recording uses selected device IDs.

### P1.4 - Window Capture & Region Overlay Completion
- [x] Filter out Acuta's own windows, zero-size/cloaked UWP ghosts, and uncapturable tool windows in `crates/capture-win/src/window.rs`; refresh live when opening Window picker; handle closed/elevated/minimized target windows cleanly.
- [x] Upgrade `ui/src/components/RegionOverlay.tsx` with draggable corner/edge resize handles, re-drag adjustment, multi-DPI coordinate verification, and explicit Confirm / Cancel controls.
- **Required Skills:** `sardine-mode`, `tdd`, `verify-acuta`, `deslop`.
- **Exit Gate:** `node tools/verify-acuta.mjs --feature region-and-window` returns `VERIFIED` + real Window and cropped Region recordings verified via `ffprobe`.

---

## Phase P2 - Strict Anti-Slop Linting

### P2.1 - Migrate `ui/` Linting to `@cloudflare/oxlint-config`
- [x] Follow `migrate-oxlint-config`: install `oxlint` and `@cloudflare/oxlint-config` in `ui/`, create `ui/oxlint.config.ts`, keep Biome strictly for formatting (`biome format`), and update `ui/package.json` (`lint` runs oxlint + biome format check) and `.github/workflows/ci.yml`.
- [x] Commit a passing baseline, then ratchet high-value anti-slop rules (unsafe `any`, floating promises, unused variables/imports, dead branches) cleanly with passing tests.
- **Required Skills:** `migrate-oxlint-config`, `sardine-mode`, `deslop`.
- **Exit Gate:** `pnpm --dir ui lint`, `pnpm --dir ui typecheck`, `pnpm --dir ui test` 100% green.

---

## Phase P3 - Monochrome Precision-Instrument UI/UX Redesign (Zero Slop)

### P3.1 - Capture Surfaces Redesign (Capture Bar, Popovers, Region Overlay, Recording Pill)
- [x] Apply `impeccable`, `better-interface` (`better-layout`, `better-colors`, `better-typography`, `better-ui`, `better-accessibility`, `better-motion`, `better-writing`), `emil-design-eng`, and `break-ui` across Capture Bar, Popovers (Display/Window/Mic/Speaker/FPS), Region Overlay, and Recording Pill.
- [x] Enforce Acuta's monochrome dark precision-instrument identity: calibrated obsidian surfaces, crisp 1px specular borders, optical alignment, keyboard roving/focus rings, <=180ms snappy motion respecting `prefers-reduced-motion`, zero decorative cards/neon/gradients.
- [x] Stress-test worst-case data (long window/device names, missing mic, small regions, 100%/150%/200% DPI).
- **Required Skills:** `impeccable`, `better-interface`, `emil-design-eng`, `break-ui`, `sardine-mode`, `verify-acuta`.
- **Exit Gate:** Real desktop screenshots visually verified + `capture-bar-and-lifecycle`, `audio-devices`, `region-and-window` all `VERIFIED`.

### P3.2 - Editor & Export Dialog Redesign + Real Media E2E
- [x] Apply the same monochrome precision-instrument design system to `EditorShell`, `Timeline`, `ContextualInspector`, `ExportDialog`, and `TelemetryDebugViewer`.
- [x] Prove real end-to-end clip journey inside `acuta.exe`: record real clip → auto-open Editor → non-black WebGPU/WebCodecs preview & smooth scrub → trim/cut + auto-zoom + undo/redo → real Web MP4 and GIF exports verified by `ffprobe`, fixing any real playback/export defects uncovered along the way.
- **Required Skills:** `impeccable`, `better-interface`, `emil-design-eng`, `sardine-mode`, `verify-acuta`.
- **Exit Gate:** `node tools/verify-acuta.mjs --feature editor-and-export` returns `VERIFIED` with `ffprobe`-valid exported MP4 + GIF + clean real Editor screenshot.

---

## Phase P4 - Architecture Deepening & Anti-Slop Hardening

### P4.1 - Architecture Deepening & Thermo-Nuclear Quality Pass
- [x] Run `improve-codebase-architecture`, `thermo-nuclear-code-quality-review`, and `deslop` on hotspots (`crates/app/src/lib.rs`, `crates/app/src/session.rs`, `ui/src/components/CaptureBar.tsx`).
- [x] Decompose god files into deep, clean-seam modules; remove dead code, duplicate state, and shallow wrappers.
- **Required Skills:** `improve-codebase-architecture`, `thermo-nuclear-code-quality-review`, `deslop`, `sardine-mode`, `verify-acuta`.
- **Exit Gate:** `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test`, `pnpm --dir ui lint`, `pnpm --dir ui typecheck`, `pnpm --dir ui test`, `gitleaks`, and `node tools/verify-acuta.mjs --all` all 100% green.

---

## Phase P5 - Production Packaging & Release Sign-Off

### P5.1 - Release Installer Build, Installed-Binary Smoke Test & Security Sign-Off
- [x] Build release NSIS/MSI installers (`acuta.exe` + bundled GPL FFmpeg DLLs + GPL notices).
- [x] Run `node tools/verify-acuta.mjs --all --binary target\release\acuta.exe` and confirm every feature returns `VERIFIED`.
- [x] Run `gitleaks`, `cargo audit` / `pnpm audit`, and update `CHANGELOG.md` and `README.md`.
- **Required Skills:** `sardine-mode`, `verify-acuta`, `deslop`.
- **Exit Gate:** Full `verify-acuta --all` `VERIFIED` on release binary, zero high/critical security findings, clean working tree on `hardening/v1.0-prod`.

---

## Known Bugs & Harness Fixes

*(All 5 defects discovered during P1.1/P1.2 testing are now tracked directly in **P1.2b** above.)*
