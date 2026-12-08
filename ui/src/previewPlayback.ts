import type { AudioPlaybackEngine } from "./audioPlayback";
import type { EditRange, PreviewIndexPayload, PreviewSampleMeta } from "./ipc";
import { getClipTrimBounds, resolvePlaybackSourceTime } from "./timelineModel";
import type {
  CompositorFrameParams,
  WebGpuPreviewRenderer,
} from "./webgpuPreview";

export interface BinaryBatchSample {
  index: number;
  isKeyframe: boolean;
  ptsUs: number;
  durationUs: number;
  data: Uint8Array;
}

export interface DecodePlan {
  kind: "hit" | "incremental" | "seek";
  startIndex: number;
  endIndex: number;
}

export interface WebCodecsSupportResult {
  supported: boolean;
  hardware: boolean;
  needsProxy: boolean;
  reason?: string;
}

export function decodeBase64ToBytes(b64: string): Uint8Array {
  if (!b64) {
    return new Uint8Array(0);
  }
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

export function findSampleIndexAtTime(
  samples: ReadonlyArray<PreviewSampleMeta>,
  targetUs: number,
): number {
  if (samples.length === 0) {
    return -1;
  }
  const safeT = Math.max(0, targetUs);
  let lo = 0;
  let hi = samples.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (samples[mid].pts_us <= safeT) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return Math.max(0, lo - 1);
}

export function computeDecodePlan(
  samples: ReadonlyArray<PreviewSampleMeta>,
  lastDecodedIndex: number,
  targetIndex: number,
  needsKeyframe = false,
): DecodePlan {
  if (samples.length === 0 || targetIndex < 0) {
    return { kind: "hit", startIndex: 0, endIndex: 0 };
  }
  const clampedTarget = Math.min(samples.length - 1, Math.max(0, targetIndex));
  if (clampedTarget === lastDecodedIndex) {
    return {
      kind: "hit",
      startIndex: clampedTarget,
      endIndex: clampedTarget,
    };
  }

  const targetMeta = samples[clampedTarget];
  if (
    !needsKeyframe &&
    lastDecodedIndex >= 0 &&
    lastDecodedIndex < samples.length &&
    clampedTarget > lastDecodedIndex &&
    samples[lastDecodedIndex].keyframe_index === targetMeta.keyframe_index
  ) {
    return {
      kind: "incremental",
      startIndex: lastDecodedIndex + 1,
      endIndex: clampedTarget,
    };
  }

  return {
    kind: "seek",
    startIndex: targetMeta.keyframe_index,
    endIndex: clampedTarget,
  };
}

export function parseSampleBatchBinary(
  buffer: ArrayBuffer,
): Array<BinaryBatchSample> {
  if (buffer.byteLength < 4) {
    return [];
  }
  const view = new DataView(buffer);
  const bytes = new Uint8Array(buffer);
  const count = view.getUint32(0, true);
  const out: Array<BinaryBatchSample> = [];
  let off = 4;

  for (let i = 0; i < count; i += 1) {
    if (off + 28 > buffer.byteLength) {
      break;
    }
    const index = view.getUint32(off, true);
    const flags = view.getUint8(off + 4);
    const ptsUs = Number(view.getBigUint64(off + 8, true));
    const durationUs = Number(view.getBigUint64(off + 16, true));
    const byteLen = view.getUint32(off + 24, true);
    off += 28;
    if (off + byteLen > buffer.byteLength) {
      break;
    }
    out.push({
      index,
      isKeyframe: (flags & 1) !== 0,
      ptsUs,
      durationUs,
      data: bytes.subarray(off, off + byteLen),
    });
    off += byteLen;
  }

  return out;
}

export async function checkWebCodecsSupport(
  config: {
    codec: string;
    codedWidth: number;
    codedHeight: number;
    description?: Uint8Array;
  },
  forceUnsupported = false,
): Promise<WebCodecsSupportResult> {
  if (forceUnsupported) {
    return {
      supported: false,
      hardware: false,
      needsProxy: true,
      reason: "forced unsupported codec proxy test",
    };
  }
  if (typeof VideoDecoder === "undefined") {
    return {
      supported: false,
      hardware: false,
      needsProxy: false,
      reason: "WebCodecs VideoDecoder unavailable",
    };
  }

  const baseConfig: VideoDecoderConfig = {
    codec: config.codec,
    codedWidth: config.codedWidth,
    codedHeight: config.codedHeight,
    description:
      config.description && config.description.byteLength > 0
        ? config.description
        : undefined,
  };

  try {
    const hw = await VideoDecoder.isConfigSupported({
      ...baseConfig,
      hardwareAcceleration: "prefer-hardware",
    });
    if (hw.supported) {
      return { supported: true, hardware: true, needsProxy: false };
    }
  } catch {
    /* hardware probe unsupported */
  }

  try {
    const sw = await VideoDecoder.isConfigSupported({
      ...baseConfig,
      hardwareAcceleration: "prefer-software",
    });
    if (sw.supported) {
      return { supported: true, hardware: false, needsProxy: false };
    }
  } catch {
    /* software probe unsupported */
  }

  return {
    supported: false,
    hardware: false,
    needsProxy: true,
    reason: `WebCodecs cannot decode '${config.codec}'`,
  };
}

export class WebCodecsPreviewController {
  private decoder: VideoDecoder | null = null;
  private decoderNeedsKeyframe = true;
  private lastDecodedIndex = -1;
  private frameCache = new Map<number, VideoFrame>();
  private readonly maxCacheFrames = 4;
  private sampleCache = new Map<number, BinaryBatchSample>();
  private readonly maxCachedSamples = 512;

  private activeFrame: VideoFrame | null = null;
  private busy = false;
  private queuedSeekUs: number | null = null;
  private playing = false;
  private playRafId: number | null = null;
  private playStartPerfMs = 0;
  private playStartTimeUs = 0;
  private currentTimeUs = 0;
  private disposed = false;

  private pendingResolve: ((frame: VideoFrame | null) => void) | null = null;
  private pendingTargetPtsUs = -1;

  constructor(
    private readonly index: PreviewIndexPayload,
    private readonly renderer: WebGpuPreviewRenderer,
    private readonly canvas: HTMLCanvasElement,
    private readonly audio: AudioPlaybackEngine | null,
    private readonly onTimeUpdate?: (timeUs: number) => void,
    private readonly getCompositorParams?: (
      framePtsUs: number,
    ) => CompositorFrameParams,
    private readonly getEdits?: () => ReadonlyArray<EditRange>,
    private readonly onPlayStateChange?: (playing: boolean) => void,
  ) {}

  async init(
    hardwareAcceleration: "prefer-hardware" | "prefer-software",
  ): Promise<void> {
    const description = decodeBase64ToBytes(this.index.description_b64);
    const decoder = new VideoDecoder({
      output: (frame) => this.handleDecodedFrame(frame),
      error: () => {
        if (this.pendingResolve) {
          const r = this.pendingResolve;
          this.pendingResolve = null;
          r(null);
        }
      },
    });
    decoder.configure({
      codec: this.index.codec,
      codedWidth: this.index.width,
      codedHeight: this.index.height,
      description: description.byteLength > 0 ? description : undefined,
      hardwareAcceleration,
      optimizeForLatency: true,
    });
    this.decoder = decoder;
    this.decoderNeedsKeyframe = true;
  }

  private handleDecodedFrame(frame: VideoFrame): void {
    if (this.disposed) {
      frame.close();
      return;
    }
    const ts = frame.timestamp;
    const isTarget =
      this.pendingTargetPtsUs < 0 ||
      Math.abs(ts - this.pendingTargetPtsUs) <= 1500;

    if (isTarget) {
      if (this.activeFrame && this.activeFrame !== frame) {
        let cached = false;
        for (const v of this.frameCache.values()) {
          if (v === this.activeFrame) {
            cached = true;
            break;
          }
        }
        if (!cached) {
          this.activeFrame.close();
        }
      }
      this.activeFrame = frame;
      if (this.pendingResolve) {
        const resolve = this.pendingResolve;
        this.pendingResolve = null;
        resolve(frame);
      }
    } else {
      frame.close();
    }
  }

  private cacheFrame(index: number, frame: VideoFrame): void {
    const existing = this.frameCache.get(index);
    if (existing && existing !== frame) {
      existing.close();
    }
    this.frameCache.set(index, frame);
    while (this.frameCache.size > this.maxCacheFrames) {
      const oldestKey = this.frameCache.keys().next().value;
      if (oldestKey === undefined) {
        break;
      }
      const old = this.frameCache.get(oldestKey);
      this.frameCache.delete(oldestKey);
      if (old && old !== this.activeFrame) {
        old.close();
      }
    }
  }

  private renderCurrentFrame(isStatic: boolean): void {
    if (!this.activeFrame || this.disposed) {
      return;
    }
    const framePtsUs = Math.max(
      0,
      Math.min(
        this.index.duration_us,
        Number.isFinite(this.activeFrame.timestamp)
          ? this.activeFrame.timestamp
          : this.currentTimeUs,
      ),
    );
    const params = this.getCompositorParams?.(framePtsUs) ?? {};
    this.renderer.renderVideoFrame(
      this.activeFrame,
      Math.max(1, this.canvas.width),
      Math.max(1, this.canvas.height),
      { ...params, isStatic: params.isStatic ?? isStatic },
    );
  }

  rerender(isStatic = true): void {
    this.renderCurrentFrame(isStatic);
  }

  async seekToUs(targetUs: number): Promise<void> {
    if (this.disposed) {
      return;
    }
    this.currentTimeUs = Math.max(
      0,
      Math.min(this.index.duration_us, Math.round(targetUs)),
    );
    if (this.busy) {
      this.queuedSeekUs = this.currentTimeUs;
      return;
    }

    this.busy = true;
    try {
      let nextUs: number | null = this.currentTimeUs;
      while (nextUs !== null && !this.disposed) {
        this.queuedSeekUs = null;
        await this.decodeAndRenderAt(nextUs, !this.playing);
        nextUs = this.queuedSeekUs;
      }
    } finally {
      this.busy = false;
    }
  }

  private async decodeAndRenderAt(
    targetUs: number,
    isStatic: boolean,
  ): Promise<void> {
    const targetIdx = findSampleIndexAtTime(this.index.samples, targetUs);
    if (targetIdx < 0 || !this.decoder) {
      return;
    }

    const cached = this.frameCache.get(targetIdx);
    if (cached) {
      this.activeFrame = cached;
      this.renderCurrentFrame(isStatic);
      return;
    }

    const plan = computeDecodePlan(
      this.index.samples,
      this.lastDecodedIndex,
      targetIdx,
      this.decoderNeedsKeyframe,
    );
    if (plan.kind === "hit") {
      this.renderCurrentFrame(isStatic);
      return;
    }

    const chunks: Array<BinaryBatchSample> = [];
    let cursor = plan.startIndex;
    while (cursor <= plan.endIndex) {
      const cachedSample = this.sampleCache.get(cursor);
      if (cachedSample) {
        chunks.push(cachedSample);
        cursor += 1;
        continue;
      }
      const fetchCount = Math.min(64, this.index.samples.length - cursor);
      if (fetchCount <= 0) {
        break;
      }
      const url = `${this.index.samples_base_url}?start=${cursor}&count=${fetchCount}`;
      const resp = await fetch(url);
      if (!resp.ok) {
        return;
      }
      const batch = parseSampleBatchBinary(await resp.arrayBuffer());
      if (batch.length === 0) {
        break;
      }
      for (const s of batch) {
        this.sampleCache.set(s.index, s);
      }
      while (this.sampleCache.size > this.maxCachedSamples) {
        const oldest = this.sampleCache.keys().next().value;
        if (oldest === undefined) {
          break;
        }
        this.sampleCache.delete(oldest);
      }
      for (const s of batch) {
        if (s.index >= cursor && s.index <= plan.endIndex) {
          chunks.push(s);
        }
      }
      cursor = Math.min(plan.endIndex + 1, cursor + batch.length);
    }
    if (
      chunks.length === 0 ||
      this.disposed ||
      !this.decoder ||
      this.decoder.state !== "configured"
    ) {
      return;
    }

    const targetSample = this.index.samples[targetIdx];
    this.pendingTargetPtsUs = targetSample.pts_us;

    const framePromise = new Promise<VideoFrame | null>((resolve) => {
      this.pendingResolve = resolve;
    });

    let decodedAnyKeyframe = false;
    for (const sample of chunks) {
      if (this.decoder.state !== "configured") {
        break;
      }
      if (sample.isKeyframe) {
        decodedAnyKeyframe = true;
      }
      this.decoder.decode(
        new EncodedVideoChunk({
          type: sample.isKeyframe ? "key" : "delta",
          timestamp: sample.ptsUs,
          duration: sample.durationUs,
          data: sample.data,
        }),
      );
    }

    if (decodedAnyKeyframe || !this.decoderNeedsKeyframe) {
      this.decoderNeedsKeyframe = false;
    }

    let decoded: VideoFrame | null;
    if (isStatic || plan.kind === "seek") {
      if (this.decoder.state === "configured") {
        await this.decoder.flush();
        this.decoderNeedsKeyframe = true;
      }
      decoded = await Promise.race([
        framePromise,
        new Promise<null>((r) => {
          setTimeout(() => r(null), 1500);
        }),
      ]);
    } else {
      decoded = await Promise.race([
        framePromise,
        new Promise<null>((r) => {
          setTimeout(() => r(null), 120);
        }),
      ]);
      if (!decoded && this.decoder.state === "configured") {
        await this.decoder.flush();
        this.decoderNeedsKeyframe = true;
        decoded = await Promise.race([
          framePromise,
          new Promise<null>((r) => {
            setTimeout(() => r(null), 1500);
          }),
        ]);
      }
    }

    this.lastDecodedIndex = targetIdx;
    if (decoded) {
      this.cacheFrame(targetIdx, decoded);
      this.renderCurrentFrame(isStatic);
    }
  }

  async play(): Promise<void> {
    if (this.playing || this.disposed) {
      return;
    }
    const initialEdits = this.getEdits?.() ?? [];
    if (initialEdits.length > 0) {
      const startRes = resolvePlaybackSourceTime(
        initialEdits,
        this.currentTimeUs,
        this.index.duration_us,
      );
      if (startRes.status === "end") {
        this.currentTimeUs = getClipTrimBounds(
          initialEdits,
          this.index.duration_us,
        ).trimInUs;
        this.onTimeUpdate?.(this.currentTimeUs);
      } else if (startRes.status === "skip") {
        this.currentTimeUs = startRes.sourceUs;
        this.onTimeUpdate?.(this.currentTimeUs);
      }
    } else if (this.currentTimeUs >= this.index.duration_us - 1000) {
      this.currentTimeUs = 0;
      this.onTimeUpdate?.(0);
    }

    this.playing = true;
    this.onPlayStateChange?.(true);
    this.playStartTimeUs = this.currentTimeUs;
    this.playStartPerfMs = performance.now();
    if (this.audio?.hasTracks()) {
      await this.audio.playFrom(this.currentTimeUs);
      if (!this.playing || this.disposed) {
        return;
      }
    }

    const tick = () => {
      if (!this.playing || this.disposed) {
        return;
      }
      const audioTime = this.audio?.getCurrentTimeUs();
      const rawUs =
        audioTime !== null && audioTime !== undefined
          ? audioTime
          : Math.round(
              this.playStartTimeUs +
                (performance.now() - this.playStartPerfMs) * 1000,
            );

      const edits = this.getEdits?.() ?? [];
      if (edits.length > 0) {
        const res = resolvePlaybackSourceTime(
          edits,
          rawUs,
          this.index.duration_us,
        );
        if (res.status === "end") {
          this.pause();
          this.currentTimeUs = res.sourceUs;
          this.onTimeUpdate?.(this.currentTimeUs);
          return;
        }
        if (res.status === "skip") {
          this.playStartTimeUs = res.sourceUs;
          this.playStartPerfMs = performance.now();
          this.currentTimeUs = res.sourceUs;
          if (this.audio?.hasTracks()) {
            void this.audio.playFrom(res.sourceUs);
          }
          this.onTimeUpdate?.(res.sourceUs);
          void this.seekToUs(res.sourceUs);
          this.playRafId = requestAnimationFrame(tick);
          return;
        }
      } else if (rawUs >= this.index.duration_us) {
        this.pause();
        this.currentTimeUs = this.index.duration_us;
        this.onTimeUpdate?.(this.currentTimeUs);
        return;
      }

      this.onTimeUpdate?.(rawUs);
      void this.seekToUs(rawUs);
      this.playRafId = requestAnimationFrame(tick);
    };
    this.playRafId = requestAnimationFrame(tick);
  }

  pause(): void {
    const wasPlaying = this.playing;
    this.playing = false;
    if (this.playRafId !== null) {
      cancelAnimationFrame(this.playRafId);
      this.playRafId = null;
    }
    this.audio?.pause();
    if (wasPlaying) {
      this.onPlayStateChange?.(false);
    }
    this.renderCurrentFrame(true);
  }

  isPlaying(): boolean {
    return this.playing;
  }

  dispose(): void {
    this.disposed = true;
    this.pause();
    if (this.decoder) {
      try {
        this.decoder.close();
      } catch {
        /* already closed */
      }
      this.decoder = null;
    }
    for (const frame of this.frameCache.values()) {
      frame.close();
    }
    this.frameCache.clear();
    this.sampleCache.clear();
    if (this.activeFrame) {
      try {
        this.activeFrame.close();
      } catch {
        /* already closed */
      }
      this.activeFrame = null;
    }
  }
}
