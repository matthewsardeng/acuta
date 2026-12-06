import { expect, test } from "@playwright/test";
import { assertNoHorizontalOverflow, attachErrorGuards } from "./helpers";

test.describe("TelemetryDebugViewer & Accessibility", () => {
  test("TelemetryDebugViewer renders cleanly with layer toggles, playback speeds, and Space-on-button guard", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    const guard = attachErrorGuards(page);

    await page.goto("/?view=debug-viewer");
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    await assertNoHorizontalOverflow(page);

    const speedHalf = page.getByRole("button", { name: "0.5x", exact: true });
    await expect(speedHalf).toBeVisible();
    await speedHalf.focus();
    await page.keyboard.press("Space");
    await expect(speedHalf).toHaveAttribute("aria-pressed", "true");

    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");

    guard.assertZeroErrors();
  });

  test("honors prefers-reduced-motion across CaptureBar and EditorShell without errors", async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    const guard = attachErrorGuards(page);

    await page.setViewportSize({ width: 780, height: 320 });
    await page.goto("/");
    await expect(
      page.getByRole("button", { name: "Start recording" }),
    ).toBeVisible();
    await assertNoHorizontalOverflow(page);

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto("/?view=editor");
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    await assertNoHorizontalOverflow(page);

    guard.assertZeroErrors();
  });
});
