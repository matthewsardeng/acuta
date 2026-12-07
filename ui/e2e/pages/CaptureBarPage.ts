import type { Locator, Page } from "@playwright/test";

export class CaptureBarPage {
  readonly page: Page;
  readonly displayBtn: Locator;
  readonly windowBtn: Locator;
  readonly regionBtn: Locator;
  readonly micBtn: Locator;
  readonly micPickerBtn: Locator;
  readonly systemBtn: Locator;
  readonly speakerPickerBtn: Locator;
  readonly fpsBtn: Locator;
  readonly settingsBtn: Locator;
  readonly editorBtn: Locator;
  readonly recordBtn: Locator;

  constructor(page: Page) {
    this.page = page;
    this.displayBtn = page.getByRole("button", { name: "Capture display" });
    this.windowBtn = page.getByRole("button", { name: "Capture window" });
    this.regionBtn = page.getByRole("button", { name: "Capture region" });
    this.micBtn = page.getByRole("button", {
      name: /^(Mute|Enable) microphone$/i,
    });
    this.micPickerBtn = page.getByRole("button", { name: "Select microphone" });
    this.systemBtn = page.getByRole("button", {
      name: /^(Mute|Enable) system audio$/i,
    });
    this.speakerPickerBtn = page.getByRole("button", {
      name: "Select speaker",
    });
    this.fpsBtn = page.getByRole("button", { name: "Frame rate cap" });
    this.settingsBtn = page.getByRole("button", { name: "Capture settings" });
    this.editorBtn = page.getByRole("button", { name: "Open Editor" });
    this.recordBtn = page.getByRole("button", {
      name: /Start recording|Cancel countdown/,
    });
  }

  async goto(): Promise<void> {
    await this.page.goto("/");
  }
}
