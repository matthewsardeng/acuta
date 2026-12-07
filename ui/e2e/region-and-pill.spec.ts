import { expect, test } from "@playwright/test";
import { assertNoHorizontalOverflow, attachErrorGuards } from "./helpers";

test.describe("RegionOverlay & RecordingPill UX & UI", () => {
  test("RegionOverlay supports pointer drag, 8 resize handles, box move, re-drag, keyboard adjust, Confirm/Cancel, and multi-DPI scaling", async ({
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

    // Drag outside on scrim to draw a fresh 300x200 box (does NOT auto-confirm)
    await page.mouse.move(150, 120);
    await page.mouse.down();
    await page.mouse.move(450, 320, { steps: 5 });
    await page.mouse.up();
    await expect(dimsReadout).toBeVisible();
    await expect(dimsReadout).toContainText("300 × 200 px");
    await expect(page.locator("[data-handle]")).toHaveCount(8);
    await expect(
      page.getByRole("button", { name: "Confirm region" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Cancel region selection" }),
    ).toBeVisible();

    // Drag bottom-right resize handle by (+80, +60) -> 380x260
    const seHandle = page.locator('[data-handle="se"]');
    const seBox = await seHandle.boundingBox();
    expect(seBox).not.toBeNull();
    if (seBox) {
      await page.mouse.move(
        seBox.x + seBox.width / 2,
        seBox.y + seBox.height / 2,
      );
      await page.mouse.down();
      await page.mouse.move(
        seBox.x + seBox.width / 2 + 80,
        seBox.y + seBox.height / 2 + 60,
        { steps: 4 },
      );
      await page.mouse.up();
    }
    await expect(dimsReadout).toContainText("380 × 260 px");

    // Drag selection interior to move without changing dimensions
    const selBox = await page
      .locator(".region-overlay__selection")
      .boundingBox();
    expect(selBox).not.toBeNull();
    if (selBox) {
      await page.mouse.move(
        selBox.x + selBox.width / 2,
        selBox.y + selBox.height / 2,
      );
      await page.mouse.down();
      await page.mouse.move(
        selBox.x + selBox.width / 2 + 40,
        selBox.y + selBox.height / 2 + 30,
        { steps: 4 },
      );
      await page.mouse.up();
    }
    await expect(dimsReadout).toContainText("380 × 260 px");

    // Re-drag outside on the scrim replaces the selection
    await page.mouse.move(20, 400);
    await page.mouse.down();
    await page.mouse.move(220, 520, { steps: 4 });
    await page.mouse.up();
    await expect(dimsReadout).toContainText("200 × 120 px");

    await page.keyboard.press("Escape");

    // Multi-DPI coordinate verification (150% DPI on negative-offset secondary monitor)
    await page.goto("/?view=region&x=-2560&y=0&w=2560&h=1440&dpi=1.5");
    await page.mouse.move(100, 100);
    await page.mouse.down();
    await page.mouse.move(300, 200, { steps: 4 });
    await page.mouse.up();
    await expect(dimsReadout).toContainText("300 × 150 px");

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

  test("RegionOverlay keeps dims badge outside tiny 48x48 box and avoids overflow at 200% DPI", async ({
    page,
  }) => {
    const guard = attachErrorGuards(page);

    await page.setViewportSize({ width: 640, height: 360 });
    await page.goto("/?view=region&x=0&y=0&w=1280&h=720&dpi=2");
    await assertNoHorizontalOverflow(page);

    // Draw small 48x48 CSS box near top-left edge (20,20 -> 68,68)
    await page.mouse.move(20, 20);
    await page.mouse.down();
    await page.mouse.move(68, 68, { steps: 3 });
    await page.mouse.up();

    const dims = page.locator(".region-overlay__dims");
    const sel = page.locator(".region-overlay__selection");
    await expect(dims).toBeVisible();
    const dimsBox = await dims.boundingBox();
    const selBox = await sel.boundingBox();
    expect(dimsBox).not.toBeNull();
    expect(selBox).not.toBeNull();
    if (dimsBox && selBox) {
      const overlaps =
        dimsBox.x < selBox.x + selBox.width &&
        dimsBox.x + dimsBox.width > selBox.x &&
        dimsBox.y < selBox.y + selBox.height &&
        dimsBox.y + dimsBox.height > selBox.y;
      expect(overlaps).toBe(false);
    }

    guard.assertZeroErrors();
  });
});
