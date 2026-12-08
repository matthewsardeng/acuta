# Capture Bar, Window Shell & Lifecycle

## Sub-features
- Process & Task Manager identity (`acuta.exe`, not `recorder-app.exe`).
- True-transparent frameless floating pill with zero OS Mica/Acrylic rectangular box behind it.
- Dynamic window height that tightly hugs the pill when idle and expands only while a popover or notice is open.
- Explicit Minimize and Close controls on the Capture Bar.
- Independent window lifecycle: clicking Capture Bar Close (`X`) or sending `WM_CLOSE` hides only the Capture Bar if the Editor (or Telemetry Viewer) is open; when no other window or active recording/export remains, it cleanly terminates `acuta.exe` (exit code 0).

## How to get to it (user POV)
1. Launch Acuta from Start Menu / desktop / compiled binary.
2. Observe the floating capture pill on the desktop — there should be no dark grey rectangular box around it.
3. Verify Task Manager shows `acuta.exe`.
4. Click Minimize to tuck Acuta away, restore via taskbar/tray, then right-click taskbar icon -> Close window (or click the bar's Close button) to exit cleanly.

## Driving it with verify-acuta
```powershell
node tools/verify-acuta.mjs --feature capture-bar-and-lifecycle
```
Dismisses first-run notice if present, asserts `ProcessName === "acuta"`, idle logical window height `<= 120px`, transparent `html`/`body` with `data-vibrancy="none"`, presence of Minimize and Close buttons, dynamic window expand on Display popover open (`> idle + 30px`) and shrink back (`<= 120px`) on Escape, `.shell__meta` dark obsidian backing with zero horizontal overflow, Capture Source keyboard roving (`ArrowRight`/`ArrowLeft`), Settings popover focus-in / Escape restore / outside-click dismissal, saves `capture-bar-webview.png` + `capture-bar-popover-webview.png` + `capture-bar-idle.png`, and sends Win32 `WM_CLOSE` asserting clean process exit within 5s.

## Gotchas
- Standalone `cargo build` binaries must be built with `--features tauri/custom-protocol` (after `pnpm --dir ui build`) so WebView2 embeds `ui/dist` instead of connecting to `devUrl` `localhost:1420`.
- All pre-P1.1 lifecycle and box-background defects are resolved and verified on `target/release/acuta.exe`.
