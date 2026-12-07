import { expect, test } from "@playwright/test";
import {
  assertNoHorizontalOverflow,
  attachErrorGuards,
  installMockTauri,
} from "./helpers";
import { CaptureBarPage } from "./pages/CaptureBarPage";

test.describe("CaptureBar UX & UI", () => {
  test("renders cleanly at 780x320 desktop viewport with working popovers, keyboard navigation, and preview recording", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 780, height: 320 });
    const guard = attachErrorGuards(page);
    const bar = new CaptureBarPage(page);

    await bar.goto();
    await expect(bar.displayBtn).toBeVisible();
    await expect(bar.windowBtn).toBeVisible();
    await expect(bar.regionBtn).toBeVisible();
    await expect(bar.recordBtn).toBeVisible();
    await assertNoHorizontalOverflow(page);

    await bar.displayBtn.click();
    const displayPopover = page.getByRole("region", { name: "Select display" });
    await expect(displayPopover).toBeVisible();
    await assertNoHorizontalOverflow(page);
    await page.keyboard.press("Escape");
    await expect(displayPopover).toBeHidden();
    await expect(bar.displayBtn).toBeFocused();

    await bar.windowBtn.click();
    const windowPopover = page.getByRole("region", { name: "Select window" });
    await expect(windowPopover).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(windowPopover).toBeHidden();
    await expect(bar.windowBtn).toBeFocused();

    await bar.fpsBtn.click();
    const fpsPopover = page.getByRole("region", { name: "Select frame rate" });
    await expect(fpsPopover).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(fpsPopover).toBeHidden();
    await expect(bar.fpsBtn).toBeFocused();

    await expect(bar.micBtn).toHaveAttribute("aria-pressed", "true");
    await bar.micBtn.click();
    await expect(bar.micBtn).toHaveAttribute("aria-pressed", "false");

    await bar.micPickerBtn.click();
    const micPopover = page.getByRole("region", { name: "Select microphone" });
    await expect(micPopover).toBeVisible();
    await micPopover.getByRole("button", { name: /Microphone/i }).click();
    await expect(micPopover).toBeHidden();
    await expect(bar.micPickerBtn).toBeFocused();
    await expect(bar.micBtn).toHaveAttribute("aria-pressed", "true");

    await expect(bar.systemBtn).toHaveAttribute("aria-pressed", "true");
    await bar.systemBtn.click();
    await expect(bar.systemBtn).toHaveAttribute("aria-pressed", "false");

    await bar.speakerPickerBtn.click();
    const speakerPopover = page.getByRole("region", { name: "Select speaker" });
    await expect(speakerPopover).toBeVisible();
    await speakerPopover.getByRole("button", { name: /Speakers/i }).click();
    await expect(speakerPopover).toBeHidden();
    await expect(bar.speakerPickerBtn).toBeFocused();
    await expect(bar.systemBtn).toHaveAttribute("aria-pressed", "true");

    await bar.settingsBtn.click();
    const settingsPopover = page.getByRole("region", {
      name: "Capture settings",
    });
    await expect(settingsPopover).toBeVisible();
    await assertNoHorizontalOverflow(page);

    const countdown3 = settingsPopover.getByRole("button", {
      name: "Countdown 3s",
    });
    const countdown0 = settingsPopover.getByRole("button", {
      name: "Countdown 0s",
    });
    await expect(countdown0).toHaveAttribute("aria-pressed", "true");
    await countdown3.click();
    await expect(countdown3).toHaveAttribute("aria-pressed", "true");
    await countdown0.click();
    await expect(countdown0).toHaveAttribute("aria-pressed", "true");

    const pristineBtn = settingsPopover.getByRole("button", {
      name: "Pristine",
    });
    const standardBtn = settingsPopover.getByRole("button", {
      name: "Standard",
    });
    await pristineBtn.click();
    await expect(pristineBtn).toHaveAttribute("aria-pressed", "true");
    await standardBtn.click();
    await expect(standardBtn).toHaveAttribute("aria-pressed", "true");

    const startHotkeyBtn = settingsPopover.getByRole("button", {
      name: "Configure start/stop hotkey",
    });
    await startHotkeyBtn.click();
    await expect(startHotkeyBtn).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    await expect(startHotkeyBtn).toHaveAttribute("aria-pressed", "false");
    await expect(settingsPopover).toBeVisible();

    const pauseHotkeyBtn = settingsPopover.getByRole("button", {
      name: "Configure pause/resume hotkey",
    });
    await pauseHotkeyBtn.click();
    await expect(pauseHotkeyBtn).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    await expect(pauseHotkeyBtn).toHaveAttribute("aria-pressed", "false");

    await page.keyboard.press("Escape");
    await expect(settingsPopover).toBeHidden();
    await expect(bar.settingsBtn).toBeFocused();

    await expect(bar.editorBtn).toBeVisible();

    await bar.recordBtn.click();
    const stopBtn = page.getByRole("button", { name: "Stop recording" });
    await expect(stopBtn).toBeVisible();
    const pauseBtn = page.getByRole("button", { name: "Pause recording" });
    await pauseBtn.click();
    await expect(
      page.getByRole("button", { name: "Resume recording" }),
    ).toBeVisible();
    await stopBtn.click();
    await expect(bar.recordBtn).toBeVisible();

    guard.assertZeroErrors();
  });

  test("handles Tauri IPC first-run guidance, preflight notices, error alerts, and completion actions", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 780, height: 320 });
    const guard = attachErrorGuards(page);
    await installMockTauri(page, {
      firstRunCompleted: false,
      micDeviceCount: 1,
      suggestedFpsCap: 60,
      preflightNotices: [
        {
          kind: "throughput_exceeded",
          severity: "warning",
          message: "Encoder throughput below 165 Hz native refresh rate.",
        },
      ],
      failStartRecording: "Simulated capture permission error",
    });

    const bar = new CaptureBarPage(page);
    await bar.goto();

    const guidance = page.getByRole("region", {
      name: "First-run permissions and licensing guidance",
    });
    await expect(guidance).toBeVisible();
    await expect(guidance).toContainText("GPL-3.0-only");
    await assertNoHorizontalOverflow(page);

    await page.getByRole("button", { name: "Mic Settings" }).click();
    await page.getByRole("button", { name: "Got it" }).click();
    await expect(guidance).toBeHidden();

    const capBtn = page.getByRole("button", { name: "Cap to 60 Hz" });
    await expect(capBtn).toBeVisible();
    await capBtn.click();
    await expect(bar.fpsBtn).toContainText("60");

    await bar.recordBtn.click();
    const alert = page.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert).toContainText("Simulated capture permission error");

    await page.evaluate(() => {
      const w = window as unknown as {
        __MOCK_TAURI_EMIT__: (ev: string, payload: unknown) => void;
      };
      w.__MOCK_TAURI_EMIT__("recorder://recording-completed", {
        folder: String.raw`C:\Recordings\rec_demo`,
        active_duration_ms: 4200,
        segments: [{ index: 0, start_us: 0, end_us: 4_200_000 }],
        dropped_frames: 0,
      });
    });

    await expect(
      page.getByRole("button", { name: "Open in Editor" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Inspect telemetry" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Open folder" }),
    ).toBeVisible();

    await bar.micPickerBtn.click();
    const micPopover = page.getByRole("region", { name: "Select microphone" });
    await expect(micPopover).toBeVisible();
    await micPopover
      .getByRole("button", { name: /Headset Microphone/i })
      .click();
    await expect(micPopover).toBeHidden();

    await bar.editorBtn.click();

    const invokedCmds = await page.evaluate(() => {
      const w = window as unknown as {
        __MOCK_TAURI_INVOKED__: Array<{
          cmd: string;
          args?: Record<string, unknown>;
        }>;
      };
      return w.__MOCK_TAURI_INVOKED__;
    });
    const cmdNames = invokedCmds.map((x) => x.cmd);
    expect(cmdNames).toContain("open_windows_mic_settings");
    expect(cmdNames).toContain("dismiss_first_run_guidance");
    expect(cmdNames).toContain("open_editor_window");
    const updateCall = invokedCmds.find((x) => x.cmd === "update_settings");
    expect(
      (updateCall?.args?.next as { mic_device_id?: string } | undefined)
        ?.mic_device_id,
    ).toBe("headset-mic");

    guard.assertZeroErrors();
  });

  test("handles worst-case break-ui data, keyboard roving, outside-click dismissal, and missing mic recovery at 780x320", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 780, height: 320 });
    const guard = attachErrorGuards(page);
    const longWinTitle =
      "Aleksandra Wiśniewska-Kowalczyk — Quarterly_Architecture_Review_v12_final_export.pdf — Visual Studio Code";
    const longSpeakerName =
      "Headphones (Sony WH-1000XM5 Hands-Free AG Audio High-Definition Bluetooth Stereo Endpoint)";

    await installMockTauri(page, {
      firstRunCompleted: true,
      initialMicDeviceId: "removed-usb-mic",
      sourcesOverride: {
        windows: [
          {
            hwnd: 2020,
            title: longWinTitle,
            process_name: "Code.exe",
            pid: 4040,
            bounds_px: { x: 0, y: 0, width: 3840, height: 2160 },
            monitor_id: String.raw`\\.\DISPLAY1`,
            is_minimized: false,
          },
        ],
        mic_devices: [],
        system_devices: [
          { id: "long-spk", name: longSpeakerName, is_default: true },
        ],
      },
      failStartRecording: String.raw`Failed to open C:\Users\aleksandra.wisniewska\Documents\Recordings\2026-12-07\screen_capture_segment_001.mp4`,
    });

    const bar = new CaptureBarPage(page);
    await bar.goto();
    await assertNoHorizontalOverflow(page);

    // Keyboard roving across Capture Source fieldset
    await bar.displayBtn.focus();
    await expect(bar.displayBtn).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(bar.windowBtn).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(bar.regionBtn).toBeFocused();
    await page.keyboard.press("Home");
    await expect(bar.displayBtn).toBeFocused();

    // Long window title truncates cleanly with full-value tooltip and zero overflow
    await bar.windowBtn.click();
    const windowPopover = page.getByRole("region", { name: "Select window" });
    await expect(windowPopover).toBeVisible();
    await assertNoHorizontalOverflow(page);
    const winItem = windowPopover.locator(".popover-item").first();
    await expect(winItem).toHaveAttribute(
      "title",
      `${longWinTitle} (Code.exe)`,
    );

    // Outside-click closes open popover
    await page.locator(".shell__meta").click();
    await expect(windowPopover).toBeHidden();

    // Missing mic + disconnected saved device shows note + Mic Settings recovery button
    await bar.micPickerBtn.click();
    const micPopover = page.getByRole("region", { name: "Select microphone" });
    await expect(micPopover).toBeVisible();
    await expect(micPopover.locator(".popover-note")).toBeVisible();
    await expect(
      micPopover.getByRole("button", { name: "Mic Settings" }),
    ).toBeVisible();
    await assertNoHorizontalOverflow(page);
    await page.keyboard.press("Escape");

    // Long speaker name truncates with tooltip and zero overflow
    await bar.speakerPickerBtn.click();
    const spkPopover = page.getByRole("region", { name: "Select speaker" });
    await expect(spkPopover).toBeVisible();
    await expect(
      spkPopover.locator(".popover-item[data-device-id='long-spk']"),
    ).toHaveAttribute("title", longSpeakerName);
    await assertNoHorizontalOverflow(page);
    await page.keyboard.press("Escape");

    // Settings popover moves focus inside on open and restores focus on Escape
    await bar.settingsBtn.click();
    const settingsPopover = page.getByRole("region", {
      name: "Capture settings",
    });
    await expect(settingsPopover).toBeVisible();
    await expect(settingsPopover.locator("button:focus")).toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(settingsPopover).toBeHidden();
    await expect(bar.settingsBtn).toBeFocused();

    // Unbreakable file path in error alert wraps cleanly without horizontal overflow
    await bar.recordBtn.click();
    const alert = page.getByRole("alert");
    await expect(alert).toBeVisible();
    await assertNoHorizontalOverflow(page);

    guard.assertZeroErrors();
  });
});
