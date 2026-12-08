import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauriRuntime } from "./ipc";

export const WINDOW_DRAG_THRESHOLD_PX = 6;

export interface DragThresholdOptions {
  thresholdPx?: number;
  startDragging?: () => Promise<void> | void;
  eventTarget?: EventTarget;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (typeof Element === "undefined" || !(target instanceof Element)) {
    return false;
  }
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    return true;
  }
  return Boolean(target.closest('[contenteditable="true"], .selectable-text'));
}

export async function startCurrentWindowDragging(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await getCurrentWindow().startDragging();
}

/**
 * Initiates a native Tauri window drag when the user holds primary click and moves
 * more than `thresholdPx` (default 6px) anywhere on the floating bar (even over buttons),
 * suppressing the subsequent synthetic click event so normal clicks stay 100% responsive.
 */
export function handleBarPointerDownForDrag(
  ev: Pick<PointerEvent, "button" | "clientX" | "clientY" | "target">,
  options?: DragThresholdOptions,
): void {
  if (ev.button !== 0 || isEditableTarget(ev.target)) {
    return;
  }
  const bus =
    options?.eventTarget ??
    (typeof window !== "undefined" ? window : undefined);
  if (!bus) {
    return;
  }
  const threshold = options?.thresholdPx ?? WINDOW_DRAG_THRESHOLD_PX;
  const triggerDrag = options?.startDragging ?? startCurrentWindowDragging;
  const startX = ev.clientX;
  const startY = ev.clientY;
  let dragged = false;

  const cleanup = () => {
    bus.removeEventListener("pointermove", onMove, true);
    bus.removeEventListener("pointerup", onEnd, true);
    bus.removeEventListener("pointercancel", onEnd, true);
  };

  const suppressNextClick = (clickEv: Event) => {
    clickEv.preventDefault();
    clickEv.stopPropagation();
  };

  const onMove = (moveEv: Event) => {
    if (dragged) {
      return;
    }
    const pe = moveEv as PointerEvent;
    const dist = Math.hypot(pe.clientX - startX, pe.clientY - startY);
    if (dist > threshold) {
      dragged = true;
      cleanup();
      bus.addEventListener("click", suppressNextClick, {
        capture: true,
        once: true,
      });
      setTimeout(() => {
        bus.removeEventListener("click", suppressNextClick, true);
      }, 400);
      void Promise.resolve(triggerDrag()).catch(() => {
        /* ignore drag cancellation */
      });
    }
  };

  const onEnd = () => {
    cleanup();
  };

  bus.addEventListener("pointermove", onMove, true);
  bus.addEventListener("pointerup", onEnd, true);
  bus.addEventListener("pointercancel", onEnd, true);
}
