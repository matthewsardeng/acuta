import { describe, expect, it, vi } from "vitest";
import {
  type AutosaveStatus,
  CommandStack,
  DebouncedAutosaver,
  type TimerAdapter,
  addZoomSegmentCommand,
  createSyntheticEditorWorkspace,
  removeZoomSegmentCommand,
  totalKeptDurationUs,
  updateAudioCommand,
  updateCursorCommand,
  updateEditsCommand,
  updateFrameCommand,
  updateZoomSegmentCommand,
} from "./editorModel";
import type { ProjectFile } from "./ipc";

function createFakeTimers() {
  let nextId = 1;
  const tasks = new Map<number, { cb: () => void; atMs: number }>();
  let nowMs = 0;

  const adapter: TimerAdapter = {
    setTimeout(cb, ms) {
      const id = nextId++;
      tasks.set(id, { cb, atMs: nowMs + ms });
      return id as unknown as ReturnType<typeof setTimeout>;
    },
    clearTimeout(handle) {
      tasks.delete(handle as unknown as number);
    },
  };

  return {
    adapter,
    advance(ms: number) {
      nowMs += ms;
      for (const [id, task] of [...tasks.entries()]) {
        if (task.atMs <= nowMs) {
          tasks.delete(id);
          task.cb();
        }
      }
    },
    pendingCount() {
      return tasks.size;
    },
  };
}

describe("EditorModel — CommandStack & Project Round-Trip (M3.1)", () => {
  it("executes, undoes, and redoes edits across all ProjectFile sections immutably", () => {
    const initial = createSyntheticEditorWorkspace().project;
    const stack = new CommandStack();
    expect(stack.canUndo()).toBe(false);
    expect(stack.canRedo()).toBe(false);
    expect(stack.isDirty()).toBe(false);

    const s1 = stack.execute(
      initial,
      updateCursorCommand({ renderer: "bitmap", size: 1.5 }),
      1000,
    );
    expect(initial.cursor.renderer).toBe("vector");
    expect(s1.cursor.renderer).toBe("bitmap");
    expect(s1.cursor.size).toBe(1.5);
    expect(stack.isDirty()).toBe(true);

    const s2 = stack.execute(s1, updateFrameCommand({ padding_px: 72 }), 2000);
    expect(s2.frame.padding_px).toBe(72);

    const s3 = stack.execute(
      s2,
      addZoomSegmentCommand({
        id: "seg-manual-2",
        origin: "manual",
        edited: true,
        start_us: 8_000_000,
        end_us: 10_000_000,
        scale: 1.25,
        target: { kind: "follow_cursor", dead_zone: 32 },
        ease_in: { duration_ms: 300, curve: "ease_in_out" },
        ease_out: { duration_ms: 300, curve: "ease_in_out" },
      }),
      3000,
    );
    expect(s3.zoom.segments.map((z) => z.id)).toEqual([
      "seg-auto-1",
      "seg-manual-2",
    ]);

    const s4 = stack.execute(
      s3,
      updateZoomSegmentCommand("seg-auto-1", { scale: 1.4 }),
      4000,
    );
    expect(s4.zoom.segments[0].scale).toBe(1.4);
    expect(s4.zoom.segments[0].edited).toBe(true);

    const s5 = stack.execute(
      s4,
      updateAudioCommand((a) => {
        a.tracks.mic.denoise_rnnoise = true;
      }),
      5000,
    );
    const s6 = stack.execute(
      s5,
      updateEditsCommand("Trim clip", [
        { src_in_us: 1_000_000, src_out_us: 12_000_000 },
      ]),
      6000,
    );
    expect(totalKeptDurationUs(s6.edits)).toBe(11_000_000);

    let cur: ProjectFile = s6;
    for (let i = 0; i < 6; i += 1) {
      const prev = stack.undo(cur);
      expect(prev).not.toBeNull();
      cur = prev as ProjectFile;
    }
    expect(cur).toEqual(initial);
    expect(stack.canUndo()).toBe(false);
    expect(stack.canRedo()).toBe(true);
    expect(stack.isDirty()).toBe(false);

    for (let i = 0; i < 6; i += 1) {
      const next = stack.redo(cur);
      expect(next).not.toBeNull();
      cur = next as ProjectFile;
    }
    expect(cur).toEqual(s6);
    expect(stack.canRedo()).toBe(false);

    const afterUndo = stack.undo(cur) as ProjectFile;
    expect(stack.canRedo()).toBe(true);
    const afterBranch = stack.execute(
      afterUndo,
      removeZoomSegmentCommand("seg-manual-2"),
      7000,
    );
    expect(stack.canRedo()).toBe(false);
    expect(afterBranch.zoom.segments.map((z) => z.id)).toEqual(["seg-auto-1"]);
  });

  it("coalesces rapid slider edits with matching mergeKey within window and enforces maxDepth", () => {
    const initial = createSyntheticEditorWorkspace().project;
    const stack = new CommandStack(3, 400);

    const a = stack.execute(
      initial,
      updateFrameCommand({ padding_px: 52 }, "Padding", "frame.padding"),
      1000,
    );
    const b = stack.execute(
      a,
      updateFrameCommand({ padding_px: 60 }, "Padding", "frame.padding"),
      1150,
    );
    const c = stack.execute(
      b,
      updateFrameCommand({ padding_px: 80 }, "Padding", "frame.padding"),
      1300,
    );
    expect(stack.depth()).toBe(1);
    expect(c.frame.padding_px).toBe(80);

    const undone = stack.undo(c) as ProjectFile;
    expect(undone.frame.padding_px).toBe(48);
    const redone = stack.redo(undone) as ProjectFile;
    expect(redone.frame.padding_px).toBe(80);

    let cur = redone;
    cur = stack.execute(
      cur,
      updateFrameCommand({ corner_radius_px: 16 }),
      2000,
    );
    cur = stack.execute(
      cur,
      updateFrameCommand({ corner_radius_px: 20 }),
      3000,
    );
    cur = stack.execute(
      cur,
      updateFrameCommand({ corner_radius_px: 24 }),
      4000,
    );
    expect(stack.depth()).toBe(3);
  });

  it("debounces rapid edits, supports immediate flush, and handles in-flight edits", async () => {
    const timers = createFakeTimers();
    const saved: ProjectFile[] = [];
    const statuses: AutosaveStatus[] = [];

    const gate: { resolve?: () => void } = {};
    const saveFn = vi.fn(async (proj: ProjectFile) => {
      saved.push(proj);
      if (saved.length === 1) {
        await new Promise<void>((res) => {
          gate.resolve = res;
        });
      }
    });

    const autosaver = new DebouncedAutosaver(
      saveFn,
      600,
      (s) => statuses.push(s),
      timers.adapter,
    );
    const base = createSyntheticEditorWorkspace().project;

    autosaver.schedule({ ...base, frame: { ...base.frame, padding_px: 50 } });
    timers.advance(200);
    autosaver.schedule({ ...base, frame: { ...base.frame, padding_px: 60 } });
    timers.advance(200);
    autosaver.schedule({ ...base, frame: { ...base.frame, padding_px: 70 } });
    expect(saveFn).not.toHaveBeenCalled();

    timers.advance(600);
    expect(saveFn).toHaveBeenCalledTimes(1);
    expect(saved[0].frame.padding_px).toBe(70);
    expect(autosaver.getStatus()).toBe("saving");

    autosaver.schedule({ ...base, frame: { ...base.frame, padding_px: 88 } });
    gate.resolve?.();
    await Promise.resolve();
    await Promise.resolve();

    await autosaver.flushNow();
    expect(timers.pendingCount()).toBe(0);
    expect(saveFn).toHaveBeenCalledTimes(2);
    expect(saved[1].frame.padding_px).toBe(88);
    expect(autosaver.getStatus()).toBe("saved");
    expect(statuses).toContain("dirty");
    expect(statuses).toContain("saving");
  });

  it("serializes ProjectFile JSON matching Architecture §5 snake_case contract", () => {
    const proj = createSyntheticEditorWorkspace().project;
    const roundTrip = JSON.parse(JSON.stringify(proj)) as ProjectFile;
    expect(roundTrip).toEqual(proj);
    expect(roundTrip.schema_version).toBe(1);
    expect(roundTrip.edits[0]).toHaveProperty("src_in_us");
    expect(roundTrip.edits[0]).toHaveProperty("src_out_us");
    expect(roundTrip.zoom.auto).toHaveProperty("allow_upscaling", false);
    expect(roundTrip.audio.tracks.mic).toHaveProperty("denoise_rnnoise", false);
  });
});
