import type { ExportJobPhase, ExportJobStatus } from "./ipc";

export type ExportPresetId =
  | "web"
  | "high"
  | "pristine"
  | "webm_vp9"
  | "webm_av1"
  | "web_loop"
  | "web_loop_webm"
  | "gif";

export interface ExportPresetOption {
  id: ExportPresetId;
  label: string;
  shortLabel: string;
  codec: string;
  containerExt: "mp4" | "webm" | "gif";
  defaultQuality: number;
  muted: boolean;
  looping: boolean;
  gifMaxWidth?: number;
  detail: string;
}

export const DEFAULT_GIF_MAX_WIDTH = 1280;
export const DEFAULT_GIF_QUALITY = 90;
export const GIF_FPS_OPTIONS = [50, 33, 25] as const;

export const EXPORT_PRESETS: ReadonlyArray<ExportPresetOption> = [
  {
    id: "web",
    label: "Web (MP4 H.264)",
    shortLabel: "Web MP4",
    codec: "h264",
    containerExt: "mp4",
    defaultQuality: 18,
    muted: false,
    looping: false,
    detail: "H.264 High 4:2:0 · Broadest compatibility",
  },
  {
    id: "high",
    label: "High (MP4 HEVC / AV1)",
    shortLabel: "High MP4",
    codec: "hevc",
    containerExt: "mp4",
    defaultQuality: 18,
    muted: false,
    looping: false,
    detail: "HEVC / AV1 4:2:0 · Compact high detail",
  },
  {
    id: "pristine",
    label: "Archive / Pristine (MP4 4:4:4)",
    shortLabel: "Pristine 4:4:4",
    codec: "h264_444",
    containerExt: "mp4",
    defaultQuality: 12,
    muted: false,
    looping: false,
    detail: "4:4:4 slow · Razor-sharp ClearType UI text",
  },
  {
    id: "webm_vp9",
    label: "WebM (VP9)",
    shortLabel: "WebM VP9",
    codec: "vp9",
    containerExt: "webm",
    defaultQuality: 24,
    muted: false,
    looping: false,
    detail: "VP9 + Opus · Open web delivery",
  },
  {
    id: "webm_av1",
    label: "WebM (AV1)",
    shortLabel: "WebM AV1",
    codec: "av1",
    containerExt: "webm",
    defaultQuality: 24,
    muted: false,
    looping: false,
    detail: "AV1 + Opus · Smallest web footprint",
  },
  {
    id: "web_loop",
    label: "Web Loop (Muted MP4)",
    shortLabel: "Web Loop",
    codec: "h264",
    containerExt: "mp4",
    defaultQuality: 20,
    muted: true,
    looping: true,
    detail: "Muted full-FPS MP4 · Crisp GIF alternative",
  },
  {
    id: "web_loop_webm",
    label: "Web Loop (Muted WebM)",
    shortLabel: "Loop WebM",
    codec: "av1",
    containerExt: "webm",
    defaultQuality: 24,
    muted: true,
    looping: true,
    detail: "Muted full-FPS WebM · Open web loop",
  },
  {
    id: "gif",
    label: "Animated GIF (gifski)",
    shortLabel: "GIF",
    codec: "gifski",
    containerExt: "gif",
    defaultQuality: DEFAULT_GIF_QUALITY,
    muted: true,
    looping: true,
    gifMaxWidth: DEFAULT_GIF_MAX_WIDTH,
    detail: "Per-frame palettes · 50 / 33 / 25 fps, max 1280 px",
  },
];

export function normalizeExportPresetId(raw: string): ExportPresetId {
  switch (raw.trim().toLowerCase()) {
    case "web":
    case "mp4_web":
      return "web";
    case "high":
    case "mp4_high":
      return "high";
    case "pristine":
    case "archive":
    case "mp4_pristine":
      return "pristine";
    case "webm":
    case "webm_vp9":
    case "vp9":
      return "webm_vp9";
    case "webm_av1":
    case "av1":
      return "webm_av1";
    case "web_loop":
    case "loop":
      return "web_loop";
    case "web_loop_webm":
      return "web_loop_webm";
    case "gif":
      return "gif";
    default:
      return "web";
  }
}

export function getExportPreset(id: string): ExportPresetOption {
  const normalized = normalizeExportPresetId(id);
  return EXPORT_PRESETS.find((p) => p.id === normalized) ?? EXPORT_PRESETS[0];
}

export function snapGifFps(fps: number): 50 | 33 | 25 {
  if (fps >= 42) {
    return 50;
  }
  if (fps >= 29) {
    return 33;
  }
  return 25;
}

export function clampGifDimensions(
  width: number,
  height: number,
  maxWidth = DEFAULT_GIF_MAX_WIDTH,
): { width: number; height: number } {
  const w = Math.max(16, Math.round(width));
  const h = Math.max(16, Math.round(height));
  const limit = Math.max(16, Math.round(maxWidth));
  if (w <= limit) {
    return {
      width: Math.max(16, w & ~1),
      height: Math.max(16, h & ~1),
    };
  }
  const scale = limit / w;
  return {
    width: Math.max(16, limit & ~1),
    height: Math.max(16, Math.round(h * scale) & ~1),
  };
}

export function resolveEffectiveOutputDimensions(
  presetId: ExportPresetId,
  width: number,
  height: number,
  gifMaxWidth = DEFAULT_GIF_MAX_WIDTH,
): { width: number; height: number } {
  if (presetId === "gif") {
    return clampGifDimensions(width, height, gifMaxWidth);
  }
  return {
    width: Math.max(16, Math.round(width) & ~1),
    height: Math.max(16, Math.round(height) & ~1),
  };
}

export function getAvailableFpsOptions(
  presetId: ExportPresetId,
  sourceFpsHint: number,
): Array<number> {
  if (presetId === "gif") {
    return [...GIF_FPS_OPTIONS];
  }
  const options = new Set<number>([30, 60]);
  const roundedSource = Math.round(sourceFpsHint);
  if (Number.isFinite(roundedSource) && roundedSource > 60) {
    const capped = Math.min(240, roundedSource);
    options.add(capped);
  }
  return [...options].sort((a, b) => a - b);
}

export function estimateExportFileSizeBytes(params: {
  presetId: ExportPresetId;
  width: number;
  height: number;
  fps: number;
  durationUs: number;
  quality?: number;
  hasAudio: boolean;
  gifMaxWidth?: number;
}): number {
  if (!Number.isFinite(params.durationUs) || params.durationUs <= 0) {
    return 0;
  }
  const preset = getExportPreset(params.presetId);
  const dims = resolveEffectiveOutputDimensions(
    preset.id,
    params.width,
    params.height,
    params.gifMaxWidth ?? preset.gifMaxWidth ?? DEFAULT_GIF_MAX_WIDTH,
  );
  const effFps =
    preset.id === "gif"
      ? snapGifFps(Math.max(1, params.fps))
      : Math.max(1, Math.round(params.fps));

  const durationSec = params.durationUs / 1_000_000;
  const pixelsPerSec = dims.width * dims.height * effFps;
  const fpsEfficiency = (30 / Math.max(1, effFps)) ** 0.35;
  const cq = params.quality ?? preset.defaultQuality;

  let videoBps: number;
  if (preset.id === "gif") {
    const clampedQ = Math.min(100, Math.max(1, cq));
    const qScale = 0.45 + 0.75 * (clampedQ / 100);
    videoBps = pixelsPerSec * 0.24 * fpsEfficiency * qScale;
  } else {
    const baseBppMap: Record<Exclude<ExportPresetId, "gif">, number> = {
      web: 0.055,
      high: 0.042,
      pristine: 0.115,
      webm_vp9: 0.04,
      webm_av1: 0.032,
      web_loop: 0.045,
      web_loop_webm: 0.03,
    };
    const baseBpp = baseBppMap[preset.id];
    const clampedCq = Math.min(45, Math.max(8, cq));
    const deltaCq = preset.defaultQuality - clampedCq;
    const qualityMult = 2 ** Math.max(-2, Math.min(2, deltaCq / 6));
    videoBps = pixelsPerSec * baseBpp * fpsEfficiency * qualityMult;
  }

  let audioBps = 0;
  if (params.hasAudio && !preset.muted) {
    audioBps = preset.containerExt === "webm" ? 128_000 : 192_000;
  }

  const totalBytes = Math.round(((videoBps + audioBps) * durationSec) / 8);
  return Math.max(1024, totalBytes);
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} B`;
  }
  const kb = bytes / 1024;
  if (kb < 1024) {
    return `${kb.toFixed(kb >= 100 ? 0 : 1)} KB`;
  }
  const mb = kb / 1024;
  if (mb < 1024) {
    return `${mb.toFixed(mb >= 100 ? 0 : 1)} MB`;
  }
  const gb = mb / 1024;
  return `${gb.toFixed(2)} GB`;
}

export function computeExportEtaMs(
  framesDone: number,
  totalFrames: number,
  elapsedMs: number,
): number | null {
  if (totalFrames <= 0 || framesDone <= 0 || elapsedMs < 200) {
    return null;
  }
  if (framesDone >= totalFrames) {
    return 0;
  }
  const remaining = totalFrames - framesDone;
  const eta = Math.round((elapsedMs * remaining) / framesDone);
  return Number.isFinite(eta) && eta >= 0 ? eta : null;
}

export function formatEtaMs(etaMs: number | null | undefined): string {
  if (etaMs === null || etaMs === undefined || !Number.isFinite(etaMs)) {
    return "Estimating…";
  }
  if (etaMs <= 0) {
    return "Finishing…";
  }
  if (etaMs < 1000) {
    return "< 1s left";
  }
  const totalSec = Math.ceil(etaMs / 1000);
  if (totalSec < 60) {
    return `${totalSec}s left`;
  }
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${mins}m ${String(secs).padStart(2, "0")}s left`;
}

export function formatElapsedDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) {
    return "0.0s";
  }
  const sec = ms / 1000;
  if (sec < 60) {
    return `${sec.toFixed(1)}s`;
  }
  const mins = Math.floor(sec / 60);
  const rem = Math.round(sec % 60);
  return `${mins}m ${String(rem).padStart(2, "0")}s`;
}

export function isExportActive(phase: ExportJobPhase): boolean {
  return phase === "running" || phase === "cancelling";
}

export function sanitizeExportFilenameStem(raw: string): string {
  const cleaned = raw
    .trim()
    .replaceAll(".", "_")
    .replaceAll(/[^a-zA-Z0-9\-_ ]/g, "")
    .slice(0, 96)
    .trim()
    .replaceAll(/^_+|_+$/g, "")
    .replaceAll(/\s+/g, "_");
  return cleaned || "recording_export";
}

export function buildDefaultExportFilename(
  recordingFolder: string,
  presetId: ExportPresetId,
): string {
  const normalized = recordingFolder.replaceAll("\\", "/").replace(/\/+$/, "");
  const parts = normalized.split("/");
  const base = parts.at(-1) || "recording";
  return sanitizeExportFilenameStem(`${base}_${presetId}`);
}

export function createIdleExportStatus(): ExportJobStatus {
  return {
    job_id: 0,
    phase: "idle",
    recording_folder: "",
    output_path: "",
    output_dir: "",
    file_name: "",
    preset: "web",
    preset_label: "Web (MP4 H.264)",
    width: 0,
    height: 0,
    fps: 0,
    frames_rendered: 0,
    frames_encoded: 0,
    total_frames: 0,
    progress_pct: 0,
    elapsed_ms: 0,
    eta_ms: null,
    bytes_written: null,
    has_audio: false,
    audio_rnnoise_applied: false,
  };
}
