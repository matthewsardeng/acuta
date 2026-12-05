export type VibrancyMode = "mica" | "acrylic" | "none";

interface TauriInternals {
  invoke?: <T>(cmd: string) => Promise<T>;
}

export async function syncWindowVibrancy(): Promise<VibrancyMode> {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__?: TauriInternals }
  ).__TAURI_INTERNALS__;

  let mode: VibrancyMode = "none";
  if (internals?.invoke) {
    try {
      const result = await internals.invoke<VibrancyMode>("vibrancy_mode");
      if (result === "mica" || result === "acrylic" || result === "none") {
        mode = result;
      }
    } catch {
      mode = "none";
    }
  }

  document.documentElement.dataset.vibrancy = mode;
  return mode;
}
