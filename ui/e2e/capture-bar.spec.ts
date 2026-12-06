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

    await expect(bar.systemBtn).toHaveAttribute("aria-pressed", "true");
    await bar.systemBtn.click();
    await expect(bar.systemBtn).toHaveAttribute("aria-pressed", "false");

    const countdownBtn = page.getByRole("button", {
      name: /Countdown timer/i,
    });
    await expect(countdownBtn).toHaveText("0s");
    await countdownBtn.click();
    await expect(countdownBtn).toHaveText("3s");
    await countdownBtn.click();
    await expect(countdownBtn).toHaveText("5s");
    await countdownBtn.click();
    await expect(countdownBtn).toHaveText("0s");

    await bar.hotkeyBtn.click();
    await expect(bar.hotkeyBtn).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    await expect(bar.hotkeyBtn).toHaveAttribute("aria-pressed", "false");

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
        folder: "C:\\Recordings\\rec_demo",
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

    const invokedCmds = await page.evaluate(() => {
      const w = window as unknown as {
        __MOCK_TAURI_INVOKED__: Array<{ cmd: string }>;
      };
      return w.__MOCK_TAURI_INVOKED__.map((x) => x.cmd);
    });
    expect(invokedCmds).toContain("open_windows_mic_settings");
    expect(invokedCmds).toContain("dismiss_first_run_guidance");

    guard.assertZeroErrors();
  });
});
