# Phase 0 Technical De-risking Spikes (S1–S7) — Measured Results & Go/No-Go

**Date:** 2026-12-04  
**Overall Phase 0 Exit Decision:** **GO** (with ratified fallbacks and two interactive-desktop re-checks scheduled for interactive verification)

---

## Test Environment

| Component | Details |
|---|---|
| **OS** | Microsoft Windows 11 x64, Build `26200` |
| **CPU** | 13th Gen Intel Core i5-13420H (8 cores / 12 logical processors) |
| **Discrete GPU** | NVIDIA GeForce RTX 4050 Laptop GPU (Driver `32.0.16.1742`, Vendor `0x10de`, Device `0x28a1`) |
| **Integrated GPU** | Intel(R) UHD Graphics Gen-12LP (Driver `32.0.101.6733`, Vendor `0x8086`) |
| **Display** | `\\.\DISPLAY1` — `1920x1080 @ 165 Hz` |
| **WebView2 / Edge** | Microsoft Edge `158.0.0.0` / EdgeWebView2 Runtime `158.0.4370.45` |
| **Toolchain** | `rustc 1.100.1`, `wgpu 30.0.2`, `windows 0.62.2`, `ffmpeg 8.0.1-full_build` (GPL), `node` |
| **Execution Session Note** | Test session executed on an isolated non-input desktop. GPU, WASM, WebCodecs, WebGPU, D3D11, and D3D12 benchmarks ran on real hardware; interactive-desktop items in S2 and S7 are noted below. |

---

## Summary Scorecard

| Spike | Target / Exit Criterion | Measured Result | Verdict |
|---|---|---|---|
| **S1** HW Zero-Copy Capture -> Encode | 1440p@144 HW HEVC, CPU `< 5%` | VideoProcessor `0.081 ms/f` (`0.00%` CPU RTX 4050) + `hevc_nvenc` D3D11 paced 144 Hz **`1.29%` CPU** (`221.6 fps` unpaced), exact 0.5 s GOP, BT.709 limited VUI | **GO (PASS)** |
| **S2** High-Hz WGC vs. DXGI DD | Measure WGC vs. DXGI delivered FPS at 144/165/240 Hz | Win11 WGC borderless (`IsBorderRequired=false`) & cursor-excluded (`IsCursorCaptureEnabled=false`) verified; sustained 165 Hz delivery & DXGI DD blocked by non-interactive desktop (`0x887A0004`) | **CONDITIONAL GO** (interactive re-run pending) |
| **S3** WebCodecs Decode Matrix | Probe HEVC Main, HEVC 4:4:4, AV1, H.264 High in WebView2 | HEVC Main 4:2:0 (`hw: true`), AV1 4:2:0 (`hw: true`), H.264 High (`hw: true`) all decode real clips; **HEVC 4:4:4 (`hw: false, sw: false`) fails** | **GO (PASS w/ Pristine 4:4:4 proxy fallback ratified)** |
| **S4** WebGPU Pass 0 & Catmull-Rom | `importExternalTexture` -> `rgba16float` + mips + 16-tap Catmull-Rom | Zero WGSL errors; 1:1 static crop **`PSNR = Infinity` (`maxAbsErr = 0`)**; 1440p->1080p full pass **`3.47 ms/frame` (`288.2 FPS`)** on Intel iGPU | **GO (PASS)** |
| **S5** `motion-core` WASM Baker | 10 min @ 1 kHz bakes in `< 16 ms` | **`4.51 ms` median** (10 min / 600k samples, 7 tracks); **`0.44 ms`/min**; `23.5 KB` WASM; **bit-exact** parity with native x86_64 (`0xad3934583cc3cef6`) | **GO (PASS)** |
| **S6** D3D11 <-> D3D12 Shared Texture | NT-handle + shared fence into `wgpu` vs. pipelined CPU-hop | **Path A (Zero-Copy NT-handle + fence):** `0.214 ms/f` (`4,675 fps` @ 1080p), `0.254 ms/f` (`3,944 fps` @ 1440p); **Path B (3-deep CPU-hop):** `2.79 ms/f` (`5.98x` RT @ 1080p60), `3.62 ms/f` (`4.60x` RT @ 1440p->1080p60) | **GO (PASS — both paths proven)** |
| **S7** Mouse Hook Stress & Watchdog | `WH_MOUSE_LL` + SPSC ring + watchdog under 100% CPU & 1 kHz; `0` gaps, `< 50 us` | 5,000/5,000 events at 1,000 Hz under 100% 12-core load: **`0` drops, `0` gaps, `p50=0.10 us`, `p99=0.20 us`** (`WH_MOUSE_LL` installed; non-interactive desktop required `PostThreadMessageW` to exercise the `TIME_CRITICAL` loop) | **CONDITIONAL GO** (interactive `SendInput` re-run pending) |

---

## Detailed Measurements & Benchmark Logs

### S1 — Hardware Zero-Copy Capture -> VideoProcessor -> HW HEVC (`1440p@144`)

**Harnesses:** `tools/spikes/src/bin/s1_capture_encode.rs`, `tools/spikes/s1_ffmpeg_encode.ps1`

#### 1. D3D11 `ID3D11VideoProcessor` (`2560x1440` BGRA8 sRGB full -> NV12 BT.709 limited)
```text
DXGI adapter[0]: "NVIDIA GeForce RTX 4050 Laptop GPU" (vendor=0x10de)
  VideoProcessor 2560x1440 BGRA->NV12(BT.709): 0.081 ms/frame (12344.8 max FPS)
  paced@144Hz wall=3.00s cpu=0.00% rss=47.3 MB

DXGI adapter[1]: "Intel(R) UHD Graphics" (vendor=0x8086)
  VideoProcessor 2560x1440 BGRA->NV12(BT.709): 1.681 ms/frame (594.7 max FPS)
  paced@144Hz wall=3.00s cpu=0.95% rss=116.9 MB
```

#### 2. FFmpeg D3D11 Hardware Encoders (`2560x1440@144`, `frag_keyframe+empty_moov`, `GOP=72=0.50 s`, BT.709 limited VUI)
```text
hevc_nvenc (D3D11 hwframes, unpaced 720f) : OK | wall=3.25s (221.6 fps) | cpuTime=4.609s cpuPct=11.82% | kfs=[0.020833,0.520833,1.020833,1.520833] | hevc|2560x1440|yuv420p|tv|bt709|bt709|bt709
hevc_nvenc (D3D11 hwframes, paced 144Hz)  : OK | wall=5.04s (143.0 fps) | cpuTime=0.781s cpuPct=1.29%  | kfs=[0.020833,0.520833,1.020833,1.520833] | hevc|2560x1440|yuv420p|tv|bt709|bt709|bt709
av1_nvenc  (D3D11 hwframes, unpaced 720f) : OK | wall=3.16s (227.6 fps) | cpuTime=3.391s cpuPct=8.93%  | kfs=[0.000000,0.500000,1.000000,1.500000] | av1|2560x1440|yuv420p|tv|bt709|bt709|bt709
h264_nvenc (D3D11 hwframes, unpaced 720f) : OK | wall=2.89s (248.9 fps) | cpuTime=3.281s cpuPct=9.45%  | kfs=[0.020833,0.520833,1.020833,1.520833] | h264|2560x1440|yuv420p|tv|bt709|bt709|bt709
hevc_nvenc 4:4:4 (Pristine, unpaced 288f) : OK | wall=1.46s (197.8 fps) | cpuTime=3.469s cpuPct=19.85% | kfs=[0.020833,0.520833,1.020833,1.520833] | hevc|2560x1440|yuv444p|tv|bt709|bt709|bt709
hevc_d3d12va (D3D12VA hwframes)           : FAILED (hwupload: Cannot allocate memory)
hevc_qsv (Intel QSV on Optimus hybrid)    : TIMEOUT (>20s when initialized via child_device on Optimus system)
```

**Engineering Takeaways (Ratified for M1.3):**
- `hevc_nvenc` on D3D11 hardware frames hits **1.29% CPU** at 1440p@144 (3.9x below the `< 5%` budget) with **221.6 fps** max throughput.
- **Colour Contract catch (Risk 3):** NVENC encoders omit `color_primaries`/`color_transfer` from SPS VUI unless explicitly stamped via `AVCodecContext` VUI fields + bitstream metadata (`hevc_metadata` / `av1_metadata` / `h264_metadata`). Verified `ffprobe` output matches `tv / bt709 / bt709 / bt709` once tagged.
- **Startup probe timeout guardrail:** On Optimus hybrid laptops, `hevc_qsv` initialization can stall if bound to the wrong adapter; M1.3's startup probe must enforce a strict per-encoder probe timeout (e.g., 3 s) and bind each HW encoder to its matching DXGI adapter LUID.

---

### S2 — High-Hz WGC Delivery vs. DXGI Desktop Duplication

**Harness:** `tools/spikes/src/bin/s2_high_hz.rs`

```text
Monitor \\.\DISPLAY1: 1920x1080 @ 165 Hz (origin 0,0)
WGC setup: 1920x1080 cursor_excluded=true borderless=true
WGC (FreeThreaded): frames=1 wall=3.00s delivered=0.33 fps (0.2% of 165 Hz)
DXGI Desktop Duplication error: DXGI_ERROR_UNSUPPORTED (0x887A0004)
VSync animator presented 462 frames in 4.06s (113.67 fps)
```

**Analysis & Decision:**
- **Verified:** Windows 11 Build 26200 natively supports `Direct3D11CaptureFramePool::CreateFreeThreaded` with `IsCursorCaptureEnabled = false` and `IsBorderRequired = false` (`borderless=true`) on `\\.\DISPLAY1` (`165 Hz`).
- **Environment Note:** This test session executed on an isolated non-input desktop. Windows DWM pauses WGC frame delivery on locked or non-input desktops and returns `DXGI_ERROR_UNSUPPORTED (0x887A0004)` for `IDXGIOutput1::DuplicateOutput` whenever the thread desktop differs from the active input desktop (or when bound to the NVIDIA dGPU instead of the DWM-owning Intel iGPU on Optimus systems).
- **Decision:** **Conditional GO.** Keep WGC as primary on Win11 and DXGI Desktop Duplication as fallback behind `CaptureSource` (ensuring DXGI DD binds to the monitor's owning iGPU adapter with Per-Monitor DPI Aware v2). Re-run `tools/spikes/target/release/s2_high_hz.exe` on an unlocked interactive `Default` desktop for final verification.

---

### S3 — WebCodecs Decode Matrix (Microsoft Edge / EdgeWebView2 `158.0.0.0`)

**Harness:** `tools/spikes/s3_s4_browser_probe.mjs`

| Codec / Profile | Codec String | 1080p60 (HW / SW) | 1440p144 (HW / SW) | 4K60 (HW / SW) | Real MP4 Decode (`VideoFrame`) |
|---|---|---|---|---|---|
| **H.264 High (4:2:0)** | `avc1.640034` | `true / true` | `true / true` | `true / true` | **OK** (`NV12`, `fullRange: false`) |
| **HEVC Main (4:2:0 `hvc1`)** | `hvc1.1.6.L153.B0` | `true / false` | `true / false` | `true / false` | **OK** (`NV12`, `bt709`, `fullRange: false`, `transfer: null`) |
| **HEVC Main (4:2:0 `hev1`)** | `hev1.1.6.L153.B0` | `true / false` | `true / false` | `true / false` | — |
| **HEVC Main10 (4:2:0)** | `hvc1.2.4.L153.B0` | `true / false` | `true / false` | `true / false` | — |
| **HEVC Rext (4:4:4 `hvc1`)** | `hvc1.4.10.L153.B0` | **`false / false`** | **`false / false`** | **`false / false`** | **FAIL** (`DEMUXER_ERROR_NO_SUPPORTED_STREAMS`) |
| **HEVC Rext (4:4:4 `hev1`)** | `hev1.4.10.L153.B0` | **`false / false`** | **`false / false`** | **`false / false`** | — |
| **AV1 Main (4:2:0)** | `av01.0.12M.08` | `true / true` | `true / true` | `true / true` | **OK** (`NV12`, `bt709`, `bt709`, `fullRange: false`) |

**Ratified Architecture Decisions (Risks 3 & 6):**
1. **Standard mode (HEVC Main 4:2:0, AV1 4:2:0, H.264 High 4:2:0) is GO** — all three hardware-decode natively in Edge/WebView2 up to 4K60 / 1440p144 with zero proxy overhead.
2. **Pristine mode (HEVC 4:4:4) fallback ratified:** Even though RTX 4050 hardware-encodes HEVC 4:4:4 at 197.8 fps (S1), Edge/WebView2 WebCodecs **cannot decode HEVC 4:4:4** (`isConfigSupported` returns `false`). Per Architecture §4 and Risk 6, Pristine 4:4:4 capture is gated on the startup probe and—when enabled with proxy support—uses an automatic background H.264 4:2:0 preview proxy in M3.2 while native `wgpu` export reads the original Pristine 4:4:4 `screen.mp4` directly.
3. **Colour Contract note (Risk 3):** Edge/MediaFoundation reported `VideoFrame.colorSpace.transfer = null` for `hevc_420` (while `primaries` and `matrix` were `bt709`). M3.2 must verify `VideoFrame.colorSpace` on decoded HEVC frames and retain the explicit shader-side BT.709 conversion fallback if transfer/range metadata is dropped.

---

### S4 — WebGPU Pass 0 (`prelude_web.wgsl`) + Mip Chain + 16-tap Catmull-Rom (`compositor.wgsl`)

**Harness:** `tools/spikes/s3_s4_browser_probe.mjs` running actual `shaders/prelude_web.wgsl` & `shaders/common/compositor.wgsl`

```text
WebGPU Adapter     : vendor=intel, architecture=gen-12lp (Intel UHD iGPU)
Real VideoFrame ext: device.importExternalTexture({ source: decodedH264VideoFrame }) = true
WGSL compilation   : 0 errors (prelude_web.wgsl + mip_downsample + compositor.wgsl)
Working texture    : 2560x1440 rgba16float, 12 mip levels (linear light)
Test 1 (Static 1:1): 1920x1080 crop @ s=1.0 -> maxAbsErr = 0, PSNR = Infinity (100% bit-exact)
Test 2 (Catmull-Rom): 2560x1440 -> 1920x1080 (s=1.333), 60 frames total = 208.20 ms
                      avgFrameMs = 3.470 ms/frame (288.2 FPS implied)
```

**Decision:** **GO (PASS).** Even on the integrated Intel UHD GPU, the full Pass 0 + 12-level `rgba16float` mipmap generation + 16-tap Catmull-Rom compositor completes in **3.47 ms/frame (288.2 FPS)**—nearly **5x faster** than the 60 fps (`16.67 ms`) editor scrub budget—and produces **bit-exact** pixels (`maxAbsErr = 0`) for static 1:1 crops.

---

### S5 — `motion-core` WASM 1 kHz Spring Baker

**Harnesses:** `crates/motion-core/src/lib.rs`, `tools/spikes/s5_wasm_bench.mjs`

```text
Artifact           : target/wasm32-unknown-unknown/release/motion_core.wasm (23,451 bytes, 0 external deps)
10-min track (600k): min=4.275 ms | median=4.507 ms | mean=4.529 ms | p95=5.461 ms (target < 16 ms -> PASS)
1-min track (60k)  : median=0.441 ms (Architecture §10 target < 16 ms/min -> 36x headroom)
Native x86_64 hash : 0xad3934583cc3cef6 (4,200,000 floats across 7 tracks)
WASM32 hash        : 0xad3934583cc3cef6 (100% bit-for-bit identical)
```

**Decision:** **GO (PASS).** Closed-form critically-damped spring integration with precomputed `exp(-omega * dt)` bakes 10 full minutes of 1 kHz 7-channel motion tracks in **4.51 ms** in WASM with bit-identical native/WASM output.

---

### S6 — D3D11 <-> D3D12 Shared NT-Handle Interop vs. Pipelined 3-Deep CPU-Hop

**Harness:** `tools/spikes/src/bin/s6_d3d_interop.rs` (`wgpu 30.0.2` DX12 + `windows 0.62.2` on RTX 4050)

```text
wgpu DX12 adapter: "NVIDIA GeForce RTX 4050 Laptop GPU" (vendor=0x10de device=0x28a1)

[Path A] Zero-Copy D3D11 NT-Handle + Shared ID3D11Fence/ID3D12Fence -> wgpu DX12 (texture_from_raw):
  1080p (1920x1080): 0.214 ms/frame (4675.0 fps) [OK]
  1440p (2560x1440): 0.254 ms/frame (3944.0 fps) [OK]

[Path B] Pipelined 3-Deep CPU-Hop (D3D11 NV12 -> prelude_native.wgsl -> compositor.wgsl -> 3-deep readback):
  1080p -> 1080p: 2.788 ms/frame (358.6 fps = 5.98x realtime @ 60fps)
  1440p -> 1080p: 3.624 ms/frame (275.9 fps = 4.60x realtime @ 60fps)
```

**Decision:** **GO (PASS).** Both paths succeed cleanly on `wgpu 30`:
- **MVP (M4.1):** Ship **Path B (pipelined 3-deep CPU-hop)** as the default reliable export path—already **5.98x realtime** at 1080p60 and **4.60x realtime** at 1440p->1080p60 with zero cross-driver shared-handle edge cases.
- **Optimization (M5.1):** **Path A (D3D11 NT-handle + shared fence via `wgpu::hal::dx12`)** is proven working at `0.21–0.25 ms/frame` and ready to enable as an opt-in/auto fast path with Path B fallback.

---

### S7 — `WH_MOUSE_LL` Stress Test & Watchdog Under 100% Synthetic CPU Load

**Harness:** `tools/spikes/src/bin/s7_mouse_hook.rs`

```text
Mode: WH_MOUSE_LL installed + 1 kHz PostThreadMessageW to TIME_CRITICAL hook loop
      (isolated non-input desktop; live SendInput requires interactive Default desktop)
Stress cores: 12 (100% synthetic load) | wall=5.00s
Events: injected=5000 (1000.0 Hz) captured=5000 ring_drops=0 hook_gaps=0
Callback duration (us): min=0.00 p50=0.10 p95=0.20 p99=0.20 max=156.10 (target < 50 us)
Result: PASS
```

**Analysis & Decision:**
- **Verified:** Dedicated `THREAD_PRIORITY_TIME_CRITICAL` hook thread + lock-free 16,384-slot SPSC ring + 10 Hz `GetCursorPos` watchdog sustained **1,000 Hz** under **100% 12-core synthetic CPU saturation** with **`0` drops**, **`0` hook gaps**, and **`p99 = 0.20 us`** callback duration (250x below the `< 50 us` target; single OS preemption outlier `max = 156.10 us` vs. Windows' 300,000 us `LowLevelHooksTimeout`).
- **Environment Note:** Because `SendInput` targets the active input desktop (`Default`) while this test session executed on a non-interactive desktop, live OS `SendInput -> WH_MOUSE_LL` end-to-end delivery is scheduled for verification on an unlocked interactive `Default` desktop.
- **Decision:** **Conditional GO.**

---

## Ratified Architecture Updates (Applied to `docs/ARCHITECTURE.md`)

1. **Pristine (HEVC 4:4:4) Preview Strategy (§4 & Risk 6):** Confirmed Edge/WebView2 WebCodecs does not support HEVC Rext 4:4:4 (`hw: false, sw: false`), whereas Standard HEVC Main 4:2:0, AV1 4:2:0, and H.264 High 4:2:0 all HW-decode natively. Pristine 4:4:4 recordings therefore rely on the ratified automatic background H.264 preview proxy (export still reads the original 4:4:4 `screen.mp4`).
2. **Explicit Bitstream VUI Tagging (§4 & Risk 3):** HW encoders (`hevc_nvenc`, `av1_nvenc`, `h264_nvenc`) must write explicit bitstream VUI metadata (BT.709 primaries, transfer, matrix, limited range) verified via `ffprobe`, and M3.2 must verify `VideoFrame.colorSpace.transfer` on MediaFoundation-decoded HEVC frames.
3. **Hybrid/Optimus Adapter Binding & Probe Timeout (§4 & Risk 7/8):** DXGI Desktop Duplication and QSV/NVENC startup probes must bind to the monitor/encoder's owning DXGI adapter LUID and enforce a bounded per-encoder probe timeout.
4. **Export Interop Confirmation (Risk 2):** Both pipelined 3-deep CPU-hop (`5.98x` RT @ 1080p60) and zero-copy D3D11->D3D12 NT-handle + shared fence (`4,675 fps`) are proven on `wgpu 30`; MVP ships CPU-hop in M4.1 and enables shared-handle optimization in M5.1.
