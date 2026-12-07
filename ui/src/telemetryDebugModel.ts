import type {
  CursorShapeDef,
  MouseButton,
  PointerGestureKind,
  RecordingManifestData,
  TelemetryDebugSession,
  TelemetryTimelineData,
  TimedMarker,
  TimedWindowBounds,
  WindowState,
} from "./ipc";

export const WINDOW_INTERP_MAX_GAP_US = 250_000;
export const DEFAULT_CLICK_MARKER_WINDOW_US = 450_000;

export interface Point2D {
  x: number;
  y: number;
}

export interface Rect2D {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ContainedViewport {
  x: number;
  y: number;
  width: number;
  height: number;
  scaleX: number;
  scaleY: number;
}

export interface OverlayLayerVisibility {
  cursor: boolean;
  clicks: boolean;
  windowBounds: boolean;
  focusRect: boolean;
  caretRect: boolean;
}

export const DEFAULT_OVERLAY_LAYERS: OverlayLayerVisibility = {
  cursor: true,
  clicks: true,
  windowBounds: true,
  focusRect: true,
  caretRect: true,
};

export interface ActiveClickOverlay {
  kind: PointerGestureKind;
  button: MouseButton;
  down_t_us: number;
  desktopPos: Point2D;
  capturePos: Point2D;
  dragEndCapturePos: Point2D | null;
  ageRatio: number;
}

export interface WindowBoundsOverlay {
  t_us: number;
  window_id: number;
  is_foreground: boolean;
  state: WindowState;
  interpolated: boolean;
  desktopRect: Rect2D;
  captureRect: Rect2D;
}

export interface FocusRectOverlay {
  t_us: number;
  controlType: string;
  captureRect: Rect2D;
}

export interface CaretRectOverlay {
  t_us: number;
  captureRect: Rect2D;
}

export interface TelemetryOverlaySnapshot {
  t_us: number;
  captureOrigin: Point2D;
  originInterpolated: boolean;
  cursorDesktop: Point2D | null;
  cursorCapture: Point2D | null;
  cursorSampleTUs: number | null;
  cursorLagUs: number | null;
  cursorLagFrames: number | null;
  cursorVisible: boolean;
  cursorShape: CursorShapeDef | null;
  activeClicks: Array<ActiveClickOverlay>;
  windowBounds: WindowBoundsOverlay | null;
  focusRect: FocusRectOverlay | null;
  caretRect: CaretRectOverlay | null;
  hookGapCount: number;
  recentMarkers: Array<TimedMarker>;
}

export function parseHwndToken(token: string | undefined): number | null {
  if (!token) {
    return null;
  }
  const trimmed = token.trim();
  if (!trimmed) {
    return null;
  }
  const parsed = /^0x/i.test(trimmed)
    ? Number.parseInt(trimmed.slice(2), 16)
    : Number.parseInt(trimmed, 10);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

function upperBound(arr: ReadonlyArray<number>, target: number): number {
  let lo = 0;
  let hi = arr.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (arr[mid] <= target) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

function lowerBoundBy<T>(
  arr: ReadonlyArray<T>,
  target: number,
  key: (item: T) => number,
): number {
  let lo = 0;
  let hi = arr.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (key(arr[mid]) < target) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

function latestIndexAtOrBefore<T>(
  arr: ReadonlyArray<T>,
  tUs: number,
  key: (item: T) => number,
): number {
  let lo = 0;
  let hi = arr.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (key(arr[mid]) <= tUs) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo - 1;
}

interface InterpolatedWindowResult {
  rect: Rect2D;
  t_us: number;
  window_id: number;
  is_foreground: boolean;
  state: WindowState;
  interpolated: boolean;
}

function findInterpolatedWindow(
  windowBounds: ReadonlyArray<TimedWindowBounds>,
  tUs: number,
  preferredWindowId: number | null,
): InterpolatedWindowResult | null {
  let first: TimedWindowBounds | null = null;
  let prev: TimedWindowBounds | null = null;
  let next: TimedWindowBounds | null = null;

  for (let i = 0; i < windowBounds.length; i += 1) {
    const item = windowBounds[i];
    const b = item.bounds;
    if (
      b.state === "minimized" ||
      b.rect_px.width <= 0 ||
      b.rect_px.height <= 0
    ) {
      continue;
    }
    const matches =
      preferredWindowId !== null
        ? b.window_id === preferredWindowId
        : b.is_foreground;
    if (!matches) {
      continue;
    }

    if (first === null) {
      first = item;
    }
    if (item.t_us <= tUs) {
      prev = item;
    } else {
      next = item;
      break;
    }
  }

  if (prev === null && first === null && preferredWindowId !== null) {
    return findInterpolatedWindow(windowBounds, tUs, null);
  }

  const p = prev ?? first;
  if (!p) {
    return null;
  }

  if (
    prev !== null &&
    next !== null &&
    next.bounds.window_id === p.bounds.window_id &&
    next.t_us > p.t_us &&
    next.t_us - p.t_us <= WINDOW_INTERP_MAX_GAP_US
  ) {
    const alpha = (tUs - p.t_us) / (next.t_us - p.t_us);
    const lerp = (a: number, b: number) => a + (b - a) * alpha;
    return {
      rect: {
        x: lerp(p.bounds.rect_px.x, next.bounds.rect_px.x),
        y: lerp(p.bounds.rect_px.y, next.bounds.rect_px.y),
        width: lerp(p.bounds.rect_px.width, next.bounds.rect_px.width),
        height: lerp(p.bounds.rect_px.height, next.bounds.rect_px.height),
      },
      t_us: p.t_us,
      window_id: p.bounds.window_id,
      is_foreground: p.bounds.is_foreground,
      state: p.bounds.state,
      interpolated: true,
    };
  }

  return {
    rect: {
      x: p.bounds.rect_px.x,
      y: p.bounds.rect_px.y,
      width: p.bounds.rect_px.width,
      height: p.bounds.rect_px.height,
    },
    t_us: p.t_us,
    window_id: p.bounds.window_id,
    is_foreground: p.bounds.is_foreground,
    state: p.bounds.state,
    interpolated: false,
  };
}

export function evaluateCaptureOriginAt(
  timeline: TelemetryTimelineData,
  manifest: RecordingManifestData,
  tUs: number,
): {
  origin: Point2D;
  interpolated: boolean;
  windowResult: InterpolatedWindowResult | null;
} {
  const target = manifest.target;
  if (!target) {
    const fg = findInterpolatedWindow(timeline.window_bounds, tUs, null);
    return { origin: { x: 0, y: 0 }, interpolated: false, windowResult: fg };
  }

  if (target.kind === "region") {
    const origin = target.crop_rect_px
      ? { x: target.crop_rect_px.x, y: target.crop_rect_px.y }
      : target.monitor
        ? { x: target.monitor.bounds_px.x, y: target.monitor.bounds_px.y }
        : { x: 0, y: 0 };
    const fg = findInterpolatedWindow(timeline.window_bounds, tUs, null);
    return { origin, interpolated: false, windowResult: fg };
  }

  if (target.kind === "display") {
    const origin = target.monitor
      ? { x: target.monitor.bounds_px.x, y: target.monitor.bounds_px.y }
      : { x: 0, y: 0 };
    const fg = findInterpolatedWindow(timeline.window_bounds, tUs, null);
    return { origin, interpolated: false, windowResult: fg };
  }

  const targetHwnd = parseHwndToken(target.window?.hwnd_token);
  const win = findInterpolatedWindow(timeline.window_bounds, tUs, targetHwnd);
  if (win) {
    return {
      origin: { x: win.rect.x, y: win.rect.y },
      interpolated: win.interpolated,
      windowResult: win,
    };
  }
  const fallback = target.monitor
    ? { x: target.monitor.bounds_px.x, y: target.monitor.bounds_px.y }
    : { x: 0, y: 0 };
  return { origin: fallback, interpolated: false, windowResult: null };
}

export function sampleTelemetryAt(
  timeline: TelemetryTimelineData,
  manifest: RecordingManifestData,
  tUs: number,
  frameRateHint = 60,
  clickWindowUs = DEFAULT_CLICK_MARKER_WINDOW_US,
): TelemetryOverlaySnapshot {
  const safeTUs = Math.max(0, tUs);
  const frameDurationUs = 1_000_000 / Math.max(1, frameRateHint);

  const { origin, interpolated, windowResult } = evaluateCaptureOriginAt(
    timeline,
    manifest,
    safeTUs,
  );

  const moveIdx = upperBound(timeline.move_t_us, safeTUs) - 1;
  let cursorDesktop: Point2D | null = null;
  let cursorCapture: Point2D | null = null;
  let cursorSampleTUs: number | null = null;
  let cursorLagUs: number | null = null;
  let cursorLagFrames: number | null = null;

  if (moveIdx >= 0) {
    const dx = timeline.move_x[moveIdx];
    const dy = timeline.move_y[moveIdx];
    cursorDesktop = { x: dx, y: dy };
    cursorCapture = { x: dx - origin.x, y: dy - origin.y };
    cursorSampleTUs = timeline.move_t_us[moveIdx];
    cursorLagUs = safeTUs - cursorSampleTUs;
    cursorLagFrames = cursorLagUs / frameDurationUs;
  }

  const shapeIdx = latestIndexAtOrBefore(
    timeline.cursor_shapes,
    safeTUs,
    (s) => s.t_us,
  );
  let cursorVisible = true;
  let cursorShape: CursorShapeDef | null = null;
  if (shapeIdx >= 0) {
    const cs = timeline.cursor_shapes[shapeIdx];
    cursorVisible = cs.visible;
    cursorShape = timeline.cursor_shape_defs[String(cs.shape_id)] ?? null;
  }

  const safeClickWindow = Math.max(1, clickWindowUs);
  const minT = Math.max(0, safeTUs - safeClickWindow);
  const startGesture = lowerBoundBy(
    timeline.derived_gestures,
    minT,
    (g) => g.down_t_us,
  );
  const activeClicks: Array<ActiveClickOverlay> = [];
  for (let i = startGesture; i < timeline.derived_gestures.length; i += 1) {
    const g = timeline.derived_gestures[i];
    if (g.down_t_us > safeTUs) {
      break;
    }
    const ageRatio = Math.min(
      1,
      Math.max(0, (safeTUs - g.down_t_us) / safeClickWindow),
    );
    activeClicks.push({
      kind: g.kind,
      button: g.button,
      down_t_us: g.down_t_us,
      desktopPos: { x: g.down_x, y: g.down_y },
      capturePos: { x: g.down_x - origin.x, y: g.down_y - origin.y },
      dragEndCapturePos:
        g.kind === "drag"
          ? { x: g.up_x - origin.x, y: g.up_y - origin.y }
          : null,
      ageRatio,
    });
  }

  const windowBounds: WindowBoundsOverlay | null = windowResult
    ? {
        t_us: windowResult.t_us,
        window_id: windowResult.window_id,
        is_foreground: windowResult.is_foreground,
        state: windowResult.state,
        interpolated: windowResult.interpolated,
        desktopRect: windowResult.rect,
        captureRect: {
          x: windowResult.rect.x - origin.x,
          y: windowResult.rect.y - origin.y,
          width: windowResult.rect.width,
          height: windowResult.rect.height,
        },
      }
    : null;

  const focusIdx = latestIndexAtOrBefore(
    timeline.focus_rects,
    safeTUs,
    (f) => f.t_us,
  );
  const focusRect: FocusRectOverlay | null =
    focusIdx >= 0
      ? {
          t_us: timeline.focus_rects[focusIdx].t_us,
          controlType: timeline.focus_rects[focusIdx].focus.uia_control_type,
          captureRect: {
            x: timeline.focus_rects[focusIdx].focus.rect_px.x - origin.x,
            y: timeline.focus_rects[focusIdx].focus.rect_px.y - origin.y,
            width: timeline.focus_rects[focusIdx].focus.rect_px.width,
            height: timeline.focus_rects[focusIdx].focus.rect_px.height,
          },
        }
      : null;

  const caretIdx = latestIndexAtOrBefore(
    timeline.caret_rects,
    safeTUs,
    (c) => c.t_us,
  );
  const caretRect: CaretRectOverlay | null =
    caretIdx >= 0
      ? {
          t_us: timeline.caret_rects[caretIdx].t_us,
          captureRect: {
            x: timeline.caret_rects[caretIdx].caret.rect_px.x - origin.x,
            y: timeline.caret_rects[caretIdx].caret.rect_px.y - origin.y,
            width: timeline.caret_rects[caretIdx].caret.rect_px.width,
            height: timeline.caret_rects[caretIdx].caret.rect_px.height,
          },
        }
      : null;

  let hookGapCount = 0;
  const recentMarkers: Array<TimedMarker> = [];
  for (const m of timeline.markers) {
    if (m.marker.kind === "hook_gap") {
      hookGapCount += 1;
    }
    if (Math.abs(m.t_us - safeTUs) <= 1_000_000) {
      recentMarkers.push(m);
    }
  }

  return {
    t_us: safeTUs,
    captureOrigin: origin,
    originInterpolated: interpolated,
    cursorDesktop,
    cursorCapture,
    cursorSampleTUs,
    cursorLagUs,
    cursorLagFrames,
    cursorVisible,
    cursorShape,
    activeClicks,
    windowBounds,
    focusRect,
    caretRect,
    hookGapCount,
    recentMarkers,
  };
}

export function computeContainedViewport(
  containerW: number,
  containerH: number,
  sourceW: number,
  sourceH: number,
): ContainedViewport {
  const safeCw = Math.max(1, containerW);
  const safeCh = Math.max(1, containerH);
  const safeSw = Math.max(1, sourceW);
  const safeSh = Math.max(1, sourceH);

  const scale = Math.min(safeCw / safeSw, safeCh / safeSh);
  const width = safeSw * scale;
  const height = safeSh * scale;
  const x = (safeCw - width) * 0.5;
  const y = (safeCh - height) * 0.5;

  return {
    x,
    y,
    width,
    height,
    scaleX: width / safeSw,
    scaleY: height / safeSh,
  };
}

export function formatTimecodeUs(tUs: number): string {
  const safeMs = Math.max(0, Math.round(tUs / 1000));
  const mins = Math.floor(safeMs / 60_000);
  const secs = Math.floor((safeMs % 60_000) / 1000);
  const ms = safeMs % 1000;
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}.${String(ms).padStart(3, "0")}`;
}

export function drawTelemetryOverlay(
  ctx: CanvasRenderingContext2D,
  viewport: ContainedViewport,
  snapshot: TelemetryOverlaySnapshot,
  layers: OverlayLayerVisibility,
  drawCalibrationGrid = false,
): void {
  const toCanvasX = (cx: number) => viewport.x + cx * viewport.scaleX;
  const toCanvasY = (cy: number) => viewport.y + cy * viewport.scaleY;

  ctx.save();
  ctx.beginPath();
  ctx.rect(viewport.x, viewport.y, viewport.width, viewport.height);
  ctx.clip();

  if (drawCalibrationGrid) {
    ctx.fillStyle = "#0e0e11";
    ctx.fillRect(viewport.x, viewport.y, viewport.width, viewport.height);
    ctx.strokeStyle = "rgba(255, 255, 255, 0.06)";
    ctx.lineWidth = 1;
    const stepX = 160 * viewport.scaleX;
    const stepY = 160 * viewport.scaleY;
    for (let x = viewport.x; x <= viewport.x + viewport.width; x += stepX) {
      ctx.beginPath();
      ctx.moveTo(x, viewport.y);
      ctx.lineTo(x, viewport.y + viewport.height);
      ctx.stroke();
    }
    for (let y = viewport.y; y <= viewport.y + viewport.height; y += stepY) {
      ctx.beginPath();
      ctx.moveTo(viewport.x, y);
      ctx.lineTo(viewport.x + viewport.width, y);
      ctx.stroke();
    }
  }

  if (layers.windowBounds && snapshot.windowBounds) {
    const r = snapshot.windowBounds.captureRect;
    const rx = toCanvasX(r.x);
    const ry = toCanvasY(r.y);
    const rw = r.width * viewport.scaleX;
    const rh = r.height * viewport.scaleY;
    ctx.save();
    ctx.strokeStyle = "rgba(147, 197, 253, 0.85)";
    ctx.lineWidth = 1.5;
    ctx.setLineDash([6, 4]);
    ctx.strokeRect(
      rx + 0.5,
      ry + 0.5,
      Math.max(0, rw - 1),
      Math.max(0, rh - 1),
    );
    ctx.setLineDash([]);
    const tag = `window 0x${snapshot.windowBounds.window_id.toString(16).toUpperCase()} (${Math.round(snapshot.windowBounds.desktopRect.x)}, ${Math.round(snapshot.windowBounds.desktopRect.y)})${snapshot.windowBounds.interpolated ? " interp" : ""}`;
    drawTag(
      ctx,
      Math.max(viewport.x + 6, rx + 6),
      Math.max(viewport.y + 6, ry + 6),
      tag,
      "#0c1929",
      "#bfdbfe",
    );
    ctx.restore();
  }

  if (layers.focusRect && snapshot.focusRect) {
    const r = snapshot.focusRect.captureRect;
    const rx = toCanvasX(r.x);
    const ry = toCanvasY(r.y);
    const rw = r.width * viewport.scaleX;
    const rh = r.height * viewport.scaleY;
    ctx.save();
    ctx.fillStyle = "rgba(250, 204, 21, 0.08)";
    ctx.fillRect(rx, ry, rw, rh);
    ctx.strokeStyle = "rgba(250, 204, 21, 0.92)";
    ctx.lineWidth = 1.5;
    ctx.strokeRect(
      rx + 0.5,
      ry + 0.5,
      Math.max(0, rw - 1),
      Math.max(0, rh - 1),
    );
    drawTag(
      ctx,
      rx,
      Math.max(viewport.y + 4, ry - 20),
      `focus:${snapshot.focusRect.controlType}`,
      "#272009",
      "#fde047",
    );
    ctx.restore();
  }

  if (layers.caretRect && snapshot.caretRect) {
    const r = snapshot.caretRect.captureRect;
    const rx = toCanvasX(r.x);
    const ry = toCanvasY(r.y);
    const rw = Math.max(2, r.width * viewport.scaleX);
    const rh = Math.max(10, r.height * viewport.scaleY);
    ctx.save();
    ctx.fillStyle = "rgba(52, 211, 153, 0.95)";
    ctx.fillRect(rx, ry, rw, rh);
    drawTag(ctx, rx + rw + 4, ry, "caret", "#06241b", "#6ee7b7");
    ctx.restore();
  }

  if (layers.clicks) {
    for (const click of snapshot.activeClicks) {
      const cx = toCanvasX(click.capturePos.x);
      const cy = toCanvasY(click.capturePos.y);
      const alpha = Math.max(0.1, 1 - click.ageRatio);
      const radius = 8 + click.ageRatio * 22;

      ctx.save();
      ctx.strokeStyle =
        click.button === "right"
          ? `rgba(251, 191, 36, ${alpha.toFixed(2)})`
          : `rgba(242, 97, 97, ${alpha.toFixed(2)})`;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(cx, cy, radius, 0, Math.PI * 2);
      ctx.stroke();

      if (click.dragEndCapturePos) {
        const ex = toCanvasX(click.dragEndCapturePos.x);
        const ey = toCanvasY(click.dragEndCapturePos.y);
        ctx.setLineDash([4, 3]);
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.lineTo(ex, ey);
        ctx.stroke();
        ctx.setLineDash([]);
      }

      const btnLabel =
        click.button === "left"
          ? "L"
          : click.button === "right"
            ? "R"
            : click.button === "middle"
              ? "M"
              : click.button.toUpperCase();
      drawTag(
        ctx,
        cx + 12,
        cy - 12,
        `${click.kind}:${btnLabel}`,
        "#2b0d0d",
        "#fca5a5",
      );
      ctx.restore();
    }
  }

  if (layers.cursor && snapshot.cursorCapture && snapshot.cursorVisible) {
    const cx = toCanvasX(snapshot.cursorCapture.x);
    const cy = toCanvasY(snapshot.cursorCapture.y);
    const arm = 12;

    ctx.save();

    ctx.strokeStyle = "rgba(12, 12, 14, 0.92)";
    ctx.lineWidth = 3.5;
    ctx.beginPath();
    ctx.moveTo(cx - arm, cy);
    ctx.lineTo(cx + arm, cy);
    ctx.moveTo(cx, cy - arm);
    ctx.lineTo(cx, cy + arm);
    ctx.stroke();

    ctx.strokeStyle = "#fafafa";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(cx - arm, cy);
    ctx.lineTo(cx + arm, cy);
    ctx.moveTo(cx, cy - arm);
    ctx.lineTo(cx, cy + arm);
    ctx.stroke();

    ctx.fillStyle = "#f26161";
    ctx.beginPath();
    ctx.arc(cx, cy, 2.5, 0, Math.PI * 2);
    ctx.fill();

    const kind = snapshot.cursorShape?.system_kind ?? "raw";
    drawTag(
      ctx,
      cx + 10,
      cy + 10,
      `${kind} (${Math.round(snapshot.cursorCapture.x)}, ${Math.round(snapshot.cursorCapture.y)})`,
      "#141416",
      "#f4f4f6",
    );
    ctx.restore();
  }

  ctx.restore();
}

function drawTag(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  text: string,
  bg: string,
  fg: string,
): void {
  ctx.font = '500 11px "Cascadia Mono", ui-monospace, monospace';
  const metrics = ctx.measureText(text);
  const padX = 5;
  const h = 16;
  const w = metrics.width + padX * 2;
  ctx.fillStyle = bg;
  ctx.fillRect(x, y, w, h);
  ctx.fillStyle = fg;
  ctx.textBaseline = "middle";
  ctx.fillText(text, x + padX, y + h * 0.5 + 0.5);
}

export function createSyntheticMovingWindowDebugSession(): TelemetryDebugSession {
  const durationUs = 8_000_000;
  const windowId = 0x42_a0;
  const width = 1280;
  const height = 720;

  const moveT: Array<number> = [];
  const moveX: Array<number> = [];
  const moveY: Array<number> = [];
  const windowBounds: Array<TimedWindowBounds> = [];

  for (let ms = 0; ms <= 8000; ms += 16) {
    const tUs = ms * 1000;
    const progress = ms / 8000;

    const dragT = Math.min(1, Math.max(0, (ms - 1000) / 5000));
    const wx = Math.round(120 + dragT * 320);
    const wy = Math.round(90 + dragT * 120);

    if (
      ms === 0 ||
      (ms >= 1000 && ms <= 6000 && ms % 32 === 0) ||
      ms === 8000
    ) {
      windowBounds.push({
        t_us: tUs,
        bounds: {
          window_id: windowId,
          rect_px: { x: wx, y: wy, width, height },
          is_foreground: true,
          state: "normal",
        },
      });
    }

    const angle = progress * Math.PI * 2;
    const localX = Math.round(width * 0.5 + Math.cos(angle) * 280);
    const localY = Math.round(height * 0.5 + Math.sin(angle) * 160);
    moveT.push(tUs);
    moveX.push(wx + localX);
    moveY.push(wy + localY);
  }

  return {
    folder: "synthetic://moving-window-demo",
    media_url: null,
    has_telemetry: true,
    frame_rate_hint: 60,
    manifest: {
      schema_version: 1,
      qpc_freq: 10_000_000,
      t0_qpc: 1_000_000,
      segments: [{ start_us: 0, end_us: durationUs }],
      target: {
        kind: "window",
        window: {
          hwnd_token: `0x${windowId.toString(16).toUpperCase()}`,
          title: "Moving Window Demo",
          process: "demo.exe",
        },
        output_size_px: { width, height },
      },
      video: {
        file: "screen.mp4",
        codec: "hevc",
        chroma: "4:2:0",
        width,
        height,
        fps_cap: 60,
        vfr: true,
        color_space: "bt709_limited",
        dropped_frames: 0,
      },
    },
    timeline: {
      qpc_freq: 10_000_000,
      t0_qpc: 1_000_000,
      duration_us: durationUs,
      move_t_us: moveT,
      move_x: moveX,
      move_y: moveY,
      buttons: [
        { t_us: 2_000_000, x: 540, y: 470, button: "left", action: "down" },
        { t_us: 2_090_000, x: 541, y: 470, button: "left", action: "up" },
        { t_us: 5_000_000, x: 760, y: 390, button: "right", action: "down" },
        { t_us: 5_080_000, x: 760, y: 390, button: "right", action: "up" },
      ],
      derived_gestures: [
        {
          kind: "click",
          button: "left",
          down_t_us: 2_000_000,
          up_t_us: 2_090_000,
          down_x: 540,
          down_y: 470,
          up_x: 541,
          up_y: 470,
        },
        {
          kind: "click",
          button: "right",
          down_t_us: 5_000_000,
          up_t_us: 5_080_000,
          down_x: 760,
          down_y: 390,
          up_x: 760,
          up_y: 390,
        },
      ],
      cursor_shapes: [
        { t_us: 0, shape_id: 1, visible: true },
        { t_us: 3_500_000, shape_id: 2, visible: true },
      ],
      cursor_shape_defs: {
        "1": {
          id: 1,
          hash: "demo-arrow",
          hotspot_x: 6,
          hotspot_y: 4,
          w: 32,
          h: 32,
          system_kind: "arrow",
        },
        "2": {
          id: 2,
          hash: "demo-ibeam",
          hotspot_x: 16,
          hotspot_y: 16,
          w: 32,
          h: 32,
          system_kind: "ibeam",
        },
      },
      window_bounds: windowBounds,
      focus_rects: [
        {
          t_us: 1_500_000,
          focus: {
            rect_px: { x: 420, y: 310, width: 320, height: 48 },
            uia_control_type: "edit",
          },
        },
        {
          t_us: 4_500_000,
          focus: {
            rect_px: { x: 640, y: 360, width: 180, height: 40 },
            uia_control_type: "button",
          },
        },
      ],
      caret_rects: [
        {
          t_us: 1_800_000,
          caret: { rect_px: { x: 488, y: 322, width: 2, height: 22 } },
        },
      ],
      markers: [],
      heartbeats_count: 8,
      unknown_records_skipped: 0,
      recovered_cleanly: true,
    },
  };
}
