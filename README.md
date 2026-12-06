# Recorder

Recorder is a Windows desktop screen recorder and non-destructive video editor built with Tauri, Rust, SolidJS, WebCodecs, WebGPU, and wgpu.

## Capabilities

- Native-resolution variable frame rate capture for displays, windows, and single-monitor regions using Windows Graphics Capture and DXGI Desktop Duplication.
- Hardware-accelerated fragmented MP4 encoding (HEVC, AV1, H.264, with libx264 fallback) and separate QPC-anchored WASAPI system and microphone Opus audio tracks.
- 1 kHz pointer, cursor shape, window bounds, UI Automation focus rectangle, and text caret telemetry stored in an append-only binary log.
- Non-destructive timeline editing, deterministic cursor smoothing, auto-zoom, and single-pass shader resampling shared between editor preview and native GPU export.
- Export presets for MP4, WebM, muted Web Loop, and GIF via gifski, with optional RNNoise microphone denoising.

## Download

Prebuilt Windows x64 installers (`Recorder_<version>_x64-setup.exe` and `Recorder_<version>_x64_en-US.msi`) with SHA-256 checksums are available on the [Releases](https://github.com/matthewsardeng/recorder/releases) page.

## System Requirements

- Windows 10 version 2004 (build 19041) or later, or Windows 11 (64-bit x64).
- Microsoft Edge WebView2 Runtime.
- Direct3D 11/12 capable GPU (NVIDIA NVENC, Intel QSV, or AMD AMF recommended; CPU fallback included).

## Building from Source

Prerequisites: Rust toolchain with the `wasm32-unknown-unknown` target, MSVC Build Tools, Node.js, `pnpm`, and the Tauri CLI.

```powershell
powershell -File tools/vendor-ffmpeg.ps1
pnpm --dir ui install
pnpm --dir ui build
cargo test --workspace
cargo tauri build
```

## Documentation

- [User Guide](./docs/USER_GUIDE.md)
- [Keyboard Shortcuts](./docs/KEYBOARD_SHORTCUTS.md)
- [Troubleshooting](./docs/TROUBLESHOOTING.md)
- [Architecture](./docs/ARCHITECTURE.md)
- [Roadmap](./docs/ROADMAP.md)
- [Changelog](./CHANGELOG.md)
- [Contributing](./CONTRIBUTING.md)
- [Third-Party Notices](./THIRD_PARTY_NOTICES.md)

## License

Distributed under the GNU General Public License, Version 3 (`GPL-3.0-only`). See [LICENSE](./LICENSE) and [SOURCE_OFFER.txt](./SOURCE_OFFER.txt).
