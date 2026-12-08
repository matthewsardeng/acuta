import type { ZoomSegment } from "./ipc";
import { MotionCoreWasm } from "./motionCoreWasm";
import type { BakedMotionTracks, CursorBakeInput } from "./motionCoreWasm";
import type {
  CameraOnlyBakeResult,
  MotionWorkerRequest,
  MotionWorkerResponse,
} from "./motionWorker";

export class MotionWorkerClient {
  private worker: Worker | null = null;
  private directWasm: Promise<MotionCoreWasm> | null = null;
  private lastDirectCursorX: Float32Array | null = null;
  private lastDirectCursorY: Float32Array | null = null;
  private nextRequestId = 1;
  private latestRequestId = 0;
  private inFlight = false;
  private pending: {
    req: MotionWorkerRequest;
    resolve: (res: BakedMotionTracks | CameraOnlyBakeResult | null) => void;
    reject: (err: Error) => void;
  } | null = null;
  private activeResolvers = new Map<
    number,
    {
      resolve: (res: BakedMotionTracks | CameraOnlyBakeResult | null) => void;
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

    const req: MotionWorkerRequest = { kind: "full", requestId, input };
    return new Promise<BakedMotionTracks | null>((resolve, reject) => {
      const wrappedResolve = (
        res: BakedMotionTracks | CameraOnlyBakeResult | null,
      ) => resolve(res as BakedMotionTracks | null);
      if (this.inFlight) {
        if (this.pending) {
          this.pending.resolve(null);
        }
        this.pending = { req, resolve: wrappedResolve, reject };
        return;
      }
      this.dispatchToWorker(req, wrappedResolve, reject);
    });
  }

  bakeCameraOnly(
    zoomSegments: ReadonlyArray<ZoomSegment>,
    sourceWidth: number,
    sourceHeight: number,
    cameraOmega = 10.0,
  ): Promise<CameraOnlyBakeResult | null> {
    if (this.disposed) {
      return Promise.resolve(null);
    }

    const requestId = this.nextRequestId;
    this.nextRequestId += 1;
    this.latestRequestId = requestId;

    if (!this.worker) {
      return this.bakeCameraDirect(
        requestId,
        zoomSegments,
        sourceWidth,
        sourceHeight,
        cameraOmega,
      );
    }

    const req: MotionWorkerRequest = {
      kind: "camera",
      requestId,
      zoomSegments,
      sourceWidth,
      sourceHeight,
      cameraOmega,
    };
    return new Promise<CameraOnlyBakeResult | null>((resolve, reject) => {
      const wrappedResolve = (
        res: BakedMotionTracks | CameraOnlyBakeResult | null,
      ) => resolve(res as CameraOnlyBakeResult | null);
      if (this.inFlight) {
        if (this.pending) {
          this.pending.resolve(null);
        }
        this.pending = { req, resolve: wrappedResolve, reject };
        return;
      }
      this.dispatchToWorker(req, wrappedResolve, reject);
    });
  }

  private dispatchToWorker(
    req: MotionWorkerRequest,
    resolve: (res: BakedMotionTracks | CameraOnlyBakeResult | null) => void,
    reject: (err: Error) => void,
  ): void {
    if (!this.worker) {
      resolve(null);
      return;
    }
    this.inFlight = true;
    this.activeResolvers.set(req.requestId, { resolve, reject });
    this.worker.postMessage(req);
  }

  private handleWorkerResponse(response: MotionWorkerResponse): void {
    this.inFlight = false;
    const entry = this.activeResolvers.get(response.requestId);
    this.activeResolvers.delete(response.requestId);

    if (entry) {
      if (response.error) {
        entry.reject(new Error(response.error));
      } else if (this.disposed || response.requestId < this.latestRequestId) {
        entry.resolve(null);
      } else if (response.kind === "camera") {
        entry.resolve(response.camera ?? null);
      } else {
        entry.resolve(response.tracks ?? null);
      }
    }

    if (this.pending && !this.disposed) {
      const next = this.pending;
      this.pending = null;
      this.dispatchToWorker(next.req, next.resolve, next.reject);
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
    this.lastDirectCursorX = tracks.cursorX;
    this.lastDirectCursorY = tracks.cursorY;
    if (this.disposed || requestId < this.latestRequestId) {
      return null;
    }
    return tracks;
  }

  private async bakeCameraDirect(
    requestId: number,
    zoomSegments: ReadonlyArray<ZoomSegment>,
    sourceWidth: number,
    sourceHeight: number,
    cameraOmega: number,
  ): Promise<CameraOnlyBakeResult | null> {
    if (!this.lastDirectCursorX || !this.lastDirectCursorY) {
      return null;
    }
    if (!this.directWasm) {
      this.directWasm = MotionCoreWasm.instantiate();
    }
    const wasm = await this.directWasm;
    if (this.disposed || requestId < this.latestRequestId) {
      return null;
    }
    const cam = wasm.bakeCameraTracks(
      this.lastDirectCursorX,
      this.lastDirectCursorY,
      zoomSegments,
      sourceWidth,
      sourceHeight,
      cameraOmega,
    );
    if (this.disposed || requestId < this.latestRequestId) {
      return null;
    }
    return {
      camCx: cam.camCx,
      camCy: cam.camCy,
      camZoom: cam.camZoom,
      cameraBitHashHex: cam.camHashHex,
    };
  }

  dispose(): void {
    this.disposed = true;
    this.lastDirectCursorX = null;
    this.lastDirectCursorY = null;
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
