import {
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onMount,
} from "solid-js";
import { invokeCommand, isTauriRuntime, listenEvent } from "../ipc";
import type { RecordingFolderSummary, TelemetryDebugSession } from "../ipc";
import {
  DEFAULT_OVERLAY_LAYERS,
  computeContainedViewport,
  createSyntheticMovingWindowDebugSession,
  drawTelemetryOverlay,
  formatTimecodeUs,
  sampleTelemetryAt,
} from "../telemetryDebugModel";
import type { OverlayLayerVisibility } from "../telemetryDebugModel";
import { PauseIcon, PlayIcon } from "./icons/Icons";

type VideoFrameCallbackVideo = HTMLVideoElement & {
  requestVideoFrameCallback?: (
    cb: (now: DOMHighResTimeStamp, meta: { mediaTime: number }) => void,
  ) => number;
  cancelVideoFrameCallback?: (handle: number) => void;
};

const PLAYBACK_RATES = [0.25, 0.5, 1] as const;

export function TelemetryDebugViewer() {
  const tauri = isTauriRuntime();

  const [recordings, setRecordings] = createSignal<
    Array<RecordingFolderSummary>
  >([]);
  const [session, setSession] = createSignal<TelemetryDebugSession | null>(
    null,
  );
  const [loading, setLoading] = createSignal(false);
  const [errorMsg, setErrorMsg] = createSignal<string | null>(null);

  const [currentTimeUs, setCurrentTimeUs] = createSignal(0);
  const [isPlaying, setIsPlaying] = createSignal(false);
  const [playbackRate, setPlaybackRate] = createSignal<number>(1);
  const [offsetMs, setOffsetMs] = createSignal(0);
  const [layers, setLayers] = createSignal<OverlayLayerVisibility>({
    ...DEFAULT_OVERLAY_LAYERS,
  });

  let stageRef: HTMLDivElement | undefined;
  let videoRef: VideoFrameCallbackVideo | undefined;
  let canvasRef: HTMLCanvasElement | undefined;
  let rafId: number | undefined;
  let vfcId: number | undefined;
  let lastSyntheticTickMs = 0;

  const sourceDimensions = createMemo(() => {
    const s = session();
    const w =
      s?.manifest.video?.width ??
      s?.manifest.target?.output_size_px.width ??
      1280;
    const h =
      s?.manifest.video?.height ??
      s?.manifest.target?.output_size_px.height ??
      720;
    return { width: Math.max(1, w), height: Math.max(1, h) };
  });

  const frameRate = createMemo(() =>
    Math.max(1, session()?.frame_rate_hint ?? 60),
  );
  const frameStepUs = createMemo(() => Math.round(1_000_000 / frameRate()));

  const durationUs = createMemo(() => {
    const s = session();
    if (!s) {
      return 0;
    }
    const segEnd = s.manifest.segments.reduce(
      (max, seg) => Math.max(max, seg.end_us),
      0,
    );
    return Math.max(s.timeline.duration_us, segEnd, 1);
  });

  const effectiveTimeUs = createMemo(() =>
    Math.max(0, currentTimeUs() + offsetMs() * 1000),
  );

  const snapshot = createMemo(() => {
    const s = session();
    if (!s) {
      return null;
    }
    return sampleTelemetryAt(
      s.timeline,
      s.manifest,
      effectiveTimeUs(),
      frameRate(),
    );
  });

  const currentFrameIndex = createMemo(() =>
    Math.round(currentTimeUs() / Math.max(1, frameStepUs())),
  );

  const loadFolder = async (folder: string) => {
    setLoading(true);
    setErrorMsg(null);
    setIsPlaying(false);
    setCurrentTimeUs(0);
    setOffsetMs(0);

    try {
      const loaded = await invokeCommand<TelemetryDebugSession>(
        "load_telemetry_debug_session",
        { folder },
      );
      setSession(loaded);
    } catch (error) {
      setErrorMsg(String(error));
    } finally {
      setLoading(false);
    }
  };

  const refreshRecordingsList = async (initialFolder?: string | null) => {
    if (!tauri) {
      const demo = createSyntheticMovingWindowDebugSession();
      setSession(demo);
      setRecordings([
        {
          folder: demo.folder,
          name: "moving-window-demo (synthetic)",
          active_duration_ms: Math.round(demo.timeline.duration_us / 1000),
          has_video: false,
          has_telemetry: true,
          target_kind: "window",
          width: 1280,
          height: 720,
        },
      ]);
      setCurrentTimeUs(2_100_000);
      return;
    }

    try {
      const list =
        await invokeCommand<Array<RecordingFolderSummary>>("list_recordings");
      setRecordings(list);
      const target = initialFolder?.trim() || list[0]?.folder;
      if (target) {
        await loadFolder(target);
      }
    } catch (error) {
      setErrorMsg(String(error));
    }
  };

  const renderOverlayFrame = () => {
    const canvas = canvasRef;
    const stage = stageRef;
    const snap = snapshot();
    const s = session();
    if (!canvas || !stage || !snap || !s) {
      return;
    }

    const rect = stage.getBoundingClientRect();
    const cssW = Math.max(1, Math.floor(rect.width));
    const cssH = Math.max(1, Math.floor(rect.height));
    const dpr = Math.max(1, window.devicePixelRatio || 1);

    const targetPxW = Math.round(cssW * dpr);
    const targetPxH = Math.round(cssH * dpr);
    if (canvas.width !== targetPxW || canvas.height !== targetPxH) {
      canvas.width = targetPxW;
      canvas.height = targetPxH;
    }

    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssW, cssH);

    const dims = sourceDimensions();
    const videoW =
      videoRef && videoRef.videoWidth > 0 ? videoRef.videoWidth : dims.width;
    const videoH =
      videoRef && videoRef.videoHeight > 0 ? videoRef.videoHeight : dims.height;
    const viewport = computeContainedViewport(cssW, cssH, videoW, videoH);

    drawTelemetryOverlay(ctx, viewport, snap, layers(), !s.media_url);
  };

  const seekToUs = (nextUs: number) => {
    const clamped = Math.max(0, Math.min(durationUs(), Math.round(nextUs)));
    setCurrentTimeUs(clamped);
    if (videoRef && session()?.media_url) {
      videoRef.currentTime = clamped / 1_000_000;
    }
  };

  const stepFrames = (delta: number) => {
    setIsPlaying(false);
    if (videoRef && !videoRef.paused) {
      videoRef.pause();
    }
    seekToUs(currentTimeUs() + delta * frameStepUs());
  };

  const togglePlay = () => {
    const s = session();
    if (!s) {
      return;
    }
    if (s.media_url && videoRef) {
      if (videoRef.paused) {
        videoRef.playbackRate = playbackRate();
        void videoRef.play();
        setIsPlaying(true);
      } else {
        videoRef.pause();
        setIsPlaying(false);
      }
      return;
    }
    lastSyntheticTickMs = performance.now();
    setIsPlaying((prev) => !prev);
  };

  const toggleLayer = (key: keyof OverlayLayerVisibility) => {
    setLayers((curr) => ({ ...curr, [key]: !curr[key] }));
  };

  const stopLoops = () => {
    if (rafId !== undefined) {
      cancelAnimationFrame(rafId);
      rafId = undefined;
    }
    if (vfcId !== undefined && videoRef?.cancelVideoFrameCallback) {
      videoRef.cancelVideoFrameCallback(vfcId);
      vfcId = undefined;
    }
  };

  createEffect(() => {
    snapshot();
    layers();
    session();
    renderOverlayFrame();
  });

  createEffect(() => {
    const rate = playbackRate();
    if (videoRef) {
      videoRef.playbackRate = rate;
    }
  });

  createEffect(() => {
    stopLoops();
    const s = session();
    const playing = isPlaying();
    if (!s) {
      return;
    }

    if (s.media_url && videoRef) {
      const video = videoRef;
      if (video.requestVideoFrameCallback) {
        const onFrame = (
          _now: DOMHighResTimeStamp,
          meta: { mediaTime: number },
        ) => {
          setCurrentTimeUs(Math.round(meta.mediaTime * 1_000_000));
          if (video.requestVideoFrameCallback) {
            vfcId = video.requestVideoFrameCallback(onFrame);
          }
        };
        vfcId = video.requestVideoFrameCallback(onFrame);
      } else if (playing) {
        const tick = () => {
          setCurrentTimeUs(Math.round(video.currentTime * 1_000_000));
          if (!video.paused) {
            rafId = requestAnimationFrame(tick);
          }
        };
        rafId = requestAnimationFrame(tick);
      }
      return;
    }

    if (playing) {
      lastSyntheticTickMs = performance.now();
      const tick = (now: number) => {
        const dtMs = Math.max(0, now - lastSyntheticTickMs);
        lastSyntheticTickMs = now;
        const next = currentTimeUs() + dtMs * 1000 * playbackRate();
        if (next >= durationUs()) {
          setCurrentTimeUs(0);
        } else {
          setCurrentTimeUs(Math.round(next));
        }
        rafId = requestAnimationFrame(tick);
      };
      rafId = requestAnimationFrame(tick);
    }
  });

  onMount(() => {
    const params = new URLSearchParams(window.location.search);
    const initialFolder = params.get("folder");
    void refreshRecordingsList(initialFolder);

    const unlisteners: Array<() => void> = [];
    if (tauri) {
      void listenEvent<string>(
        "recorder://debug-viewer-open-folder",
        (path) => {
          void invokeCommand<Array<RecordingFolderSummary>>("list_recordings")
            .then((list) => setRecordings(list))
            .catch(() => {});
          void loadFolder(path);
        },
      ).then((fn) => {
        unlisteners.push(fn);
      });

      void listenEvent("recorder://recording-completed", () => {
        void invokeCommand<Array<RecordingFolderSummary>>("list_recordings")
          .then((list) => setRecordings(list))
          .catch(() => {});
      }).then((fn) => {
        unlisteners.push(fn);
      });
    }

    const observer =
      typeof ResizeObserver !== "undefined" && stageRef
        ? new ResizeObserver(() => renderOverlayFrame())
        : undefined;
    if (observer && stageRef) {
      observer.observe(stageRef);
    }

    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "SELECT" || tag === "INPUT" || tag === "TEXTAREA") {
        return;
      }
      if (e.code === "Space") {
        if (
          tag === "BUTTON" ||
          tag === "A" ||
          target?.getAttribute("role") === "button"
        ) {
          return;
        }
        e.preventDefault();
        togglePlay();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        stepFrames(-1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        stepFrames(1);
      }
    };
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      stopLoops();
      observer?.disconnect();
      for (const fn of unlisteners) {
        fn();
      }
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  return (
    <main class="debug-viewer">
      <header class="debug-viewer__header glass-surface">
        <div class="debug-viewer__title-group">
          <h1 class="debug-viewer__title">Telemetry Debug Viewer</h1>
          <Show when={recordings().length > 0}>
            <select
              class="debug-viewer__select"
              aria-label="Select recording"
              value={session()?.folder ?? ""}
              onChange={(e) => {
                const folder = e.currentTarget.value;
                if (folder && tauri) {
                  void loadFolder(folder);
                }
              }}
            >
              <For each={recordings()}>
                {(rec) => (
                  <option value={rec.folder}>
                    {rec.name} ({rec.width}×{rec.height}
                    {rec.target_kind ? ` · ${rec.target_kind}` : ""})
                  </option>
                )}
              </For>
            </select>
          </Show>
        </div>

        <fieldset
          class="debug-viewer__layers"
          aria-label="Telemetry overlay layers"
        >
          <For
            each={
              [
                ["cursor", "Cursor"],
                ["clicks", "Clicks"],
                ["windowBounds", "Window"],
                ["focusRect", "Focus"],
                ["caretRect", "Caret"],
              ] as const
            }
          >
            {([key, label]) => (
              <button
                type="button"
                class="bar-chip"
                aria-pressed={layers()[key]}
                onClick={() => toggleLayer(key)}
              >
                {label}
              </button>
            )}
          </For>
        </fieldset>
      </header>

      <Show when={errorMsg()}>
        {(err) => (
          <div
            class="notice-row glass-surface notice-row--critical"
            role="alert"
          >
            <span>{err()}</span>
          </div>
        )}
      </Show>

      <section
        class="debug-viewer__stage"
        ref={stageRef}
        aria-label="Recorded video with raw telemetry overlay"
      >
        <Show
          when={session()}
          fallback={
            <p class="debug-viewer__empty">
              {loading()
                ? "Loading recording and telemetry..."
                : "No saved recording found yet. Record a clip to inspect raw telemetry alignment."}
            </p>
          }
        >
          {(s) => (
            <>
              <Show when={s().media_url}>
                {(url) => (
                  <video
                    ref={(el) => {
                      videoRef = el;
                    }}
                    class="debug-viewer__video"
                    src={url()}
                    preload="auto"
                    muted
                    playsinline
                    onLoadedMetadata={() => renderOverlayFrame()}
                    onTimeUpdate={(e) => {
                      if (!videoRef?.requestVideoFrameCallback) {
                        setCurrentTimeUs(
                          Math.round(e.currentTarget.currentTime * 1_000_000),
                        );
                      }
                    }}
                    onPlay={() => setIsPlaying(true)}
                    onPause={() => setIsPlaying(false)}
                    onEnded={() => setIsPlaying(false)}
                  />
                )}
              </Show>
              <canvas
                ref={canvasRef}
                class="debug-viewer__canvas"
                aria-label="Raw telemetry overlay canvas"
              />
            </>
          )}
        </Show>
      </section>

      <Show when={session()}>
        {(s) => (
          <footer class="debug-viewer__controls glass-surface">
            <div class="debug-viewer__transport">
              <button
                type="button"
                class="bar-chip"
                onClick={togglePlay}
                aria-label={isPlaying() ? "Pause playback" : "Play playback"}
              >
                <Show
                  when={isPlaying()}
                  fallback={<PlayIcon size={20} active={false} />}
                >
                  <PauseIcon size={20} active />
                </Show>
                <span>{isPlaying() ? "Pause" : "Play"}</span>
              </button>
              <button
                type="button"
                class="bar-chip tabular-nums"
                onClick={() => stepFrames(-1)}
                title="Step backward 1 frame (Left Arrow)"
              >
                -1f
              </button>
              <button
                type="button"
                class="bar-chip tabular-nums"
                onClick={() => stepFrames(1)}
                title="Step forward 1 frame (Right Arrow)"
              >
                +1f
              </button>

              <input
                type="range"
                class="debug-viewer__scrubber"
                aria-label="Timeline position"
                min={0}
                max={durationUs()}
                step={Math.max(1000, Math.round(frameStepUs() / 2))}
                value={currentTimeUs()}
                onInput={(e) => seekToUs(Number(e.currentTarget.value))}
              />

              <span class="debug-viewer__time tabular-nums">
                {formatTimecodeUs(currentTimeUs())} /{" "}
                {formatTimecodeUs(durationUs())} &middot; f{currentFrameIndex()}
              </span>

              <fieldset
                class="debug-viewer__rate-group"
                aria-label="Playback speed"
              >
                <For each={PLAYBACK_RATES}>
                  {(rate) => (
                    <button
                      type="button"
                      class={
                        playbackRate() === rate
                          ? "bar-chip bar-chip--active tabular-nums"
                          : "bar-chip tabular-nums"
                      }
                      aria-pressed={playbackRate() === rate}
                      onClick={() => setPlaybackRate(rate)}
                    >
                      {rate}x
                    </button>
                  )}
                </For>
              </fieldset>
            </div>

            <div class="debug-viewer__metrics tabular-nums">
              <span>
                target: {s().manifest.target?.kind ?? "unknown"}{" "}
                {sourceDimensions().width}×{sourceDimensions().height} @{" "}
                {Math.round(frameRate())} Hz
              </span>
              <span class="debug-stats__sep" aria-hidden="true">
                &middot;
              </span>
              <span>
                moves: {s().timeline.move_t_us.length.toLocaleString()} &middot;
                clicks: {s().timeline.derived_gestures.length} &middot; windows:{" "}
                {s().timeline.window_bounds.length} &middot; focus:{" "}
                {s().timeline.focus_rects.length} &middot; caret:{" "}
                {s().timeline.caret_rects.length}
              </span>
              <Show when={snapshot()}>
                {(snap) => (
                  <>
                    <span class="debug-stats__sep" aria-hidden="true">
                      &middot;
                    </span>
                    <span>
                      cursor cap:{" "}
                      {snap().cursorCapture
                        ? `(${Math.round(snap().cursorCapture?.x ?? 0)}, ${Math.round(snap().cursorCapture?.y ?? 0)})`
                        : "-"}
                    </span>
                    <span class="debug-stats__sep" aria-hidden="true">
                      &middot;
                    </span>
                    <span>
                      origin: ({Math.round(snap().captureOrigin.x)},{" "}
                      {Math.round(snap().captureOrigin.y)})
                      {snap().originInterpolated ? " interp" : ""}
                    </span>
                    <span class="debug-stats__sep" aria-hidden="true">
                      &middot;
                    </span>
                    <span
                      class={
                        (snap().cursorLagFrames ?? 0) > 1
                          ? "debug-stats__item--warn"
                          : ""
                      }
                    >
                      sample Δ:{" "}
                      {snap().cursorLagUs !== null
                        ? `${((snap().cursorLagUs ?? 0) / 1000).toFixed(1)} ms (${(snap().cursorLagFrames ?? 0).toFixed(2)} f)`
                        : "-"}
                    </span>
                    <span class="debug-stats__sep" aria-hidden="true">
                      &middot;
                    </span>
                    <span
                      class={
                        snap().hookGapCount > 0 ? "debug-stats__item--warn" : ""
                      }
                    >
                      hook gaps: {snap().hookGapCount}
                    </span>
                  </>
                )}
              </Show>
            </div>
          </footer>
        )}
      </Show>
    </main>
  );
}
