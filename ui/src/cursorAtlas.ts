import { RENDER_CURSOR_WASM_BASE64 } from "virtual:render-cursor-wasm";
import type { CursorShapeDef, TelemetryTimelineData } from "./ipc";

export const VECTOR_CURSOR_VIEWBOX_PX = 32;
export const ATLAS_GUTTER_PX = 2;
export const ATLAS_COLS = 4;
export const ATLAS_ROWS = 3;

export const CURSOR_BUCKET_SIZES = [
  16, 23, 32, 45, 64, 91, 128, 181, 256,
] as const;

export type VectorCursorKind =
  | "arrow"
  | "ibeam"
  | "hand"
  | "wait"
  | "resize_ns"
  | "resize_ew"
  | "resize_nesw"
  | "resize_nwse"
  | "crosshair"
  | "not_allowed"
  | "move";

export const VECTOR_CURSOR_KINDS: ReadonlyArray<VectorCursorKind> = [
  "arrow",
  "ibeam",
  "hand",
  "wait",
  "resize_ns",
  "resize_ew",
  "resize_nesw",
  "resize_nwse",
  "crosshair",
  "not_allowed",
  "move",
] as const;

const VECTOR_HOTSPOTS_VIEWBOX: Record<VectorCursorKind, [number, number]> = {
  arrow: [6, 4],
  ibeam: [16, 16],
  hand: [13, 4],
  wait: [16, 16],
  resize_ns: [16, 16],
  resize_ew: [16, 16],
  resize_nesw: [16, 16],
  resize_nwse: [16, 16],
  crosshair: [16, 16],
  not_allowed: [16, 16],
  move: [16, 16],
};

export interface CursorAtlasSlot {
  readonly kind: VectorCursorKind;
  readonly pxX: number;
  readonly pxY: number;
  readonly sizePx: number;
  readonly uvRect: readonly [number, number, number, number];
  readonly hotspotNormX: number;
  readonly hotspotNormY: number;
}

export interface RasterizedCursorAtlas {
  readonly bucketPx: number;
  readonly width: number;
  readonly height: number;

  readonly rgbaPremul: Uint8Array;
  readonly slots: Record<VectorCursorKind, CursorAtlasSlot>;
  readonly bitHashHex: string;
}

export interface DecodedCursorBitmap {
  readonly key: string;
  readonly width: number;
  readonly height: number;
  readonly hotspotNormX: number;
  readonly hotspotNormY: number;
  readonly rgbaPremul: Uint8Array;
}

export interface ActiveCursorShape {
  readonly visible: boolean;
  readonly vectorKind: VectorCursorKind;
  readonly shapeDef: CursorShapeDef | null;
}

export function normalizeVectorCursorKind(
  systemKind?: string | null,
): VectorCursorKind {
  if (!systemKind) {
    return "arrow";
  }
  const lower = systemKind.toLowerCase();
  if ((VECTOR_CURSOR_KINDS as ReadonlyArray<string>).includes(lower)) {
    return lower as VectorCursorKind;
  }
  return "arrow";
}

export function selectCursorBucketPx(effectivePx: number): number {
  if (!Number.isFinite(effectivePx) || effectivePx <= CURSOR_BUCKET_SIZES[0]) {
    return CURSOR_BUCKET_SIZES[0];
  }
  const needed = Math.ceil(effectivePx);
  for (const b of CURSOR_BUCKET_SIZES) {
    if (b >= needed) {
      return b;
    }
  }
  return CURSOR_BUCKET_SIZES.at(-1) ?? CURSOR_BUCKET_SIZES[0];
}

export function atlasDimensionsForBucket(bucketPx: number): {
  width: number;
  height: number;
} {
  const cellStride = bucketPx + 2 * ATLAS_GUTTER_PX;
  return {
    width: ATLAS_COLS * cellStride,
    height: ATLAS_ROWS * cellStride,
  };
}

export function computeAtlasSlots(
  bucketPx: number,
): Record<VectorCursorKind, CursorAtlasSlot> {
  const { width, height } = atlasDimensionsForBucket(bucketPx);
  const cellStride = bucketPx + 2 * ATLAS_GUTTER_PX;
  const invW = 1 / width;
  const invH = 1 / height;

  const out = {} as Record<VectorCursorKind, CursorAtlasSlot>;
  for (let idx = 0; idx < VECTOR_CURSOR_KINDS.length; idx += 1) {
    const kind = VECTOR_CURSOR_KINDS[idx];
    const col = idx % ATLAS_COLS;
    const row = Math.floor(idx / ATLAS_COLS);
    const pxX = col * cellStride + ATLAS_GUTTER_PX;
    const pxY = row * cellStride + ATLAS_GUTTER_PX;
    const [hx, hy] = VECTOR_HOTSPOTS_VIEWBOX[kind];
    out[kind] = {
      kind,
      pxX,
      pxY,
      sizePx: bucketPx,
      uvRect: [pxX * invW, pxY * invH, bucketPx * invW, bucketPx * invH],
      hotspotNormX: hx / VECTOR_CURSOR_VIEWBOX_PX,
      hotspotNormY: hy / VECTOR_CURSOR_VIEWBOX_PX,
    };
  }
  return out;
}

export function premultiplyStraightRgba(
  src: Uint8Array | Uint8ClampedArray,
): Uint8Array {
  const out = new Uint8Array(src.length);
  for (let i = 0; i + 3 < src.length; i += 4) {
    const a = src[i + 3];
    if (a === 255) {
      out[i] = src[i];
      out[i + 1] = src[i + 1];
      out[i + 2] = src[i + 2];
      out[i + 3] = 255;
    } else if (a === 0) {
      out[i] = 0;
      out[i + 1] = 0;
      out[i + 2] = 0;
      out[i + 3] = 0;
    } else {
      out[i] = Math.round((src[i] * a) / 255);
      out[i + 1] = Math.round((src[i + 1] * a) / 255);
      out[i + 2] = Math.round((src[i + 2] * a) / 255);
      out[i + 3] = a;
    }
  }
  return out;
}

export function resolveActiveCursorShape(
  timeline: TelemetryTimelineData | null,
  timeUs: number,
): ActiveCursorShape {
  if (!timeline || timeline.cursor_shapes.length === 0) {
    return { visible: true, vectorKind: "arrow", shapeDef: null };
  }
  const shapes = timeline.cursor_shapes;
  const safeT = Math.max(0, timeUs);
  let lo = 0;
  let hi = shapes.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (shapes[mid].t_us <= safeT) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  const idx = Math.max(0, lo - 1);
  const sample = shapes[idx];
  const def = timeline.cursor_shape_defs[String(sample.shape_id)] ?? null;
  return {
    visible: sample.visible,
    vectorKind: normalizeVectorCursorKind(def?.system_kind),
    shapeDef: def,
  };
}

interface RenderCursorWasmExports {
  memory: WebAssembly.Memory;
  wasm_alloc_u8(len: number): number;
  wasm_free_u8(ptr: number, len: number): void;
  wasm_cursor_bucket_px(effectivePx: number): number;
  wasm_cursor_atlas_width(requestedPx: number): number;
  wasm_cursor_atlas_height(requestedPx: number): number;
  wasm_rasterize_cursor_atlas(
    requestedPx: number,
    outRgbaPtr: number,
    outRgbaLen: number,
  ): bigint;
}

function decodeBase64ToBytes(base64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(base64);
  const bytes = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function formatHashHex(raw: bigint): string {
  const unsigned = BigInt.asUintN(64, raw);
  return `0x${unsigned.toString(16).padStart(16, "0")}`;
}

export class RenderCursorAtlasWasm {
  private readonly exports: RenderCursorWasmExports;
  private readonly cache = new Map<number, RasterizedCursorAtlas>();

  private constructor(exports: RenderCursorWasmExports) {
    this.exports = exports;
  }

  static async instantiate(): Promise<RenderCursorAtlasWasm> {
    const bytes = decodeBase64ToBytes(RENDER_CURSOR_WASM_BASE64);
    const { instance } = await WebAssembly.instantiate(bytes, {});
    return new RenderCursorAtlasWasm(
      instance.exports as unknown as RenderCursorWasmExports,
    );
  }

  selectBucketPx(effectivePx: number): number {
    return this.exports.wasm_cursor_bucket_px(effectivePx);
  }

  getOrRasterizeAtlas(effectivePx: number): RasterizedCursorAtlas {
    const bucketPx = this.exports.wasm_cursor_bucket_px(effectivePx);
    const cached = this.cache.get(bucketPx);
    if (cached) {
      return cached;
    }

    const e = this.exports;
    const width = e.wasm_cursor_atlas_width(bucketPx);
    const height = e.wasm_cursor_atlas_height(bucketPx);
    const byteLen = width * height * 4;
    const ptr = e.wasm_alloc_u8(byteLen);
    try {
      const hash = e.wasm_rasterize_cursor_atlas(bucketPx, ptr, byteLen);
      if (hash === 0n) {
        throw new Error(
          `resvg WASM rasterization failed for bucket ${bucketPx}px`,
        );
      }
      const rgbaPremul = new Uint8Array(e.memory.buffer, ptr, byteLen).slice();
      const atlas: RasterizedCursorAtlas = {
        bucketPx,
        width,
        height,
        rgbaPremul,
        slots: computeAtlasSlots(bucketPx),
        bitHashHex: formatHashHex(hash),
      };
      this.cache.set(bucketPx, atlas);
      return atlas;
    } finally {
      e.wasm_free_u8(ptr, byteLen);
    }
  }

  clearCache(): void {
    this.cache.clear();
  }
}
