import { MotionCoreWasm } from "./motionCoreWasm";
import type { BakedMotionTracks, CursorBakeInput } from "./motionCoreWasm";
import type { MotionWorkerRequest, MotionWorkerResponse } from "./motionWorker";

export class MotionWorkerClient {
  private worker: Worker | null = null;
  private directWasm: Promise<MotionCoreWasm> | null = null;
  private nextRequestId = 1;
  private latestRequestId = 0;
  private inFlight = false;
  private pending: {
    requestId: number;
    input: CursorBakeInput;
    resolve: (tracks: BakedMotionTracks | null) => void;
    reject: (err: Error) => void;
  } | null = null;
  private activeResolvers = new Map<
    number,
    {
      resolve: (tracks: BakedMotionTracks | null) => void;
      reject: (err: Error) => void;
    }
  >();
  private disposed = false;

  constructor(useWorker = typeof Worker !== "undefined") {
    if (useWorker && typeof Worker !== "undefined") {
      try {
        this.worker = new Worker(
          new URL("./motionWorker.ts", import.meta.url),
          { type: "module" },
        );
        this.worker.onmessage = (event: MessageEvent<MotionWorkerResponse>) => {
          this.handleWorkerResponse(event.data);
        };
        this.worker.onerror = (err) => {
          const error = new Error(err.message || "Motion worker error");
          for (const [, entry] of this.activeResolvers) {
            entry.reject(error);
          }
          this.activeResolvers.clear();
          this.inFlight = false;
        };
      } catch {
        this.worker = null;
      }
    }
  }

  bake(input: CursorBakeInput): Promise<BakedMotionTracks | null> {
    if (this.disposed) {
      return Promise.resolve(null);
    }

    const requestId = this.nextRequestId;
    this.nextRequestId += 1;
    this.latestRequestId = requestId;

    if (!this.worker) {
      return this.bakeDirect(requestId, input);
    }

    return new Promise<BakedMotionTracks | null>((resolve, reject) => {
      if (this.inFlight) {
        if (this.pending) {
          this.pending.resolve(null);
        }
        this.pending = { requestId, input, resolve, reject };
        return;
      }
      this.dispatchToWorker(requestId, input, resolve, reject);
    });
  }

  private dispatchToWorker(
    requestId: number,
    input: CursorBakeInput,
    resolve: (tracks: BakedMotionTracks | null) => void,
    reject: (err: Error) => void,
  ): void {
    if (!this.worker) {
      resolve(null);
      return;
    }
    this.inFlight = true;
    this.activeResolvers.set(requestId, { resolve, reject });
    const req: MotionWorkerRequest = { requestId, input };
    this.worker.postMessage(req);
  }

  private handleWorkerResponse(response: MotionWorkerResponse): void {
    this.inFlight = false;
    const entry = this.activeResolvers.get(response.requestId);
    this.activeResolvers.delete(response.requestId);

    if (entry) {
      if (response.error) {
        entry.reject(new Error(response.error));
      } else if (
        this.disposed ||
        response.requestId < this.latestRequestId ||
        !response.tracks
      ) {
        entry.resolve(null);
      } else {
        entry.resolve(response.tracks);
      }
    }

    if (this.pending && !this.disposed) {
      const next = this.pending;
      this.pending = null;
      this.dispatchToWorker(
        next.requestId,
        next.input,
        next.resolve,
        next.reject,
      );
    }
  }

  private async bakeDirect(
    requestId: number,
    input: CursorBakeInput,
  ): Promise<BakedMotionTracks | null> {
    if (!this.directWasm) {
      this.directWasm = MotionCoreWasm.instantiate();
    }
    const wasm = await this.directWasm;
    if (this.disposed || requestId < this.latestRequestId) {
      return null;
    }
    const tracks = wasm.bakeCursorMotion(input);
    if (this.disposed || requestId < this.latestRequestId) {
      return null;
    }
    return tracks;
  }

  dispose(): void {
    this.disposed = true;
    if (this.pending) {
      this.pending.resolve(null);
      this.pending = null;
    }
    for (const [, entry] of this.activeResolvers) {
      entry.resolve(null);
    }
    this.activeResolvers.clear();
    if (this.worker) {
      this.worker.terminate();
      this.worker = null;
    }
    if (this.directWasm) {
      void this.directWasm.then((w) => w.dispose());
      this.directWasm = null;
    }
  }
}
