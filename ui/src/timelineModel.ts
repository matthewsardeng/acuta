import type { EditRange, ZoomSegment } from "./ipc";

export const MIN_KEPT_CLIP_DURATION_US = 100_000;
export const MIN_ZOOM_SEGMENT_DURATION_US = 200_000;
export const DEFAULT_SNAP_THRESHOLD_PX = 8;
export const MIN_TIMELINE_ZOOM = 1;
export const MAX_TIMELINE_ZOOM = 16;

export interface DeletedRange {
  start_us: number;
  end_us: number;
  kind: "trim_start" | "cut" | "trim_end";
}

export type SnapKind =
  | "playhead"
  | "click"
  | "zoom_edge"
  | "edit_edge"
  | "clip_bound";

export interface SnapTarget {
  timeUs: number;
  kind: SnapKind;
  label: string;
}

export interface SnapResult {
  timeUs: number;
  snappedTo: SnapTarget | null;
}

export interface PlaybackResolution {
  status: "keep" | "skip" | "end";
  sourceUs: number;
}

export interface RulerTick {
  timeUs: number;
  major: boolean;
  label: string;
}

export interface RulerLayout {
  majorStepUs: number;
  minorStepUs: number;
  ticks: Array<RulerTick>;
}

export function clampUs(us: number, minUs: number, maxUs: number): number {
  if (!Number.isFinite(us)) {
    return minUs;
  }
  return Math.max(minUs, Math.min(maxUs, Math.round(us)));
}

export function normalizeEdits(
  edits: ReadonlyArray<EditRange>,
  durationUs: number,
): Array<EditRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const cleaned: Array<EditRange> = [];
  for (const r of edits) {
    const start = clampUs(r.src_in_us, 0, safeDur);
    const end = clampUs(r.src_out_us, 0, safeDur);
    if (end > start) {
      cleaned.push({ src_in_us: start, src_out_us: end });
    }
  }
  cleaned.sort(
    (a, b) => a.src_in_us - b.src_in_us || a.src_out_us - b.src_out_us,
  );

  const merged: Array<EditRange> = [];
  for (const r of cleaned) {
    const prev = merged.at(-1);
    if (prev && r.src_in_us <= prev.src_out_us) {
      prev.src_out_us = Math.max(prev.src_out_us, r.src_out_us);
    } else {
      merged.push({ ...r });
    }
  }
  return merged;
}

export function effectiveEdits(
  edits: ReadonlyArray<EditRange>,
  durationUs: number,
): Array<EditRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const norm = normalizeEdits(edits, safeDur);
  return norm.length > 0 ? norm : [{ src_in_us: 0, src_out_us: safeDur }];
}

export function getClipTrimBounds(
  edits: ReadonlyArray<EditRange>,
  durationUs: number,
): { trimInUs: number; trimOutUs: number } {
  const eff = effectiveEdits(edits, durationUs);
  return {
    trimInUs: eff[0].src_in_us,
    trimOutUs: eff.at(-1)?.src_out_us ?? durationUs,
  };
}

export function computeDeletedRanges(
  edits: ReadonlyArray<EditRange>,
  durationUs: number,
): Array<DeletedRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const eff = effectiveEdits(edits, safeDur);
  const gaps: Array<DeletedRange> = [];

  if (eff[0].src_in_us > 0) {
    gaps.push({
      start_us: 0,
      end_us: eff[0].src_in_us,
      kind: "trim_start",
    });
  }
  for (let i = 0; i < eff.length - 1; i += 1) {
    const start = eff[i].src_out_us;
    const end = eff[i + 1].src_in_us;
    if (end > start) {
      gaps.push({ start_us: start, end_us: end, kind: "cut" });
    }
  }
  const lastOut = eff.at(-1)?.src_out_us ?? safeDur;
  if (lastOut < safeDur) {
    gaps.push({
      start_us: lastOut,
      end_us: safeDur,
      kind: "trim_end",
    });
  }
  return gaps;
}

function sumEditsDurationUs(edits: ReadonlyArray<EditRange>): number {
  let total = 0;
  for (const r of edits) {
    total += Math.max(0, r.src_out_us - r.src_in_us);
  }
  return total;
}

export function trimStartEdit(
  edits: ReadonlyArray<EditRange>,
  newInUs: number,
  durationUs: number,
  minKeptUs = MIN_KEPT_CLIP_DURATION_US,
): Array<EditRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const minKeep = Math.min(safeDur, Math.max(1, Math.round(minKeptUs)));
  const eff = effectiveEdits(edits, safeDur);
  const lastOut = eff.at(-1)?.src_out_us ?? safeDur;
  const maxAllowedIn = Math.max(0, lastOut - minKeep);
  const targetIn = clampUs(newInUs, 0, maxAllowedIn);

  if (targetIn <= eff[0].src_in_us) {
    const next = eff.map((r) => ({ ...r }));
    next[0].src_in_us = targetIn;
    return normalizeEdits(next, safeDur);
  }

  const trimmed: Array<EditRange> = [];
  for (const r of eff) {
    if (r.src_out_us <= targetIn) {
      continue;
    }
    trimmed.push({
      src_in_us: Math.max(r.src_in_us, targetIn),
      src_out_us: r.src_out_us,
    });
  }

  if (trimmed.length === 0 || sumEditsDurationUs(trimmed) < minKeep) {
    const fallbackStart = Math.max(0, lastOut - minKeep);
    return [{ src_in_us: fallbackStart, src_out_us: lastOut }];
  }
  return normalizeEdits(trimmed, safeDur);
}

export function trimEndEdit(
  edits: ReadonlyArray<EditRange>,
  newOutUs: number,
  durationUs: number,
  minKeptUs = MIN_KEPT_CLIP_DURATION_US,
): Array<EditRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const minKeep = Math.min(safeDur, Math.max(1, Math.round(minKeptUs)));
  const eff = effectiveEdits(edits, safeDur);
  const firstIn = eff[0].src_in_us;
  const minAllowedOut = Math.min(safeDur, firstIn + minKeep);
  const targetOut = clampUs(newOutUs, minAllowedOut, safeDur);

  const lastIdx = eff.length - 1;
  if (targetOut >= eff[lastIdx].src_out_us) {
    const next = eff.map((r) => ({ ...r }));
    next[lastIdx].src_out_us = targetOut;
    return normalizeEdits(next, safeDur);
  }

  const trimmed: Array<EditRange> = [];
  for (const r of eff) {
    if (r.src_in_us >= targetOut) {
      break;
    }
    trimmed.push({
      src_in_us: r.src_in_us,
      src_out_us: Math.min(r.src_out_us, targetOut),
    });
  }

  if (trimmed.length === 0 || sumEditsDurationUs(trimmed) < minKeep) {
    const fallbackEnd = Math.min(safeDur, firstIn + minKeep);
    return [{ src_in_us: firstIn, src_out_us: fallbackEnd }];
  }
  return normalizeEdits(trimmed, safeDur);
}

export function cutRangeFromEdits(
  edits: ReadonlyArray<EditRange>,
  rawStartUs: number,
  rawEndUs: number,
  durationUs: number,
  minKeptUs = MIN_KEPT_CLIP_DURATION_US,
): Array<EditRange> | null {
  const safeDur = Math.max(1, Math.round(durationUs));
  const minKeep = Math.min(safeDur, Math.max(1, Math.round(minKeptUs)));
  const cutStart = clampUs(Math.min(rawStartUs, rawEndUs), 0, safeDur);
  const cutEnd = clampUs(Math.max(rawStartUs, rawEndUs), 0, safeDur);
  if (cutEnd <= cutStart) {
    return null;
  }

  const eff = effectiveEdits(edits, safeDur);
  const remaining: Array<EditRange> = [];
  let changed = false;

  for (const r of eff) {
    if (cutEnd <= r.src_in_us || cutStart >= r.src_out_us) {
      remaining.push({ ...r });
      continue;
    }
    changed = true;
    if (cutStart > r.src_in_us) {
      remaining.push({ src_in_us: r.src_in_us, src_out_us: cutStart });
    }
    if (cutEnd < r.src_out_us) {
      remaining.push({ src_in_us: cutEnd, src_out_us: r.src_out_us });
    }
  }

  if (!changed) {
    return null;
  }
  const normalized = normalizeEdits(remaining, safeDur);
  if (normalized.length === 0 || sumEditsDurationUs(normalized) < minKeep) {
    return null;
  }
  return normalized;
}

export function restoreDeletedRange(
  edits: ReadonlyArray<EditRange>,
  startUs: number,
  endUs: number,
  durationUs: number,
): Array<EditRange> {
  const safeDur = Math.max(1, Math.round(durationUs));
  const a = clampUs(Math.min(startUs, endUs), 0, safeDur);
  const b = clampUs(Math.max(startUs, endUs), 0, safeDur);
  if (b <= a) {
    return effectiveEdits(edits, safeDur);
  }
  return normalizeEdits(
    [...effectiveEdits(edits, safeDur), { src_in_us: a, src_out_us: b }],
    safeDur,
  );
}

export function isSourceTimeKept(
  edits: ReadonlyArray<EditRange>,
  srcUs: number,
  durationUs: number,
): boolean {
  const eff = effectiveEdits(edits, durationUs);
  const lastIdx = eff.length - 1;
  for (let i = 0; i < eff.length; i += 1) {
    const r = eff[i];
    if (i === lastIdx) {
      if (srcUs >= r.src_in_us && srcUs <= r.src_out_us) {
        return true;
      }
    } else if (srcUs >= r.src_in_us && srcUs < r.src_out_us) {
      return true;
    }
  }
  return false;
}

export function resolvePlaybackSourceTime(
  edits: ReadonlyArray<EditRange>,
  srcUs: number,
  durationUs: number,
): PlaybackResolution {
  const eff = effectiveEdits(edits, durationUs);
  for (const r of eff) {
    if (srcUs < r.src_in_us) {
      return { status: "skip", sourceUs: r.src_in_us };
    }
    if (srcUs < r.src_out_us) {
      return { status: "keep", sourceUs: srcUs };
    }
  }
  return { status: "end", sourceUs: eff.at(-1)?.src_out_us ?? durationUs };
}

export function sourceToEditedTimeUs(
  edits: ReadonlyArray<EditRange>,
  srcUs: number,
  durationUs: number,
): number {
  const eff = effectiveEdits(edits, durationUs);
  let acc = 0;
  for (const r of eff) {
    if (srcUs <= r.src_in_us) {
      return acc;
    }
    if (srcUs < r.src_out_us) {
      return acc + (srcUs - r.src_in_us);
    }
    acc += r.src_out_us - r.src_in_us;
  }
  return acc;
}

export function editedToSourceTimeUs(
  edits: ReadonlyArray<EditRange>,
  editedUs: number,
  durationUs: number,
): number {
  const eff = effectiveEdits(edits, durationUs);
  const clamped = Math.max(0, Math.round(editedUs));
  let acc = 0;
  for (const r of eff) {
    const len = r.src_out_us - r.src_in_us;
    if (clamped < acc + len) {
      return r.src_in_us + (clamped - acc);
    }
    acc += len;
  }
  return eff.at(-1)?.src_out_us ?? durationUs;
}

export function stepPlayheadSkippingCuts(
  edits: ReadonlyArray<EditRange>,
  currentSourceUs: number,
  deltaUs: number,
  durationUs: number,
): number {
  const eff = effectiveEdits(edits, durationUs);
  const totalKept = sumEditsDurationUs(eff);
  const currentEdited = sourceToEditedTimeUs(eff, currentSourceUs, durationUs);
  const nextEdited = clampUs(currentEdited + deltaUs, 0, totalKept);
  return editedToSourceTimeUs(eff, nextEdited, durationUs);
}

export function collectSnapTargets(opts: {
  durationUs: number;
  edits: ReadonlyArray<EditRange>;
  zoomSegments: ReadonlyArray<ZoomSegment>;
  clickTimestampsUs: ReadonlyArray<number>;
  playheadUs: number;
  excludePlayhead?: boolean;
  excludeZoomId?: string;
}): Array<SnapTarget> {
  const targets: Array<SnapTarget> = [
    { timeUs: 0, kind: "clip_bound", label: "Start" },
    {
      timeUs: Math.max(1, Math.round(opts.durationUs)),
      kind: "clip_bound",
      label: "End",
    },
  ];

  if (!opts.excludePlayhead) {
    targets.push({
      timeUs: Math.round(opts.playheadUs),
      kind: "playhead",
      label: "Playhead",
    });
  }

  for (const e of opts.edits) {
    targets.push(
      {
        timeUs: Math.round(e.src_in_us),
        kind: "edit_edge",
        label: "Edit in",
      },
      {
        timeUs: Math.round(e.src_out_us),
        kind: "edit_edge",
        label: "Edit out",
      },
    );
  }

  for (const seg of opts.zoomSegments) {
    if (opts.excludeZoomId && seg.id === opts.excludeZoomId) {
      continue;
    }
    targets.push(
      {
        timeUs: Math.round(seg.start_us),
        kind: "zoom_edge",
        label: `Zoom ${seg.scale.toFixed(2)}x start`,
      },
      {
        timeUs: Math.round(seg.end_us),
        kind: "zoom_edge",
        label: `Zoom ${seg.scale.toFixed(2)}x end`,
      },
    );
  }

  for (const clickUs of opts.clickTimestampsUs) {
    targets.push({
      timeUs: Math.round(clickUs),
      kind: "click",
      label: "Click",
    });
  }

  targets.sort((a, b) => a.timeUs - b.timeUs);
  return targets;
}

export function snapTimeUs(
  rawUs: number,
  targets: ReadonlyArray<SnapTarget>,
  pxPerUs: number,
  snapEnabled: boolean,
  thresholdPx = DEFAULT_SNAP_THRESHOLD_PX,
): SnapResult {
  const rounded = Math.round(rawUs);
  if (!snapEnabled || targets.length === 0 || pxPerUs <= 0) {
    return { timeUs: rounded, snappedTo: null };
  }

  const thresholdUs = thresholdPx / pxPerUs;
  let best: SnapTarget | null = null;
  let bestDist = thresholdUs + 1;

  for (const t of targets) {
    const dist = Math.abs(t.timeUs - rounded);
    if (dist <= thresholdUs && dist < bestDist) {
      best = t;
      bestDist = dist;
    }
  }

  return best
    ? { timeUs: best.timeUs, snappedTo: best }
    : { timeUs: rounded, snappedTo: null };
}

export function findAdjacentSnapTarget(
  targets: ReadonlyArray<SnapTarget>,
  currentUs: number,
  direction: -1 | 1,
): SnapTarget | null {
  const epsilonUs = 1000;
  if (direction > 0) {
    for (const t of targets) {
      if (t.timeUs > currentUs + epsilonUs) {
        return t;
      }
    }
    return null;
  }
  for (let i = targets.length - 1; i >= 0; i -= 1) {
    if (targets[i].timeUs < currentUs - epsilonUs) {
      return targets[i];
    }
  }
  return null;
}

export function moveZoomSegment(
  seg: Pick<ZoomSegment, "start_us" | "end_us">,
  proposedStartUs: number,
  durationUs: number,
): { start_us: number; end_us: number } {
  const safeDur = Math.max(1, Math.round(durationUs));
  const segLen = Math.max(
    MIN_ZOOM_SEGMENT_DURATION_US,
    seg.end_us - seg.start_us,
  );
  const clampedStart = clampUs(
    proposedStartUs,
    0,
    Math.max(0, safeDur - segLen),
  );
  return {
    start_us: clampedStart,
    end_us: Math.min(safeDur, clampedStart + segLen),
  };
}

export function resizeZoomSegmentStart(
  seg: Pick<ZoomSegment, "start_us" | "end_us">,
  proposedStartUs: number,
  minDurationUs = MIN_ZOOM_SEGMENT_DURATION_US,
): { start_us: number; end_us: number } {
  const maxStart = Math.max(0, seg.end_us - minDurationUs);
  return {
    start_us: clampUs(proposedStartUs, 0, maxStart),
    end_us: seg.end_us,
  };
}

export function resizeZoomSegmentEnd(
  seg: Pick<ZoomSegment, "start_us" | "end_us">,
  proposedEndUs: number,
  durationUs: number,
  minDurationUs = MIN_ZOOM_SEGMENT_DURATION_US,
): { start_us: number; end_us: number } {
  const safeDur = Math.max(1, Math.round(durationUs));
  const minEnd = Math.min(safeDur, seg.start_us + minDurationUs);
  return {
    start_us: seg.start_us,
    end_us: clampUs(proposedEndUs, minEnd, safeDur),
  };
}

const MAJOR_STEP_CANDIDATES_US = [
  100_000, 250_000, 500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000,
  15_000_000, 30_000_000, 60_000_000, 120_000_000, 300_000_000, 600_000_000,
] as const;

export function formatRulerLabel(timeUs: number, majorStepUs: number): string {
  const totalSec = Math.max(0, timeUs) / 1_000_000;
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec - mins * 60;
  if (majorStepUs < 1_000_000) {
    return `${String(mins).padStart(2, "0")}:${secs.toFixed(1).padStart(4, "0")}`;
  }
  return `${String(mins).padStart(2, "0")}:${String(Math.floor(secs)).padStart(2, "0")}`;
}

export function computeRulerTicks(
  durationUs: number,
  trackWidthPx: number,
  minMajorSpacingPx = 84,
): RulerLayout {
  const safeDur = Math.max(1, Math.round(durationUs));
  const safeWidth = Math.max(120, trackWidthPx);
  const pxPerUs = safeWidth / safeDur;

  let majorStepUs: number =
    MAJOR_STEP_CANDIDATES_US.at(-1) ?? MAJOR_STEP_CANDIDATES_US[0];
  for (const candidate of MAJOR_STEP_CANDIDATES_US) {
    if (candidate * pxPerUs >= minMajorSpacingPx) {
      majorStepUs = candidate;
      break;
    }
  }
  const subdivisions = majorStepUs >= 1_000_000 ? 4 : 2;
  const minorStepUs = Math.max(10_000, Math.round(majorStepUs / subdivisions));

  const ticks: Array<RulerTick> = [];
  for (let t = 0; t <= safeDur; t += minorStepUs) {
    const major = t % majorStepUs === 0;
    ticks.push({
      timeUs: t,
      major,
      label: major ? formatRulerLabel(t, majorStepUs) : "",
    });
  }
  return { majorStepUs, minorStepUs, ticks };
}

export interface TimelineKeyInput {
  key: string;
  code?: string;
  shiftKey?: boolean;
  altKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
}

export interface TimelineKeyContext {
  durationUs: number;
  frameDurationUs: number;
  currentTimeUs: number;
  edits: ReadonlyArray<EditRange>;
  zoomSegments: ReadonlyArray<ZoomSegment>;
  clickTimestampsUs: ReadonlyArray<number>;
  selectedZoomId: string | null;
  cutMarkInUs: number | null;
  cutMarkOutUs: number | null;
}

export type TimelineKeyAction =
  | { type: "toggle_play" }
  | { type: "seek"; timeUs: number }
  | { type: "trim_in_to_playhead" }
  | { type: "trim_out_to_playhead" }
  | { type: "mark_cut_in" }
  | { type: "mark_cut_out" }
  | { type: "apply_cut" }
  | { type: "toggle_cut_mode" }
  | { type: "clear_marks_or_selection" }
  | { type: "add_zoom" }
  | { type: "delete_selected_zoom"; id: string }
  | { type: "nudge_zoom"; id: string; deltaUs: number }
  | { type: "trim_zoom_start_to_playhead"; id: string }
  | { type: "trim_zoom_end_to_playhead"; id: string }
  | { type: "select_zoom"; id: string; seekUs: number }
  | { type: "toggle_snap" }
  | { type: "timeline_zoom_in" }
  | { type: "timeline_zoom_out" }
  | { type: "timeline_zoom_reset" };

export function resolveTimelineKeyAction(
  ev: TimelineKeyInput,
  ctx: TimelineKeyContext,
): TimelineKeyAction | null {
  if (ev.ctrlKey || ev.metaKey) {
    return null;
  }

  const key = ev.key;
  const lower = key.toLowerCase();
  const hasCutRange =
    ctx.cutMarkInUs !== null &&
    ctx.cutMarkOutUs !== null &&
    Math.abs(ctx.cutMarkOutUs - ctx.cutMarkInUs) > 0;

  if (ev.code === "Space" || lower === "k") {
    return { type: "toggle_play" };
  }

  if (key === "ArrowLeft" || key === "ArrowRight") {
    const dir = key === "ArrowLeft" ? -1 : 1;
    if (ev.altKey) {
      const targets = collectSnapTargets({
        durationUs: ctx.durationUs,
        edits: ctx.edits,
        zoomSegments: ctx.zoomSegments,
        clickTimestampsUs: ctx.clickTimestampsUs,
        playheadUs: ctx.currentTimeUs,
        excludePlayhead: true,
      });
      const adj = findAdjacentSnapTarget(targets, ctx.currentTimeUs, dir);
      if (!adj) {
        return null;
      }
      return { type: "seek", timeUs: adj.timeUs };
    }
    const stepUs = ev.shiftKey
      ? 1_000_000
      : Math.max(1000, Math.round(ctx.frameDurationUs));
    const nextUs = stepPlayheadSkippingCuts(
      ctx.edits,
      ctx.currentTimeUs,
      dir * stepUs,
      ctx.durationUs,
    );
    return { type: "seek", timeUs: nextUs };
  }

  if (lower === "j" || lower === "l") {
    const dir = lower === "j" ? -1 : 1;
    const stepUs = ev.shiftKey ? 5_000_000 : 1_000_000;
    const nextUs = stepPlayheadSkippingCuts(
      ctx.edits,
      ctx.currentTimeUs,
      dir * stepUs,
      ctx.durationUs,
    );
    return { type: "seek", timeUs: nextUs };
  }

  if (key === "Home" || key === "End") {
    const bounds = getClipTrimBounds(ctx.edits, ctx.durationUs);
    return {
      type: "seek",
      timeUs: key === "Home" ? bounds.trimInUs : bounds.trimOutUs,
    };
  }

  if (key === "[" || key === "{") {
    if (ev.shiftKey && ctx.selectedZoomId) {
      return { type: "trim_zoom_start_to_playhead", id: ctx.selectedZoomId };
    }
    return { type: "trim_in_to_playhead" };
  }

  if (key === "]" || key === "}") {
    if (ev.shiftKey && ctx.selectedZoomId) {
      return { type: "trim_zoom_end_to_playhead", id: ctx.selectedZoomId };
    }
    return { type: "trim_out_to_playhead" };
  }

  if (lower === "i") {
    return { type: "mark_cut_in" };
  }
  if (lower === "o") {
    return { type: "mark_cut_out" };
  }

  if (lower === "x") {
    return hasCutRange ? { type: "apply_cut" } : { type: "toggle_cut_mode" };
  }

  if (key === "Delete" || key === "Backspace") {
    if (hasCutRange) {
      return { type: "apply_cut" };
    }
    if (ctx.selectedZoomId) {
      return { type: "delete_selected_zoom", id: ctx.selectedZoomId };
    }
    return null;
  }

  if (lower === "z") {
    return { type: "add_zoom" };
  }
  if (lower === "s") {
    return { type: "toggle_snap" };
  }
  if (key === "Escape") {
    return { type: "clear_marks_or_selection" };
  }

  if (key === "=" || key === "+") {
    return { type: "timeline_zoom_in" };
  }
  if (key === "-") {
    return { type: "timeline_zoom_out" };
  }
  if (key === "0") {
    return { type: "timeline_zoom_reset" };
  }

  if ((key === "," || key === ".") && ctx.zoomSegments.length > 0) {
    const sorted = [...ctx.zoomSegments].sort(
      (a, b) => a.start_us - b.start_us,
    );
    const curIdx = ctx.selectedZoomId
      ? sorted.findIndex((s) => s.id === ctx.selectedZoomId)
      : -1;
    const nextIdx =
      key === "."
        ? (curIdx + 1) % sorted.length
        : curIdx <= 0
          ? sorted.length - 1
          : curIdx - 1;
    const chosen = sorted[nextIdx];
    return { type: "select_zoom", id: chosen.id, seekUs: chosen.start_us };
  }

  return null;
}

export interface TimelineGlobalKeyGuardInput {
  keyboardDisabled?: boolean;
  key: string;
  code?: string;
  targetTag?: string | null;
  targetRole?: string | null;
  isContentEditable?: boolean;
  timelineControl?: string | null;
}

export function shouldIgnoreTimelineGlobalKey(
  opts: TimelineGlobalKeyGuardInput,
): boolean {
  if (opts.keyboardDisabled) {
    return true;
  }
  const tag = opts.targetTag?.toUpperCase() ?? "";
  if (
    tag === "INPUT" ||
    tag === "SELECT" ||
    tag === "TEXTAREA" ||
    opts.isContentEditable
  ) {
    return true;
  }
  if (
    opts.timelineControl === "handle" ||
    opts.timelineControl === "zoom-segment"
  ) {
    return true;
  }
  if (opts.code === "Space" || opts.key === " ") {
    const role = opts.targetRole?.toLowerCase() ?? "";
    if (
      (tag === "BUTTON" && role !== "slider") ||
      tag === "A" ||
      role === "button"
    ) {
      return true;
    }
  }
  return false;
}
