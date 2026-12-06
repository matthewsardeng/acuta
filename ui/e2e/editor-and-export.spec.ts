import { expect, test } from "@playwright/test";
import { assertNoHorizontalOverflow, attachErrorGuards } from "./helpers";
import { EditorPage } from "./pages/EditorPage";

test.describe("EditorShell, Timeline, ContextualInspector & ExportDialog UX & UI", () => {
  test("supports full editing workflow, inspector tabs, undo/redo, and modal export dialog", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    const guard = attachErrorGuards(page);
    const editor = new EditorPage(page);

    await editor.goto();
    await expect(editor.heading).toBeVisible();
    await expect(editor.exportBtn).toBeVisible();
    await assertNoHorizontalOverflow(page);

    await editor.playPauseBtn.click();
    await expect(
      page.getByRole("button", { name: /^Pause \(Space\)$/i }),
    ).toBeVisible();
    await page.getByRole("button", { name: /^Pause \(Space\)$/i }).click();
    await expect(
      page.getByRole("button", { name: /^Play \(Space\)$/i }),
    ).toBeVisible();

    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Shift+ArrowRight");
    await page.keyboard.press("z");
    await expect(editor.undoBtn).toBeEnabled();

    await editor.undoBtn.click();
    await expect(editor.redoBtn).toBeEnabled();
    await editor.redoBtn.click();

    for (const tabName of ["Clip", "Cursor", "Frame", "Audio"]) {
      const btn = page.getByRole("button", { name: tabName, exact: true });
      await expect(btn).toBeVisible();
      await btn.click();
      await expect(btn).toHaveAttribute("aria-pressed", "true");
      await assertNoHorizontalOverflow(page);
    }

    await page.keyboard.press("Control+e");
    await expect(editor.exportDialog).toBeVisible();
    await assertNoHorizontalOverflow(page);

    const dialogFocusInside = await page.evaluate(() => {
      const dlg = document.querySelector("dialog");
      return Boolean(dlg?.contains(document.activeElement));
    });
    expect(dialogFocusInside).toBe(true);

    for (const presetLabel of [
      "High MP4",
      "Pristine 4:4:4",
      "WebM VP9",
      "Web Loop",
      "GIF",
      "Web MP4",
    ]) {
      const presetBtn = editor.exportDialog.getByRole("button", {
        name: new RegExp(presetLabel, "i"),
      });
      await expect(presetBtn).toBeVisible();
      await presetBtn.click();
    }

    const fileInput = editor.exportDialog.locator(".export-filename-input");
    await expect(fileInput).toBeVisible();
    await fileInput.fill("release_demo_clip");

    const startExportBtn = editor.exportDialog.getByRole("button", {
      name: /Start Export/i,
    });
    await expect(startExportBtn).toBeVisible();
    await startExportBtn.click();

    await expect(
      editor.exportDialog
        .getByRole("button", { name: /Export Another|Close/i })
        .first(),
    ).toBeVisible({ timeout: 15000 });

    await page.keyboard.press("Escape");
    await expect(editor.exportDialog).toBeHidden();

    guard.assertZeroErrors();
  });
});
