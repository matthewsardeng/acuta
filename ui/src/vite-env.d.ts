declare module "virtual:recorder-shaders" {
  export const PRELUDE_WEB_WGSL: string;
  export const COMPOSITOR_WGSL: string;
  export const MIP_DOWNSAMPLE_WGSL: string;
  export const ASSEMBLED_WEB_WGSL: string;
}

declare module "virtual:motion-core-wasm" {
  export const MOTION_CORE_WASM_BASE64: string;
}

declare module "virtual:motion-core-native-parity" {
  export const NATIVE_MOTION_PARITY: ReadonlyArray<{
    seed: number;
    duration_ms: number;
    bit_hash_hex: string;
  }>;
}

declare module "virtual:motion-core-camera-parity" {
  export const NATIVE_CAMERA_PARITY: ReadonlyArray<{
    name: string;
    segments: ReadonlyArray<{
      id: string;
      origin: "auto" | "manual";
      edited: boolean;
      start_us: number;
      end_us: number;
      scale: number;
      target_kind: "follow_cursor" | "fixed_rect";
    }>;
    cam_hash_hex: string;
  }>;
}

declare module "virtual:render-cursor-wasm" {
  export const RENDER_CURSOR_WASM_BASE64: string;
}

declare module "virtual:render-cursor-parity" {
  export const NATIVE_CURSOR_ATLAS_PARITY: ReadonlyArray<{
    bucket_px: number;
    width: number;
    height: number;
    byte_len: number;
    bit_hash_hex: string;
  }>;
}
