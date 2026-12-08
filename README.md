<p align="center">
  <img src="./docs/media/acuta-banner.png" alt="Acuta: Lightweight, high-FPS Windows screen recorder and non-destructive video editor with no-blur zoom" width="100%" />
</p>

## Demo

https://github.com/user-attachments/assets/264f8683-d405-4661-b253-e92524a7e710

## Highlights

- **Native Windows capture**: Full display, window, and region capture with hardware encoding (NVENC, QSV, AMF, or CPU fallback) and dual-track system and microphone audio.
- **No-blur zoom**: Deterministic auto-zoom and manual zoom segments with single-pass resampling and lossless zoom headroom guardrails.
- **Non-destructive editor**: Trim, interior cuts, cursor smoothing, framing, and preview/export parity without modifying source recordings.
- **Flexible export**: MP4, WebM, Web Loop, and GIF presets with optional microphone denoising.

## Download

Prebuilt Windows x64 installers (`.exe` and `.msi`) and `SHA256SUMS.txt` are available on [GitHub Releases](https://github.com/matthewsardeng/acuta/releases/latest).

## System Requirements

- Windows 10 (version 2004 / build 19041 or later) or Windows 11 (64-bit x64)
- Microsoft Edge WebView2 Runtime (installed automatically if absent)
- Direct3D 11/12 GPU (NVIDIA NVENC, Intel QSV, or AMD AMF recommended; CPU fallback included)

## Building from Source

Requires Rust (with the `wasm32-unknown-unknown` target), MSVC Build Tools, Node.js 22+, and `pnpm` 10+.

```powershell
powershell -File tools/vendor-ffmpeg.ps1
cargo build -p motion-core --lib --target wasm32-unknown-unknown --release
cargo build -p render --lib --target wasm32-unknown-unknown --release
pnpm --dir ui install
pnpm --dir ui build
Push-Location crates/app; pnpm dlx @tauri-apps/cli@2 build --bundles nsis msi; Pop-Location
```

## Documentation

- [User Guide](./docs/USER_GUIDE.md)
- [Keyboard Shortcuts](./docs/KEYBOARD_SHORTCUTS.md)
- [Troubleshooting](./docs/TROUBLESHOOTING.md)
- [Architecture](./docs/ARCHITECTURE.md)
- [Changelog](./CHANGELOG.md)
- [Contributing](./CONTRIBUTING.md)
- [Third-Party Notices](./THIRD_PARTY_NOTICES.md)

## License

Licensed under the GNU General Public License v3.0 (`GPL-3.0-only`). See [LICENSE](./LICENSE) and [SOURCE_OFFER.txt](./SOURCE_OFFER.txt).
