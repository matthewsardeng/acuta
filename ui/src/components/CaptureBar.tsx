import {
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onMount,
} from "solid-js";
import {
  type AppSettings,
  type CaptureSourcesSnapshot,
  type CompletedRecording,
  type DisplayInfo,
  type EncoderProfileSummary,
  type FirstRunGuidance,
  PREVIEW_FALLBACK_SOURCES,
  type PreflightReport,
  type RecordingStatusPayload,
  type RectPx,
  type SettingsResponse,
  type StartTargetRequest,
  type UpdateCheckResult,
  type WindowInfo,
  invokeCommand,
  isTauriRuntime,
  listenEvent,
} from "../ipc";
import {
  buildFpsOptions,
  formatBytes,
  formatElapsedMs,
  formatHz,
  keyboardEventToHotkey,
  nextCountdown,
  rateToHz,
} from "../recordingModel";
import { formatLosslessZoom } from "../zoom";
import { RecordingPill } from "./RecordingPill";
import { RegionOverlay } from "./RegionOverlay";
import {
  DisplayIcon,
  MicIcon,
  RecordIcon,
  RegionIcon,
  SpeakerIcon,
  WindowIcon,
} from "./icons/Icons";

type TargetKind = "display" | "window" | "region";
type ActivePopover = "none" | "display" | "window" | "fps";

export function CaptureBar() {
  const tauri = isTauriRuntime();

  const [sources, setSources] = createSignal<CaptureSourcesSnapshot>(
    PREVIEW_FALLBACK_SOURCES,
  );
  const [targetKind, setTargetKind] = createSignal<TargetKind>("display");
  const [selectedDisplayId, setSelectedDisplayId] = createSignal<string>(
    PREVIEW_FALLBACK_SOURCES.displays[0].id,
  );
  const [selectedWindowHwnd, setSelectedWindowHwnd] = createSignal<
    number | null
  >(PREVIEW_FALLBACK_SOURCES.windows[0]?.hwnd ?? null);
  const [selectedRegion, setSelectedRegion] = createSignal<RectPx | null>(null);

  const [micEnabled, setMicEnabled] = createSignal(true);
  const [systemEnabled, setSystemEnabled] = createSignal(true);
  const [fpsCap, setFpsCap] = createSignal<number | null>(null);

  const [settings, setSettings] = createSignal<AppSettings>({
    global_hotkey: "Ctrl+Shift+R",
    countdown_seconds: 0,
    recordings_dir: "",
    show_debug_stats: false,
    first_run_completed: !tauri,
  });
  const [firstRunGuidance, setFirstRunGuidance] =
    createSignal<FirstRunGuidance | null>(null);
  const [updateNotice, setUpdateNotice] = createSignal<string | null>(null);
  const [hotkeyError, setHotkeyError] = createSignal<string | null>(null);
  const [editingHotkey, setEditingHotkey] = createSignal(false);

  const [encoderProfile, setEncoderProfile] =
    createSignal<EncoderProfileSummary | null>(null);
  const [preflight, setPreflight] = createSignal<PreflightReport | null>(null);
  const [activePopover, setActivePopover] = createSignal<ActivePopover>("none");
  const [countdownRemaining, setCountdownRemaining] = createSignal<
    number | null
  >(null);
  const [errorMsg, setErrorMsg] = createSignal<string | null>(null);
  const [lastCompleted, setLastCompleted] =
    createSignal<CompletedRecording | null>(null);
  const [starting, setStarting] = createSignal(false);

  const [previewOverlayOpen, setPreviewOverlayOpen] = createSignal(false);
  const [previewRecording, setPreviewRecording] =
    createSignal<RecordingStatusPayload | null>(null);
  let previewTimerId: ReturnType<typeof setInterval> | undefined;
  let countdownTimerId: ReturnType<typeof setInterval> | undefined;
  let displayBtnRef: HTMLButtonElement | undefined;
  let windowBtnRef: HTMLButtonElement | undefined;
  let regionBtnRef: HTMLButtonElement | undefined;
  let fpsBtnRef: HTMLButtonElement | undefined;
  let recordBtnRef: HTMLButtonElement | undefined;
  let popoverRef: HTMLElement | undefined;

  const closePopover = (restoreFocus: boolean) => {
    const prev = activePopover();
    if (prev === "none") return;
    setActivePopover("none");
    if (!restoreFocus) return;
    const trigger =
      prev === "display"
        ? displayBtnRef
        : prev === "window"
          ? windowBtnRef
          : fpsBtnRef;
    queueMicrotask(() => trigger?.focus());
  };

  const onPopoverKeyDown = (ev: KeyboardEvent) => {
    if (
      ev.key !== "ArrowDown" &&
      ev.key !== "ArrowUp" &&
      ev.key !== "Home" &&
      ev.key !== "End"
    ) {
      return;
    }
    const items = Array.from(
      popoverRef?.querySelectorAll<HTMLButtonElement>(
        ".popover-item:not(:disabled)",
      ) ?? [],
    );
    if (items.length === 0) return;
    ev.preventDefault();
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    if (ev.key === "Home") {
      items[0].focus();
    } else if (ev.key === "End") {
      items[items.length - 1].focus();
    } else if (ev.key === "ArrowDown") {
      items[(idx + 1 + items.length) % items.length].focus();
    } else {
      items[(idx - 1 + items.length) % items.length].focus();
    }
  };

  const selectedDisplay = createMemo<DisplayInfo | undefined>(() => {
    const list = sources().displays;
    return list.find((d) => d.id === selectedDisplayId()) ?? list[0];
  });

  const selectedWindow = createMemo<WindowInfo | undefined>(() => {
    const hwnd = selectedWindowHwnd();
    const list = sources().windows;
    return list.find((w) => w.hwnd === hwnd) ?? list[0];
  });

  const nativeHz = createMemo<number>(() => {
    const d = selectedDisplay();
    return d ? rateToHz(d.refresh_hz) : 60;
  });

  const fpsOptions = createMemo(() => buildFpsOptions(selectedDisplay()));

  const activeDimensions = createMemo<{ width: number; height: number }>(() => {
    const kind = targetKind();
    if (kind === "window") {
      const w = selectedWindow();
      if (w) return { width: w.bounds_px.width, height: w.bounds_px.height };
    } else if (kind === "region") {
      const r = selectedRegion();
      if (r) return { width: r.width, height: r.height };
    }
    const d = selectedDisplay();
    return d
      ? { width: d.bounds_px.width, height: d.bounds_px.height }
      : { width: 1920, height: 1080 };
  });

  const currentTargetRequest = createMemo<StartTargetRequest | null>(() => {
    const kind = targetKind();
    if (kind === "display") {
      const d = selectedDisplay();
      return d ? { kind: "display", display_id: d.id } : null;
    }
    if (kind === "window") {
      const w = selectedWindow();
      return w ? { kind: "window", hwnd: w.hwnd } : null;
    }
    const r = selectedRegion();
    return r ? { kind: "region", rect_px: r } : null;
  });

  const refreshSources = async () => {
    if (!tauri) return;
    try {
      const snap = await invokeCommand<CaptureSourcesSnapshot>(
        "list_capture_sources",
      );
      setSources(snap);
      if (
        snap.displays.length > 0 &&
        !snap.displays.some((d) => d.id === selectedDisplayId())
      ) {
        setSelectedDisplayId(snap.displays[0].id);
      }
      if (
        snap.windows.length > 0 &&
        !snap.windows.some((w) => w.hwnd === selectedWindowHwnd())
      ) {
        setSelectedWindowHwnd(snap.windows[0].hwnd);
      }
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const refreshPreflight = async () => {
    if (!tauri) return;
    const target = currentTargetRequest();
    if (!target) {
      setPreflight(null);
      return;
    }
    try {
      const report = await invokeCommand<PreflightReport>("check_preflight", {
        req: {
          target,
          fps_cap: fpsCap(),
          record_mic: micEnabled(),
          record_system: systemEnabled(),
          quality_mode: "standard",
        },
      });
      setPreflight(report);
    } catch {}
  };

  const cancelCountdown = () => {
    if (countdownTimerId !== undefined) {
      clearInterval(countdownTimerId);
      countdownTimerId = undefined;
    }
    setCountdownRemaining(null);
  };

  const executeStartRecording = async () => {
    const target = currentTargetRequest();
    if (!target) {
      if (targetKind() === "region") {
        void launchRegionOverlay();
      }
      return;
    }
    setErrorMsg(null);
    setActivePopover("none");

    if (!tauri) {
      const targetFps = fpsCap() ?? nativeHz();
      setPreviewRecording({
        phase: "recording",
        elapsed_ms: 0,
        segment_count: 1,
        diagnostics: {
          delivered_fps: targetFps,
          target_fps: targetFps,
          encode_latency_ms: 1.6,
          avg_encode_latency_ms: 1.6,
          p95_encode_latency_ms: 2.3,
          max_encode_latency_ms: 2.8,
          frames_received: 0,
          frames_encoded: 0,
          capture_dropped_frames: 0,
          encoder_dropped_frames: 0,
          total_dropped_frames: 0,
          fragments_flushed: 0,
          bytes_written: 0,
          backend: "hevc_nvenc",
          zero_copy_d3d11: true,
        },
      });
      previewTimerId = setInterval(() => {
        setPreviewRecording((curr) => {
          if (!curr || curr.phase !== "recording") return curr;
          const elapsed_ms = curr.elapsed_ms + 250;
          const prev = curr.diagnostics;
          const stepFrames = Math.max(1, Math.round(targetFps * 0.25));
          const encoded = (prev?.frames_encoded ?? 0) + stepFrames;
          return {
            ...curr,
            elapsed_ms,
            diagnostics: prev
              ? {
                  ...prev,
                  frames_received: encoded,
                  frames_encoded: encoded,
                  fragments_flushed: Math.floor(elapsed_ms / 500),
                }
              : prev,
          };
        });
      }, 250);
      return;
    }

    setStarting(true);
    try {
      await invokeCommand("start_recording", {
        req: {
          target,
          fps_cap: fpsCap(),
          record_mic: micEnabled(),
          record_system: systemEnabled(),
          quality_mode: "standard",
        },
      });
      setLastCompleted(null);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setStarting(false);
    }
  };

  const triggerRecord = () => {
    if (starting() || preflight()?.can_start === false) return;
    if (countdownRemaining() !== null) {
      cancelCountdown();
      return;
    }
    if (targetKind() === "region" && !selectedRegion()) {
      void launchRegionOverlay();
      return;
    }

    const secs = settings().countdown_seconds;
    if (secs <= 0) {
      void executeStartRecording();
      return;
    }

    setActivePopover("none");
    setCountdownRemaining(secs);
    countdownTimerId = setInterval(() => {
      const next = (countdownRemaining() ?? 1) - 1;
      if (next <= 0) {
        cancelCountdown();
        void executeStartRecording();
      } else {
        setCountdownRemaining(next);
      }
    }, 1000);
  };

  const launchRegionOverlay = async () => {
    setTargetKind("region");
    setActivePopover("none");
    if (!tauri) {
      setPreviewOverlayOpen(true);
      return;
    }
    try {
      await invokeCommand("open_region_overlay", {
        displayId: selectedDisplay()?.id ?? null,
      });
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const saveSettings = async (next: AppSettings) => {
    setSettings(next);
    if (!tauri) return;
    try {
      const resp = await invokeCommand<SettingsResponse>("update_settings", {
        next,
      });
      setSettings(resp.settings);
      setHotkeyError(resp.hotkey_error ?? null);
    } catch (err) {
      setHotkeyError(String(err));
    }
  };

  const cycleCountdown = () => {
    const curr = settings();
    void saveSettings({
      ...curr,
      countdown_seconds: nextCountdown(curr.countdown_seconds),
    });
  };

  const openRecordingFolder = async (folder: string) => {
    if (!tauri) return;
    await invokeCommand("reveal_recording_folder", { path: folder }).catch(
      (err) => setErrorMsg(String(err)),
    );
  };

  const openDebugViewer = async (folder?: string) => {
    if (!tauri) {
      window.open("/?view=debug-viewer", "_blank", "noopener");
      return;
    }
    await invokeCommand("open_telemetry_debug_viewer", {
      folder: folder ?? null,
    }).catch((err) => setErrorMsg(String(err)));
  };

  const openEditor = async (folder?: string) => {
    if (!tauri) {
      window.open("/?view=editor", "_blank", "noopener");
      return;
    }
    await invokeCommand("open_editor_window", {
      recordingFolder: folder ?? null,
    }).catch((err) => setErrorMsg(String(err)));
  };

  createEffect(() => {
    if (activePopover() === "none") return;
    queueMicrotask(() => {
      const target =
        popoverRef?.querySelector<HTMLButtonElement>(
          '.popover-item[aria-pressed="true"]',
        ) ?? popoverRef?.querySelector<HTMLButtonElement>(".popover-item");
      target?.focus();
    });
  });

  createEffect(() => {
    void targetKind();
    void selectedDisplayId();
    void selectedWindowHwnd();
    void selectedRegion();
    void fpsCap();
    void micEnabled();
    void systemEnabled();
    void encoderProfile();
    void refreshPreflight();
  });

  onMount(() => {
    if (tauri) {
      void refreshSources();
      void invokeCommand<SettingsResponse>("get_settings")
        .then((res) => {
          setSettings(res.settings);
          setHotkeyError(res.hotkey_error ?? null);
        })
        .catch(() => {});
      void invokeCommand<EncoderProfileSummary>("get_encoder_profile")
        .then((p) => setEncoderProfile(p))
        .catch(() => {});
      void invokeCommand<FirstRunGuidance>("get_first_run_guidance")
        .then((g) => setFirstRunGuidance(g))
        .catch(() => {});

      const unlisteners: Array<() => void> = [];
      void listenEvent<RectPx | null>("recorder://region-selected", (rect) => {
        if (rect) {
          setSelectedRegion(rect);
          setTargetKind("region");
        }
      }).then((fn) => unlisteners.push(fn));

      void listenEvent<CompletedRecording>(
        "recorder://recording-completed",
        (completed) => {
          setLastCompleted(completed);
          void refreshPreflight();
        },
      ).then((fn) => unlisteners.push(fn));

      void listenEvent("recorder://encoder-profile-ready", () => {
        void invokeCommand<EncoderProfileSummary>("get_encoder_profile")
          .then((p) => setEncoderProfile(p))
          .catch(() => {});
      }).then((fn) => unlisteners.push(fn));

      void listenEvent<boolean>("recorder://debug-stats-changed", (visible) => {
        setSettings((curr) => ({
          ...curr,
          show_debug_stats: Boolean(visible),
        }));
      }).then((fn) => unlisteners.push(fn));

      void listenEvent("recorder://toggle-debug-stats", () => {
        const next = !settings().show_debug_stats;
        void invokeCommand<boolean>("set_debug_stats_overlay", {
          visible: next,
        })
          .then((v) =>
            setSettings((curr) => ({ ...curr, show_debug_stats: Boolean(v) })),
          )
          .catch(() => {});
      }).then((fn) => unlisteners.push(fn));

      void listenEvent("recorder://hotkey-toggle", async () => {
        const st = await invokeCommand<RecordingStatusPayload>(
          "get_recording_status",
        ).catch(() => null);
        if (!st || st.phase === "idle") {
          triggerRecord();
        } else {
          await invokeCommand("stop_recording").catch(() => {});
        }
      }).then((fn) => unlisteners.push(fn));

      void listenEvent("recorder://check-updates", async () => {
        try {
          const res =
            await invokeCommand<UpdateCheckResult>("check_for_updates");
          setUpdateNotice(res.message);
        } catch (err) {
          setErrorMsg(String(err));
        }
      }).then((fn) => unlisteners.push(fn));

      onCleanup(() => {
        for (const unlisten of unlisteners) unlisten();
      });
    }

    const onKeyDown = (ev: KeyboardEvent) => {
      if (editingHotkey()) {
        ev.preventDefault();
        if (ev.key === "Escape") {
          setEditingHotkey(false);
          return;
        }
        const parsed = keyboardEventToHotkey(ev);
        if (parsed) {
          setEditingHotkey(false);
          void saveSettings({ ...settings(), global_hotkey: parsed });
        }
        return;
      }
      if (ev.key === "Escape") {
        if (countdownRemaining() !== null) {
          cancelCountdown();
        } else if (activePopover() !== "none") {
          closePopover(true);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => {
      window.removeEventListener("keydown", onKeyDown);
      cancelCountdown();
      if (previewTimerId !== undefined) clearInterval(previewTimerId);
    });
  });

  const throughputWarning = createMemo(
    () => preflight()?.throughput && !preflight()?.throughput?.sustainable,
  );

  const displayedFpsLabel = createMemo(() => {
    const cap = fpsCap();
    return cap !== null ? formatHz(cap) : formatHz(nativeHz());
  });

  return (
    <main class="shell">
      <h1 class="sr-only">Recorder Capture Bar</h1>
      <Show when={previewOverlayOpen()}>
        <RegionOverlay
          displayBounds={selectedDisplay()?.bounds_px}
          dpiScale={selectedDisplay()?.dpi_scale}
          onComplete={(rect) => {
            setPreviewOverlayOpen(false);
            if (rect) setSelectedRegion(rect);
            queueMicrotask(() => regionBtnRef?.focus());
          }}
        />
      </Show>

      <Show
        when={!previewRecording()}
        fallback={
          <RecordingPill
            previewStatus={previewRecording() ?? undefined}
            initialShowStats={settings().show_debug_stats}
            onPreviewTogglePause={() =>
              setPreviewRecording((curr) =>
                curr
                  ? {
                      ...curr,
                      phase: curr.phase === "paused" ? "recording" : "paused",
                      segment_count:
                        curr.phase === "paused"
                          ? curr.segment_count + 1
                          : curr.segment_count,
                    }
                  : curr,
              )
            }
            onPreviewStop={() => {
              if (previewTimerId !== undefined) {
                clearInterval(previewTimerId);
                previewTimerId = undefined;
              }
              setPreviewRecording(null);
            }}
          />
        }
      >
        <div class="shell__stack">
          <section
            class="capture-bar glass-surface"
            aria-label="Capture bar"
            data-tauri-drag-region
          >
            <fieldset class="capture-bar__group" aria-label="Capture source">
              <button
                ref={displayBtnRef}
                type="button"
                class="bar-btn"
                aria-label="Capture display"
                aria-haspopup="listbox"
                aria-pressed={targetKind() === "display"}
                aria-expanded={activePopover() === "display"}
                onClick={() => {
                  setTargetKind("display");
                  void refreshSources();
                  setActivePopover((p) =>
                    p === "display" ? "none" : "display",
                  );
                }}
              >
                <DisplayIcon active={targetKind() === "display"} />
                <span>Display</span>
              </button>

              <button
                ref={windowBtnRef}
                type="button"
                class="bar-btn"
                aria-label="Capture window"
                aria-haspopup="listbox"
                aria-pressed={targetKind() === "window"}
                aria-expanded={activePopover() === "window"}
                onClick={() => {
                  setTargetKind("window");
                  void refreshSources();
                  setActivePopover((p) => (p === "window" ? "none" : "window"));
                }}
              >
                <WindowIcon active={targetKind() === "window"} />
                <span>Window</span>
              </button>

              <button
                ref={regionBtnRef}
                type="button"
                class="bar-btn"
                aria-label="Capture region"
                aria-pressed={targetKind() === "region"}
                onClick={() => void launchRegionOverlay()}
              >
                <RegionIcon active={targetKind() === "region"} />
                <span>
                  {selectedRegion() && targetKind() === "region"
                    ? `${selectedRegion()?.width}×${selectedRegion()?.height}`
                    : "Region"}
                </span>
              </button>
            </fieldset>

            <span class="capture-bar__divider" aria-hidden="true" />

            <fieldset class="capture-bar__group" aria-label="Audio sources">
              <button
                type="button"
                class={!micEnabled() ? "bar-btn bar-btn--muted" : "bar-btn"}
                aria-label={
                  micEnabled() ? "Mute microphone" : "Enable microphone"
                }
                aria-pressed={micEnabled()}
                onClick={() => setMicEnabled((v) => !v)}
              >
                <MicIcon muted={!micEnabled()} />
              </button>

              <button
                type="button"
                class={!systemEnabled() ? "bar-btn bar-btn--muted" : "bar-btn"}
                aria-label={
                  systemEnabled() ? "Mute system audio" : "Enable system audio"
                }
                aria-pressed={systemEnabled()}
                onClick={() => setSystemEnabled((v) => !v)}
              >
                <SpeakerIcon muted={!systemEnabled()} />
              </button>
            </fieldset>

            <span class="capture-bar__divider" aria-hidden="true" />

            <button
              ref={fpsBtnRef}
              type="button"
              class={
                throughputWarning()
                  ? "bar-chip bar-chip--warn tabular-nums"
                  : "bar-chip tabular-nums"
              }
              aria-label="Frame rate cap"
              aria-haspopup="listbox"
              aria-expanded={activePopover() === "fps"}
              onClick={() =>
                setActivePopover((p) => (p === "fps" ? "none" : "fps"))
              }
            >
              <span>{displayedFpsLabel()}</span>
              <Show when={throughputWarning()}>
                <span class="bar-chip__warn-dot" aria-hidden="true" />
              </Show>
            </button>

            <button
              type="button"
              class="bar-chip tabular-nums"
              aria-label={`Countdown timer ${settings().countdown_seconds} seconds`}
              title="Toggle pre-record countdown (0s / 3s / 5s)"
              onClick={cycleCountdown}
            >
              {settings().countdown_seconds === 0
                ? "0s"
                : `${settings().countdown_seconds}s`}
            </button>

            <button
              type="button"
              class={editingHotkey() ? "bar-chip bar-chip--active" : "bar-chip"}
              aria-label="Configure global hotkey"
              aria-pressed={editingHotkey()}
              title="Click and press shortcut (e.g. Ctrl+Shift+R)"
              onClick={() => setEditingHotkey((e) => !e)}
            >
              {editingHotkey() ? "Press keys…" : settings().global_hotkey}
            </button>

            <button
              ref={recordBtnRef}
              type="button"
              class="bar-btn bar-btn--record"
              aria-label={
                countdownRemaining() !== null
                  ? "Cancel countdown"
                  : "Start recording"
              }
              disabled={starting() || preflight()?.can_start === false}
              onClick={triggerRecord}
            >
              <RecordIcon active={countdownRemaining() !== null} />
              <span class="tabular-nums">
                {countdownRemaining() !== null
                  ? `In ${countdownRemaining()}s`
                  : "Record"}
              </span>
            </button>
          </section>

          <Show when={activePopover() === "display"}>
            <section
              ref={popoverRef}
              class="bar-popover glass-surface"
              aria-label="Select display"
              onKeyDown={onPopoverKeyDown}
            >
              <For each={sources().displays}>
                {(d) => (
                  <button
                    type="button"
                    aria-pressed={selectedDisplay()?.id === d.id}
                    class="popover-item"
                    onClick={() => {
                      setSelectedDisplayId(d.id);
                      setFpsCap(null);
                      closePopover(true);
                    }}
                  >
                    <span class="popover-item__title">
                      {d.friendly_name}
                      {d.hdr_active ? " · HDR" : ""}
                    </span>
                    <span class="popover-item__meta tabular-nums">
                      {d.bounds_px.width}&times;{d.bounds_px.height} &middot;{" "}
                      {formatHz(rateToHz(d.refresh_hz))}
                    </span>
                  </button>
                )}
              </For>
            </section>
          </Show>

          <Show when={activePopover() === "window"}>
            <section
              ref={popoverRef}
              class="bar-popover glass-surface"
              aria-label="Select window"
              onKeyDown={onPopoverKeyDown}
            >
              <Show
                when={sources().windows.length > 0}
                fallback={
                  <p class="popover-empty">
                    No capturable top-level windows found.
                  </p>
                }
              >
                <For each={sources().windows}>
                  {(w) => (
                    <button
                      type="button"
                      aria-pressed={selectedWindow()?.hwnd === w.hwnd}
                      class="popover-item"
                      onClick={() => {
                        setSelectedWindowHwnd(w.hwnd);
                        closePopover(true);
                      }}
                    >
                      <span class="popover-item__title">{w.title}</span>
                      <span class="popover-item__meta tabular-nums">
                        {w.process_name || "Window"} &middot;{" "}
                        {w.bounds_px.width}&times;{w.bounds_px.height}
                      </span>
                    </button>
                  )}
                </For>
              </Show>
            </section>
          </Show>

          <Show when={activePopover() === "fps"}>
            <section
              ref={popoverRef}
              class="bar-popover bar-popover--compact glass-surface"
              aria-label="Select frame rate"
              onKeyDown={onPopoverKeyDown}
            >
              <button
                type="button"
                aria-pressed={fpsCap() === null}
                class="popover-item"
                onClick={() => {
                  setFpsCap(null);
                  closePopover(true);
                }}
              >
                <span class="popover-item__title">
                  Native ({formatHz(nativeHz())})
                </span>
                <span class="popover-item__meta">Default</span>
              </button>
              <For each={fpsOptions()}>
                {(hz) => (
                  <button
                    type="button"
                    aria-pressed={fpsCap() === hz}
                    class="popover-item"
                    onClick={() => {
                      setFpsCap(hz);
                      closePopover(true);
                    }}
                  >
                    <span class="popover-item__title tabular-nums">
                      {hz} Hz
                    </span>
                    <span class="popover-item__meta">
                      {hz === preflight()?.throughput?.suggested_fps_cap
                        ? "Recommended cap"
                        : "Cap"}
                    </span>
                  </button>
                )}
              </For>
            </section>
          </Show>

          <p class="shell__meta tabular-nums">
            {activeDimensions().width} &times; {activeDimensions().height}{" "}
            &middot;{" "}
            {formatLosslessZoom(
              activeDimensions().width,
              activeDimensions().height,
              1920,
              1080,
            )}{" "}
            at 1080p
            <Show when={preflight()?.disk}>
              {(disk) => <> &middot; {formatBytes(disk().free_bytes)} free</>}
            </Show>
          </p>

          <Show
            when={
              (preflight()?.notices.length ?? 0) > 0 ||
              hotkeyError() ||
              errorMsg() ||
              updateNotice() ||
              (!settings().first_run_completed && firstRunGuidance()) ||
              lastCompleted()
            }
          >
            <div class="notice-stack" aria-live="polite">
              <Show
                when={!settings().first_run_completed && firstRunGuidance()}
              >
                {(guide) => (
                  <section
                    class="notice-row glass-surface notice-row--info"
                    aria-label="First-run permissions and licensing guidance"
                  >
                    <span>
                      {guide().mic_device_count > 0
                        ? `Microphone ready (${guide().mic_device_count} detected).`
                        : "No microphone detected — check Windows Microphone privacy."}{" "}
                      {guide().is_elevated
                        ? "Running as Administrator (elevated apps supported)."
                        : "Elevated apps require Run as Administrator for input capture."}{" "}
                      Local-only &middot; {guide().license_spdx}.
                    </span>
                    <div class="notice-row__actions">
                      <button
                        type="button"
                        class="notice-row__action"
                        onClick={() => {
                          if (tauri) {
                            void invokeCommand(
                              "open_windows_mic_settings",
                            ).catch((err) => setErrorMsg(String(err)));
                          }
                        }}
                      >
                        Mic Settings
                      </button>
                      <button
                        type="button"
                        class="notice-row__action"
                        onClick={() => {
                          setSettings((curr) => ({
                            ...curr,
                            first_run_completed: true,
                          }));
                          if (tauri) {
                            void invokeCommand(
                              "dismiss_first_run_guidance",
                            ).catch(() => {});
                          }
                          queueMicrotask(() => recordBtnRef?.focus());
                        }}
                      >
                        Got it
                      </button>
                    </div>
                  </section>
                )}
              </Show>

              <Show when={updateNotice()}>
                {(msg) => (
                  <output class="notice-row glass-surface notice-row--info">
                    <span>{msg()}</span>
                    <button
                      type="button"
                      class="notice-row__action"
                      onClick={() => setUpdateNotice(null)}
                    >
                      Dismiss
                    </button>
                  </output>
                )}
              </Show>
              <For each={preflight()?.notices ?? []}>
                {(notice) => (
                  <div
                    class={`notice-row glass-surface notice-row--${notice.severity}`}
                  >
                    <span>{notice.message}</span>
                    <Show
                      when={
                        notice.kind === "throughput_exceeded" &&
                        preflight()?.throughput?.suggested_fps_cap
                      }
                    >
                      {(cap) => (
                        <button
                          type="button"
                          class="notice-row__action"
                          onClick={() => setFpsCap(cap())}
                        >
                          Cap to {cap()} Hz
                        </button>
                      )}
                    </Show>
                    <Show
                      when={
                        notice.kind !== "throughput_exceeded" &&
                        notice.action_hint
                      }
                    >
                      <span class="notice-row__hint">{notice.action_hint}</span>
                    </Show>
                  </div>
                )}
              </For>

              <Show when={hotkeyError()}>
                {(err) => (
                  <div class="notice-row glass-surface notice-row--warning">
                    <span>{err()}</span>
                  </div>
                )}
              </Show>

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

              <Show when={lastCompleted()}>
                {(done) => (
                  <div class="notice-row glass-surface notice-row--info">
                    <span class="tabular-nums">
                      Saved ({formatElapsedMs(done().active_duration_ms)},{" "}
                      {done().segments.length}{" "}
                      {done().segments.length === 1 ? "segment" : "segments"}
                      {done().dropped_frames > 0
                        ? `, ${done().dropped_frames} dropped`
                        : ""}
                      ){done().stop_reason ? ` — ${done().stop_reason}` : ""}
                    </span>
                    <div class="notice-row__actions">
                      <button
                        type="button"
                        class="notice-row__action"
                        onClick={() => void openEditor(done().folder)}
                      >
                        Open in Editor
                      </button>
                      <button
                        type="button"
                        class="notice-row__action"
                        onClick={() => void openDebugViewer(done().folder)}
                      >
                        Inspect telemetry
                      </button>
                      <button
                        type="button"
                        class="notice-row__action"
                        onClick={() => void openRecordingFolder(done().folder)}
                      >
                        Open folder
                      </button>
                    </div>
                  </div>
                )}
              </Show>
            </div>
          </Show>
        </div>
      </Show>
    </main>
  );
}
