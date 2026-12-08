import {
  ASSEMBLED_WEB_WGSL,
  COMPOSITOR_WGSL,
  PRELUDE_WEB_WGSL,
} from "virtual:recorder-shaders";
import { describe, expect, it } from "vitest";
import { computeAudioTrackSchedule } from "./audioPlayback";
import type { PreviewSampleMeta } from "./ipc";
import {
  WebCodecsPreviewController,
  checkWebCodecsSupport,
  computeDecodePlan,
  findSampleIndexAtTime,
  parseSampleBatchBinary,
} from "./previewPlayback";
import {
  COMPOSITOR_UNIFORMS_BYTE_SIZE,
  classifyResamplingRegime,
  computeCompositorUniforms,
  isCameraStaticHold,
  shouldCompensateBt709ExternalTransfer,
} from "./webgpuPreview";

function makeSamples(count: number, gopSize: number): Array<PreviewSampleMeta> {
  const out: Array<PreviewSampleMeta> = [];
  for (let i = 0; i < count; i += 1) {
    const isKf = i % gopSize === 0;
    out.push({
      index: i,
      pts_us: i * 16_667,
      duration_us: 16_667,
      is_keyframe: isKf,
      keyframe_index: i - (i % gopSize),
    });
  }
  return out;
}

describe("PreviewPlaybackPipeline (M3.2)", () => {
  it("assembles single-source-of-truth WGSL shaders via Vite virtual module", () => {
    expect(PRELUDE_WEB_WGSL).toContain("fs_pass0_web");
    expect(COMPOSITOR_WGSL).toContain("fs_compositor");
    expect(COMPOSITOR_WGSL).toContain("fs_compositor_linear");
    expect(COMPOSITOR_WGSL).toContain("fs_rcas");
    expect(COMPOSITOR_WGSL).toContain("sample_catmull_rom_16tap");
    expect(COMPOSITOR_WGSL).toContain("sample_fsr1_easu");
    expect(COMPOSITOR_WGSL).toContain("apply_fsr1_rcas");
    expect(ASSEMBLED_WEB_WGSL).toContain("fs_pass0_web");
    expect(ASSEMBLED_WEB_WGSL).toContain("fs_compositor");
  });

  it("binary-searches frame timestamps and plans hit / incremental / GOP-seek decodes", () => {
    const samples = makeSamples(90, 30);

    expect(findSampleIndexAtTime(samples, 0)).toBe(0);
    expect(findSampleIndexAtTime(samples, 500_010)).toBe(30);
    expect(findSampleIndexAtTime(samples, 510_000)).toBe(30);
    expect(findSampleIndexAtTime(samples, 9_999_999)).toBe(89);

    expect(computeDecodePlan(samples, 10, 10)).toEqual({
      kind: "hit",
      startIndex: 10,
      endIndex: 10,
    });

    expect(computeDecodePlan(samples, 10, 10, true)).toEqual({
      kind: "seek",
      startIndex: 0,
      endIndex: 10,
    });

    expect(computeDecodePlan(samples, 10, 14, false)).toEqual({
      kind: "incremental",
      startIndex: 11,
      endIndex: 14,
    });

    expect(computeDecodePlan(samples, 10, 14, true)).toEqual({
      kind: "seek",
      startIndex: 0,
      endIndex: 14,
    });

    expect(computeDecodePlan(samples, 10, 42)).toEqual({
      kind: "seek",
      startIndex: 30,
      endIndex: 42,
    });

    expect(computeDecodePlan(samples, 14, 5)).toEqual({
      kind: "seek",
      startIndex: 0,
      endIndex: 5,
    });
  });

  it("parses binary sample batches matching Rust demux wire layout", () => {
    const buf = new ArrayBuffer(4 + 28 + 3 + 28 + 2);
    const view = new DataView(buf);
    const u8 = new Uint8Array(buf);
    view.setUint32(0, 2, true);

    view.setUint32(4, 0, true);
    view.setUint8(8, 1);
    view.setBigUint64(12, 0n, true);
    view.setBigUint64(20, 16_667n, true);
    view.setUint32(28, 3, true);
    u8.set([0xaa, 0xbb, 0xcc], 32);

    const off1 = 35;
    view.setUint32(off1, 1, true);
    view.setUint8(off1 + 4, 0);
    view.setBigUint64(off1 + 8, 16_667n, true);
    view.setBigUint64(off1 + 16, 16_667n, true);
    view.setUint32(off1 + 24, 2, true);
    u8.set([0x11, 0x22], off1 + 28);

    const parsed = parseSampleBatchBinary(buf);
    expect(parsed).toHaveLength(2);
    expect(parsed[0].isKeyframe).toBe(true);
    expect([...parsed[0].data]).toEqual([0xaa, 0xbb, 0xcc]);
    expect(parsed[1].isKeyframe).toBe(false);
    expect(parsed[1].ptsUs).toBe(16_667);
    expect([...parsed[1].data]).toEqual([0x11, 0x22]);
  });

  it("computes exact 256-byte single-matrix CompositorUniforms across all 3 resampling regimes", () => {
    const down = computeCompositorUniforms(
      2560,
      1440,
      1920,
      1080,
      1.0,
      0.5,
      0.5,
      true,
      11,
    );
    expect(down.byteLength).toBe(COMPOSITOR_UNIFORMS_BYTE_SIZE);
    expect(down[0]).toBe(2560);
    expect(down[1]).toBe(1440);
    expect(down[6]).toBe(1920);
    expect(down[7]).toBe(1080);
    expect(down[8]).toBeCloseTo(2560 / 1920, 4);
    expect(down[10]).toBeCloseTo(0, 4);
    expect(down[11]).toBeCloseTo(2560 / 1920, 4);
    expect(down[16]).toBe(1.0);
    expect(down[17]).toBe(11);
    expect(
      classifyResamplingRegime(down[11], down[15], true, "catmull_rom"),
    ).toBe("downscale_mip_catmull_rom");

    const exact1to1 = computeCompositorUniforms(
      3840,
      2160,
      1920,
      1080,
      2.0,
      0.5001,
      0.5002,
      true,
      11,
    );
    expect(exact1to1[11]).toBeCloseTo(1.0, 5);
    expect(exact1to1[15]).toBeCloseTo(1.0, 5);
    expect(exact1to1[10]).toBe(Math.round(exact1to1[10]));
    expect(exact1to1[14]).toBe(Math.round(exact1to1[14]));
    expect(
      classifyResamplingRegime(
        exact1to1[11],
        exact1to1[15],
        true,
        "fsr1_easu_rcas",
      ),
    ).toBe("static_one_to_one_point");

    const staticDown = computeCompositorUniforms(
      3840,
      2160,
      1920,
      1080,
      1.5,
      0.4321,
      0.5678,
      true,
      11,
    );
    const gridX = staticDown[10] / staticDown[11];
    const gridY = staticDown[14] / staticDown[15];
    expect(Math.abs(gridX - Math.round(gridX))).toBeLessThan(1e-4);
    expect(Math.abs(gridY - Math.round(gridY))).toBeLessThan(1e-4);

    const padded = computeCompositorUniforms(
      3840,
      2160,
      1920,
      1080,
      2.0,
      0.5,
      0.5,
      true,
      11,
      60,
    );
    expect(padded[6]).toBe(1707);
    expect(padded[7]).toBe(960);

    const srcAtTlX = padded[8] * (padded[4] + 0.5) + padded[10];
    const srcAtTlY = padded[13] * (padded[5] + 0.5) + padded[14];
    expect(Math.abs(srcAtTlX - (960 + 0.5 * padded[8]))).toBeLessThanOrEqual(
      padded[8],
    );
    expect(Math.abs(srcAtTlY - (540 + 0.5 * padded[13]))).toBeLessThanOrEqual(
      padded[13],
    );

    const upDefault = computeCompositorUniforms(
      3840,
      2160,
      1920,
      1080,
      3.0,
      0.5,
      0.5,
      true,
      11,
      0,
      "catmull_rom",
    );
    expect(upDefault[18]).toBe(0.0);
    expect(
      classifyResamplingRegime(
        upDefault[11],
        upDefault[15],
        true,
        "catmull_rom",
      ),
    ).toBe("upscale_catmull_rom");

    const upFsr = computeCompositorUniforms(
      3840,
      2160,
      1920,
      1080,
      3.0,
      0.5,
      0.5,
      true,
      11,
      0,
      "fsr1_easu_rcas",
      0.4,
    );
    expect(upFsr[18]).toBe(2.0);
    expect(upFsr[19]).toBeCloseTo(0.4, 5);
    expect(
      classifyResamplingRegime(
        upFsr[11],
        upFsr[15],
        true,
        "fsr1_easu_rcas",
        0.4,
      ),
    ).toBe("upscale_fsr1_easu_rcas");

    const tracks = {
      durationMs: 5,
      camCx: new Float32Array([960, 960, 960, 975, 990]),
      camCy: new Float32Array([540, 540, 540, 540, 540]),
      camZoom: new Float32Array([2, 2, 2, 1.8, 1.6]),
    };
    expect(isCameraStaticHold(tracks, 1000)).toBe(true);
    expect(isCameraStaticHold(tracks, 3000)).toBe(false);
  });

  it("schedules QPC-anchored Web Audio tracks with start_us delay and mid-track seek offset", () => {
    expect(computeAudioTrackSchedule(100_000, 500_000, 10.0)).toEqual({
      play: true,
      delaySec: 0.4,
      offsetSec: 0,
    });

    expect(computeAudioTrackSchedule(2_500_000, 500_000, 10.0)).toEqual({
      play: true,
      delaySec: 0,
      offsetSec: 2.0,
    });

    expect(computeAudioTrackSchedule(15_000_000, 500_000, 10.0).play).toBe(
      false,
    );
  });

  it("triggers proxy fallback cleanly when forced unsupported", async () => {
    const forced = await checkWebCodecsSupport(
      { codec: "hvc1.4.10.L153.B0", codedWidth: 2560, codedHeight: 1440 },
      true,
    );
    expect(forced.supported).toBe(false);
    expect(forced.needsProxy).toBe(true);
  });

  it("activates BT.709 Pass 0 transfer compensation for MediaFoundation null/bt709 video frames only", () => {
    expect(PRELUDE_WEB_WGSL).toContain("fn fs_pass0_web_bt709");
    expect(
      shouldCompensateBt709ExternalTransfer({
        primaries: "bt709",
        transfer: null,
        matrix: "bt709",
        fullRange: false,
      }),
    ).toBe(true);
    expect(
      shouldCompensateBt709ExternalTransfer({
        primaries: "bt709",
        transfer: "bt709",
        matrix: "bt709",
        fullRange: false,
      }),
    ).toBe(true);
    expect(
      shouldCompensateBt709ExternalTransfer({
        primaries: "bt709",
        transfer: "srgb",
        matrix: "rgb",
        fullRange: true,
      }),
    ).toBe(false);
    expect(shouldCompensateBt709ExternalTransfer(null)).toBe(false);
  });

  it("emits onPlayStateChange on play/pause and rewinds from end of clip", async () => {
    const rafCallbacks: Array<FrameRequestCallback> = [];
    const origRaf = globalThis.requestAnimationFrame;
    const origCaf = globalThis.cancelAnimationFrame;
    globalThis.requestAnimationFrame = (cb: FrameRequestCallback) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    };
    globalThis.cancelAnimationFrame = () => {};

    try {
      const states: Array<boolean> = [];
      const times: Array<number> = [];
      const ctrl = new WebCodecsPreviewController(
        {
          recording_folder: "rec",
          is_proxy: false,
          proxy_status: { state: "idle" },
          codec: "avc1.64002a",
          description_b64: "",
          width: 1920,
          height: 1080,
          duration_us: 1_000_000,
          frame_rate_hint: 60,
          samples_base_url: "http://127.0.0.1/samples",
          sample_count: 0,
          samples: [],
          audio_tracks: [],
        },
        {
          renderVideoFrame: () => {},
        } as never,
        { width: 1920, height: 1080 } as HTMLCanvasElement,
        null,
        (tUs) => times.push(tUs),
        () => ({}),
        () => [],
        (playing) => states.push(playing),
      );

      await ctrl.seekToUs(1_000_000);
      await ctrl.play();
      expect(states).toEqual([true]);
      expect(times.at(-1)).toBe(0);
      expect(ctrl.isPlaying()).toBe(true);

      ctrl.pause();
      expect(states).toEqual([true, false]);
      expect(ctrl.isPlaying()).toBe(false);
      ctrl.dispose();
    } finally {
      globalThis.requestAnimationFrame = origRaf;
      globalThis.cancelAnimationFrame = origCaf;
    }
  });

  it("renders compositor params at continuous currentTimeUs rather than stale VFR frame timestamp", async () => {
    const observedPts: Array<number> = [];
    const renderedFrames: Array<unknown> = [];
    const fakeFrame = {
      timestamp: 0,
      close: () => {},
    } as unknown as VideoFrame;

    const ctrl = new WebCodecsPreviewController(
      {
        recording_folder: "rec",
        is_proxy: false,
        proxy_status: { state: "idle" },
        codec: "avc1.64002a",
        description_b64: "",
        width: 1920,
        height: 1080,
        duration_us: 2_000_000,
        frame_rate_hint: 60,
        samples_base_url: "http://127.0.0.1/samples",
        sample_count: 2,
        samples: [
          {
            index: 0,
            pts_us: 0,
            duration_us: 1_000_000,
            is_keyframe: true,
            keyframe_index: 0,
          },
          {
            index: 1,
            pts_us: 1_000_000,
            duration_us: 1_000_000,
            is_keyframe: false,
            keyframe_index: 0,
          },
        ],
        audio_tracks: [],
      },
      {
        renderVideoFrame: (f: unknown) => {
          renderedFrames.push(f);
        },
      } as never,
      { width: 1920, height: 1080 } as HTMLCanvasElement,
      null,
      undefined,
      (renderTimeUs) => {
        observedPts.push(renderTimeUs);
        return {};
      },
    );

    // Seed cached VFR frame at t=0 and seek to t=350ms (mid-VFR hold)
    (ctrl as unknown as { activeFrame: VideoFrame }).activeFrame = fakeFrame;
    (ctrl as unknown as { frameCache: Map<number, VideoFrame> }).frameCache.set(
      0,
      fakeFrame,
    );
    (ctrl as unknown as { decoder: unknown }).decoder = {
      state: "configured",
      decodeQueueSize: 0,
      close: () => {},
    };

    await ctrl.seekToUs(350_000);
    expect(renderedFrames.length).toBeGreaterThanOrEqual(1);
    expect(observedPts.at(-1)).toBe(350_000);
    ctrl.dispose();
  });

  it("bounds live VideoFrame surfaces (<= 4) across 40-frame playback to prevent D3D11 hardware pool deadlock", async () => {
    const samples = makeSamples(40, 10);
    let liveFrames = 0;
    let peakLiveFrames = 0;
    let maxObservedQueue = 0;
    const renderedTimestamps: Array<number> = [];

    const origFetch = globalThis.fetch;
    const origVD = globalThis.VideoDecoder;
    const origChunk = globalThis.EncodedVideoChunk;
    const origRaf = globalThis.requestAnimationFrame;
    const origCaf = globalThis.cancelAnimationFrame;

    const makeBatchBuf = (start: number, count: number): ArrayBuffer => {
      const end = Math.min(samples.length, start + count);
      const n = Math.max(0, end - start);
      const buf = new ArrayBuffer(4 + n * (28 + 4));
      const dv = new DataView(buf);
      const bytes = new Uint8Array(buf);
      dv.setUint32(0, n, true);
      let off = 4;
      for (let i = start; i < end; i += 1) {
        const s = samples[i];
        dv.setUint32(off, s.index, true);
        dv.setUint8(off + 4, s.is_keyframe ? 1 : 0);
        dv.setBigUint64(off + 8, BigInt(s.pts_us), true);
        dv.setBigUint64(off + 16, BigInt(s.duration_us), true);
        dv.setUint32(off + 24, 4, true);
        bytes.set([0, 0, 0, i & 0xff], off + 28);
        off += 32;
      }
      return buf;
    };

    let currentPerfMs = 0;
    const origPerfNow = performance.now.bind(performance);
    performance.now = () => currentPerfMs;

    const rafQueue: Array<FrameRequestCallback> = [];
    globalThis.requestAnimationFrame = (cb: FrameRequestCallback) => {
      rafQueue.push(cb);
      return rafQueue.length;
    };
    globalThis.cancelAnimationFrame = () => {};

    globalThis.fetch = async (input: string | URL | Request) => {
      const url = new URL(String(input));
      const start = Number(url.searchParams.get("start") ?? 0);
      const count = Number(url.searchParams.get("count") ?? 16);
      return new Response(makeBatchBuf(start, count), { status: 200 });
    };

    class MockChunk {
      type: "key" | "delta";
      timestamp: number;
      duration: number;
      data: Uint8Array;
      constructor(init: {
        type: "key" | "delta";
        timestamp: number;
        duration?: number;
        data: BufferSource;
      }) {
        this.type = init.type;
        this.timestamp = init.timestamp;
        this.duration = init.duration ?? 0;
        this.data = new Uint8Array(
          ArrayBuffer.isView(init.data)
            ? init.data.buffer.slice(
                init.data.byteOffset,
                init.data.byteOffset + init.data.byteLength,
              )
            : init.data.slice(0),
        );
      }
    }

    const createdDecoders: Array<MockHwPoolDecoder> = [];
    class MockHwPoolDecoder {
      state: "unconfigured" | "configured" | "closed" = "unconfigured";
      decodeQueueSize = 0;
      private readonly onOutput: (f: VideoFrame) => void;
      private readonly onError: (e: DOMException) => void;
      private readonly poolLimit = 6;

      constructor(init: {
        output: (f: VideoFrame) => void;
        error: (e: DOMException) => void;
      }) {
        this.onOutput = init.output;
        this.onError = init.error;
        createdDecoders.push(this);
      }
      configure() {
        this.state = "configured";
      }
      reset() {
        this.state = "unconfigured";
        this.decodeQueueSize = 0;
      }
      close() {
        this.state = "closed";
        this.decodeQueueSize = 0;
      }
      decode(chunk: MockChunk) {
        if (this.state !== "configured") {
          throw new Error("decoder not configured");
        }
        this.decodeQueueSize += 1;
        maxObservedQueue = Math.max(maxObservedQueue, this.decodeQueueSize);
        if (liveFrames >= this.poolLimit) {
          // Simulate D3D11 hardware surface pool starvation deadlock
          return;
        }
        liveFrames += 1;
        peakLiveFrames = Math.max(peakLiveFrames, liveFrames);
        let closed = false;
        const frame = {
          timestamp: chunk.timestamp,
          codedWidth: 1920,
          codedHeight: 1080,
          displayWidth: 1920,
          displayHeight: 1080,
          close: () => {
            if (!closed) {
              closed = true;
              liveFrames -= 1;
            }
          },
        } as unknown as VideoFrame;
        this.decodeQueueSize -= 1;
        this.onOutput(frame);
      }
      async flush() {
        return;
      }
      triggerError() {
        this.state = "closed";
        this.onError(new DOMException("simulated decode error"));
      }
    }

    (globalThis as unknown as { VideoDecoder: unknown }).VideoDecoder =
      MockHwPoolDecoder;
    (
      globalThis as unknown as { EncodedVideoChunk: unknown }
    ).EncodedVideoChunk = MockChunk;

    try {
      const ctrl = new WebCodecsPreviewController(
        {
          recording_folder: "rec",
          is_proxy: false,
          proxy_status: { state: "idle" },
          codec: "hev1.1.6.H153.90",
          description_b64: "",
          width: 1920,
          height: 1080,
          duration_us: 40 * 16_667,
          frame_rate_hint: 60,
          samples_base_url: "http://127.0.0.1/samples",
          sample_count: samples.length,
          samples,
          audio_tracks: [],
        },
        {
          renderVideoFrame: (f: VideoFrame) => {
            renderedTimestamps.push(f.timestamp);
          },
        } as never,
        { width: 1920, height: 1080 } as HTMLCanvasElement,
        null,
      );

      await ctrl.init("prefer-hardware");
      await ctrl.seekToUs(0);
      await ctrl.play();

      for (let step = 0; step < 38; step += 1) {
        currentPerfMs = step * 16.667;
        const cb = rafQueue.shift();
        if (cb) {
          cb(currentPerfMs);
        }
        await Promise.resolve();
        await Promise.resolve();
      }

      // Trigger simulated decoder error mid-playback and verify recovery
      createdDecoders.at(-1)?.triggerError();
      expect(createdDecoders.at(-1)?.state).toBe("configured");
      expect(createdDecoders.length).toBeGreaterThanOrEqual(2);

      // Seek back mid-playback and verify frame updates without exceeding surface cap
      await ctrl.seekToUs(20 * 16_667);
      const cbAfterSeek = rafQueue.shift();
      if (cbAfterSeek) {
        cbAfterSeek(currentPerfMs);
      }
      await Promise.resolve();
      await Promise.resolve();

      expect(peakLiveFrames).toBeLessThanOrEqual(4);
      expect(maxObservedQueue).toBeLessThanOrEqual(4);
      expect(Math.max(...renderedTimestamps)).toBeGreaterThanOrEqual(
        30 * 16_667,
      );

      ctrl.dispose();
      expect(liveFrames).toBe(0);
    } finally {
      performance.now = origPerfNow;
      globalThis.fetch = origFetch;
      globalThis.VideoDecoder = origVD;
      globalThis.EncodedVideoChunk = origChunk;
      globalThis.requestAnimationFrame = origRaf;
      globalThis.cancelAnimationFrame = origCaf;
    }
  });
});
