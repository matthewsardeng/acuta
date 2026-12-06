import type { Locator, Page } from "@playwright/test";

export class CaptureBarPage {
  readonly page: Page;
  readonly displayBtn: Locator;
  readonly windowBtn: Locator;
  readonly regionBtn: Locator;
  readonly micBtn: Locator;
  readonly systemBtn: Locator;
  readonly fpsBtn: Locator;
  readonly hotkeyBtn: Locator;
  readonly recordBtn: Locator;

  constructor(page: Page) {
    this.page = page;
    this.displayBtn = page.getByRole("button", { name: "Capture display" });
    this.windowBtn = page.getByRole("button", { name: "Capture window" });
    this.regionBtn = page.getByRole("button", { name: "Capture region" });
    this.micBtn = page.getByRole("button", { name: /microphone/i });
    this.systemBtn = page.getByRole("button", { name: /system audio/i });
    this.fpsBtn = page.getByRole("button", { name: "Frame rate cap" });
    this.hotkeyBtn = page.getByRole("button", {
      name: "Configure global hotkey",
    });
    this.recordBtn = page.getByRole("button", {
      name: /Start recording|Cancel countdown/,
    });
  }

  async goto(): Promise<void> {
    await this.page.goto("/");
  }
}
