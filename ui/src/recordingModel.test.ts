import { describe, expect, it } from "vitest";
import { PREVIEW_FALLBACK_SOURCES } from "./ipc";
import {
  adjustRegionBoxByKey,
  buildFpsOptions,
  clampRegionBox,
  computeRegionDimsPosition,
  computeRegionToolbarPosition,
  formatBytes,
  formatDeliveredFps,
  formatDisplayName,
  formatDropsLabel,
  formatElapsedMs,
  formatHz,
  formatLatencyMs,
  keyboardEventToHotkey,
  moveRegionBox,
  normalizeRegionSelection,
  physicalRectToCssBox,
  resizeRegionBox,
  resolveAudioDeviceLabel,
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

  it("formats byte sizes", () => {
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

  it("resolves active, default, empty, and disconnected audio device labels", () => {
    const devices = [
      { id: "mic-1", name: "USB Condenser Mic", is_default: true },
      { id: "mic-2", name: "Headset Mic", is_default: false },
    ];
    expect(resolveAudioDeviceLabel(devices, "mic-2")).toBe("Headset Mic");
    expect(resolveAudioDeviceLabel(devices, null)).toBe(
      "System Default (USB Condenser Mic)",
    );
    expect(resolveAudioDeviceLabel(devices, "removed-mic")).toBe(
      "Disconnected device",
    );
    expect(resolveAudioDeviceLabel([], null)).toBe("System Default");
  });

  it("round-trips physical region rectangles and CSS boxes across mixed DPI scales", () => {
    const bounds = { x: -2560, y: 0, width: 2560, height: 1440 };
    for (const scale of [1, 1.25, 1.5, 1.75, 2]) {
      const rect = normalizeRegionSelection(100, 80, 420, 240, bounds, scale);
      expect(rect).not.toBeNull();
      const css = physicalRectToCssBox(rect, bounds, scale);
      expect(css).not.toBeNull();
      expect(css?.left).toBeCloseTo(100, 1);
      expect(css?.top).toBeCloseTo(80, 1);
      expect(css?.width).toBeCloseTo(320, 1);
      expect(css?.height).toBeCloseTo(160, 1);
    }

    expect(
      physicalRectToCssBox(
        { x: 100, y: 100, width: 300, height: 200 },
        bounds,
        1.5,
      ),
    ).toBeNull();
  });

  it("moves and resizes region boxes from all 8 handles while anchoring opposite edges", () => {
    const origin = { left: 200, top: 150, width: 300, height: 200 };

    const moved = moveRegionBox(origin, 1000, 1000, 1000, 600);
    expect(moved).toEqual({ left: 700, top: 400, width: 300, height: 200 });
    expect(moveRegionBox(origin, -500, -500, 1000, 600)).toEqual({
      left: 0,
      top: 0,
      width: 300,
      height: 200,
    });

    const nw = resizeRegionBox(origin, "nw", 400, 400, 1000, 600, 32);
    expect(nw).toEqual({ left: 468, top: 318, width: 32, height: 32 });
    expect(nw.left + nw.width).toBe(500);
    expect(nw.top + nw.height).toBe(350);

    const se = resizeRegionBox(origin, "se", 80, 60, 1000, 600, 32);
    expect(se).toEqual({ left: 200, top: 150, width: 380, height: 260 });

    const n = resizeRegionBox(origin, "n", 99, -200, 1000, 600, 32);
    expect(n).toEqual({ left: 200, top: 0, width: 300, height: 350 });

    const s = resizeRegionBox(origin, "s", 0, 500, 1000, 600, 32);
    expect(s).toEqual({ left: 200, top: 150, width: 300, height: 450 });

    const w = resizeRegionBox(origin, "w", 50, 0, 1000, 600, 32);
    expect(w).toEqual({ left: 250, top: 150, width: 250, height: 200 });

    const e = resizeRegionBox(origin, "e", -500, 0, 1000, 600, 32);
    expect(e).toEqual({ left: 200, top: 150, width: 32, height: 200 });

    const ne = resizeRegionBox(origin, "ne", 50, -30, 1000, 600, 32);
    expect(ne).toEqual({ left: 200, top: 120, width: 350, height: 230 });

    const sw = resizeRegionBox(origin, "sw", -40, 40, 1000, 600, 32);
    expect(sw).toEqual({ left: 160, top: 150, width: 340, height: 240 });

    expect(
      clampRegionBox(
        { left: -20, top: -10, width: 2000, height: 100 },
        800,
        600,
      ),
    ).toEqual({ left: 0, top: 0, width: 800, height: 100 });
  });

  it("positions region action toolbar below, above near bottom edge, or inside full-screen boxes", () => {
    const mid = computeRegionToolbarPosition(
      { left: 200, top: 150, width: 300, height: 200 },
      1280,
      720,
    );
    expect(mid.top).toBe(360);

    const nearBottom = computeRegionToolbarPosition(
      { left: 200, top: 480, width: 300, height: 220 },
      1280,
      720,
    );
    expect(nearBottom.top).toBe(434);

    const fullScreen = computeRegionToolbarPosition(
      { left: 0, top: 0, width: 1280, height: 720 },
      1280,
      720,
    );
    expect(fullScreen.top).toBe(674);
  });

  it("formats raw Windows GDI display names cleanly while preserving monitor names", () => {
    expect(
      formatDisplayName({
        friendly_name: String.raw`\\.\DISPLAY1`,
        is_primary: true,
      }),
    ).toBe("Display 1");
    expect(
      formatDisplayName({
        friendly_name: String.raw`\\.\DISPLAY2`,
        is_primary: false,
      }),
    ).toBe("Display 2");
    expect(
      formatDisplayName({
        friendly_name: "  Dell U2723QE  ",
        is_primary: false,
      }),
    ).toBe("Dell U2723QE");
    expect(formatDisplayName({ friendly_name: "   ", is_primary: true })).toBe(
      "Display",
    );
  });

  it("positions region dimensions badge outside small boxes and inside full-screen boxes", () => {
    // Mid-screen box: placed cleanly above
    expect(
      computeRegionDimsPosition(
        { left: 200, top: 150, width: 300, height: 200 },
        1280,
        720,
      ),
    ).toEqual({ left: 200, top: 116 });

    // Small 48x48 box at top-left edge: placed below so it never covers the box
    const topLeftSmall = computeRegionDimsPosition(
      { left: 20, top: 20, width: 48, height: 48 },
      1280,
      720,
    );
    expect(topLeftSmall.top).toBe(76);
    expect(topLeftSmall.left).toBe(20);

    // Full-screen box at 200% DPI (640x360 CSS): placed inside top-left
    expect(
      computeRegionDimsPosition(
        { left: 0, top: 0, width: 640, height: 360 },
        640,
        360,
      ),
    ).toEqual({ left: 8, top: 8 });
  });
});
