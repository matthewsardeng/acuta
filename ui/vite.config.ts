import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { Plugin } from "vite";
import solidPlugin from "vite-plugin-solid";
import { defineConfig } from "vitest/config";

const VIRTUAL_SHADERS_ID = "virtual:recorder-shaders";
const RESOLVED_VIRTUAL_SHADERS_ID = `\0${VIRTUAL_SHADERS_ID}`;
const VIRTUAL_MOTION_WASM_ID = "virtual:motion-core-wasm";
const RESOLVED_VIRTUAL_MOTION_WASM_ID = `\0${VIRTUAL_MOTION_WASM_ID}`;
const VIRTUAL_MOTION_PARITY_ID = "virtual:motion-core-native-parity";
const RESOLVED_VIRTUAL_MOTION_PARITY_ID = `\0${VIRTUAL_MOTION_PARITY_ID}`;
const VIRTUAL_CAMERA_PARITY_ID = "virtual:motion-core-camera-parity";
const RESOLVED_VIRTUAL_CAMERA_PARITY_ID = `\0${VIRTUAL_CAMERA_PARITY_ID}`;
const VIRTUAL_RENDER_CURSOR_WASM_ID = "virtual:render-cursor-wasm";
const RESOLVED_VIRTUAL_RENDER_CURSOR_WASM_ID = `\0${VIRTUAL_RENDER_CURSOR_WASM_ID}`;
const VIRTUAL_RENDER_CURSOR_PARITY_ID = "virtual:render-cursor-parity";
const RESOLVED_VIRTUAL_RENDER_CURSOR_PARITY_ID = `\0${VIRTUAL_RENDER_CURSOR_PARITY_ID}`;

const MIP_DOWNSAMPLE_WGSL = `@group(0) @binding(0) var prev_tex: texture_2d<f32>;
@group(0) @binding(1) var lin_samp: sampler;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_mip(@builtin(vertex_index) idx: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0),
  );
  var o: VsOut;
  o.pos = vec4<f32>(p[idx], 0.0, 1.0);
  o.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5);
  return o;
}

@fragment
fn fs_mip(in: VsOut) -> @location(0) vec4<f32> {
  return textureSampleLevel(prev_tex, lin_samp, in.uv, 0.0);
}`;

function recorderWgslPlugin(): Plugin {
  const shadersDir = resolve(import.meta.dirname, "../shaders");
  const preludePath = resolve(shadersDir, "prelude_web.wgsl");
  const compositorPath = resolve(shadersDir, "common/compositor.wgsl");

  return {
    name: "recorder-wgsl-assembly",
    resolveId(id) {
      if (id === VIRTUAL_SHADERS_ID) {
        return RESOLVED_VIRTUAL_SHADERS_ID;
      }
      return undefined;
    },
    load(id) {
      if (id !== RESOLVED_VIRTUAL_SHADERS_ID) {
        return undefined;
      }
      this.addWatchFile(preludePath);
      this.addWatchFile(compositorPath);
      const prelude = readFileSync(preludePath, "utf8");
      const compositor = readFileSync(compositorPath, "utf8");
      const assembled = `${prelude}\n${compositor}`;
      return [
        `export const PRELUDE_WEB_WGSL = ${JSON.stringify(prelude)};`,
        `export const COMPOSITOR_WGSL = ${JSON.stringify(compositor)};`,
        `export const MIP_DOWNSAMPLE_WGSL = ${JSON.stringify(MIP_DOWNSAMPLE_WGSL)};`,
        `export const ASSEMBLED_WEB_WGSL = ${JSON.stringify(assembled)};`,
      ].join("\n");
    },
  };
}

function motionCoreWasmPlugin(): Plugin {
  const repoRoot = resolve(import.meta.dirname, "..");
  const wasmPath = resolve(
    repoRoot,
    "target/wasm32-unknown-unknown/release/motion_core.wasm",
  );

  return {
    name: "motion-core-wasm-virtual",
    resolveId(id) {
      if (id === VIRTUAL_MOTION_WASM_ID) {
        return RESOLVED_VIRTUAL_MOTION_WASM_ID;
      }
      if (id === VIRTUAL_MOTION_PARITY_ID) {
        return RESOLVED_VIRTUAL_MOTION_PARITY_ID;
      }
      if (id === VIRTUAL_CAMERA_PARITY_ID) {
        return RESOLVED_VIRTUAL_CAMERA_PARITY_ID;
      }
      return undefined;
    },
    load(id) {
      if (id === RESOLVED_VIRTUAL_CAMERA_PARITY_ID) {
        const stdout = execFileSync(
          "cargo",
          ["run", "-p", "motion-core", "--example", "camera_parity", "--quiet"],
          { cwd: repoRoot, encoding: "utf8" },
        );
        return `export const NATIVE_CAMERA_PARITY = ${stdout.trim()};`;
      }
      if (id === RESOLVED_VIRTUAL_MOTION_PARITY_ID) {
        const stdout = execFileSync(
          "cargo",
          ["run", "-p", "motion-core", "--example", "motion_parity", "--quiet"],
          { cwd: repoRoot, encoding: "utf8" },
        );
        return `export const NATIVE_MOTION_PARITY = ${stdout.trim()};`;
      }
      if (id !== RESOLVED_VIRTUAL_MOTION_WASM_ID) {
        return undefined;
      }
      if (!existsSync(wasmPath)) {
        execFileSync(
          "cargo",
          [
            "build",
            "-p",
            "motion-core",
            "--lib",
            "--target",
            "wasm32-unknown-unknown",
            "--release",
          ],
          { cwd: repoRoot, stdio: "inherit" },
        );
      }
      this.addWatchFile(wasmPath);
      const base64 = readFileSync(wasmPath).toString("base64");
      return `export const MOTION_CORE_WASM_BASE64 = ${JSON.stringify(base64)};`;
    },
  };
}

function renderCursorWasmPlugin(): Plugin {
  const repoRoot = resolve(import.meta.dirname, "..");
  const wasmPath = resolve(
    repoRoot,
    "target/wasm32-unknown-unknown/release/render.wasm",
  );

  return {
    name: "render-cursor-wasm-virtual",
    resolveId(id) {
      if (id === VIRTUAL_RENDER_CURSOR_WASM_ID) {
        return RESOLVED_VIRTUAL_RENDER_CURSOR_WASM_ID;
      }
      if (id === VIRTUAL_RENDER_CURSOR_PARITY_ID) {
        return RESOLVED_VIRTUAL_RENDER_CURSOR_PARITY_ID;
      }
      return undefined;
    },
    load(id) {
      if (id === RESOLVED_VIRTUAL_RENDER_CURSOR_PARITY_ID) {
        const stdout = execFileSync(
          "cargo",
          [
            "run",
            "-p",
            "render",
            "--example",
            "cursor_atlas_parity",
            "--quiet",
          ],
          { cwd: repoRoot, encoding: "utf8" },
        );
        return `export const NATIVE_CURSOR_ATLAS_PARITY = ${stdout.trim()};`;
      }
      if (id !== RESOLVED_VIRTUAL_RENDER_CURSOR_WASM_ID) {
        return undefined;
      }
      if (!existsSync(wasmPath)) {
        execFileSync(
          "cargo",
          [
            "build",
            "-p",
            "render",
            "--lib",
            "--target",
            "wasm32-unknown-unknown",
            "--release",
          ],
          { cwd: repoRoot, stdio: "inherit" },
        );
      }
      this.addWatchFile(wasmPath);
      const base64 = readFileSync(wasmPath).toString("base64");
      return `export const RENDER_CURSOR_WASM_BASE64 = ${JSON.stringify(base64)};`;
    },
  };
}

export default defineConfig({
  plugins: [
    recorderWgslPlugin(),
    motionCoreWasmPlugin(),
    renderCursorWasmPlugin(),
    solidPlugin(),
  ],
  worker: {
    format: "es",
    plugins: () => [motionCoreWasmPlugin()],
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    target: "es2022",
  },
  test: {
    include: ["src/**/*.test.ts"],
    css: true,
    fileParallelism: false,
  },
});
