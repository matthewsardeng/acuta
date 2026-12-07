export function computeLosslessZoomLimit(
  captureW: number,
  captureH: number,
  outputW: number,
  outputH: number,
): number {
  if (outputW <= 0 || outputH <= 0) {
    return 1;
  }
  return Math.max(0, Math.min(captureW / outputW, captureH / outputH));
}

export function formatLosslessZoom(
  captureW: number,
  captureH: number,
  outputW: number,
  outputH: number,
): string {
  const limit = computeLosslessZoomLimit(captureW, captureH, outputW, outputH);
  return `Sharp up to ${limit.toFixed(2)}x`;
}

export function exceedsLosslessZoom(scale: number, zMax: number): boolean {
  return scale > zMax + 0.005;
}

export function clampZoomScaleToLossless(
  scale: number,
  zMax: number,
  allowUpscaling: boolean,
): number {
  const safeScale = Number.isFinite(scale) ? Math.max(1.0, scale) : 1.0;
  if (allowUpscaling) {
    return safeScale;
  }
  const ceiling = Number.isFinite(zMax) ? Math.max(1.0, zMax) : 1.0;
  return Math.min(safeScale, ceiling);
}

export interface ExportResolutionPreset {
  id: string;
  label: string;
  width: number;
  height: number;
}

export interface ResolutionZoomAssessment extends ExportResolutionPreset {
  zMax: number;
  keepsZoomLossless: boolean;
  recommended: boolean;
}

export const DEFAULT_EXPORT_RESOLUTIONS: ReadonlyArray<ExportResolutionPreset> =
  [
    { id: "720p", label: "720p", width: 1280, height: 720 },
    { id: "1080p", label: "1080p", width: 1920, height: 1080 },
    { id: "1440p", label: "1440p", width: 2560, height: 1440 },
    { id: "4k", label: "4K", width: 3840, height: 2160 },
  ];

export function getMaxProjectZoomScale(
  segments: ReadonlyArray<{ scale: number }>,
): number {
  let maxScale = 1.0;
  for (const seg of segments) {
    if (Number.isFinite(seg.scale) && seg.scale > maxScale) {
      maxScale = seg.scale;
    }
  }
  return maxScale;
}

export function assessExportResolutionPresets(
  captureW: number,
  captureH: number,
  maxProjectZoom: number,
): Array<ResolutionZoomAssessment> {
  const targetZoom = Number.isFinite(maxProjectZoom)
    ? Math.max(1.0, maxProjectZoom)
    : 1.0;

  const items: Array<ResolutionZoomAssessment> =
    DEFAULT_EXPORT_RESOLUTIONS.flatMap((p) => {
      if (p.width > captureW || p.height > captureH) {
        return [];
      }
      const zMax = computeLosslessZoomLimit(
        captureW,
        captureH,
        p.width,
        p.height,
      );
      return [
        {
          ...p,
          zMax,
          keepsZoomLossless: !exceedsLosslessZoom(targetZoom, zMax),
          recommended: false,
        },
      ];
    });

  if (items.length === 0 && captureW >= 16 && captureH >= 16) {
    items.push({
      id: "source",
      label: "Source",
      width: captureW,
      height: captureH,
      zMax: 1.0,
      keepsZoomLossless: !exceedsLosslessZoom(targetZoom, 1.0),
      recommended: false,
    });
  }

  let recommendedIdx = -1;
  for (let i = items.length - 1; i >= 0; i--) {
    if (items[i].keepsZoomLossless) {
      recommendedIdx = i;
      break;
    }
  }
  if (recommendedIdx >= 0) {
    items[recommendedIdx].recommended = true;
  } else if (items.length > 0) {
    items[0].recommended = true;
  }

  return items;
}
