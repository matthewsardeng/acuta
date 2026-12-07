# Window Capture & Region Overlay

## Sub-features
- Live-refreshed Window picker (`Open windows` + `Refresh`) listing real capturable top-level windows (excluding Acuta's own windows, invisible/cloaked UWP ghosts, zero-size/tiny `<32px` windows, non-root child windows, and click-through/no-activate overlays).
- Clean preflight and recording guards for closed, minimized, hidden/cloaked, and elevated (UIPI) target windows.
- Full-screen transparent Region selection overlay on the target display with drag-to-select, 8 draggable corner/edge resize handles, interior box drag-to-move, re-drag replacement, physical pixel dimensions readout, explicit Confirm / Cancel controls, keyboard arrow/Alt+arrow adjust, and Esc-to-cancel.
- Real WGC window capture (including odd-dimension flooring) and GPU-cropped region capture producing valid `screen.mp4` matching target dimensions.

## How to get to it (user POV)
1. Click Window on the Capture Bar, pick an open app window (or click Refresh), and record it.
2. Click Region on the Capture Bar, drag a rectangle on screen, adjust edges/corners or move the box if needed, click Confirm (or press Enter / Esc to cancel), and record the region.

## Driving it with verify-acuta
```powershell
node tools/verify-acuta.mjs --feature region-and-window
```
Spawns a real WinForms target window, verifies Window picker listing + self-exclusion + Refresh, verifies minimized/closed window preflight blocking, records a real Window capture (`ffprobe` + non-black check), tests Region overlay Escape cancellation, draws + resizes + moves + confirms a Region on `view=region`, and records a real GPU-cropped Region capture verifying exact `screen.mp4` dimensions and non-black pixels.

## Gotchas
- Always reset the Capture Bar source back to Display after `region-and-window` so subsequent features run isolated.
- Always terminate the spawned WinForms test window PID in `finally`.
