# Recorder — Keyboard Shortcuts Reference

Every workflow in Recorder—from capture setup and region selection to timeline editing, zooming, and exporting—is fully operable from the keyboard.

---

## Global & Recording

| Shortcut | Context | Action |
|---|---|---|
| `Ctrl+Shift+R` | Global (Windows) | Start or stop recording (default; configurable in the Capture Bar) |
| `Ctrl+Shift+D` | Recording Pill | Toggle live debug stats overlay (FPS, encode latency, drops, backend) |
| `Tab` / `Shift+Tab` | Capture Bar / Recording Pill | Move focus across controls |
| `Enter` / `Space` | Capture Bar buttons | Activate control or open Display / Window / FPS popover |
| `ArrowUp` / `ArrowDown` | Open Capture Bar popover | Move through Display, Window, or FPS options |
| `Home` / `End` | Open Capture Bar popover | Jump to first or last popover option |
| `Escape` | Open Capture Bar popover | Close popover and restore focus to its trigger button |

> **Global hotkey rules:** Rebinding the global hotkey requires at least one modifier (`Ctrl`, `Alt`, `Shift`, or `Win`) combined with `A–Z`, `0–9`, `F1–F12`, or `Space` so normal typing is never intercepted.

---

## Region Selection Overlay

| Shortcut | Action |
|---|---|
| `ArrowLeft` / `ArrowRight` / `ArrowUp` / `ArrowDown` | Initialize a centered 60% crop box (if none exists) or nudge selection by `16 px` |
| `Shift+Arrow` | Nudge selection by `64 px` |
| `Alt+Arrow` | Resize selection by `16 px` (clamped to display bounds, minimum `32×32` CSS px) |
| `Alt+Shift+Arrow` | Resize selection by `64 px` |
| `Enter` | Confirm selected region and return focus to the `Region` button (ignored when the `Esc to cancel` button is focused) |
| `Escape` | Cancel region selection and return focus to the `Region` button |

---

## Editor (Global)

All editor global shortcuts are automatically disabled while the Export Dialog is open. `Ctrl+Z` and `Ctrl+Y` yield to native text editing when focus is inside a text/number input or textarea.

| Shortcut | Action |
|---|---|
| `Ctrl+Z` | Undo |
| `Ctrl+Y` or `Ctrl+Shift+Z` | Redo |
| `Ctrl+S` | Save project immediately |
| `Ctrl+E` | Open Export Dialog |

---

## Timeline — Playback & Navigation

Timeline shortcuts automatically yield when focus is inside an `<input>`, `<select>`, `<textarea>`, contenteditable element, focused timeline handle/segment, or open modal. When focus is on a push button or link, `Space` activates that button instead of toggling playback.

| Shortcut | Action |
|---|---|
| `Space` or `K` | Play / Pause |
| `ArrowLeft` / `ArrowRight` | Step backward / forward 1 frame (seamlessly skips deleted cut gaps) |
| `Shift+ArrowLeft` / `Shift+ArrowRight` | Step backward / forward `1 s` |
| `Alt+ArrowLeft` / `Alt+ArrowRight` | Jump to previous / next magnetic snap target (clicks, zoom edges, edit edges, clip bounds) |
| `J` / `L` | Seek backward / forward `1 s` |
| `Shift+J` / `Shift+L` | Seek backward / forward `5 s` |
| `Home` / `End` | Jump playhead to clip Trim In / Trim Out |
| `S` | Toggle magnetic snapping |
| `=` or `+` | Zoom timeline view in |
| `-` | Zoom timeline view out |
| `0` | Reset timeline view zoom to `1x` |
| `Escape` | Clear active cut marks / exit Cut mode, or deselect current zoom segment |

---

## Timeline — Trimming, Cutting & Zoom Segments

| Shortcut | Action |
|---|---|
| `[` | Set clip Trim In to current playhead |
| `]` | Set clip Trim Out to current playhead |
| `I` | Mark Cut In at current playhead |
| `O` | Mark Cut Out at current playhead |
| `X` | Apply marked cut range (if `I` and `O` are set), or toggle Cut drag mode |
| `Delete` or `Backspace` | Apply marked cut range (if set), or delete currently selected zoom segment |
| `Z` | Add a manual zoom segment at the current playhead |
| `,` / `.` | Select previous / next zoom segment and seek playhead to its start |
| `Shift+[` | Trim selected zoom segment start to current playhead |
| `Shift+]` | Trim selected zoom segment end to current playhead |

### Focused Timeline Handles & Segments

Use `Tab` to focus individual handles or zoom segments on the timeline for fine keyboard adjustment:

| Focused Control | Shortcut | Action |
|---|---|---|
| **Trim In / Trim Out handle** (`role="slider"`) | `ArrowLeft` / `ArrowRight` | Adjust trim edge by `±100 ms` |
| **Trim In / Trim Out handle** | `Shift+ArrowLeft` / `Shift+ArrowRight` | Adjust trim edge by `±1 s` |
| **Zoom segment body** | `ArrowLeft` / `ArrowRight` | Nudge segment timing by `±100 ms` (preserves duration) |
| **Zoom segment body** | `Shift+ArrowLeft` / `Shift+ArrowRight` | Nudge segment timing by `±500 ms` |
| **Zoom segment body** | `Delete` / `Backspace` | Delete zoom segment |
| **Zoom start / end handle** | `ArrowLeft` / `ArrowRight` | Resize zoom edge by `±100 ms` |
| **Zoom start / end handle** | `Shift+ArrowLeft` / `Shift+ArrowRight` | Resize zoom edge by `±500 ms` |

---

## Export Dialog

| Shortcut | Action |
|---|---|
| `Tab` / `Shift+Tab` | Cycle focus within the modal dialog (focus trapped inside dialog) |
| `Escape` | Close dialog and restore focus to the trigger control |

---

## Telemetry Debug Viewer

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause (yields to focused buttons) |
| `ArrowLeft` / `ArrowRight` | Step backward / forward 1 frame |
