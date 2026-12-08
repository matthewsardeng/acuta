import { getCurrentWindow } from "@tauri-apps/api/window";
import { invokeCommand, isTauriRuntime } from "./ipc";

export const WINDOW_DRAG_THRESHOLD_PX = 6;

export interface DragThresholdOptions {
  thresholdPx?: number;
  startDragging?: () => Promise<boolean | undefined> | boolean | undefined;
  moveBy?: (dx: number, dy: number) => Promise<void> | void;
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

export async function startCurrentWindowDragging(): Promise<boolean> {
  if (!isTauriRuntime()) {
    return false;
  }
  try {
    return await invokeCommand<boolean>("start_window_drag");
  } catch {
    /* fallback to Tauri window drag if custom command is unavailable */
  }
  try {
    await getCurrentWindow().startDragging();
    return true;
  } catch {
    return false;
  }
}

export async function moveCurrentWindowBy(
  dx: number,
  dy: number,
): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  await invokeCommand("move_window_by", { dx, dy });
}

/**
 * Initiates a native Tauri window drag when the user holds primary click and moves
 * more than `thresholdPx` (default 6px) anywhere on the floating bar (even over buttons),
 * suppressing the subsequent synthetic click event so normal clicks stay 100% responsive.
 */
export function handleBarPointerDownForDrag(
  ev: Pick<PointerEvent, "button" | "clientX" | "clientY" | "target"> & {
    screenX?: number;
    screenY?: number;
  },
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
  const moveWindowBy = options?.moveBy ?? moveCurrentWindowBy;
  const startX = ev.clientX;
  const startY = ev.clientY;
  let lastMoveX = ev.screenX ?? ev.clientX;
  let lastMoveY = ev.screenY ?? ev.clientY;
  let dragged = false;
  let manualTracking = false;
  let finished = false;

  const cleanup = () => {
    finished = true;
    manualTracking = false;
    bus.removeEventListener("pointermove", onMove, true);
    bus.removeEventListener("pointerup", onEnd, true);
    bus.removeEventListener("pointercancel", onEnd, true);
    bus.removeEventListener("blur", onEnd);
  };

  const suppressNextClick = (clickEv: Event) => {
    clickEv.preventDefault();
    clickEv.stopPropagation();
  };

  const onMove = (moveEv: Event) => {
    if (finished) {
      return;
    }
    const pe = moveEv as PointerEvent;
    if (manualTracking) {
      const curX = pe.screenX ?? pe.clientX;
      const curY = pe.screenY ?? pe.clientY;
      const dx = curX - lastMoveX;
      const dy = curY - lastMoveY;
      if (dx !== 0 || dy !== 0) {
        lastMoveX = curX;
        lastMoveY = curY;
        void Promise.resolve(moveWindowBy(dx, dy)).catch(() => {
          /* ignore move cancellation */
        });
      }
      return;
    }
    if (dragged) {
      return;
    }
    const dist = Math.hypot(pe.clientX - startX, pe.clientY - startY);
    if (dist > threshold) {
      dragged = true;
      const curX = pe.screenX ?? pe.clientX;
      const curY = pe.screenY ?? pe.clientY;
      const initialDx = curX - lastMoveX;
      const initialDy = curY - lastMoveY;
      lastMoveX = curX;
      lastMoveY = curY;

      bus.addEventListener("click", suppressNextClick, {
        capture: true,
        once: true,
      });
      setTimeout(() => {
        bus.removeEventListener("click", suppressNextClick, true);
      }, 400);

      void Promise.resolve(triggerDrag())
        .then((nativeStarted) => {
          if (finished) {
            return;
          }
          if (nativeStarted === false) {
            manualTracking = true;
            if (initialDx !== 0 || initialDy !== 0) {
              void Promise.resolve(moveWindowBy(initialDx, initialDy)).catch(
                () => {
                  /* ignore move cancellation */
                },
              );
            }
          } else {
            cleanup();
          }
        })
        .catch(() => {
          cleanup();
        });
    }
  };

  const onEnd = () => {
    cleanup();
  };

  bus.addEventListener("pointermove", onMove, true);
  bus.addEventListener("pointerup", onEnd, true);
  bus.addEventListener("pointercancel", onEnd, true);
  bus.addEventListener("blur", onEnd);
}
