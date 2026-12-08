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
  if (!needsKeyframe && clampedTarget === lastDecodedIndex) {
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
  private decoderConfig: VideoDecoderConfig | null = null;
  private recoveryAttempts = 0;
  private decoderNeedsKeyframe = true;
  private lastDecodedIndex = -1;
  private lastFedIndex = -1;
  private frameCache = new Map<number, VideoFrame>();
  private readonly maxCacheFrames = 3;
  private sampleCache = new Map<number, BinaryBatchSample>();
  private readonly maxCachedSamples = 512;
  private readonly decodeLookahead = 2;
  private readonly maxDecodeQueueSize = 4;
  private prefetchInFlight = false;
  private staticSeekActive = false;
  private lastStaticSeekFrame: VideoFrame | null = null;

  private activeFrame: VideoFrame | null = null;
  private busy = false;
  private queuedSeekUs: number | null = null;
  private queuedPlaybackIdx: number | null = null;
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
    this.decoderConfig = {
      codec: this.index.codec,
      codedWidth: this.index.width,
      codedHeight: this.index.height,
      description: description.byteLength > 0 ? description : undefined,
      hardwareAcceleration,
      optimizeForLatency: true,
    };
    this.recoveryAttempts = 0;
    this.createAndConfigureDecoder();
  }

  private createAndConfigureDecoder(): void {
    if (!this.decoderConfig) {
      return;
    }
    if (this.decoder) {
      try {
        this.decoder.close();
      } catch {
        /* already closed */
      }
      this.decoder = null;
    }
    const decoder = new VideoDecoder({
      output: (frame) => this.handleDecodedFrame(frame),
      error: () => {
        if (this.pendingResolve) {
          const r = this.pendingResolve;
          this.pendingResolve = null;
          r(null);
        }
        if (!this.disposed && this.recoveryAttempts < 3) {
          this.recoveryAttempts += 1;
          this.clearFrameCache(true);
          try {
            this.createAndConfigureDecoder();
          } catch {
            /* recovery failed */
          }
        }
      },
    });
    decoder.configure(this.decoderConfig);
    this.decoder = decoder;
    this.decoderNeedsKeyframe = true;
    this.lastFedIndex = -1;
  }

  private resetDecoder(): void {
    if (!this.decoderConfig) {
      this.decoderNeedsKeyframe = true;
      this.lastFedIndex = -1;
      return;
    }
    if (this.decoder && this.decoder.state === "configured") {
      try {
        this.decoder.reset();
        this.decoder.configure(this.decoderConfig);
        this.decoderNeedsKeyframe = true;
        this.lastFedIndex = -1;
        return;
      } catch {
        /* fall through to recreate */
      }
    }
    try {
      this.createAndConfigureDecoder();
    } catch {
      this.decoderNeedsKeyframe = true;
      this.lastFedIndex = -1;
    }
  }

  private isFrameCached(frame: VideoFrame): boolean {
    for (const v of this.frameCache.values()) {
      if (v === frame) {
        return true;
      }
    }
    return false;
  }

  private setActiveFrame(next: VideoFrame | null): void {
    const old = this.activeFrame;
    this.activeFrame = next;
    if (old && old !== next && !this.isFrameCached(old)) {
      try {
        old.close();
      } catch {
        /* already closed */
      }
    }
  }

  private pruneFramesBefore(minKeepIdx: number): void {
    for (const [idx, frame] of this.frameCache.entries()) {
      if (idx < minKeepIdx && frame !== this.activeFrame) {
        this.frameCache.delete(idx);
        try {
          frame.close();
        } catch {
          /* already closed */
        }
      }
    }
  }

  private clearFrameCache(keepActive = true): void {
    for (const [idx, frame] of this.frameCache.entries()) {
      this.frameCache.delete(idx);
      if (!keepActive || frame !== this.activeFrame) {
        try {
          frame.close();
        } catch {
          /* already closed */
        }
      }
    }
  }

  private clearLastStaticSeekFrame(): void {
    if (
      this.lastStaticSeekFrame &&
      this.lastStaticSeekFrame !== this.activeFrame &&
      !this.isFrameCached(this.lastStaticSeekFrame)
    ) {
      try {
        this.lastStaticSeekFrame.close();
      } catch {
        /* already closed */
      }
    }
    this.lastStaticSeekFrame = null;
  }

  private handleDecodedFrame(frame: VideoFrame): void {
    if (this.disposed) {
      frame.close();
      return;
    }
    const ts = frame.timestamp;
    const sampleIdx = findSampleIndexAtTime(this.index.samples, ts);

    if (!this.staticSeekActive) {
      if (sampleIdx < 0) {
        frame.close();
        return;
      }
      const curIdx = findSampleIndexAtTime(
        this.index.samples,
        this.currentTimeUs,
      );
      if (
        sampleIdx < curIdx - 1 &&
        this.activeFrame &&
        this.activeFrame.timestamp >= ts
      ) {
        frame.close();
        return;
      }
      this.cacheFrame(sampleIdx, frame);
      this.lastDecodedIndex = Math.max(this.lastDecodedIndex, sampleIdx);
      if (
        !this.activeFrame ||
        (sampleIdx <= curIdx && ts >= this.activeFrame.timestamp)
      ) {
        this.setActiveFrame(frame);
      }
      this.pruneFramesBefore(curIdx);
      if (
        this.pendingResolve &&
        (this.pendingTargetPtsUs < 0 || ts >= this.pendingTargetPtsUs - 1500)
      ) {
        const resolve = this.pendingResolve;
        this.pendingResolve = null;
        resolve(frame);
      }
      return;
    }

    const isTarget =
      this.pendingTargetPtsUs < 0 ||
      Math.abs(ts - this.pendingTargetPtsUs) <= 1500;

    if (isTarget) {
      this.clearLastStaticSeekFrame();
      if (sampleIdx >= 0) {
        this.cacheFrame(sampleIdx, frame);
      }
      this.setActiveFrame(frame);
      if (this.pendingResolve) {
        const resolve = this.pendingResolve;
        this.pendingResolve = null;
        resolve(frame);
      }
    } else if (this.pendingTargetPtsUs >= 0 && ts < this.pendingTargetPtsUs) {
      this.clearLastStaticSeekFrame();
      this.lastStaticSeekFrame = frame;
    } else {
      frame.close();
    }
  }

  private cacheFrame(index: number, frame: VideoFrame): void {
    const existing = this.frameCache.get(index);
    if (existing && existing !== frame) {
      if (existing === this.activeFrame) {
        this.activeFrame = frame;
      }
      try {
        existing.close();
      } catch {
        /* already closed */
      }
    }
    this.frameCache.set(index, frame);
    if (this.frameCache.size <= this.maxCacheFrames) {
      return;
    }
    const curIdx = findSampleIndexAtTime(
      this.index.samples,
      this.currentTimeUs,
    );
    while (this.frameCache.size > this.maxCacheFrames) {
      let evictKey: number | undefined;
      let worstScore = -1;
      for (const [k, v] of this.frameCache.entries()) {
        if (k === index || v === this.activeFrame) {
          continue;
        }
        const score =
          k < curIdx ? 1_000_000 + (curIdx - k) : Math.abs(k - curIdx);
        if (score > worstScore) {
          worstScore = score;
          evictKey = k;
        }
      }
      if (evictKey === undefined) {
        break;
      }
      const old = this.frameCache.get(evictKey);
      this.frameCache.delete(evictKey);
      if (old && old !== this.activeFrame) {
        try {
          old.close();
        } catch {
          /* already closed */
        }
      }
    }
  }

  private pickBestCachedFrame(targetIdx: number): VideoFrame | null {
    const exact = this.frameCache.get(targetIdx);
    if (exact) {
      return exact;
    }
    let bestIdx = -1;
    let bestFrame: VideoFrame | null = null;
    for (const [idx, frame] of this.frameCache.entries()) {
      if (idx <= targetIdx && idx > bestIdx) {
        bestIdx = idx;
        bestFrame = frame;
      }
    }
    return bestFrame;
  }

  private async fetchSamplesIntoCache(
    startIndex: number,
    endIndex: number,
  ): Promise<Array<BinaryBatchSample>> {
    const chunks: Array<BinaryBatchSample> = [];
    let cursor = startIndex;
    while (cursor <= endIndex && !this.disposed) {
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
        return chunks;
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
        if (s.index >= cursor && s.index <= endIndex) {
          chunks.push(s);
        }
      }
      cursor = Math.min(endIndex + 1, cursor + batch.length);
    }
    return chunks;
  }

  private maybePrefetchSamples(fromIndex: number): void {
    const nextIdx = fromIndex + 32;
    if (
      this.prefetchInFlight ||
      this.disposed ||
      nextIdx >= this.index.samples.length ||
      this.sampleCache.has(nextIdx)
    ) {
      return;
    }
    this.prefetchInFlight = true;
    const fetchCount = Math.min(64, this.index.samples.length - nextIdx);
    const url = `${this.index.samples_base_url}?start=${nextIdx}&count=${fetchCount}`;
    void fetch(url)
      .then((resp) => (resp.ok ? resp.arrayBuffer() : null))
      .then((buf) => {
        if (!buf || this.disposed) {
          return;
        }
        const batch = parseSampleBatchBinary(buf);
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
      })
      .catch(() => {})
      .finally(() => {
        this.prefetchInFlight = false;
      });
  }

  private renderCurrentFrame(isStatic: boolean): void {
    if (!this.activeFrame || this.disposed) {
      return;
    }
    const renderTimeUs = Math.max(
      0,
      Math.min(this.index.duration_us, this.currentTimeUs),
    );
    const params = this.getCompositorParams?.(renderTimeUs) ?? {};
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
    const clamped = Math.max(
      0,
      Math.min(this.index.duration_us, Math.round(targetUs)),
    );
    this.currentTimeUs = clamped;
    if (this.playing) {
      this.playStartTimeUs = clamped;
      this.playStartPerfMs = performance.now();
      const targetIdx = findSampleIndexAtTime(this.index.samples, clamped);
      if (targetIdx >= 0) {
        const cached = this.frameCache.get(targetIdx);
        if (cached) {
          this.setActiveFrame(cached);
          this.pruneFramesBefore(targetIdx);
          this.renderCurrentFrame(false);
        }
        if (
          targetIdx < this.lastFedIndex - this.maxCacheFrames ||
          targetIdx > this.lastFedIndex + this.decodeLookahead
        ) {
          this.clearFrameCache(true);
          this.resetDecoder();
        }
        void this.pumpPlaybackDecode(targetIdx);
      }
      return;
    }

    if (this.busy) {
      this.queuedSeekUs = this.currentTimeUs;
      return;
    }

    this.busy = true;
    try {
      let nextUs: number | null = this.currentTimeUs;
      while (nextUs !== null && !this.disposed && !this.playing) {
        this.queuedSeekUs = null;
        await this.decodeAndRenderAt(nextUs, true);
        nextUs = this.queuedSeekUs;
      }
    } finally {
      this.busy = false;
    }
  }

  private async pumpPlaybackDecode(targetIdx: number): Promise<void> {
    if (this.disposed || !this.playing || !this.decoder || targetIdx < 0) {
      return;
    }
    if (this.busy) {
      this.queuedPlaybackIdx = targetIdx;
      return;
    }

    this.busy = true;
    this.staticSeekActive = false;
    try {
      let curTarget: number | null = targetIdx;
      while (
        curTarget !== null &&
        this.playing &&
        !this.disposed &&
        this.decoder &&
        this.decoder.state === "configured"
      ) {
        this.queuedPlaybackIdx = null;
        const clampedTarget = Math.min(
          this.index.samples.length - 1,
          Math.max(0, curTarget),
        );
        const feedEnd = Math.min(
          this.index.samples.length - 1,
          clampedTarget + this.decodeLookahead,
        );

        let feedStart = -1;
        const targetKf = this.index.samples[clampedTarget].keyframe_index;
        if (
          this.decoderNeedsKeyframe ||
          this.lastFedIndex < 0 ||
          clampedTarget < this.lastFedIndex - this.maxCacheFrames
        ) {
          if (clampedTarget < this.lastFedIndex - this.maxCacheFrames) {
            this.clearFrameCache(true);
            if (this.decoder.decodeQueueSize > 0) {
              this.resetDecoder();
            }
          }
          feedStart = targetKf;
        } else if (clampedTarget > this.lastFedIndex) {
          if (
            clampedTarget > this.lastFedIndex + this.decodeLookahead * 2 &&
            targetKf > this.lastFedIndex + 1
          ) {
            this.clearFrameCache(true);
            if (this.decoder.decodeQueueSize > 0) {
              this.resetDecoder();
            }
            feedStart = targetKf;
          } else {
            feedStart =
              targetKf > this.lastFedIndex + 1
                ? targetKf
                : this.lastFedIndex + 1;
          }
        } else if (
          this.lastFedIndex < feedEnd &&
          this.decoder.decodeQueueSize < this.maxDecodeQueueSize
        ) {
          feedStart = this.lastFedIndex + 1;
        }

        if (feedStart >= 0 && feedStart <= feedEnd) {
          const chunks = await this.fetchSamplesIntoCache(feedStart, feedEnd);
          if (
            !this.playing ||
            this.disposed ||
            !this.decoder ||
            this.decoder.state !== "configured"
          ) {
            break;
          }
          let fedAnyKeyframe = false;
          for (const sample of chunks) {
            if (this.decoder.state !== "configured") {
              break;
            }
            if (this.decoder.decodeQueueSize >= this.maxDecodeQueueSize) {
              break;
            }
            if (sample.isKeyframe) {
              fedAnyKeyframe = true;
            }
            this.decoder.decode(
              new EncodedVideoChunk({
                type: sample.isKeyframe ? "key" : "delta",
                timestamp: sample.ptsUs,
                duration: sample.durationUs,
                data: sample.data,
              }),
            );
            this.lastFedIndex = sample.index;
          }
          if (fedAnyKeyframe || !this.decoderNeedsKeyframe) {
            this.decoderNeedsKeyframe = false;
          }
          this.maybePrefetchSamples(this.lastFedIndex);
        }

        if (
          clampedTarget >= this.index.samples.length - 1 &&
          !this.frameCache.has(clampedTarget) &&
          this.decoder.state === "configured"
        ) {
          await this.decoder.flush();
          this.decoderNeedsKeyframe = true;
          this.lastFedIndex = -1;
        }

        curTarget = this.queuedPlaybackIdx;
      }
    } finally {
      this.busy = false;
      if (!this.playing && !this.disposed && this.queuedSeekUs !== null) {
        const nextSeek = this.queuedSeekUs;
        this.queuedSeekUs = null;
        void this.seekToUs(nextSeek);
      }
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
      this.setActiveFrame(cached);
      this.renderCurrentFrame(isStatic);
      return;
    }

    if (isStatic) {
      this.clearFrameCache(true);
    }

    const plan = computeDecodePlan(
      this.index.samples,
      this.lastDecodedIndex,
      targetIdx,
      this.decoderNeedsKeyframe || targetIdx === this.lastDecodedIndex,
    );
    if (plan.kind === "hit") {
      this.renderCurrentFrame(isStatic);
      return;
    }

    const chunks = await this.fetchSamplesIntoCache(
      plan.startIndex,
      plan.endIndex,
    );
    if (
      chunks.length === 0 ||
      this.disposed ||
      !this.decoder ||
      this.decoder.state !== "configured"
    ) {
      return;
    }

    this.staticSeekActive = isStatic;
    this.clearLastStaticSeekFrame();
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
      this.lastFedIndex = sample.index;
    }

    if (decodedAnyKeyframe || !this.decoderNeedsKeyframe) {
      this.decoderNeedsKeyframe = false;
    }

    let decoded: VideoFrame | null;
    if (isStatic) {
      if (this.decoder.state === "configured") {
        await this.decoder.flush();
        this.decoderNeedsKeyframe = true;
        this.lastFedIndex = -1;
      }
      if (this.pendingResolve && this.lastStaticSeekFrame) {
        const fallback = this.lastStaticSeekFrame;
        this.lastStaticSeekFrame = null;
        this.setActiveFrame(fallback);
        const resolve = this.pendingResolve;
        this.pendingResolve = null;
        resolve(fallback);
      }
      decoded = await Promise.race([
        framePromise,
        new Promise<null>((r) => {
          setTimeout(() => r(null), 1500);
        }),
      ]);
      this.clearLastStaticSeekFrame();
    } else {
      decoded = await Promise.race([
        framePromise,
        new Promise<null>((r) => {
          setTimeout(() => r(null), 120);
        }),
      ]);
    }

    this.lastDecodedIndex = targetIdx;
    if (decoded) {
      this.cacheFrame(targetIdx, decoded);
      this.setActiveFrame(decoded);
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

      this.currentTimeUs = rawUs;
      const targetIdx = findSampleIndexAtTime(this.index.samples, rawUs);
      if (targetIdx >= 0) {
        const best = this.pickBestCachedFrame(targetIdx);
        if (best) {
          this.setActiveFrame(best);
        }
        this.pruneFramesBefore(targetIdx);
        this.renderCurrentFrame(false);
        void this.pumpPlaybackDecode(targetIdx);
      }
      this.onTimeUpdate?.(rawUs);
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
    const curIdx = findSampleIndexAtTime(
      this.index.samples,
      this.currentTimeUs,
    );
    if (curIdx >= 0) {
      const best = this.pickBestCachedFrame(curIdx);
      if (best) {
        this.setActiveFrame(best);
      }
    }
    this.renderCurrentFrame(true);
  }

  isPlaying(): boolean {
    return this.playing;
  }

  dispose(): void {
    this.disposed = true;
    this.pause();
    this.clearLastStaticSeekFrame();
    if (this.decoder) {
      try {
        this.decoder.close();
      } catch {
        /* already closed */
      }
      this.decoder = null;
    }
    this.clearFrameCache(false);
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
