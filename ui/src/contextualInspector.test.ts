import { describe, expect, it } from "vitest";
import contextualInspectorSrc from "./components/ContextualInspector.tsx?raw";
import { ICON_COMPONENTS, ICON_NAMES } from "./components/icons/Icons";
import {
  createSyntheticEditorWorkspace,
  resolveInspectorPanel,
} from "./editorModel";

describe("Contextual Inspector & Editor Icons (M3.8)", () => {
  const ws = createSyntheticEditorWorkspace();
  const segments = ws.project.zoom.segments;

  it("maps every EditorSelection variant strictly to a single contextual panel", () => {
    expect(resolveInspectorPanel({ kind: "clip" }, segments)).toBe("clip");
    expect(resolveInspectorPanel({ kind: "cursor" }, segments)).toBe("cursor");
    expect(resolveInspectorPanel({ kind: "frame" }, segments)).toBe("frame");
    expect(resolveInspectorPanel({ kind: "audio" }, segments)).toBe("audio");
    expect(
      resolveInspectorPanel(
        { kind: "zoom_segment", id: segments[0].id },
        segments,
      ),
    ).toBe("zoom_segment");
  });

  it("falls back cleanly to Clip panel if a selected zoom segment was deleted or undone", () => {
    expect(
      resolveInspectorPanel(
        { kind: "zoom_segment", id: "deleted-id" },
        segments,
      ),
    ).toBe("clip");
    expect(
      resolveInspectorPanel({ kind: "zoom_segment", id: segments[0].id }, []),
    ).toBe("clip");
  });

  it("renders all 5 panels exclusively via SolidJS Switch/Match with zero multi-card bloat", () => {
    for (const panel of ["clip", "zoom_segment", "cursor", "frame", "audio"]) {
      expect(contextualInspectorSrc).toContain(`data-panel="${panel}"`);
    }
    expect(contextualInspectorSrc).toContain("<Switch>");
    expect(contextualInspectorSrc).not.toContain("dashboard-card");
  });

  it("registers all 9 new M3.8 editor icons alongside the 8 M0.2 icons", () => {
    const m38Icons = [
      "cut",
      "trim",
      "zoom-in",
      "zoom-out",
      "magnet",
      "undo",
      "redo",
      "play",
      "export",
    ] as const;
    for (const name of m38Icons) {
      expect(ICON_NAMES).toContain(name);
      expect(typeof ICON_COMPONENTS[name]).toBe("function");
    }
    expect(ICON_NAMES).toHaveLength(17);
  });
});
