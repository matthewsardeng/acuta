# Acuta Feature Verification Map

Every user-facing surface of Acuta is mapped below from the end user's point of view. Update these files whenever UI controls, shortcuts, or gotchas change (`maintain-verification-skill`).

| Feature | File | Primary Gate Command |
|---|---|---|
| Capture Bar, Window Shell & Lifecycle | [capture-bar-and-lifecycle.md](capture-bar-and-lifecycle.md) | `node tools/verify-acuta.mjs --feature capture-bar-and-lifecycle` |
| Recording Engine & Global Shortcuts | [recording-and-shortcuts.md](recording-and-shortcuts.md) | `node tools/verify-acuta.mjs --feature recording-and-shortcuts` |
| Mic & Speaker Device Selection | [audio-devices.md](audio-devices.md) | `node tools/verify-acuta.mjs --feature audio-devices` |
| Window Capture & Region Overlay | [region-and-window.md](region-and-window.md) | `node tools/verify-acuta.mjs --feature region-and-window` |
| Editor Playback & Export | [editor-and-export.md](editor-and-export.md) | `node tools/verify-acuta.mjs --feature editor-and-export` |
