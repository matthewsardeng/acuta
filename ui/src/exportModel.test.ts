import { describe, expect, it } from "vitest";
import exportDialogSrc from "./components/ExportDialog.tsx?raw";
import {
  EXPORT_PRESETS,
  buildDefaultExportFilename,
  clampGifDimensions,
  computeExportEtaMs,
  estimateExportFileSizeBytes,
  formatElapsedDuration,
  formatEtaMs,
  formatFileSize,
  getAvailableFpsOptions,
  getExportPreset,
  isExportActive,
  normalizeExportPresetId,
  resolveEffectiveOutputDimensions,
  sanitizeExportFilenameStem,
  snapGifFps,
} from "./exportModel";

describe("Export Dialog Model & UX Guardrails (M4.4)", () => {
  it("exposes all 8 delivery presets with accurate container and muting flags", () => {
    expect(EXPORT_PRESETS).toHaveLength(8);
    expect(getExportPreset("web").containerExt).toBe("mp4");
    expect(getExportPreset("pristine").defaultQuality).toBe(12);
    expect(getExportPreset("webm_vp9").containerExt).toBe("webm");
    expect(getExportPreset("web_loop").muted).toBe(true);
    expect(getExportPreset("web_loop").looping).toBe(true);
    expect(getExportPreset("gif").gifMaxWidth).toBe(1280);
    expect(normalizeExportPresetId("archive")).toBe("pristine");
    expect(normalizeExportPresetId("unknown_preset")).toBe("web");
  });

  it("restricts GIF FPS strictly to 50 / 33 / 25 and clamps GIF width to 1280 px", () => {
    expect(getAvailableFpsOptions("gif", 144)).toEqual([50, 33, 25]);
    expect(snapGifFps(60)).toBe(50);
    expect(snapGifFps(30)).toBe(33);
    expect(snapGifFps(15)).toBe(25);
    expect(clampGifDimensions(3840, 2160)).toEqual({
      width: 1280,
      height: 720,
    });
    expect(clampGifDimensions(800, 600)).toEqual({ width: 800, height: 600 });
    expect(resolveEffectiveOutputDimensions("gif", 2560, 1440)).toEqual({
      width: 1280,
      height: 720,
    });
    expect(getAvailableFpsOptions("web", 143.98)).toEqual([30, 60, 144]);
    expect(getAvailableFpsOptions("web", 60)).toEqual([30, 60]);
  });

  it("estimates file sizes consistently with preset quality, resolution, duration, and GIF clamping", () => {
    const dur10s = 10_000_000;
    const web1080 = estimateExportFileSizeBytes({
      presetId: "web",
      width: 1920,
      height: 1080,
      fps: 60,
      durationUs: dur10s,
      hasAudio: true,
    });
    const high1080 = estimateExportFileSizeBytes({
      presetId: "high",
      width: 1920,
      height: 1080,
      fps: 60,
      durationUs: dur10s,
      hasAudio: true,
    });
    const pristine1080 = estimateExportFileSizeBytes({
      presetId: "pristine",
      width: 1920,
      height: 1080,
      fps: 60,
      durationUs: dur10s,
      hasAudio: true,
    });
    const web720 = estimateExportFileSizeBytes({
      presetId: "web",
      width: 1280,
      height: 720,
      fps: 60,
      durationUs: dur10s,
      hasAudio: true,
    });
    const gif4k = estimateExportFileSizeBytes({
      presetId: "gif",
      width: 3840,
      height: 2160,
      fps: 60,
      durationUs: dur10s,
      hasAudio: true,
    });
    const gif720 = estimateExportFileSizeBytes({
      presetId: "gif",
      width: 1280,
      height: 720,
      fps: 50,
      durationUs: dur10s,
      hasAudio: false,
    });

    expect(pristine1080).toBeGreaterThan(web1080);
    expect(web1080).toBeGreaterThan(high1080);
    expect(web1080).toBeGreaterThan(web720);
    expect(gif4k).toBe(gif720);
    expect(
      estimateExportFileSizeBytes({
        presetId: "web",
        width: 1920,
        height: 1080,
        fps: 60,
        durationUs: 0,
        hasAudio: true,
      }),
    ).toBe(0);
  });

  it("formats file sizes, ETAs, and elapsed durations cleanly", () => {
    expect(formatFileSize(0)).toBe("0 B");
    expect(formatFileSize(512)).toBe("512 B");
    expect(formatFileSize(1536)).toBe("1.5 KB");
    expect(formatFileSize(12.4 * 1024 * 1024)).toBe("12.4 MB");
    expect(formatFileSize(1.25 * 1024 * 1024 * 1024)).toBe("1.25 GB");

    expect(computeExportEtaMs(0, 100, 1000)).toBeNull();
    expect(computeExportEtaMs(10, 100, 100)).toBeNull();
    expect(computeExportEtaMs(50, 100, 2000)).toBe(2000);
    expect(computeExportEtaMs(100, 100, 4000)).toBe(0);

    expect(formatEtaMs(null)).toBe("Estimating…");
    expect(formatEtaMs(0)).toBe("Finishing…");
    expect(formatEtaMs(500)).toBe("< 1s left");
    expect(formatEtaMs(14_200)).toBe("15s left");
    expect(formatEtaMs(125_000)).toBe("2m 05s left");

    expect(formatElapsedDuration(4200)).toBe("4.2s");
    expect(formatElapsedDuration(72_000)).toBe("1m 12s");
  });

  it("sanitizes output filename stems against traversal and builds clean defaults", () => {
    expect(sanitizeExportFilenameStem("../../etc/passwd")).toBe("etcpasswd");
    expect(sanitizeExportFilenameStem("Product Demo v1.2")).toBe(
      "Product_Demo_v1_2",
    );
    expect(sanitizeExportFilenameStem("...")).toBe("recording_export");
    expect(
      buildDefaultExportFilename(
        String.raw`C:\Videos\Recorder\rec_2026_demo`,
        "high",
      ),
    ).toBe("rec_2026_demo_high");
    expect(isExportActive("running")).toBe(true);
    expect(isExportActive("cancelling")).toBe(true);
    expect(isExportActive("completed")).toBe(false);
    expect(isExportActive("cancelled")).toBe(false);
  });

  it("renders semantic native dialog, progress bar, Z_max, background, cancel, and Open Folder controls", () => {
    expect(exportDialogSrc).toContain("<dialog");
    expect(exportDialogSrc).toContain('aria-modal="true"');
    expect(exportDialogSrc).toContain("<progress");
    expect(exportDialogSrc).toContain("Recommended");
    expect(exportDialogSrc).toContain("Continue in Background");
    expect(exportDialogSrc).toContain("Cancel Export");
    expect(exportDialogSrc).toContain("Open Folder");
  });
});
