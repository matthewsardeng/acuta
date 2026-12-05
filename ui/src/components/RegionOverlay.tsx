import { Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { type RectPx, invokeCommand, isTauriRuntime } from "../ipc";
import {
  adjustRegionBoxByKey,
  normalizeRegionSelection,
} from "../recordingModel";

export interface RegionOverlayProps {
  displayBounds?: RectPx;
  dpiScale?: number;
  onComplete?: (rect: RectPx | null) => void;
}

function readOverlayParams(props: RegionOverlayProps): {
  bounds: RectPx;
  dpiScale: number;
} {
  if (props.displayBounds) {
    return {
      bounds: props.displayBounds,
      dpiScale: props.dpiScale ?? window.devicePixelRatio ?? 1,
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
  const dpi =
    Number.parseFloat(params.get("dpi") ?? "") || window.devicePixelRatio || 1;
  return {
    bounds: { x, y, width: w, height: h },
    dpiScale: dpi > 0 ? dpi : 1,
  };
}

export function RegionOverlay(props: RegionOverlayProps) {
  const meta = readOverlayParams(props);
  const [dragStart, setDragStart] = createSignal<{
    x: number;
    y: number;
  } | null>(null);
  const [dragEnd, setDragEnd] = createSignal<{ x: number; y: number } | null>(
    null,
  );
  const [dragging, setDragging] = createSignal(false);
  let overlayRef: HTMLDivElement | undefined;

  const cssBox = createMemo(() => {
    const a = dragStart();
    const b = dragEnd();
    if (!a || !b) return null;
    const left = Math.min(a.x, b.x);
    const top = Math.min(a.y, b.y);
    const width = Math.abs(b.x - a.x);
    const height = Math.abs(b.y - a.y);
    return { left, top, width, height };
  });

  const physicalRect = createMemo<RectPx | null>(() => {
    const a = dragStart();
    const b = dragEnd();
    if (!a || !b) return null;
    return normalizeRegionSelection(
      a.x,
      a.y,
      b.x,
      b.y,
      meta.bounds,
      meta.dpiScale,
    );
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
    if (!rect) return;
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
        const nextBox = adjustRegionBoxByKey(
          cssBox(),
          ev,
          window.innerWidth || Math.round(meta.bounds.width / meta.dpiScale),
          window.innerHeight || Math.round(meta.bounds.height / meta.dpiScale),
        );
        if (nextBox) {
          ev.preventDefault();
          setDragStart({ x: nextBox.left, y: nextBox.top });
          setDragEnd({
            x: nextBox.left + nextBox.width,
            y: nextBox.top + nextBox.height,
          });
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => window.removeEventListener("keydown", onKeyDown));
  });

  const onPointerDown = (ev: PointerEvent) => {
    if (ev.button !== 0) return;
    const target = ev.currentTarget as HTMLElement;
    target.setPointerCapture?.(ev.pointerId);
    setDragStart({ x: ev.clientX, y: ev.clientY });
    setDragEnd({ x: ev.clientX, y: ev.clientY });
    setDragging(true);
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (!dragging()) return;
    setDragEnd({ x: ev.clientX, y: ev.clientY });
  };

  const onPointerUp = (ev: PointerEvent) => {
    if (!dragging()) return;
    setDragging(false);
    setDragEnd({ x: ev.clientX, y: ev.clientY });
    const rect = normalizeRegionSelection(
      dragStart()?.x ?? ev.clientX,
      dragStart()?.y ?? ev.clientY,
      ev.clientX,
      ev.clientY,
      meta.bounds,
      meta.dpiScale,
    );
    if (rect && rect.width >= 32 && rect.height >= 32) {
      void confirm(rect);
    }
  };

  return (
    <div
      ref={overlayRef}
      tabIndex={-1}
      class="region-overlay"
      role="application"
      aria-label="Region selection overlay"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
    >
      <Show
        when={cssBox()}
        fallback={<div class="region-overlay__scrim" aria-hidden="true" />}
      >
        {(box) => (
          <>
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: "0",
                right: "0",
                height: `${box().top}px`,
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: `${box().top + box().height}px`,
                right: "0",
                bottom: "0",
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: "0",
                top: `${box().top}px`,
                width: `${box().left}px`,
                height: `${box().height}px`,
              }}
              aria-hidden="true"
            />
            <div
              class="region-overlay__pane"
              style={{
                left: `${box().left + box().width}px`,
                top: `${box().top}px`,
                right: "0",
                height: `${box().height}px`,
              }}
              aria-hidden="true"
            />

            <div
              class="region-overlay__selection"
              style={{
                left: `${box().left}px`,
                top: `${box().top}px`,
                width: `${box().width}px`,
                height: `${box().height}px`,
              }}
            >
              <Show when={physicalRect()}>
                {(rect) => (
                  <div
                    class="region-overlay__dims glass-surface tabular-nums"
                    aria-live="polite"
                  >
                    {rect().width} &times; {rect().height} px
                  </div>
                )}
              </Show>
            </div>
          </>
        )}
      </Show>

      <div class="region-overlay__hint glass-surface">
        <span>
          Drag or Arrow keys to select &middot; Alt+Arrows resize &middot; Enter
          confirm
        </span>
        <span class="capture-bar__divider" aria-hidden="true" />
        <span class="tabular-nums">
          {meta.bounds.width} &times; {meta.bounds.height} px display
        </span>
        <span class="capture-bar__divider" aria-hidden="true" />
        <button
          type="button"
          class="region-overlay__cancel"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => void cancel()}
        >
          Esc to cancel
        </button>
      </div>
    </div>
  );
}
