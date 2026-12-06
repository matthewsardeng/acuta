import type { Locator, Page } from "@playwright/test";

export class EditorPage {
  readonly page: Page;
  readonly heading: Locator;
  readonly undoBtn: Locator;
  readonly redoBtn: Locator;
  readonly exportBtn: Locator;
  readonly playPauseBtn: Locator;
  readonly exportDialog: Locator;

  constructor(page: Page) {
    this.page = page;
    this.heading = page.getByRole("heading", { level: 1 });
    this.undoBtn = page.getByRole("button", { name: /Undo/i });
    this.redoBtn = page.getByRole("button", { name: /Redo/i });
    this.exportBtn = page.getByRole("button", { name: /^Export$/i });
    this.playPauseBtn = page.getByRole("button", {
      name: /^(Play|Pause) \(Space\)$/i,
    });
    this.exportDialog = page.getByRole("dialog", { name: /Export/i });
  }

  async goto(): Promise<void> {
    await this.page.goto("/?view=editor");
  }
}
