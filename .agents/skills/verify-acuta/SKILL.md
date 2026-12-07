---
name: verify-acuta
description: Project-local verification harness for Acuta (Windows Tauri 2 + WebView2). Launches the real compiled acuta.exe binary, drives it over WebView2 CDP + Win32 probes, verifies real recordings/exports with ffprobe, and preserves proof screenshots and JSON reports. Use whenever proving any Acuta bugfix, feature, or UI change.
---

# Verify Acuta

Drive and verify the **real compiled Windows desktop binary** (`acuta.exe`, or legacy `recorder-app.exe` prior to P1.1) — never accept Vite browser-mode mocks (`PREVIEW_FALLBACK_SOURCES`) as proof.

## Launch

Build the standalone desktop binary with embedded `ui/dist` (always pass `--features tauri/custom-protocol` when building outside `tauri build`, otherwise WebView2 points at `devUrl` `localhost:1420`):

```powershell
pnpm --dir ui build; cargo build -p recorder-app --bin acuta --features tauri/custom-protocol
```

`tools/verify-acuta.mjs` launches the compiled binary with:
- Isolated `WEBVIEW2_USER_DATA_FOLDER` (fresh temp dir per run so existing WebView2 profiles do not swallow flags).
- Ephemeral `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<free_port>`.
- Zero extra dependencies: loads Playwright's `chromium.connectOverCDP` directly from `ui/node_modules/@playwright/test`.

## Doctor

Run this first whenever anything looks off to confirm the binary boots, WebView2 CDP attaches, Win32 sees the visible window, and real Tauri IPC is active:

```powershell
node tools/verify-acuta.mjs --doctor
```

Ready means `doctor.ok === true`: `webview2_cdp_attached`, `process_alive_and_window_visible`, and `tauri_ipc_present_not_vite_mock` all pass.

## Drive

Run a single mapped feature or the full suite:

```powershell
node tools/verify-acuta.mjs --feature capture-bar-and-lifecycle
node tools/verify-acuta.mjs --feature audio-devices
node tools/verify-acuta.mjs --feature region-and-window
node tools/verify-acuta.mjs --feature recording-and-shortcuts
node tools/verify-acuta.mjs --feature editor-and-export
node tools/verify-acuta.mjs --all
```

Optional flags:
- `--binary <path>` — target a specific binary (e.g. `target\release\acuta.exe` or an installed copy).
- `--evidence-dir <dir>` — save proof artifacts to a deterministic folder outside the repo.
- `--recording <dir>` — pass an existing recording folder to `editor-and-export`.

Selectors use stable ARIA roles/labels (`getByRole("button", { name: ... })`) and semantic containers (`.capture-bar`, `.bar-popover`, `.editor-shell`), never fragile coordinates.

## Evidence

Proof artifacts are written outside the git repository (default `%TEMP%\acuta-verify\<timestamp>\`):
- `report.json` — structured doctor checks, per-feature checks, console/page errors, and final verdict (`VERIFIED` or `NOT VERIFIED`).
- `capture-bar-idle.png` — real Win32 desktop screenshot cropped around the Acuta window with a 48px margin so stray opaque boxes are immediately visible.
- `recording-ffprobe.json` — `ffprobe` stream/format verification of real `screen.mp4` output.

Proof standards:
- Drive real UI controls and OS messages (`WM_CLOSE`, `GetWindowDisplayAffinity`), not internal setters or mocked fallbacks.
- Inspect real side effects on disk (`recording.json`, `screen.mp4`, `telemetry.bin`, exported media) and real screenshots.

## Cleanup

`tools/verify-acuta.mjs` wraps every run in `try/finally`:
- Disconnects CDP cleanly.
- Terminates **only** the exact spawned `child.pid` tree (`taskkill /PID <pid> /T /F`) if still alive after graceful close — never kills by process name.
- Removes only the temp `WEBVIEW2_USER_DATA_FOLDER`.
- **Never deletes `--evidence-dir`**: all screenshots and `report.json` survive cleanup.

## Helpers & Feature Map

- Executable harness: [`tools/verify-acuta.mjs`](../../../tools/verify-acuta.mjs)
- Feature map index: [`features/README.md`](features/README.md)
