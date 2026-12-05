#!/usr/bin/env node

import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dirname, "..");
const preludeWebWgsl = readFileSync(
  join(repoRoot, "shaders/prelude_web.wgsl"),
  "utf8",
);
const compositorWgsl = readFileSync(
  join(repoRoot, "shaders/common/compositor.wgsl"),
  "utf8",
);
const wasmPath = join(
  repoRoot,
  "target/wasm32-unknown-unknown/release/render.wasm",
);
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
const renderWasmB64 = readFileSync(wasmPath).toString("base64");
const nativeParityJson = execFileSync(
  "cargo",
  ["run", "-p", "render", "--example", "cursor_atlas_parity", "--quiet"],
  { cwd: repoRoot, encoding: "utf8" },
).trim();

const edgeCandidates = [
  "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];
let browserExe = null;
for (const c of edgeCandidates) {
  if (existsSync(c)) {
    browserExe = c;
    break;
  }
}
if (!browserExe) {
  throw new Error("Could not locate msedge.exe or chrome.exe");
}

const workDir = mkdtempSync(join(tmpdir(), "recorder-m37-framing-"));
const profileDir = join(workDir, "profile");

const html = `<!doctype html>
<html>
<head><meta charset="utf-8"><title>M3.7 Framing & Vector Cursor Atlas Verification</title></head>
<body>
<pre id="out">Running M3.7 Framing & Vector Cursor Atlas Verification...</pre>
<script type="module">
const PRELUDE_WEB_WGSL =${JSON.stringify(preludeWebWgsl)};
const COMPOSITOR_WGSL =${JSON.stringify(compositorWgsl)};
const RENDER_WASM_B64 =${JSON.stringify(renderWasmB64)};
const NATIVE_PARITY =${nativeParityJson};
const MIP_DOWNSAMPLE_WGSL = \`
@group(0) @binding(0) var prev_tex: texture_2d<f32>;
@group(0) @binding(1) var lin_samp: sampler;
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_mip(@builtin(vertex_index) idx: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VsOut; o.pos = vec4<f32>(p[idx], 0.0, 1.0); o.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5); return o;
}
@fragment fn fs_mip(in: VsOut) -> @location(0) vec4<f32> {
  return textureSampleLevel(prev_tex, lin_samp, in.uv, 0.0);
}\`;

function decodeB64(b64) {
  const bin = atob(b64);
  const arr = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
  return arr;
}
function srgbToLin(c) {
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}
function parseHex(hex) {
  const s = hex.replace("#", "");
  return [
    srgbToLin(parseInt(s.slice(0, 2), 16) / 255),
    srgbToLin(parseInt(s.slice(2, 4), 16) / 255),
    srgbToLin(parseInt(s.slice(4, 6), 16) / 255),
  ];
}
function hex64(v) {
  return "0x" + BigInt.asUintN(64, v).toString(16).padStart(16, "0");
}

function buildUniforms(cfg) {
  const {
    srcW, srcH, outW, outH, zoom, cx, cy, paddingPx, cornerRadiusPx,
    shadowBlur, shadowOpacity, shadowOffsetY,
    bgKind, bgAngleDeg, bgStops, bgImgW, bgImgH, bgMaxMip,
    cursor, ripple,
  } = cfg;
  const maxPad = Math.max(0, (Math.min(outW, outH) - 2) * 0.5);
  const pad = Math.min(maxPad, Math.max(0, paddingPx));
  const availW = Math.max(1, outW - 2 * pad);
  const availH = Math.max(1, outH - 2 * pad);
  const fit = Math.min(availW / srcW, availH / srcH);
  const contentW = Math.min(outW, Math.max(1, Math.round(srcW * fit)));
  const contentH = Math.min(outH, Math.max(1, Math.round(srcH * fit)));
  const contentX = Math.floor((outW - contentW) * 0.5);
  const contentY = Math.floor((outH - contentH) * 0.5);

  const visW = srcW / Math.max(1, zoom);
  const visH = srcH / Math.max(1, zoom);
  const sx = visW / contentW;
  const sy = visH / contentH;
  const cropX = Math.min(Math.max(0, srcW - visW), Math.max(0, cx * srcW - visW * 0.5));
  const cropY = Math.min(Math.max(0, srcH - visH), Math.max(0, cy * srcH - visH * 0.5));
  const tx = cropX - contentX * sx;
  const ty = cropY - contentY * sy;

  const invSx = 1 / sx;
  const invSy = 1 / sy;
  let cDrawX = 0, cDrawY = 0, cDrawW = 0, cDrawH = 0, cUv = [0, 0, 1, 1], cAlpha = 0;
  if (cursor && cursor.alpha > 0) {
    const ox = (cursor.srcX - tx) * invSx;
    const oy = (cursor.srcY - ty) * invSy;
    cDrawW = cursor.baseSizePx * cursor.scale * invSx;
    cDrawH = cursor.baseSizePx * cursor.scale * invSy;
    cDrawX = ox - cursor.hotspotNormX * cDrawW;
    cDrawY = oy - cursor.hotspotNormY * cDrawH;
    cUv = cursor.uvRect;
    cAlpha = cursor.alpha;
  }

  let rOx = 0, rOy = 0, rRad = 0, rAlpha = 0;
  if (ripple && ripple.alpha > 0) {
    rOx = (ripple.srcX - tx) * invSx;
    rOy = (ripple.srcY - ty) * invSy;
    rRad = ripple.radiusSrcPx * 0.5 * (invSx + invSy);
    rAlpha = ripple.alpha;
  }

  const s = [[0,0,0,0], [0,0,0,1], [0,0,0,1], [0,0,0,1]];
  for (let i = 0; i < Math.min(4, bgStops.length); i++) {
    const rgb = parseHex(bgStops[i].color);
    s[i] = [rgb[0], rgb[1], rgb[2], bgStops[i].offset];
  }

  return new Float32Array([
    srcW, srcH, outW, outH,
    contentX, contentY, contentW, contentH,
    sx, 0, tx, sx,
    0, sy, ty, sy,
    1, 10, 0, 0.35,
    cornerRadiusPx, shadowBlur, shadowOpacity, shadowOffsetY,
    bgKind, (bgAngleDeg * Math.PI) / 180, Math.max(1, bgStops.length), bgMaxMip,
    bgImgW, bgImgH, 0, 0,
    ...s[0], ...s[1], ...s[2], ...s[3],
    cDrawX, cDrawY, cDrawW, cDrawH,
    ...cUv,
    cAlpha, 1, 0, 0,
    rOx, rOy, rRad, rAlpha,
  ]);
}

function measureSharpness(rgba, bpr, x0, y0, w, h) {
  let maxGrad = 0;
  let strongEdges = 0;
  let totalGrad = 0;
  for (let y = y0; y < y0 + h - 1; y++) {
    for (let x = x0; x < x0 + w - 1; x++) {
      const i0 = y * bpr + x * 4;
      const ix = y * bpr + (x + 1) * 4;
      const iy = (y + 1) * bpr + x * 4;
      const l0 = 0.2126 * rgba[i0] + 0.7152 * rgba[i0 + 1] + 0.0722 * rgba[i0 + 2];
      const lx = 0.2126 * rgba[ix] + 0.7152 * rgba[ix + 1] + 0.0722 * rgba[ix + 2];
      const ly = 0.2126 * rgba[iy] + 0.7152 * rgba[iy + 1] + 0.0722 * rgba[iy + 2];
      const g = Math.hypot(lx - l0, ly - l0);
      if (g > maxGrad) maxGrad = g;
      if (g > 120) strongEdges++;
      totalGrad += g;
    }
  }
  return { maxGrad, strongEdges, meanGrad: totalGrad / Math.max(1, w * h) };
}

async function run() {
  if (!navigator.gpu) throw new Error("WebGPU unavailable");
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
  if (!adapter) throw new Error("No WebGPU adapter");
  const device = await adapter.requestDevice();

  const { instance } = await WebAssembly.instantiate(decodeB64(RENDER_WASM_B64), {});
  const wasm = instance.exports;

  function rasterizeBucket(reqPx) {
    const b = wasm.wasm_cursor_bucket_px(reqPx);
    const w = wasm.wasm_cursor_atlas_width(b);
    const h = wasm.wasm_cursor_atlas_height(b);
    const len = w * h * 4;
    const ptr = wasm.wasm_alloc_u8(len);
    const hash = wasm.wasm_rasterize_cursor_atlas(b, ptr, len);
    const rgba = new Uint8Array(wasm.memory.buffer, ptr, len).slice();
    wasm.wasm_free_u8(ptr, len);
    const cell = b + 4;
    const arrowUv = [2 / w, 2 / h, b / w, b / h];
    const ibeamUv = [(cell + 2) / w, 2 / h, b / w, b / h];
    return { bucketPx: b, width: w, height: h, rgba, hashHex: hex64(hash), arrowUv, ibeamUv };
  }

  const atlas32 = rasterizeBucket(32);
  const atlas64 = rasterizeBucket(64);
  const atlas128 = rasterizeBucket(96);
  const nativeMap = Object.fromEntries(NATIVE_PARITY.map((p) => [p.bucket_px, p.bit_hash_hex]));
  const browserWasmParity = {
    b32: atlas32.hashHex === nativeMap[32],
    b64: atlas64.hashHex === nativeMap[64],
    b128: atlas128.hashHex === nativeMap[128],
    bucketFor96px: atlas128.bucketPx,
  };

  const SRC_W = 1920, SRC_H = 1080, OUT_W = 1920, OUT_H = 1080;

  const srcCanvas = new OffscreenCanvas(SRC_W, SRC_H);
  const sctx = srcCanvas.getContext("2d");
  sctx.fillStyle = "#404550";
  sctx.fillRect(0, 0, SRC_W, SRC_H);
  const vf = new VideoFrame(srcCanvas, { timestamp: 0 });

  const pass0Mod = device.createShaderModule({ code: PRELUDE_WEB_WGSL });
  const mipMod = device.createShaderModule({ code: MIP_DOWNSAMPLE_WGSL });
  const compMod = device.createShaderModule({ code: COMPOSITOR_WGSL });
  for (const [name, mod] of [["prelude_web", pass0Mod], ["mip", mipMod], ["compositor", compMod]]) {
    const ci = await mod.getCompilationInfo();
    const errs = ci.messages.filter((m) => m.type === "error");
    if (errs.length > 0) throw new Error(\`\${name} WGSL error: \${errs.map((e) => e.message).join("; ")}\`);
  }

  const pass0Pipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: pass0Mod, entryPoint: "vs_fullscreen" },
    fragment: { module: pass0Mod, entryPoint: "fs_pass0_web", targets: [{ format: "rgba16float" }] },
  });
  const mipPipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: mipMod, entryPoint: "vs_mip" },
    fragment: { module: mipMod, entryPoint: "fs_mip", targets: [{ format: "rgba16float" }] },
  });
  const compPipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: compMod, entryPoint: "vs_compositor" },
    fragment: { module: compMod, entryPoint: "fs_compositor", targets: [{ format: "rgba8unorm" }] },
  });
  const linearSampler = device.createSampler({
    magFilter: "linear", minFilter: "linear", mipmapFilter: "linear",
    addressModeU: "clamp-to-edge", addressModeV: "clamp-to-edge",
  });

  const srcMipCount = Math.floor(Math.log2(Math.max(SRC_W, SRC_H))) + 1;
  const workingTex = device.createTexture({
    size: [SRC_W, SRC_H], mipLevelCount: srcMipCount, format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  const outTex = device.createTexture({
    size: [OUT_W, OUT_H], format: "rgba8unorm",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
  });
  const uniformBuf = device.createBuffer({
    size: 256, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });
  const bytesPerRow = Math.ceil((OUT_W * 4) / 256) * 256;
  const readBuf = device.createBuffer({
    size: bytesPerRow * OUT_H, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  });

  {
    const enc = device.createCommandEncoder();
    const ext = device.importExternalTexture({ source: vf });
    const p0 = enc.beginRenderPass({ colorAttachments: [{ view: workingTex.createView({ baseMipLevel: 0, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
    p0.setPipeline(pass0Pipe);
    p0.setBindGroup(0, device.createBindGroup({
      layout: pass0Pipe.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: ext }, { binding: 1, resource: linearSampler }],
    }));
    p0.draw(3); p0.end();
    for (let lvl = 1; lvl < srcMipCount; lvl++) {
      const pm = enc.beginRenderPass({ colorAttachments: [{ view: workingTex.createView({ baseMipLevel: lvl, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
      pm.setPipeline(mipPipe);
      pm.setBindGroup(0, device.createBindGroup({
        layout: mipPipe.getBindGroupLayout(0),
        entries: [{ binding: 0, resource: workingTex.createView({ baseMipLevel: lvl - 1, mipLevelCount: 1 }) }, { binding: 1, resource: linearSampler }],
      }));
      pm.draw(3); pm.end();
    }
    device.queue.submit([enc.finish()]);
  }

  const BG_W = 2560, BG_H = 1440;
  const bgMipCount = Math.floor(Math.log2(Math.max(BG_W, BG_H))) + 1;
  const bgData = new Uint8Array(BG_W * BG_H * 4);
  for (let y = 0; y < BG_H; y++) {
    for (let x = 0; x < BG_W; x++) {
      const idx = (y * BG_W + x) * 4;
      const stripe = ((x >> 4) ^ (y >> 4)) & 1;
      bgData[idx] = stripe ? 60 : 40;
      bgData[idx + 1] = stripe ? 140 : 100;
      bgData[idx + 2] = stripe ? 180 : 140;
      bgData[idx + 3] = 255;
    }
  }
  const bgStaging = device.createTexture({
    size: [BG_W, BG_H], mipLevelCount: 1, format: "rgba8unorm-srgb",
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  device.queue.writeTexture({ texture: bgStaging }, bgData, { bytesPerRow: BG_W * 4, rowsPerImage: BG_H }, [BG_W, BG_H]);
  const bgImageTex = device.createTexture({
    size: [BG_W, BG_H], mipLevelCount: bgMipCount, format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  {
    const enc = device.createCommandEncoder();
    const p0 = enc.beginRenderPass({ colorAttachments: [{ view: bgImageTex.createView({ baseMipLevel: 0, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
    p0.setPipeline(mipPipe);
    p0.setBindGroup(0, device.createBindGroup({ layout: mipPipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: bgStaging.createView() }, { binding: 1, resource: linearSampler }] }));
    p0.draw(3); p0.end();
    for (let lvl = 1; lvl < bgMipCount; lvl++) {
      const pm = enc.beginRenderPass({ colorAttachments: [{ view: bgImageTex.createView({ baseMipLevel: lvl, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
      pm.setPipeline(mipPipe);
      pm.setBindGroup(0, device.createBindGroup({ layout: mipPipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: bgImageTex.createView({ baseMipLevel: lvl - 1, mipLevelCount: 1 }) }, { binding: 1, resource: linearSampler }] }));
      pm.draw(3); pm.end();
    }
    device.queue.submit([enc.finish()]);
  }
  bgStaging.destroy();

  function makeCursorTex(atlas) {
    const t = device.createTexture({
      size: [atlas.width, atlas.height], mipLevelCount: 1, format: "rgba8unorm",
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
    });
    device.queue.writeTexture({ texture: t }, atlas.rgba, { bytesPerRow: atlas.width * 4, rowsPerImage: atlas.height }, [atlas.width, atlas.height]);
    return t;
  }
  const tex32 = makeCursorTex(atlas32);
  const tex64 = makeCursorTex(atlas64);
  const tex128 = makeCursorTex(atlas128);

  async function renderReadback(cfg, cursorTex) {
    const u = buildUniforms(cfg);
    device.queue.writeBuffer(uniformBuf, 0, u);
    const enc = device.createCommandEncoder();
    const pc = enc.beginRenderPass({ colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }] });
    pc.setPipeline(compPipe);
    pc.setBindGroup(0, device.createBindGroup({
      layout: compPipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: workingTex.createView() },
        { binding: 1, resource: linearSampler },
        { binding: 2, resource: { buffer: uniformBuf } },
        { binding: 3, resource: bgImageTex.createView() },
        { binding: 4, resource: cursorTex.createView() },
      ],
    }));
    pc.draw(3); pc.end();
    enc.copyTextureToBuffer({ texture: outTex }, { buffer: readBuf, bytesPerRow }, [OUT_W, OUT_H]);
    device.queue.submit([enc.finish()]);
    await readBuf.mapAsync(GPUMapMode.READ);
    const rgba = new Uint8Array(readBuf.getMappedRange()).slice();
    readBuf.unmap();
    return { u, rgba };
  }

  const pxAt = (rgba, x, y) => {
    const i = y * bytesPerRow + x * 4;
    return [rgba[i], rgba[i + 1], rgba[i + 2]];
  };

  const solidRes = await renderReadback({
    srcW: SRC_W, srcH: SRC_H, outW: OUT_W, outH: OUT_H,
    zoom: 1.0, cx: 0.5, cy: 0.5,
    paddingPx: 80, cornerRadiusPx: 24,
    shadowBlur: 36, shadowOpacity: 0.6, shadowOffsetY: 16,
    bgKind: 0, bgAngleDeg: 135, bgStops: [{ color: "#324864", offset: 0 }],
    bgImgW: BG_W, bgImgH: BG_H, bgMaxMip: bgMipCount - 1,
    cursor: null, ripple: { srcX: 960, srcY: 540, radiusSrcPx: 40, alpha: 0.6 },
  }, tex32);

  const solidCornerPx = pxAt(solidRes.rgba, 4, 4);
  const solidErr = Math.max(
    Math.abs(solidCornerPx[0] - 50),
    Math.abs(solidCornerPx[1] - 72),
    Math.abs(solidCornerPx[2] - 100),
  );

  const cX = Math.round(solidRes.u[4]);
  const cY = Math.round(solidRes.u[5]);
  const cW = Math.round(solidRes.u[6]);
  const cH = Math.round(solidRes.u[7]);

  const roundedOutCorner = pxAt(solidRes.rgba, cX + 1, cY + 1);
  const contentInterior = pxAt(solidRes.rgba, cX + 120, cY + 120);

  const shadowNear = pxAt(solidRes.rgba, cX + Math.floor(cW / 2), cY + cH + 10);
  const shadowMid = pxAt(solidRes.rgba, cX + Math.floor(cW / 2), cY + cH + 34);
  const shadowFar = pxAt(solidRes.rgba, cX + Math.floor(cW / 2), OUT_H - 4);
  const luma = (p) => 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];

  const rippleCenter = pxAt(solidRes.rgba, 960, 540);
  const rippleOutRad = Math.round(solidRes.u[62]);
  const rippleRingPx = pxAt(solidRes.rgba, 960 + rippleOutRad, 540);

  const gradRes = await renderReadback({
    srcW: SRC_W, srcH: SRC_H, outW: OUT_W, outH: OUT_H,
    zoom: 1.0, cx: 0.5, cy: 0.5,
    paddingPx: 80, cornerRadiusPx: 16,
    shadowBlur: 0, shadowOpacity: 0, shadowOffsetY: 0,
    bgKind: 1, bgAngleDeg: 135,
    bgStops: [
      { color: "#10141c", offset: 0.0 },
      { color: "#607898", offset: 0.5 },
      { color: "#d8e4f0", offset: 1.0 },
    ],
    bgImgW: BG_W, bgImgH: BG_H, bgMaxMip: bgMipCount - 1,
    cursor: null, ripple: null,
  }, tex32);
  const gradTL = pxAt(gradRes.rgba, 8, 8);
  const gradTR = pxAt(gradRes.rgba, OUT_W - 8, 8);
  const gradBR = pxAt(gradRes.rgba, OUT_W - 8, OUT_H - 8);

  const imgRes = await renderReadback({
    srcW: SRC_W, srcH: SRC_H, outW: OUT_W, outH: OUT_H,
    zoom: 1.0, cx: 0.5, cy: 0.5,
    paddingPx: 80, cornerRadiusPx: 16,
    shadowBlur: 0, shadowOpacity: 0, shadowOffsetY: 0,
    bgKind: 2, bgAngleDeg: 0, bgStops: [{ color: "#000000", offset: 0 }],
    bgImgW: BG_W, bgImgH: BG_H, bgMaxMip: bgMipCount - 1,
    cursor: null, ripple: null,
  }, tex32);
  const imgBgPx = pxAt(imgRes.rgba, 20, 20);

  async function evalZoomCursor(zoom, vecAtlas, vecTex, kindUvKey) {
    const baseCfg = {
      srcW: SRC_W, srcH: SRC_H, outW: OUT_W, outH: OUT_H,
      zoom, cx: 0.5, cy: 0.5,
      paddingPx: 0, cornerRadiusPx: 0,
      shadowBlur: 0, shadowOpacity: 0, shadowOffsetY: 0,
      bgKind: 0, bgAngleDeg: 0, bgStops: [{ color: "#141416", offset: 0 }],
      bgImgW: BG_W, bgImgH: BG_H, bgMaxMip: bgMipCount - 1,
      ripple: null,
    };
    const vecFrame = await renderReadback({
      ...baseCfg,
      cursor: {
        srcX: 960, srcY: 540, baseSizePx: 32, scale: 1.0, alpha: 1.0,
        hotspotNormX: kindUvKey === "arrowUv" ? 6 / 32 : 0.5,
        hotspotNormY: kindUvKey === "arrowUv" ? 4 / 32 : 0.5,
        uvRect: vecAtlas[kindUvKey],
      },
    }, vecTex);

    const bmpFrame = await renderReadback({
      ...baseCfg,
      cursor: {
        srcX: 960, srcY: 540, baseSizePx: 32, scale: 1.0, alpha: 1.0,
        hotspotNormX: kindUvKey === "arrowUv" ? 6 / 32 : 0.5,
        hotspotNormY: kindUvKey === "arrowUv" ? 4 / 32 : 0.5,
        uvRect: atlas32[kindUvKey],
      },
    }, tex32);

    const boxHalf = Math.ceil(32 * zoom * 0.8) + 8;
    const x0 = Math.max(0, 960 - boxHalf);
    const y0 = Math.max(0, 540 - boxHalf);
    const boxSize = Math.min(OUT_W - x0, boxHalf * 2);

    let diffPixels = 0;
    let maxDiff = 0;
    for (let y = y0; y < y0 + boxSize; y++) {
      for (let x = x0; x < x0 + boxSize; x++) {
        const i = y * bytesPerRow + x * 4;
        const d = Math.max(
          Math.abs(vecFrame.rgba[i] - bmpFrame.rgba[i]),
          Math.abs(vecFrame.rgba[i + 1] - bmpFrame.rgba[i + 1]),
          Math.abs(vecFrame.rgba[i + 2] - bmpFrame.rgba[i + 2]),
        );
        if (d > 4) diffPixels++;
        if (d > maxDiff) maxDiff = d;
      }
    }
    const vecSharp = measureSharpness(vecFrame.rgba, bytesPerRow, x0, y0, boxSize, boxSize);
    const bmpSharp = measureSharpness(bmpFrame.rgba, bytesPerRow, x0, y0, boxSize, boxSize);
    return {
      zoom,
      bucketPx: vecAtlas.bucketPx,
      diffPixels,
      maxDiff,
      vecMaxGrad: Number(vecSharp.maxGrad.toFixed(1)),
      bmpMaxGrad: Number(bmpSharp.maxGrad.toFixed(1)),
      vecStrongEdges: vecSharp.strongEdges,
      bmpStrongEdges: bmpSharp.strongEdges,
    };
  }

  const arrow1x = await evalZoomCursor(1.0, atlas32, tex32, "arrowUv");
  const arrow2x = await evalZoomCursor(2.0, atlas64, tex64, "arrowUv");
  const arrow3x = await evalZoomCursor(3.0, atlas128, tex128, "arrowUv");
  const ibeam3x = await evalZoomCursor(3.0, atlas128, tex128, "ibeamUv");

  const benchU = buildUniforms({
    srcW: SRC_W, srcH: SRC_H, outW: OUT_W, outH: OUT_H,
    zoom: 3.0, cx: 0.5, cy: 0.5,
    paddingPx: 48, cornerRadiusPx: 16,
    shadowBlur: 32, shadowOpacity: 0.45, shadowOffsetY: 12,
    bgKind: 1, bgAngleDeg: 135,
    bgStops: [{ color: "#121316", offset: 0 }, { color: "#27282e", offset: 1 }],
    bgImgW: BG_W, bgImgH: BG_H, bgMaxMip: bgMipCount - 1,
    cursor: { srcX: 960, srcY: 540, baseSizePx: 32, scale: 1.0, alpha: 1.0, hotspotNormX: 6 / 32, hotspotNormY: 4 / 32, uvRect: atlas128.arrowUv },
    ripple: { srcX: 960, srcY: 540, radiusSrcPx: 28, alpha: 0.45 },
  });
  device.queue.writeBuffer(uniformBuf, 0, benchU);
  const N = 30;
  const t0 = performance.now();
  for (let i = 0; i < N; i++) {
    const enc = device.createCommandEncoder();
    const pc = enc.beginRenderPass({ colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }] });
    pc.setPipeline(compPipe);
    pc.setBindGroup(0, device.createBindGroup({
      layout: compPipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: workingTex.createView() },
        { binding: 1, resource: linearSampler },
        { binding: 2, resource: { buffer: uniformBuf } },
        { binding: 3, resource: bgImageTex.createView() },
        { binding: 4, resource: tex128.createView() },
      ],
    }));
    pc.draw(3); pc.end();
    device.queue.submit([enc.finish()]);
  }
  await device.queue.onSubmittedWorkDone();
  const fullFramingAvgMs = Number(((performance.now() - t0) / N).toFixed(3));

  vf.close();
  workingTex.destroy();
  bgImageTex.destroy();
  tex32.destroy();
  tex64.destroy();
  tex128.destroy();
  outTex.destroy();
  uniformBuf.destroy();
  readBuf.destroy();

  return {
    ok: true,
    browserWasmParity,
    solidBackground: { pixel: solidCornerPx, maxAbsErr: solidErr },
    roundedSdfAndShadow: {
      roundedOutCorner,
      contentInterior,
      shadowNearLuma: Number(luma(shadowNear).toFixed(1)),
      shadowMidLuma: Number(luma(shadowMid).toFixed(1)),
      shadowFarLuma: Number(luma(shadowFar).toFixed(1)),
      rippleCenterLuma: Number(luma(rippleCenter).toFixed(1)),
      rippleRingLuma: Number(luma(rippleRingPx).toFixed(1)),
    },
    gradientBackground: { topLeft: gradTL, topRight: gradTR, bottomRight: gradBR },
    imageBackground: { pixel: imgBgPx },
    cursorZoomDiff: { arrow1x, arrow2x, arrow3x, ibeam3x },
    perfMsFullFraming1080p: fullFramingAvgMs,
  };
}

run()
  .then((res) => {
    document.getElementById("out").textContent = JSON.stringify(res, null, 2);
    return fetch("/report", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(res) });
  })
  .catch((err) => {
    const payload = { ok: false, error: String(err?.stack ?? err) };
    document.getElementById("out").textContent = JSON.stringify(payload, null, 2);
    return fetch("/report", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(payload) });
  });
</script>
</body>
</html>`;

let resolveReport;
const reportPromise = new Promise((r) => {
  resolveReport = r;
});
const server = http.createServer((req, res) => {
  if (req.url === "/report" && req.method === "POST") {
    let body = "";
    req.on("data", (c) => {
      body += c;
    });
    req.on("end", () => {
      res.writeHead(200);
      res.end("ok");
      resolveReport(JSON.parse(body));
    });
    return;
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(html);
});

await new Promise((r) => server.listen(0, "127.0.0.1", r));
const { port } = server.address();

const child = spawn(
  browserExe,
  [
    "--headless=new",
    "--enable-unsafe-webgpu",
    "--ignore-gpu-blocklist",
    "--no-first-run",
    "--no-default-browser-check",
    `--user-data-dir=${profileDir}`,
    `http://127.0.0.1:${port}/`,
  ],
  { stdio: "ignore" },
);

const result = await Promise.race([
  reportPromise,
  new Promise((_, rej) =>
    setTimeout(() => rej(new Error("M3.7 framing/cursor test timed out")), 45_000),
  ),
]);

try {
  child.kill();
} catch {

}
server.close();
setTimeout(() => {
  try {
    rmSync(workDir, { recursive: true, force: true });
  } catch {

  }
}, 400);

console.log(JSON.stringify(result, null, 2));

if (!result.ok) {
  console.error("M3.7 verification failed:", result.error);
  process.exit(1);
}

const failures = [];
if (
  !result.browserWasmParity.b32 ||
  !result.browserWasmParity.b64 ||
  !result.browserWasmParity.b128 ||
  result.browserWasmParity.bucketFor96px !== 128
) {
  failures.push(`Browser WASM resvg parity failed: ${JSON.stringify(result.browserWasmParity)}`);
}
if (result.solidBackground.maxAbsErr > 1) {
  failures.push(`Solid background error ${result.solidBackground.maxAbsErr} > 1`);
}
const rs = result.roundedSdfAndShadow;
if (Math.abs(rs.roundedOutCorner[2] - rs.contentInterior[2]) < 5) {
  failures.push("Rounded corner SDF did not clip corner outside content radius");
}
if (!(rs.shadowNearLuma < rs.shadowMidLuma && rs.shadowMidLuma < rs.shadowFarLuma)) {
  failures.push(`Analytic shadow falloff not monotonic: ${JSON.stringify(rs)}`);
}
if (!(rs.rippleRingLuma > rs.rippleCenterLuma + 20)) {
  failures.push(`Click ripple SDF ring not visible: center=${rs.rippleCenterLuma}, ring=${rs.rippleRingLuma}`);
}
const g = result.gradientBackground;
if (!(g.topLeft[0] < g.topRight[0] && g.topRight[0] < g.bottomRight[0])) {
  failures.push(`Analytic 135deg gradient not monotonic: ${JSON.stringify(g)}`);
}
if (!(result.imageBackground.pixel[2] > result.imageBackground.pixel[0] + 40)) {
  failures.push(`Mipmapped image background unexpected pixel: ${JSON.stringify(result.imageBackground)}`);
}
const c = result.cursorZoomDiff;
if (c.arrow1x.diffPixels !== 0) {
  failures.push(`At 1x zoom (32px), vector bucket 32 and 32px baseline should match (diff=${c.arrow1x.diffPixels})`);
}
if (c.arrow2x.diffPixels === 0 || c.arrow3x.diffPixels === 0 || c.ibeam3x.diffPixels === 0) {
  failures.push("Vector cursor at 2x/3x zoom did not upgrade resolution over 32px bitmap");
}
if (c.arrow3x.vecStrongEdges <= c.arrow3x.bmpStrongEdges) {
  failures.push(
    `3x vector arrow edges not sharper than 32px bitmap: vec=${c.arrow3x.vecStrongEdges}, bmp=${c.arrow3x.bmpStrongEdges}`,
  );
}
if (c.ibeam3x.vecStrongEdges <= c.ibeam3x.bmpStrongEdges) {
  failures.push(
    `3x vector ibeam edges not sharper than 32px bitmap: vec=${c.ibeam3x.vecStrongEdges}, bmp=${c.ibeam3x.bmpStrongEdges}`,
  );
}
if (result.perfMsFullFraming1080p > 16.6) {
  failures.push(`Full framing + cursor GPU frame time ${result.perfMsFullFraming1080p} ms > 16.6 ms`);
}

if (failures.length > 0) {
  console.error("M3.7 acceptance checks failed:\n - " + failures.join("\n - "));
  process.exit(1);
}
