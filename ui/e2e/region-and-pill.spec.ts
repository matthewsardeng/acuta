import { expect, test } from "@playwright/test";
import { assertNoHorizontalOverflow, attachErrorGuards } from "./helpers";

test.describe("RegionOverlay & RecordingPill UX & UI", () => {
  test("RegionOverlay supports pointer drag, keyboard arrow nudge/resize, Cancel Enter guard, and Escape", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 720 });
    const guard = attachErrorGuards(page);

    await page.goto("/?view=region&x=0&y=0&w=1280&h=720&dpi=1");
    await assertNoHorizontalOverflow(page);

    await page.keyboard.press("ArrowRight");
    const dimsReadout = page.locator(".region-overlay__dims");
    await expect(dimsReadout).toBeVisible();
    await expect(dimsReadout).toContainText("px");

    const beforeText = await dimsReadout.innerText();
    await page.keyboard.press("Alt+ArrowRight");
    await expect(dimsReadout).not.toHaveText(beforeText);

    const cancelBtn = page.getByRole("button", { name: /Esc to cancel/i });
    await cancelBtn.focus();
    await expect(cancelBtn).toBeFocused();
    await page.keyboard.press("Enter");

    await page.mouse.move(200, 150);
    await page.mouse.down();
    await page.mouse.move(720, 480, { steps: 5 });
    await expect(dimsReadout).toBeVisible();
    await page.mouse.up();

    await page.keyboard.press("Escape");

    guard.assertZeroErrors();
  });

  test("RecordingPill renders cleanly at 420x120 with timer, stats toggle, and zero overflow", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 420, height: 120 });
    const guard = attachErrorGuards(page);

    await page.goto("/?view=pill");
    const timer = page.getByRole("timer");
    await expect(timer).toBeVisible();
    await expect(timer).toHaveAttribute("aria-live", "off");
    await assertNoHorizontalOverflow(page);

    const statsBtn = page.getByRole("button", {
      name: "Toggle debug stats overlay",
    });
    await expect(statsBtn).toHaveAttribute("aria-pressed", "false");
    await statsBtn.click();
    await expect(statsBtn).toHaveAttribute("aria-pressed", "true");
    await expect(
      page.getByRole("complementary", { name: "Live recording diagnostics" }),
    ).toBeVisible();

    await page.keyboard.press("Control+Shift+D");
    await expect(statsBtn).toHaveAttribute("aria-pressed", "false");

    await expect(
      page.getByRole("button", { name: /Pause recording|Resume recording/i }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Stop recording" }),
    ).toBeVisible();

    guard.assertZeroErrors();
  });
});
