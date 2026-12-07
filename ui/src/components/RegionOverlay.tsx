import {
  For,
  Show,
  createMemo,
  createSignal,
  onCleanup,
  onMount,
} from "solid-js";
import { invokeCommand, isTauriRuntime } from "../ipc";
import type { RectPx } from "../ipc";
import {
  adjustRegionBoxByKey,
  clampRegionBox,
  computeRegionDimsPosition,
  computeRegionToolbarPosition,
  moveRegionBox,
  normalizeRegionSelection,
  physicalRectToCssBox,
  resizeRegionBox,
} from "../recordingModel";
import type { CssRegionBox, RegionResizeHandle } from "../recordingModel";

export interface RegionOverlayProps {
  displayBounds?: RectPx;
  dpiScale?: number;
  initialRect?: RectPx | null;
  onComplete?: (rect: RectPx | null) => void;
}

const RESIZE_HANDLES: ReadonlyArray<RegionResizeHandle> = [
  "nw",
  "n",
  "ne",
  "e",
  "se",
  "s",
  "sw",
  "w",
];

function readOverlayParams(props: RegionOverlayProps): {
  bounds: RectPx;
  dpiScale: number;
  initialBox: CssRegionBox | null;
} {
  if (props.displayBounds) {
    const dpiScale = props.dpiScale ?? window.devicePixelRatio ?? 1;
    return {
      bounds: props.displayBounds,
      dpiScale,
      initialBox: physicalRectToCssBox(
        props.initialRect,
        props.displayBounds,
        dpiScale,
      ),
    };
  }
  const params = new URLSearchParams(window.location.search);
  const x = Number.parseInt(params.get("x") ?? "0", 10) || 0;
  const y = Number.parseInt(params.get("y") ?? "0", 10) || 0;
  const w =
    Number.parseInt(params.get("w") ?? "", 10) ||
    Math.round(window.innerWidth * (window.devicePixelRatio || 1));
  const h =
    Number.parseInt(params.get("h") ?? "", 10) ||
    Math.round(window.innerHeight * (window.devicePixelRatio || 1));
  const rawDpi = Number.parseFloat(params.get("dpi") ?? "");
  const dpi =
    Number.isFinite(rawDpi) && rawDpi > 0
      ? rawDpi
      : window.devicePixelRatio || 1;
  const bounds: RectPx = { x, y, width: w, height: h };

  const rx = Number.parseInt(params.get("rx") ?? "", 10);
  const ry = Number.parseInt(params.get("ry") ?? "", 10);
  const rw = Number.parseInt(params.get("rw") ?? "", 10);
  const rh = Number.parseInt(params.get("rh") ?? "", 10);
  const initialRect =
    Number.isFinite(rx) &&
    Number.isFinite(ry) &&
    Number.isFinite(rw) &&
    Number.isFinite(rh)
      ? { x: bounds.x + rx, y: bounds.y + ry, width: rw, height: rh }
      : props.initialRect;

  return {
    bounds,
    dpiScale: dpi > 0 ? dpi : 1,
    initialBox: physicalRectToCssBox(initialRect, bounds, dpi > 0 ? dpi : 1),
  };
}

type ActiveInteraction =
  | {
      kind: "draw";
      startX: number;
      startY: number;
      prevBox: CssRegionBox | null;
    }
  | {
      kind: "move";
      startX: number;
      startY: number;
      origin: CssRegionBox;
    }
  | {
      kind: "resize";
      handle: RegionResizeHandle;
      startX: number;
      startY: number;
      origin: CssRegionBox;
    };

export function RegionOverlay(props: RegionOverlayProps) {
  const meta = readOverlayParams(props);
  const [box, setBox] = createSignal<CssRegionBox | null>(meta.initialBox);
  const [interaction, setInteraction] = createSignal<ActiveInteraction | null>(
    null,
  );
  let overlayRef: HTMLDivElement | undefined;

  const viewportSize = () => ({
    w: window.innerWidth || Math.round(meta.bounds.width / meta.dpiScale),
    h: window.innerHeight || Math.round(meta.bounds.height / meta.dpiScale),
  });

  const physicalRect = createMemo<RectPx | null>(() => {
    const b = box();
    if (!b) {
      return null;
    }
    return normalizeRegionSelection(
      b.left,
      b.top,
      b.left + b.width,
      b.top + b.height,
      meta.bounds,
      meta.dpiScale,
    );
  });

  const toolbarPos = createMemo(() => {
    const b = box();
    if (!b) {
      return null;
    }
    const vp = viewportSize();
    return computeRegionToolbarPosition(b, vp.w, vp.h);
  });

  const dimsPos = createMemo(() => {
    const b = box();
    if (!b) {
      return null;
    }
    const vp = viewportSize();
    return computeRegionDimsPosition(b, vp.w, vp.h);
  });

  const cancel = async () => {
    if (props.onComplete) {
      props.onComplete(null);
      return;
    }
    if (isTauriRuntime()) {
      await invokeCommand("cancel_region_selection").catch(() => {});
    }
  };

  const confirm = async (rect: RectPx | null) => {
    if (!rect) {
      return;
    }
    if (props.onComplete) {
      props.onComplete(rect);
      return;
    }
    if (isTauriRuntime()) {
      await invokeCommand("confirm_region_selection", { rectPx: rect }).catch(
        () => {},
      );
    }
  };

  onMount(() => {
    overlayRef?.focus();
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        void cancel();
      } else if (
        ev.key === "Enter" &&
        !(ev.target instanceof HTMLButtonElement)
      ) {
        const rect = physicalRect();
        if (rect) {
          ev.preventDefault();
          void confirm(rect);
        }
      } else {
        const vp = viewportSize();
        const nextBox = adjustRegionBoxByKey(box(), ev, vp.w, vp.h);
        if (nextBox) {
          ev.preventDefault();
          setBox(nextBox);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => window.removeEventListener("keydown", onKeyDown));
  });

  const beginCapture = (ev: PointerEvent) => {
    overlayRef?.setPointerCapture?.(ev.pointerId);
  };

  const onOverlayPointerDown = (ev: PointerEvent) => {
    if (ev.button !== 0) {
      return;
    }
    beginCapture(ev);
    const prevBox = box();
    setInteraction({
      kind: "draw",
      startX: ev.clientX,
      startY: ev.clientY,
      prevBox,
    });
    setBox({ left: ev.clientX, top: ev.clientY, width: 0, height: 0 });
  };

  const onSelectionPointerDown = (ev: PointerEvent) => {
    if (ev.button !== 0) {
      return;
    }
    const current = box();
    if (!current) {
      return;
    }
    ev.stopPropagation();
    beginCapture(ev);
    setInteraction({
      kind: "move",
      startX: ev.clientX,
      startY: ev.clientY,
      origin: current,
    });
  };

  const onHandlePointerDown = (
    handle: RegionResizeHandle,
    ev: PointerEvent,
  ) => {
    if (ev.button !== 0) {
      return;
    }
    const current = box();
    if (!current) {
      return;
    }
    ev.stopPropagation();
    beginCapture(ev);
    setInteraction({
      kind: "resize",
      handle,
      startX: ev.clientX,
      startY: ev.clientY,
      origin: current,
    });
  };

  const onPointerMove = (ev: PointerEvent) => {
    const active = interaction();
    if (!active) {
      return;
    }
    const vp = viewportSize();
    if (active.kind === "draw") {
      const left = Math.max(0, Math.min(active.startX, ev.clientX));
      const top = Math.max(0, Math.min(active.startY, ev.clientY));
      const right = Math.min(vp.w, Math.max(active.startX, ev.clientX));
      const bottom = Math.min(vp.h, Math.max(active.startY, ev.clientY));
      setBox({
        left,
        top,
        width: Math.max(0, right - left),
        height: Math.max(0, bottom - top),
      });
    } else if (active.kind === "move") {
      setBox(
        moveRegionBox(
          active.origin,
          ev.clientX - active.startX,
          ev.clientY - active.startY,
          vp.w,
          vp.h,
        ),
      );
    } else {
      setBox(
        resizeRegionBox(
          active.origin,
          active.handle,
          ev.clientX - active.startX,
          ev.clientY - active.startY,
          vp.w,
          vp.h,
        ),
      );
    }
  };

  const finishInteraction = () => {
    const active = interaction();
    if (!active) {
      return;
    }
    setInteraction(null);
    if (active.kind === "draw") {
      const rect = physicalRect();
      if (!rect) {
        setBox(active.prevBox);
        return;
      }
      const b = box();
      if (b) {
        const vp = viewportSize();
        setBox(clampRegionBox(b, vp.w, vp.h));
      }
    }
  };

  return (
    <div
      ref={overlayRef}
      tabIndex={-1}
      class="region-overlay"
      role="application"
      aria-label="Region selection overlay"
      onPointerDown={onOverlayPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={finishInteraction}
      onPointerCancel={finishInteraction}
    >
      <Show
        when={box()}
        fallback={<div class="region-overlay__scrim" aria-hidden="true" />}
      >
        {(b) => (
          <>
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: "0",
                right: "0",
                height: `${b().top}px`,
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: `${b().top + b().height}px`,
                right: "0",
                bottom: "0",
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: `${b().top}px`,
                width: `${b().left}px`,
                height: `${b().height}px`,
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: `${b().left + b().width}px`,
                top: `${b().top}px`,
                right: "0",
                height: `${b().height}px`,
              }}
              aria-hidden="true"
            />

            <div
              class="region-overlay__selection"
              style={{
                left: `${b().left}px`,
                top: `${b().top}px`,
                width: `${b().width}px`,
                height: `${b().height}px`,
              }}
              onPointerDown={onSelectionPointerDown}
            >
              <For each={RESIZE_HANDLES}>
                {(handle) => (
                  <div
                    aria-hidden="true"
                    data-handle={handle}
                    class={`region-overlay__handle region-overlay__handle--${handle}`}
                    onPointerDown={(e) => onHandlePointerDown(handle, e)}
                  />
                )}
              </For>
            </div>

            <Show when={physicalRect() && dimsPos()}>
              <div
                class="region-overlay__dims glass-surface tabular-nums"
                aria-live="polite"
                style={{
                  left: `${dimsPos()?.left ?? 0}px`,
                  top: `${dimsPos()?.top ?? 0}px`,
                }}
              >
                {physicalRect()?.width} &times; {physicalRect()?.height} px
              </div>
            </Show>

            <Show when={physicalRect() && toolbarPos()}>
              <div
                class="region-overlay__actions glass-surface"
                style={{
                  left: `${toolbarPos()?.left ?? 0}px`,
                  top: `${toolbarPos()?.top ?? 0}px`,
                }}
                onPointerDown={(e) => e.stopPropagation()}
              >
                <button
                  type="button"
                  class="region-overlay__confirm"
                  aria-label="Confirm region"
                  onClick={() => void confirm(physicalRect())}
                >
                  Confirm
                </button>
                <button
                  type="button"
                  class="region-overlay__action-cancel"
                  aria-label="Cancel region selection"
                  onClick={() => void cancel()}
                >
                  Cancel
                </button>
              </div>
            </Show>
          </>
        )}
      </Show>

      <div
        class="region-overlay__hint glass-surface"
        onPointerDown={(e) => e.stopPropagation()}
      >
        <span>
          Drag to select &middot; Arrows adjust &middot; Enter confirm
        </span>
        <span class="capture-bar__divider" aria-hidden="true" />
        <span class="tabular-nums">
          {meta.bounds.width} &times; {meta.bounds.height} px
          {Math.abs(meta.dpiScale - 1) > 0.01
            ? ` · ${Math.round(meta.dpiScale * 100)}%`
            : ""}
        </span>
        <span class="capture-bar__divider" aria-hidden="true" />
        <button
          type="button"
          class="region-overlay__cancel"
          onClick={() => void cancel()}
        >
          Esc to cancel
        </button>
      </div>
    </div>
  );
}
