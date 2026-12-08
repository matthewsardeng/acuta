# Editor Playback & Export

## Sub-features
- Editor window opens cleanly with a real recorded clip (`recorder-media://` streaming, WebCodecs/WebGPU preview, or automatic H.264 preview proxy).
- Non-destructive timeline scrubbing, trim/cut edits, auto-zoom segments, and contextual inspector.
- Export dialog with MP4 / WebM / GIF presets, progress bar, cancel, and `ffprobe`-valid output files.

## How to get to it (user POV)
1. Stop a recording (stays on Capture Bar with "Open in Editor" notice) and click Open in Editor, or click Open Editor from the Capture Bar / Tray.
2. Scrub the timeline, adjust framing/zoom/cursor/audio controls in the contextual inspector, and verify preview updates smoothly.
3. Click Export, pick a preset, run export, and verify the resulting video file plays cleanly.
4. Click Close (`X`) on the Capture Bar while Editor is open — Editor stays alive, and clicking **Recorder** in the Editor toolbar restores the Capture Bar.

## Driving it with verify-acuta
```powershell
node tools/verify-acuta.mjs --feature editor-and-export
```
Or target a specific recording folder with `--recording <path-to-recording-folder>`.

Records a real Display clip, verifies Editor auto-opens with a matched recording selector, captures `editor-main-webview.png` and `editor-preview-crop.png` (asserting non-black WebGPU/WebCodecs preview), tests scrub/playback, trim/cut/restore, inspector tabs, auto-zoom/manual zoom, undo/redo, exports real Web MP4 + GIF verified by `ffprobe` and `ffmpeg signalstats` (`export-mp4-ffprobe.json`, `export-gif-ffprobe.json`), captures `export-dialog-webview.png`, and opens Telemetry Debug Viewer (`debug-viewer-webview.png`) with zero console/page errors.

## Gotchas
- Requires a valid recording folder (produced by `recording-and-shortcuts` or passed via `--recording`) to test real media playback and export.
