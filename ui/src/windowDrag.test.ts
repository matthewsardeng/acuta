import { describe, expect, it, vi } from "vitest";
import { handleBarPointerDownForDrag } from "./windowDrag";

function makePointerEvent(
  type: string,
  coords: { clientX: number; clientY: number },
): Event {
  const ev = new Event(type);
  Object.assign(ev, coords);
  return ev;
}

describe("handleBarPointerDownForDrag", () => {
  it("does not trigger window drag for small click jitter (<= 6px)", () => {
    const bus = new EventTarget();
    const startDragging = vi.fn();
    handleBarPointerDownForDrag(
      { button: 0, clientX: 100, clientY: 50, target: null },
      { startDragging, eventTarget: bus },
    );
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 104, clientY: 53 }),
    );
    bus.dispatchEvent(new Event("pointerup"));
    expect(startDragging).not.toHaveBeenCalled();
  });

  it("triggers native window drag when moved past 6px and suppresses the release click", () => {
    const bus = new EventTarget();
    const startDragging = vi.fn();
    handleBarPointerDownForDrag(
      { button: 0, clientX: 100, clientY: 50, target: null },
      { startDragging, eventTarget: bus },
    );
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 112, clientY: 50 }),
    );
    expect(startDragging).toHaveBeenCalledTimes(1);

    const clickEv = new Event("click", { cancelable: true });
    bus.dispatchEvent(clickEv);
    expect(clickEv.defaultPrevented).toBe(true);
  });

  it("ignores non-primary mouse buttons", () => {
    const bus = new EventTarget();
    const startDragging = vi.fn();
    handleBarPointerDownForDrag(
      { button: 2, clientX: 100, clientY: 50, target: null },
      { startDragging, eventTarget: bus },
    );
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 130, clientY: 50 }),
    );
    expect(startDragging).not.toHaveBeenCalled();
  });

  it("cleans up drag listeners on window blur", () => {
    const bus = new EventTarget();
    const startDragging = vi.fn();
    handleBarPointerDownForDrag(
      { button: 0, clientX: 100, clientY: 50, target: null },
      { startDragging, eventTarget: bus },
    );
    bus.dispatchEvent(new Event("blur"));
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 140, clientY: 50 }),
    );
    expect(startDragging).not.toHaveBeenCalled();
  });

  it("falls back to pointer-delta moveBy when native drag reports false", async () => {
    const bus = new EventTarget();
    const startDragging = vi.fn().mockResolvedValue(false);
    const moveBy = vi.fn();
    handleBarPointerDownForDrag(
      { button: 0, clientX: 100, clientY: 50, target: null },
      { startDragging, moveBy, eventTarget: bus },
    );
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 120, clientY: 60 }),
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(startDragging).toHaveBeenCalledTimes(1);
    expect(moveBy).toHaveBeenCalledWith(20, 10);

    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 135, clientY: 65 }),
    );
    expect(moveBy).toHaveBeenCalledWith(15, 5);

    bus.dispatchEvent(new Event("pointerup"));
    bus.dispatchEvent(
      makePointerEvent("pointermove", { clientX: 160, clientY: 80 }),
    );
    expect(moveBy).toHaveBeenCalledTimes(2);
  });
});
