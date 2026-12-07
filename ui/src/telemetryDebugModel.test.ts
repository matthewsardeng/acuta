import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_OVERLAY_LAYERS,
  computeContainedViewport,
  createSyntheticMovingWindowDebugSession,
  drawTelemetryOverlay,
  formatTimecodeUs,
  parseHwndToken,
  sampleTelemetryAt,
} from "./telemetryDebugModel";

describe("TelemetryDebugModel (M2.5)", () => {
  it("parses hex and decimal HWND tokens", () => {
    expect(parseHwndToken("0x42A0")).toBe(0x42_a0);
    expect(parseHwndToken("0X10")).toBe(16);
    expect(parseHwndToken("1024")).toBe(1024);
    expect(parseHwndToken("")).toBeNull();
    expect(parseHwndToken("invalid")).toBeNull();
  });

  it("computes exact object-fit: contain viewport for letterbox and pillarbox ratios", () => {
    const lb = computeContainedViewport(1000, 1000, 1920, 1080);
    expect(lb.width).toBeCloseTo(1000, 4);
    expect(lb.height).toBeCloseTo(562.5, 4);
    expect(lb.x).toBeCloseTo(0, 4);
    expect(lb.y).toBeCloseTo(218.75, 4);
    expect(lb.scaleX).toBeCloseTo(1000 / 1920, 6);

    const pb = computeContainedViewport(1600, 900, 1200, 900);
    expect(pb.width).toBeCloseTo(1200, 4);
    expect(pb.height).toBeCloseTo(900, 4);
    expect(pb.x).toBeCloseTo(200, 4);
    expect(pb.y).toBeCloseTo(0, 4);
  });

  it("tracks moving captured window with time-interpolated origin and <= 1 frame sample lag", () => {
    const session = createSyntheticMovingWindowDebugSession();

    const idle = sampleTelemetryAt(
      session.timeline,
      session.manifest,
      500_000,
      60,
    );
    expect(idle.captureOrigin).toEqual({ x: 120, y: 90 });
    expect(idle.originInterpolated).toBe(false);
    expect(idle.cursorLagFrames).not.toBeNull();
    expect(idle.cursorLagFrames ?? 99).toBeLessThanOrEqual(1);

    const mid = sampleTelemetryAt(
      session.timeline,
      session.manifest,
      3_516_000,
      60,
    );
    expect(mid.originInterpolated).toBe(true);
    expect(mid.captureOrigin.x).toBeGreaterThan(250);
    expect(mid.captureOrigin.x).toBeLessThan(310);
    expect(mid.cursorCapture).not.toBeNull();
    expect(mid.cursorShape?.system_kind).toBe("ibeam");
    expect(mid.focusRect?.controlType).toBe("edit");
    expect(mid.caretRect).not.toBeNull();
    expect(mid.hookGapCount).toBe(0);

    const atClick = sampleTelemetryAt(
      session.timeline,
      session.manifest,
      2_100_000,
      60,
    );
    expect(atClick.activeClicks.length).toBe(1);
    expect(atClick.activeClicks[0].button).toBe("left");
    expect(atClick.activeClicks[0].kind).toBe("click");
    expect(atClick.activeClicks[0].ageRatio).toBeGreaterThan(0);
    expect(atClick.activeClicks[0].ageRatio).toBeLessThan(1);
  });

  it("formats microsecond timecodes accurately", () => {
    expect(formatTimecodeUs(0)).toBe("00:00.000");
    expect(formatTimecodeUs(65_123_000)).toBe("01:05.123");
    expect(formatTimecodeUs(600_000_000)).toBe("10:00.000");
  });

  it("draws raw cursor, click markers, window bounds, focus rect, and caret rect on Canvas 2D", () => {
    const session = createSyntheticMovingWindowDebugSession();
    const snap = sampleTelemetryAt(
      session.timeline,
      session.manifest,
      2_050_000,
      60,
    );
    const viewport = computeContainedViewport(1280, 720, 1280, 720);

    const strokeRect = vi.fn();
    const fillRect = vi.fn();
    const arc = vi.fn();
    const fillText = vi.fn();
    const mockCtx = {
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      rect: vi.fn(),
      clip: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      fill: vi.fn(),
      strokeRect,
      fillRect,
      arc,
      setLineDash: vi.fn(),
      measureText: vi.fn(() => ({ width: 48 })),
      fillText,
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 1,
      font: "",
      textBaseline: "middle",
    } as unknown as CanvasRenderingContext2D;

    drawTelemetryOverlay(mockCtx, viewport, snap, DEFAULT_OVERLAY_LAYERS, true);

    expect(strokeRect).toHaveBeenCalled();
    expect(arc).toHaveBeenCalledTimes(2);
    const labels = fillText.mock.calls.map((c) => String(c[0]));
    expect(labels.some((l) => l.startsWith("window "))).toBe(true);
    expect(labels.some((l) => l.startsWith("focus:edit"))).toBe(true);
    expect(labels.some((l) => l === "caret")).toBe(true);
    expect(labels.some((l) => l.startsWith("click:L"))).toBe(true);
    expect(labels.some((l) => l.startsWith("arrow "))).toBe(true);
  });
});
