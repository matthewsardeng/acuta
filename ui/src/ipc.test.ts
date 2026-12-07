import { afterEach, describe, expect, it, vi } from "vitest";
import { invokeCommand, isTauriRuntime, listenEvent } from "./ipc";

describe("ipc runtime bridge", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reports non-Tauri runtime in plain node/browser environments", () => {
    expect(isTauriRuntime()).toBe(false);
  });

  it("rejects invokeCommand clearly when Tauri runtime is unavailable", async () => {
    await expect(invokeCommand("health_check")).rejects.toThrow(
      "Tauri runtime unavailable for command 'health_check'",
    );
  });

  it("returns a safe unlisten no-op outside Tauri runtime", async () => {
    const unlisten = await listenEvent("recorder://state-changed", () => {});
    expect(typeof unlisten).toBe("function");
    unlisten();
  });

  it("delegates to global __TAURI__ hooks when present", async () => {
    const invoke = vi.fn().mockResolvedValue("ok");
    const unlistenSpy = vi.fn();
    const listen = vi.fn(
      async (
        _ev: string,
        cb: (event: { payload: { phase: string } }) => void,
      ) => {
        cb({ payload: { phase: "recording" } });
        return unlistenSpy;
      },
    );

    vi.stubGlobal("window", {
      __TAURI__: { core: { invoke }, event: { listen } },
    });

    expect(isTauriRuntime()).toBe(true);
    await expect(invokeCommand<string>("health_check")).resolves.toBe("ok");
    expect(invoke).toHaveBeenCalledWith("health_check", undefined);

    const received: Array<unknown> = [];
    const unlisten = await listenEvent("recorder://state-changed", (p) => {
      received.push(p);
    });
    expect(received).toEqual([{ phase: "recording" }]);
    unlisten();
    expect(unlistenSpy).toHaveBeenCalledTimes(1);
  });
});
