import { describe, expect, it } from "vitest";
import { PREVIEW_FALLBACK_SOURCES } from "./ipc";
import {
  adjustRegionBoxByKey,
  buildFpsOptions,
  formatBytes,
  formatDeliveredFps,
  formatDropsLabel,
  formatElapsedMs,
  formatHz,
  formatLatencyMs,
  keyboardEventToHotkey,
  nextCountdown,
  normalizeRegionSelection,
} from "./recordingModel";

describe("Recording UX Model Helpers", () => {
  it("normalizes region selection in mixed-DPI physical coordinates with even dimensions", () => {
    const bounds = { x: -1920, y: 0, width: 2560, height: 1440 };

    const rect = normalizeRegionSelection(400, 300, 100, 100, bounds, 1.5);
    expect(rect).toEqual({
      x: -1920 + 150,
      y: 150,
      width: 450,
      height: 300,
    });

    const odd = normalizeRegionSelection(0, 0, 101, 51, bounds, 1.0);
    expect(odd).toEqual({ x: -1920, y: 0, width: 100, height: 50 });

    expect(normalizeRegionSelection(10, 10, 15, 15, bounds, 1.0)).toBeNull();
  });

  it("formats elapsed timers cleanly for seconds, minutes, and hours", () => {
    expect(formatElapsedMs(0)).toBe("00:00");
    expect(formatElapsedMs(65_400)).toBe("01:05");
    expect(formatElapsedMs(3_661_000)).toBe("1:01:01");
  });

  it("formats exact fractional and integer refresh rates and builds sorted FPS options", () => {
    expect(formatHz(143.98)).toBe("143.98 Hz");
    expect(formatHz(165.0)).toBe("165 Hz");
    expect(buildFpsOptions(PREVIEW_FALLBACK_SOURCES.displays[0])).toEqual([
      165, 144, 120, 60,
    ]);
  });

  it("parses keyboard events into canonical global hotkey strings", () => {
    expect(
      keyboardEventToHotkey({
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
        key: "R",
        code: "KeyR",
      }),
    ).toBe("Ctrl+Shift+R");
    expect(
      keyboardEventToHotkey({
        ctrlKey: false,
        altKey: true,
        shiftKey: false,
        metaKey: false,
        key: "F9",
        code: "F9",
      }),
    ).toBe("Alt+F9");

    expect(
      keyboardEventToHotkey({
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        key: "r",
      }),
    ).toBeNull();
    expect(
      keyboardEventToHotkey({
        ctrlKey: true,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        key: "Control",
      }),
    ).toBeNull();
  });

  it("cycles countdown options and formats byte sizes", () => {
    expect(nextCountdown(0)).toBe(3);
    expect(nextCountdown(3)).toBe(5);
    expect(nextCountdown(5)).toBe(0);
    expect(formatBytes(512 * 1024 * 1024)).toBe("512 MiB");
    expect(formatBytes(2.5 * 1024 * 1024 * 1024)).toBe("2.5 GiB");
  });

  it("formats live debug overlay FPS, latency, and drop metrics cleanly", () => {
    expect(formatDeliveredFps(143.84)).toBe("143.8 fps");
    expect(formatDeliveredFps(-1)).toBe("0.0 fps");
    expect(formatLatencyMs(1.76)).toBe("1.8 ms");
    expect(formatLatencyMs(Number.NaN)).toBe("0.0 ms");
    expect(formatDropsLabel(0)).toBe("0 drops");
    expect(formatDropsLabel(1)).toBe("1 drop");
    expect(formatDropsLabel(4)).toBe("4 drops");
  });

  it("supports keyboard-only region creation, nudging, resizing, and clamping", () => {
    expect(adjustRegionBoxByKey(null, { key: "a" }, 1000, 600)).toBeNull();

    const init = adjustRegionBoxByKey(null, { key: "ArrowRight" }, 1000, 600);
    expect(init).toEqual({ left: 200, top: 120, width: 600, height: 360 });

    const nudged = adjustRegionBoxByKey(init, { key: "ArrowRight" }, 1000, 600);
    expect(nudged).toEqual({ left: 216, top: 120, width: 600, height: 360 });

    const shiftUp = adjustRegionBoxByKey(
      nudged,
      { key: "ArrowUp", shiftKey: true },
      1000,
      600,
    );
    expect(shiftUp).toEqual({ left: 216, top: 56, width: 600, height: 360 });

    const clampedTop = adjustRegionBoxByKey(
      shiftUp,
      { key: "ArrowUp", shiftKey: true },
      1000,
      600,
    );
    expect(clampedTop).toEqual({ left: 216, top: 0, width: 600, height: 360 });

    const grown = adjustRegionBoxByKey(
      clampedTop,
      { key: "ArrowDown", altKey: true, shiftKey: true },
      1000,
      600,
    );
    expect(grown).toEqual({ left: 216, top: 0, width: 600, height: 424 });

    const minClamped = adjustRegionBoxByKey(
      { left: 100, top: 100, width: 40, height: 40 },
      { key: "ArrowLeft", altKey: true, shiftKey: true },
      1000,
      600,
    );
    expect(minClamped).toEqual({ left: 100, top: 100, width: 32, height: 40 });
  });
});
