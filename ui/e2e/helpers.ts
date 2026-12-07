import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";

export interface ErrorGuard {
  errors: Array<string>;
  assertZeroErrors: () => void;
}

export function attachErrorGuards(page: Page): ErrorGuard {
  const errors: Array<string> = [];
  page.on("pageerror", (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      errors.push(`console.error: ${msg.text()}`);
    }
  });
  return {
    errors,
    assertZeroErrors() {
      expect(
        errors,
        `Unexpected browser errors:\n${errors.join("\n")}`,
      ).toEqual([]);
    },
  };
}

export async function assertNoHorizontalOverflow(page: Page): Promise<void> {
  const metrics = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  expect(
    metrics.scrollWidth,
    `Horizontal overflow detected: scrollWidth=${metrics.scrollWidth} > clientWidth=${metrics.clientWidth}`,
  ).toBeLessThanOrEqual(metrics.clientWidth + 1);
}

export interface MockTauriConfig {
  firstRunCompleted?: boolean;
  micDeviceCount?: number;
  initialMicDeviceId?: string | null;
  sourcesOverride?: Partial<{
    windows: Array<{
      hwnd: number;
      title: string;
      process_name: string;
      pid: number;
      bounds_px: { x: number; y: number; width: number; height: number };
      monitor_id: string | null;
      is_minimized: boolean;
    }>;
    mic_devices: Array<{ id: string; name: string; is_default: boolean }>;
    system_devices: Array<{ id: string; name: string; is_default: boolean }>;
  }>;
  preflightNotices?: Array<{
    kind: string;
    severity: "info" | "warning" | "critical";
    message: string;
    action_hint?: string;
  }>;
  suggestedFpsCap?: number | null;
  failStartRecording?: string | null;
}

export async function installMockTauri(
  page: Page,
  config: MockTauriConfig = {},
): Promise<void> {
  await page.addInitScript((cfg) => {
    const invoked: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    const listeners = new Map<
      string,
      Array<(ev: { payload: unknown }) => void>
    >();

    let settings = {
      global_hotkey: "Ctrl+Shift+R",
      pause_hotkey: "Ctrl+Shift+P",
      countdown_seconds: 0,
      recordings_dir: String.raw`C:\Recordings`,
      show_debug_stats: false,
      first_run_completed: Boolean(cfg.firstRunCompleted),
      mic_device_id: cfg.initialMicDeviceId ?? null,
      system_device_id: null as string | null,
    };

    const emit = (event: string, payload: unknown) => {
      const list = listeners.get(event) ?? [];
      for (const fn of list) {
        fn({ payload });
      }
    };

    const mockSources = {
      displays: [
        {
          id: String.raw`\\.\DISPLAY1`,
          friendly_name: "Primary Display",
          hmonitor: 1,
          adapter_luid: [0, 1],
          is_primary: true,
          bounds_px: { x: 0, y: 0, width: 2560, height: 1440 },
          work_area_px: { x: 0, y: 0, width: 2560, height: 1400 },
          dpi: 144,
          dpi_scale: 1.5,
          refresh_hz: { num: 165_000, den: 1000 },
          supported_hz: [
            { num: 60_000, den: 1000 },
            { num: 120_000, den: 1000 },
            { num: 144_000, den: 1000 },
            { num: 165_000, den: 1000 },
          ],
          hdr_active: false,
        },
      ],
      windows: [
        {
          hwnd: 1001,
          title: "Acuta Workspace",
          process_name: "Code.exe",
          pid: 4000,
          bounds_px: { x: 120, y: 80, width: 1920, height: 1080 },
          monitor_id: String.raw`\\.\DISPLAY1`,
          is_minimized: false,
        },
      ],
      mic_devices: [
        { id: "default-mic", name: "Studio USB Mic", is_default: true },
        { id: "headset-mic", name: "Headset Microphone", is_default: false },
      ],
      system_devices: [
        { id: "default-sys", name: "Speakers (Realtek)", is_default: true },
        { id: "headphones-sys", name: "Studio Headphones", is_default: false },
      ],
      ...cfg.sourcesOverride,
    };

    const w = window as unknown as Record<string, unknown>;
    w.__MOCK_TAURI_INVOKED__ = invoked;
    w.__MOCK_TAURI_EMIT__ = emit;
    w.__TAURI__ = {
      core: {
        invoke: async (cmd: string, args?: Record<string, unknown>) => {
          invoked.push({ cmd, args });
          switch (cmd) {
            case "list_capture_sources":
              return mockSources;
            case "get_settings":
              return { settings };
            case "update_settings":
              settings = {
                ...settings,
                ...((args?.next ?? args?.patch) as Record<string, unknown>),
              };
              return { settings };
            case "get_encoder_profile":
              return {
                ready: true,
                best_standard_backend: "hevc_nvenc",
                best_standard_fps_1080p: 240,
                pristine_available: true,
              };
            case "get_first_run_guidance":
              return {
                mic_device_count: cfg.micDeviceCount ?? 1,
                is_elevated: false,
                ffmpeg_ready: true,
                updater_configured: false,
                license_spdx: "GPL-3.0-only",
                app_version: "1.0.0",
              };
            case "dismiss_first_run_guidance":
              settings = { ...settings, first_run_completed: true };
              return settings;
            case "open_windows_mic_settings":
              return null;
            case "check_preflight":
              return {
                can_start: true,
                disk: {
                  free_bytes: 50_000_000_000,
                  total_bytes: 500_000_000_000,
                },
                throughput: cfg.suggestedFpsCap
                  ? {
                      sustainable: false,
                      suggested_fps_cap: cfg.suggestedFpsCap,
                    }
                  : {
                      sustainable: true,
                      suggested_fps_cap: null,
                    },
                notices: cfg.preflightNotices ?? [],
              };
            case "start_recording":
              if (cfg.failStartRecording) {
                throw new Error(cfg.failStartRecording);
              }
              return {
                phase: "recording",
                elapsed_ms: 0,
                segment_count: 1,
              };
            case "open_editor_window":
            case "open_telemetry_debug_viewer":
            case "reveal_recording_folder":
              return null;
            default:
              return null;
          }
        },
      },
      event: {
        listen: async (
          event: string,
          handler: (ev: { payload: unknown }) => void,
        ) => {
          const list = listeners.get(event) ?? [];
          list.push(handler);
          listeners.set(event, list);
          return () => {
            const cur = listeners.get(event) ?? [];
            listeners.set(
              event,
              cur.filter((fn) => fn !== handler),
            );
          };
        },
      },
    };
  }, config);
}
