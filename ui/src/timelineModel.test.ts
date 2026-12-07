import { describe, expect, it } from "vitest";
import {
  CommandStack,
  createSyntheticEditorWorkspace,
  totalKeptDurationUs,
  updateEditsCommand,
} from "./editorModel";
import type { EditRange, ZoomSegment } from "./ipc";
import {
  MIN_KEPT_CLIP_DURATION_US,
  MIN_ZOOM_SEGMENT_DURATION_US,
  collectSnapTargets,
  computeDeletedRanges,
  computeRulerTicks,
  cutRangeFromEdits,
  editedToSourceTimeUs,
  findAdjacentSnapTarget,
  getClipTrimBounds,
  isSourceTimeKept,
  moveZoomSegment,
  normalizeEdits,
  resizeZoomSegmentEnd,
  resizeZoomSegmentStart,
  resolvePlaybackSourceTime,
  resolveTimelineKeyAction,
  restoreDeletedRange,
  shouldIgnoreTimelineGlobalKey,
  snapTimeUs,
  sourceToEditedTimeUs,
  stepPlayheadSkippingCuts,
  trimEndEdit,
  trimStartEdit,
} from "./timelineModel";

const DUR = 15_000_000;

function makeZoom(id: string, startUs: number, endUs: number): ZoomSegment {
  return {
    id,
    origin: "manual",
    edited: true,
    start_us: startUs,
    end_us: endUs,
    scale: 1.5,
    target: { kind: "follow_cursor", dead_zone: 48 },
    ease_in: { duration_ms: 350, curve: "ease_in_out" },
    ease_out: { duration_ms: 350, curve: "ease_in_out" },
  };
}

describe("TimelineModel — Non-Destructive Edits & Cut Skipping (M3.3)", () => {
  it("trims start/end, cuts interior ranges, restores cuts, and enforces minimum clip duration", () => {
    const base: Array<EditRange> = [{ src_in_us: 0, src_out_us: DUR }];

    const trimmedIn = trimStartEdit(base, 1_000_000, DUR);
    expect(trimmedIn).toEqual([{ src_in_us: 1_000_000, src_out_us: DUR }]);

    const trimmedBoth = trimEndEdit(trimmedIn, 14_000_000, DUR);
    expect(trimmedBoth).toEqual([
      { src_in_us: 1_000_000, src_out_us: 14_000_000 },
    ]);

    const afterCut = cutRangeFromEdits(trimmedBoth, 4_000_000, 7_000_000, DUR);
    expect(afterCut).toEqual([
      { src_in_us: 1_000_000, src_out_us: 4_000_000 },
      { src_in_us: 7_000_000, src_out_us: 14_000_000 },
    ]);

    const gaps = computeDeletedRanges(afterCut as Array<EditRange>, DUR);
    expect(gaps).toEqual([
      { start_us: 0, end_us: 1_000_000, kind: "trim_start" },
      { start_us: 4_000_000, end_us: 7_000_000, kind: "cut" },
      { start_us: 14_000_000, end_us: 15_000_000, kind: "trim_end" },
    ]);

    const restored = restoreDeletedRange(
      afterCut as Array<EditRange>,
      4_000_000,
      7_000_000,
      DUR,
    );
    expect(restored).toEqual([
      { src_in_us: 1_000_000, src_out_us: 14_000_000 },
    ]);

    expect(cutRangeFromEdits(restored, 0, DUR, DUR)).toBeNull();

    const clampedStart = trimStartEdit(restored, DUR, DUR);
    expect(totalKeptDurationUs(clampedStart)).toBe(MIN_KEPT_CLIP_DURATION_US);
    expect(getClipTrimBounds(clampedStart, DUR)).toEqual({
      trimInUs: 14_000_000 - MIN_KEPT_CLIP_DURATION_US,
      trimOutUs: 14_000_000,
    });
  });

  it("cuts skip deleted ranges during playback and stepping without shifting zoom segment source timestamps", () => {
    const ws = createSyntheticEditorWorkspace();
    const stack = new CommandStack();
    const zoomBefore = structuredClone(ws.project.zoom.segments);
    expect(zoomBefore[0].start_us).toBe(3_000_000);
    expect(zoomBefore[0].end_us).toBe(6_500_000);

    const cut1 = cutRangeFromEdits(ws.project.edits, 1_000_000, 2_500_000, DUR);
    expect(cut1).not.toBeNull();
    const p1 = stack.execute(
      ws.project,
      updateEditsCommand("Cut range", cut1 as Array<EditRange>),
    );
    const cut2 = cutRangeFromEdits(p1.edits, 8_000_000, 10_000_000, DUR);
    expect(cut2).not.toBeNull();
    const p2 = stack.execute(
      p1,
      updateEditsCommand("Cut range", cut2 as Array<EditRange>),
    );

    expect(p2.zoom.segments).toEqual(zoomBefore);
    expect(p2.edits).toEqual([
      { src_in_us: 0, src_out_us: 1_000_000 },
      { src_in_us: 2_500_000, src_out_us: 8_000_000 },
      { src_in_us: 10_000_000, src_out_us: 15_000_000 },
    ]);

    expect(resolvePlaybackSourceTime(p2.edits, 500_000, DUR)).toEqual({
      status: "keep",
      sourceUs: 500_000,
    });
    expect(resolvePlaybackSourceTime(p2.edits, 1_000_000, DUR)).toEqual({
      status: "skip",
      sourceUs: 2_500_000,
    });
    expect(resolvePlaybackSourceTime(p2.edits, 1_750_000, DUR)).toEqual({
      status: "skip",
      sourceUs: 2_500_000,
    });
    expect(resolvePlaybackSourceTime(p2.edits, 8_200_000, DUR)).toEqual({
      status: "skip",
      sourceUs: 10_000_000,
    });
    expect(resolvePlaybackSourceTime(p2.edits, 15_000_000, DUR)).toEqual({
      status: "end",
      sourceUs: 15_000_000,
    });

    expect(totalKeptDurationUs(p2.edits)).toBe(11_500_000);
    expect(sourceToEditedTimeUs(p2.edits, 3_000_000, DUR)).toBe(1_500_000);
    expect(editedToSourceTimeUs(p2.edits, 1_500_000, DUR)).toBe(3_000_000);
    expect(sourceToEditedTimeUs(p2.edits, 11_000_000, DUR)).toBe(7_500_000);
    expect(editedToSourceTimeUs(p2.edits, 7_500_000, DUR)).toBe(11_000_000);

    expect(stepPlayheadSkippingCuts(p2.edits, 950_000, 100_000, DUR)).toBe(
      2_550_000,
    );

    expect(stepPlayheadSkippingCuts(p2.edits, 2_550_000, -100_000, DUR)).toBe(
      950_000,
    );
    expect(isSourceTimeKept(p2.edits, 1_500_000, DUR)).toBe(false);
    expect(isSourceTimeKept(p2.edits, 3_000_000, DUR)).toBe(true);
  });

  it("normalizes overlapping and unsorted edits cleanly", () => {
    const messy: Array<EditRange> = [
      { src_in_us: 6_000_000, src_out_us: 9_000_000 },
      { src_in_us: 2_000_000, src_out_us: 5_000_000 },
      { src_in_us: 4_500_000, src_out_us: 6_000_000 },
      { src_in_us: 10_000_000, src_out_us: 10_000_000 },
    ];
    expect(normalizeEdits(messy, DUR)).toEqual([
      { src_in_us: 2_000_000, src_out_us: 9_000_000 },
    ]);
  });
});

describe("TimelineModel — Snapping, Zoom Lane & Ruler (M3.3)", () => {
  it("snaps to clicks, zoom segment edges, edit edges, and playhead within pixel threshold", () => {
    const edits: Array<EditRange> = [
      { src_in_us: 500_000, src_out_us: 5_000_000 },
      { src_in_us: 7_000_000, src_out_us: 14_000_000 },
    ];
    const zooms = [makeZoom("z1", 3_000_000, 6_000_000)];
    const clicks = [1_500_000, 9_200_000];

    const pxPerUs = 1000 / DUR;

    const allTargets = collectSnapTargets({
      durationUs: DUR,
      edits,
      zoomSegments: zooms,
      clickTimestampsUs: clicks,
      playheadUs: 4_000_000,
    });

    const snapClick = snapTimeUs(1_580_000, allTargets, pxPerUs, true, 8);
    expect(snapClick.timeUs).toBe(1_500_000);
    expect(snapClick.snappedTo?.kind).toBe("click");

    const snapPlayhead = snapTimeUs(3_950_000, allTargets, pxPerUs, true, 8);
    expect(snapPlayhead.timeUs).toBe(4_000_000);
    expect(snapPlayhead.snappedTo?.kind).toBe("playhead");

    const snapEdit = snapTimeUs(7_090_000, allTargets, pxPerUs, true, 8);
    expect(snapEdit.timeUs).toBe(7_000_000);
    expect(snapEdit.snappedTo?.kind).toBe("edit_edge");

    const snapZoom = snapTimeUs(2_940_000, allTargets, pxPerUs, true, 8);
    expect(snapZoom.timeUs).toBe(3_000_000);
    expect(snapZoom.snappedTo?.kind).toBe("zoom_edge");

    const withoutSelf = collectSnapTargets({
      durationUs: DUR,
      edits,
      zoomSegments: zooms,
      clickTimestampsUs: clicks,
      playheadUs: 4_000_000,
      excludeZoomId: "z1",
    });
    const noSelfSnap = snapTimeUs(2_940_000, withoutSelf, pxPerUs, true, 8);
    expect(noSelfSnap.snappedTo).toBeNull();
    expect(noSelfSnap.timeUs).toBe(2_940_000);

    const disabled = snapTimeUs(1_580_000, allTargets, pxPerUs, false, 8);
    expect(disabled.timeUs).toBe(1_580_000);
    expect(disabled.snappedTo).toBeNull();

    expect(findAdjacentSnapTarget(allTargets, 1_500_000, 1)?.timeUs).toBe(
      3_000_000,
    );
    expect(findAdjacentSnapTarget(allTargets, 3_000_000, -1)?.timeUs).toBe(
      1_500_000,
    );
  });

  it("moves and resizes zoom segments with boundary and minimum-duration clamps", () => {
    const seg = makeZoom("z1", 3_000_000, 5_000_000);
    expect(moveZoomSegment(seg, 14_000_000, DUR)).toEqual({
      start_us: 13_000_000,
      end_us: 15_000_000,
    });
    expect(moveZoomSegment(seg, -500_000, DUR)).toEqual({
      start_us: 0,
      end_us: 2_000_000,
    });
    expect(resizeZoomSegmentStart(seg, 4_950_000)).toEqual({
      start_us: 5_000_000 - MIN_ZOOM_SEGMENT_DURATION_US,
      end_us: 5_000_000,
    });
    expect(resizeZoomSegmentEnd(seg, 3_050_000, DUR)).toEqual({
      start_us: 3_000_000,
      end_us: 3_000_000 + MIN_ZOOM_SEGMENT_DURATION_US,
    });
  });

  it("computes non-overlapping ruler ticks for any track width", () => {
    const layout = computeRulerTicks(DUR, 900);
    expect(layout.majorStepUs).toBeGreaterThanOrEqual(1_000_000);
    const majors = layout.ticks.filter((t) => t.major);
    expect(majors.length).toBeGreaterThan(2);
    expect(majors[0].label).toBe("00:00");
  });
});

describe("TimelineModel — Full Keyboard-Only Edit Walkthrough (M3.3)", () => {
  it("supports complete keyboard-only scrubbing, snap-jumping, trimming, cutting, and zoom editing", () => {
    const edits: Array<EditRange> = [{ src_in_us: 0, src_out_us: DUR }];
    const zooms = [
      makeZoom("z1", 3_000_000, 6_000_000),
      makeZoom("z2", 9_000_000, 11_000_000),
    ];
    const baseCtx = {
      durationUs: DUR,
      frameDurationUs: 16_667,
      currentTimeUs: 2_000_000,
      edits,
      zoomSegments: zooms,
      clickTimestampsUs: [1_500_000, 7_500_000],
      selectedZoomId: null as string | null,
      cutMarkInUs: null as number | null,
      cutMarkOutUs: null as number | null,
    };

    expect(
      resolveTimelineKeyAction({ key: " ", code: "Space" }, baseCtx),
    ).toEqual({ type: "toggle_play" });
    expect(resolveTimelineKeyAction({ key: "k" }, baseCtx)).toEqual({
      type: "toggle_play",
    });

    expect(resolveTimelineKeyAction({ key: "ArrowRight" }, baseCtx)).toEqual({
      type: "seek",
      timeUs: 2_016_667,
    });
    expect(
      resolveTimelineKeyAction({ key: "ArrowLeft", shiftKey: true }, baseCtx),
    ).toEqual({ type: "seek", timeUs: 1_000_000 });

    expect(
      resolveTimelineKeyAction({ key: "ArrowLeft", altKey: true }, baseCtx),
    ).toEqual({ type: "seek", timeUs: 1_500_000 });
    expect(
      resolveTimelineKeyAction({ key: "ArrowRight", altKey: true }, baseCtx),
    ).toEqual({ type: "seek", timeUs: 3_000_000 });

    expect(resolveTimelineKeyAction({ key: "Home" }, baseCtx)).toEqual({
      type: "seek",
      timeUs: 0,
    });
    expect(resolveTimelineKeyAction({ key: "End" }, baseCtx)).toEqual({
      type: "seek",
      timeUs: DUR,
    });

    expect(resolveTimelineKeyAction({ key: "[" }, baseCtx)).toEqual({
      type: "trim_in_to_playhead",
    });
    expect(resolveTimelineKeyAction({ key: "]" }, baseCtx)).toEqual({
      type: "trim_out_to_playhead",
    });

    expect(resolveTimelineKeyAction({ key: "i" }, baseCtx)).toEqual({
      type: "mark_cut_in",
    });
    expect(resolveTimelineKeyAction({ key: "o" }, baseCtx)).toEqual({
      type: "mark_cut_out",
    });
    expect(resolveTimelineKeyAction({ key: "x" }, baseCtx)).toEqual({
      type: "toggle_cut_mode",
    });
    expect(
      resolveTimelineKeyAction(
        { key: "x" },
        { ...baseCtx, cutMarkInUs: 4_000_000, cutMarkOutUs: 6_000_000 },
      ),
    ).toEqual({ type: "apply_cut" });
    expect(
      resolveTimelineKeyAction(
        { key: "Delete" },
        { ...baseCtx, cutMarkInUs: 4_000_000, cutMarkOutUs: 6_000_000 },
      ),
    ).toEqual({ type: "apply_cut" });

    expect(resolveTimelineKeyAction({ key: "." }, baseCtx)).toEqual({
      type: "select_zoom",
      id: "z1",
      seekUs: 3_000_000,
    });
    expect(
      resolveTimelineKeyAction(
        { key: "." },
        { ...baseCtx, selectedZoomId: "z1" },
      ),
    ).toEqual({ type: "select_zoom", id: "z2", seekUs: 9_000_000 });
    expect(
      resolveTimelineKeyAction(
        { key: "{", shiftKey: true },
        { ...baseCtx, selectedZoomId: "z1" },
      ),
    ).toEqual({ type: "trim_zoom_start_to_playhead", id: "z1" });
    expect(
      resolveTimelineKeyAction(
        { key: "Delete" },
        { ...baseCtx, selectedZoomId: "z1" },
      ),
    ).toEqual({ type: "delete_selected_zoom", id: "z1" });
    expect(resolveTimelineKeyAction({ key: "z" }, baseCtx)).toEqual({
      type: "add_zoom",
    });

    expect(resolveTimelineKeyAction({ key: "s" }, baseCtx)).toEqual({
      type: "toggle_snap",
    });
    expect(resolveTimelineKeyAction({ key: "+" }, baseCtx)).toEqual({
      type: "timeline_zoom_in",
    });
    expect(resolveTimelineKeyAction({ key: "-" }, baseCtx)).toEqual({
      type: "timeline_zoom_out",
    });
    expect(resolveTimelineKeyAction({ key: "0" }, baseCtx)).toEqual({
      type: "timeline_zoom_reset",
    });
    expect(resolveTimelineKeyAction({ key: "Escape" }, baseCtx)).toEqual({
      type: "clear_marks_or_selection",
    });

    expect(
      resolveTimelineKeyAction({ key: "z", ctrlKey: true }, baseCtx),
    ).toBeNull();
    expect(
      resolveTimelineKeyAction({ key: "s", metaKey: true }, baseCtx),
    ).toBeNull();
  });

  it("guards global timeline shortcuts against modal dialogs, form fields, handles, and focused buttons", () => {
    expect(
      shouldIgnoreTimelineGlobalKey({
        keyboardDisabled: true,
        key: " ",
        code: "Space",
      }),
    ).toBe(true);
    expect(
      shouldIgnoreTimelineGlobalKey({
        keyboardDisabled: true,
        key: "Escape",
      }),
    ).toBe(true);

    expect(
      shouldIgnoreTimelineGlobalKey({
        key: " ",
        code: "Space",
        targetTag: "BUTTON",
        targetRole: null,
      }),
    ).toBe(true);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: " ",
        code: "Space",
        targetTag: "A",
      }),
    ).toBe(true);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: " ",
        code: "Space",
        targetTag: "DIV",
        targetRole: "button",
      }),
    ).toBe(true);

    expect(
      shouldIgnoreTimelineGlobalKey({
        key: " ",
        code: "Space",
        targetTag: "BUTTON",
        targetRole: "slider",
      }),
    ).toBe(false);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: " ",
        code: "Space",
        targetTag: "BODY",
      }),
    ).toBe(false);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: "x",
        targetTag: "BUTTON",
      }),
    ).toBe(false);

    for (const tag of ["INPUT", "SELECT", "TEXTAREA"]) {
      expect(shouldIgnoreTimelineGlobalKey({ key: "z", targetTag: tag })).toBe(
        true,
      );
    }
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: "k",
        targetTag: "DIV",
        isContentEditable: true,
      }),
    ).toBe(true);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: "ArrowRight",
        targetTag: "BUTTON",
        timelineControl: "handle",
      }),
    ).toBe(true);
    expect(
      shouldIgnoreTimelineGlobalKey({
        key: "Delete",
        targetTag: "BUTTON",
        timelineControl: "zoom-segment",
      }),
    ).toBe(true);
  });
});
