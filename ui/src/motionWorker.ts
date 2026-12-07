import { MotionCoreWasm } from "./motionCoreWasm";
import type { BakedMotionTracks, CursorBakeInput } from "./motionCoreWasm";

export interface MotionWorkerRequest {
  requestId: number;
  input: CursorBakeInput;
}

export interface MotionWorkerResponse {
  requestId: number;
  tracks?: BakedMotionTracks;
  error?: string;
}

let wasmPromise: Promise<MotionCoreWasm> | null = null;

function getWasm(): Promise<MotionCoreWasm> {
  if (!wasmPromise) {
    wasmPromise = MotionCoreWasm.instantiate();
  }
  return wasmPromise;
}

const workerScope = self as unknown as {
  onmessage: ((event: MessageEvent<MotionWorkerRequest>) => void) | null;
  postMessage(
    message: MotionWorkerResponse,
    transfer?: Array<Transferable>,
  ): void;
};

workerScope.onmessage = (event: MessageEvent<MotionWorkerRequest>) => {
  const { requestId, input } = event.data;
  void (async () => {
    try {
      const wasm = await getWasm();
      const tracks = wasm.bakeCursorMotion(input);
      const transfer: Array<Transferable> = [
        tracks.cursorX.buffer,
        tracks.cursorY.buffer,
        tracks.cursorAlpha.buffer,
        tracks.cursorScale.buffer,
        tracks.camCx.buffer,
        tracks.camCy.buffer,
        tracks.camZoom.buffer,
        tracks.rippleProgress.buffer,
        tracks.rippleAlpha.buffer,
        tracks.rippleX.buffer,
        tracks.rippleY.buffer,
      ];
      workerScope.postMessage({ requestId, tracks }, transfer);
    } catch (error) {
      workerScope.postMessage({
        requestId,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  })();
};
