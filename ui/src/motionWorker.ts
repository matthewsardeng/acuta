import {
  type BakedMotionTracks,
  type CursorBakeInput,
  MotionCoreWasm,
} from "./motionCoreWasm";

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
  postMessage(message: MotionWorkerResponse, transfer?: Transferable[]): void;
};

workerScope.onmessage = async (event: MessageEvent<MotionWorkerRequest>) => {
  const { requestId, input } = event.data;
  try {
    const wasm = await getWasm();
    const tracks = wasm.bakeCursorMotion(input);
    const transfer: Transferable[] = [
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
  } catch (err) {
    workerScope.postMessage({
      requestId,
      error: err instanceof Error ? err.message : String(err),
    });
  }
};
