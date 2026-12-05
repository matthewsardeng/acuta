#!/usr/bin/env node

import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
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

const edgeCandidates = [
  "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];

let browserExe = null;
for (const c of edgeCandidates) {
  try {
    readFileSync(c, { flag: "r" });
    browserExe = c;
    break;
  } catch {

  }
}
if (!browserExe) {
  throw new Error("Could not locate msedge.exe or chrome.exe");
}

const workDir = mkdtempSync(join(tmpdir(), "recorder-m36-fidelity-"));
const profileDir = join(workDir, "profile");

const html = `<!doctype html>
<html>
<head><meta charset="utf-8"><title>M3.6 Zoom Fidelity Acceptance</title></head>
<body>
<pre id="out">Running M3.6 Zoom Fidelity Suite...</pre>
<script type="module">
const PRELUDE_WEB_WGSL =${JSON.stringify(preludeWebWgsl)};
const COMPOSITOR_WGSL =${JSON.stringify(compositorWgsl)};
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

function srgbToLinear(u8) {
  const c = u8 / 255;
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}
function linearToSrgbByte(lin) {
  const x = Math.min(1, Math.max(0, lin));
  const s = x <= 0.0031308 ? x * 12.92 : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;
  return Math.round(s * 255);
}

function computeCompositorUniforms(
  srcW, srcH, outW, outH,
  zoomScale, centerNormX, centerNormY,
  isStatic, maxMip, paddingPx, upscaleModeNum, rcasSharpness,
) {
  const maxPad = Math.max(0, (Math.min(outW, outH) - 2) * 0.5);
  const pad = Math.min(maxPad, Math.max(0, paddingPx));
  const availW = Math.max(1, outW - 2 * pad);
  const availH = Math.max(1, outH - 2 * pad);
  const fitScale = Math.min(availW / srcW, availH / srcH);
  const contentW = Math.min(outW, Math.max(1, Math.round(srcW * fitScale)));
  const contentH = Math.min(outH, Math.max(1, Math.round(srcH * fitScale)));
  const contentX = Math.floor((outW - contentW) * 0.5);
  const contentY = Math.floor((outH - contentH) * 0.5);

  const visW = srcW / Math.max(1.0, zoomScale);
  const visH = srcH / Math.max(1.0, zoomScale);
  const sx = visW / contentW;
  const sy = visH / contentH;

  const cx = Math.min(1, Math.max(0, centerNormX)) * srcW;
  const cy = Math.min(1, Math.max(0, centerNormY)) * srcH;
  const maxCropX = Math.max(0, srcW - visW);
  const maxCropY = Math.max(0, srcH - visH);
  const rawCropX = Math.min(maxCropX, Math.max(0, cx - visW * 0.5));
  const rawCropY = Math.min(maxCropY, Math.max(0, cy - visH * 0.5));

  const snapAxis = (raw, s, maxC) =>
    Math.abs(s - 1.0) < 1e-4
      ? Math.min(Math.floor(maxC), Math.max(0, Math.round(raw)))
      : Math.min(maxC, Math.max(0, Math.round(raw / s) * s));

  const cropX = isStatic ? snapAxis(rawCropX, sx, maxCropX) : rawCropX;
  const cropY = isStatic ? snapAxis(rawCropY, sy, maxCropY) : rawCropY;
  const tx = cropX - contentX * sx;
  const ty = cropY - contentY * sy;

  const out = new Float32Array(64);
  out.set([
    srcW, srcH, outW, outH,
    contentX, contentY, contentW, contentH,
    sx, 0.0, tx, sx,
    0.0, sy, ty, sy,
    isStatic ? 1.0 : 0.0, maxMip, upscaleModeNum, rcasSharpness,
  ]);
  return out;
}

function build4kTestPattern(W, H) {
  const canvas = new OffscreenCanvas(W, H);
  const ctx = canvas.getContext("2d");

  ctx.fillStyle = "#121316";
  ctx.fillRect(0, 0, W, H);

  ctx.fillStyle = "#3a3d45";
  for (let x = 0; x < W; x += 32) ctx.fillRect(x, 0, 1, H);
  for (let y = 0; y < H; y += 32) ctx.fillRect(0, y, W, 1);

  ctx.strokeStyle = "#f2f4f8";
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.moveTo(1100, 620);
  ctx.lineTo(1480, 960);
  ctx.moveTo(1480, 620);
  ctx.lineTo(1100, 960);
  ctx.stroke();

  ctx.textBaseline = "top";
  const codeLines = [
    { x: 1040, y: 1000, parts: [["pub fn ", "#569cd6"], ["compute_compositor_uniforms", "#dcdcaa"], ["(params: ", "#d4d4d4"], ["CompositorParams", "#4ec9b0"], [") -> ", "#d4d4d4"], ["CompositorUniforms", "#4ec9b0"]] },
    { x: 1040, y: 1024, parts: [["    let ", "#569cd6"], ["z_max", "#9cdcfe"], [" = ", "#d4d4d4"], ["capture_px", "#9cdcfe"], [" / ", "#d4d4d4"], ["output_px", "#9cdcfe"], [";
    { x: 1040, y: 1048, parts: [["    assert_eq!(", "#dcdcaa"], ["regime", "#9cdcfe"], [", ", "#d4d4d4"], ["ResamplingRegime::StaticOneToOnePoint", "#4ec9b0"], [");", "#d4d4d4"]] },
  ];
  ctx.font = '12px "Consolas", "Segoe UI", monospace';
  for (const line of codeLines) {
    let cx = line.x;
    for (const [text, color] of line.parts) {
      ctx.fillStyle = color;
      ctx.fillText(text, cx, line.y);
      cx += ctx.measureText(text).width;
    }
  }
  ctx.font = '12px "Segoe UI", sans-serif';
  ctx.fillStyle = "#e8eaed";
  ctx.fillText("9pt UI Label · 1px Grid · Sharp up to 2.00x (3840x2160 -> 1920x1080)", 1040, 1080);

  const img = ctx.getImageData(0, 0, W, H);
  const d = img.data;
  for (let y = 700; y < 956; y++) {
    for (let x = 1600; x < 1856; x++) {
      const idx = (y * W + x) * 4;
      const v = ((x + y) & 1) ? 240 : 18;
      d[idx] = v;
      d[idx + 1] = v;
      d[idx + 2] = v;
      d[idx + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  return { canvas, pixels: d };
}

function computeEdgeEnergy(rgba, bytesPerRow, x0, y0, w, h) {
  let sum = 0;
  let n = 0;
  for (let y = y0; y < y0 + h - 1; y++) {
    for (let x = x0; x < x0 + w - 1; x++) {
      const i0 = y * bytesPerRow + x * 4;
      const ix = y * bytesPerRow + (x + 1) * 4;
      const iy = (y + 1) * bytesPerRow + x * 4;
      const l0 = 0.2126 * rgba[i0] + 0.7152 * rgba[i0 + 1] + 0.0722 * rgba[i0 + 2];
      const lx = 0.2126 * rgba[ix] + 0.7152 * rgba[ix + 1] + 0.0722 * rgba[ix + 2];
      const ly = 0.2126 * rgba[iy] + 0.7152 * rgba[iy + 1] + 0.0722 * rgba[iy + 2];
      sum += Math.abs(lx - l0) + Math.abs(ly - l0);
      n++;
    }
  }
  return sum / Math.max(1, n);
}

async function run() {
  if (!navigator.gpu) throw new Error("WebGPU unavailable");
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
  if (!adapter) throw new Error("Failed to acquire WebGPU adapter");
  const device = await adapter.requestDevice();

  const SRC_W = 3840;
  const SRC_H = 2160;
  const OUT_W = 1920;
  const OUT_H = 1080;
  const { canvas, pixels: srcPixels } = build4kTestPattern(SRC_W, SRC_H);
  const vf = new VideoFrame(canvas, { timestamp: 0 });

  const pass0Mod = device.createShaderModule({ code: PRELUDE_WEB_WGSL });
  const mipMod = device.createShaderModule({ code: MIP_DOWNSAMPLE_WGSL });
  const compMod = device.createShaderModule({ code: COMPOSITOR_WGSL });
  for (const [name, mod] of [["prelude_web", pass0Mod], ["mip", mipMod], ["compositor", compMod]]) {
    const ci = await mod.getCompilationInfo();
    const errs = ci.messages.filter((m) => m.type === "error");
    if (errs.length > 0) throw new Error(\`\${name} WGSL errors: \${errs.map((e) => e.message).join("; ")}\`);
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
  const compLinearPipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: compMod, entryPoint: "vs_compositor" },
    fragment: { module: compMod, entryPoint: "fs_compositor_linear", targets: [{ format: "rgba16float" }] },
  });
  const rcasPipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: compMod, entryPoint: "vs_compositor" },
    fragment: { module: compMod, entryPoint: "fs_rcas", targets: [{ format: "rgba8unorm" }] },
  });

  const linearSampler = device.createSampler({
    magFilter: "linear", minFilter: "linear", mipmapFilter: "linear",
    addressModeU: "clamp-to-edge", addressModeV: "clamp-to-edge",
  });
  const mipCount = Math.floor(Math.log2(Math.max(SRC_W, SRC_H))) + 1;
  const workingTex = device.createTexture({
    size: [SRC_W, SRC_H], mipLevelCount: mipCount, format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  const rcasTex = device.createTexture({
    size: [OUT_W, OUT_H], mipLevelCount: 1, format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  const outTex = device.createTexture({
    size: [OUT_W, OUT_H], format: "rgba8unorm",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
  });
  const uniformBuf = device.createBuffer({
    size: 256, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });
  const defaultBgTex = device.createTexture({
    size: [1, 1], mipLevelCount: 1, format: "rgba16float",
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  device.queue.writeTexture({ texture: defaultBgTex }, new Uint16Array([0, 0, 0, 0x3c00]), { bytesPerRow: 8, rowsPerImage: 1 }, [1, 1]);
  const defaultCursorTex = device.createTexture({
    size: [1, 1], mipLevelCount: 1, format: "rgba8unorm",
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  device.queue.writeTexture({ texture: defaultCursorTex }, new Uint8Array([0, 0, 0, 0]), { bytesPerRow: 4, rowsPerImage: 1 }, [1, 1]);
  const bytesPerRow = Math.ceil((OUT_W * 4) / 256) * 256;
  const readBuf = device.createBuffer({
    size: bytesPerRow * OUT_H,
    usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  });

  function encodePass0AndMips(enc, maxRatio) {
    const ext = device.importExternalTexture({ source: vf });
    const p0 = enc.beginRenderPass({
      colorAttachments: [{ view: workingTex.createView({ baseMipLevel: 0, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }],
    });
    p0.setPipeline(pass0Pipe);
    p0.setBindGroup(0, device.createBindGroup({
      layout: pass0Pipe.getBindGroupLayout(0),
      entries: [{ binding: 0, resource: ext }, { binding: 1, resource: linearSampler }],
    }));
    p0.draw(3); p0.end();

    if (maxRatio > 1.0 + 1e-4) {
      const neededMips = Math.min(mipCount, Math.max(1, Math.floor(Math.log2(maxRatio)) + 2));
      for (let lvl = 1; lvl < neededMips; lvl++) {
        const pm = enc.beginRenderPass({
          colorAttachments: [{ view: workingTex.createView({ baseMipLevel: lvl, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }],
        });
        pm.setPipeline(mipPipe);
        pm.setBindGroup(0, device.createBindGroup({
          layout: mipPipe.getBindGroupLayout(0),
          entries: [
            { binding: 0, resource: workingTex.createView({ baseMipLevel: lvl - 1, mipLevelCount: 1 }) },
            { binding: 1, resource: linearSampler },
          ],
        }));
        pm.draw(3); pm.end();
      }
    }
  }

  async function renderAndReadback(zoom, cx, cy, isStatic, paddingPx, upscaleModeNum, rcasSharp) {
    const uniforms = computeCompositorUniforms(
      SRC_W, SRC_H, OUT_W, OUT_H, zoom, cx, cy, isStatic, mipCount - 1, paddingPx, upscaleModeNum, rcasSharp,
    );
    device.queue.writeBuffer(uniformBuf, 0, uniforms);
    const sx = uniforms[11];
    const sy = uniforms[15];
    const useRcas = Math.min(sx, sy) < 1.0 - 1e-4 && upscaleModeNum >= 1.5 && rcasSharp > 1e-4;

    const enc = device.createCommandEncoder();
    encodePass0AndMips(enc, Math.max(sx, sy));

    if (useRcas) {
      const pc = enc.beginRenderPass({
        colorAttachments: [{ view: rcasTex.createView(), loadOp: "clear", storeOp: "store" }],
      });
      pc.setPipeline(compLinearPipe);
      pc.setBindGroup(0, device.createBindGroup({
        layout: compLinearPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: workingTex.createView() },
          { binding: 1, resource: linearSampler },
          { binding: 2, resource: { buffer: uniformBuf } },
        ],
      }));
      pc.draw(3); pc.end();

      const pr = enc.beginRenderPass({
        colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }],
      });
      pr.setPipeline(rcasPipe);
      pr.setBindGroup(0, device.createBindGroup({
        layout: rcasPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: rcasTex.createView() },
          { binding: 1, resource: linearSampler },
          { binding: 2, resource: { buffer: uniformBuf } },
          { binding: 3, resource: defaultBgTex.createView() },
          { binding: 4, resource: defaultCursorTex.createView() },
        ],
      }));
      pr.draw(3); pr.end();
    } else {
      const pc = enc.beginRenderPass({
        colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }],
      });
      pc.setPipeline(compPipe);
      pc.setBindGroup(0, device.createBindGroup({
        layout: compPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: workingTex.createView() },
          { binding: 1, resource: linearSampler },
          { binding: 2, resource: { buffer: uniformBuf } },
          { binding: 3, resource: defaultBgTex.createView() },
          { binding: 4, resource: defaultCursorTex.createView() },
        ],
      }));
      pc.draw(3); pc.end();
    }

    enc.copyTextureToBuffer({ texture: outTex }, { buffer: readBuf, bytesPerRow }, [OUT_W, OUT_H]);
    device.queue.submit([enc.finish()]);
    await readBuf.mapAsync(GPUMapMode.READ);
    const copy = new Uint8Array(readBuf.getMappedRange()).slice();
    readBuf.unmap();
    return { uniforms, rgba: copy };
  }

  const t1 = await renderAndReadback(2.0, 0.5, 0.5, true, 0, 0, 0.35);
  const cropX1 = Math.round(t1.uniforms[10]);
  const cropY1 = Math.round(t1.uniforms[14]);
  let maxErr1 = 0, sse1 = 0, n1 = 0;
  for (let y = 0; y < OUT_H; y++) {
    for (let x = 0; x < OUT_W; x++) {
      const oi = y * bytesPerRow + x * 4;
      const si = ((y + cropY1) * SRC_W + (x + cropX1)) * 4;
      for (let c = 0; c < 3; c++) {
        const diff = Math.abs(t1.rgba[oi + c] - srcPixels[si + c]);
        if (diff > maxErr1) maxErr1 = diff;
        sse1 += diff * diff;
        n1++;
      }
    }
  }
  const mse1 = sse1 / n1;
  const psnr1 = mse1 === 0 ? Infinity : 10 * Math.log10((255 * 255) / mse1);

  const t2 = await renderAndReadback(2.0, 0.5001, 0.5002, true, 0, 0, 0.35);
  const cropX2 = Math.round(t2.uniforms[10]);
  const cropY2 = Math.round(t2.uniforms[14]);
  let maxErr2 = 0;
  for (let y = 0; y < OUT_H; y++) {
    for (let x = 0; x < OUT_W; x++) {
      const oi = y * bytesPerRow + x * 4;
      const si = ((y + cropY2) * SRC_W + (x + cropX2)) * 4;
      for (let c = 0; c < 3; c++) {
        const diff = Math.abs(t2.rgba[oi + c] - srcPixels[si + c]);
        if (diff > maxErr2) maxErr2 = diff;
      }
    }
  }

  const t2b = await renderAndReadback(2.0, 0.5, 0.5, true, 48, 0, 0.35);
  const borderPixel = [t2b.rgba[0], t2b.rgba[1], t2b.rgba[2]];
  const cxMid = Math.floor(OUT_W / 2);
  const cyMid = Math.floor(OUT_H / 2);
  const midIdx = cyMid * bytesPerRow + cxMid * 4;
  const contentNonBlack = (t2b.rgba[midIdx] + t2b.rgba[midIdx + 1] + t2b.rgba[midIdx + 2]) > 0;

  const t3a = await renderAndReadback(1.0, 0.5, 0.5, true, 0, 0, 0.35);
  let sse3a = 0, n3a = 0, maxErr3a = 0;
  for (let y = 0; y < OUT_H; y++) {
    for (let x = 0; x < OUT_W; x++) {
      const oi = y * bytesPerRow + x * 4;
      for (let c = 0; c < 3; c++) {
        const i00 = ((2 * y) * SRC_W + (2 * x)) * 4 + c;
        const i10 = ((2 * y) * SRC_W + (2 * x + 1)) * 4 + c;
        const i01 = ((2 * y + 1) * SRC_W + (2 * x)) * 4 + c;
        const i11 = ((2 * y + 1) * SRC_W + (2 * x + 1)) * 4 + c;
        const refLin = 0.25 * (
          srgbToLinear(srcPixels[i00]) + srgbToLinear(srcPixels[i10]) +
          srgbToLinear(srcPixels[i01]) + srgbToLinear(srcPixels[i11])
        );
        const refByte = linearToSrgbByte(refLin);
        const diff = Math.abs(t3a.rgba[oi + c] - refByte);
        if (diff > maxErr3a) maxErr3a = diff;
        sse3a += diff * diff;
        n3a++;
      }
    }
  }
  const mse3a = sse3a / n3a;
  const psnr3a = mse3a === 0 ? Infinity : 10 * Math.log10((255 * 255) / mse3a);

  const t3bA = await renderAndReadback(1.5, 0.50002, 0.50002, true, 0, 0, 0.35);
  const t3bB = await renderAndReadback(1.5, 0.50008, 0.50008, true, 0, 0, 0.35);
  let maxGridDrift = 0;
  for (let i = 0; i < t3bA.rgba.length; i++) {
    const d = Math.abs(t3bA.rgba[i] - t3bB.rgba[i]);
    if (d > maxGridDrift) maxGridDrift = d;
  }

  const t4Cr = await renderAndReadback(3.0, 0.38, 0.42, true, 0, 0, 0.35);
  const t4Easu = await renderAndReadback(3.0, 0.38, 0.42, true, 0, 1, 0.35);
  const t4Rcas = await renderAndReadback(3.0, 0.38, 0.42, true, 0, 2, 0.35);

  let easuVsCrDiffPixels = 0;
  let rcasVsEasuDiffPixels = 0;
  for (let y = 0; y < OUT_H; y++) {
    for (let x = 0; x < OUT_W; x++) {
      const oi = y * bytesPerRow + x * 4;
      const d1 = Math.abs(t4Easu.rgba[oi] - t4Cr.rgba[oi]) +
                 Math.abs(t4Easu.rgba[oi + 1] - t4Cr.rgba[oi + 1]) +
                 Math.abs(t4Easu.rgba[oi + 2] - t4Cr.rgba[oi + 2]);
      if (d1 > 2) easuVsCrDiffPixels++;
      const d2 = Math.abs(t4Rcas.rgba[oi] - t4Easu.rgba[oi]) +
                 Math.abs(t4Rcas.rgba[oi + 1] - t4Easu.rgba[oi + 1]) +
                 Math.abs(t4Rcas.rgba[oi + 2] - t4Easu.rgba[oi + 2]);
      if (d2 > 2) rcasVsEasuDiffPixels++;
    }
  }
  const edgeEnergyCr = computeEdgeEnergy(t4Cr.rgba, bytesPerRow, 200, 200, 1200, 680);
  const edgeEnergyEasu = computeEdgeEnergy(t4Easu.rgba, bytesPerRow, 200, 200, 1200, 680);
  const edgeEnergyRcas = computeEdgeEnergy(t4Rcas.rgba, bytesPerRow, 200, 200, 1200, 680);

  const SWEEP_FRAMES = 20;
  let prevFrame = null;
  let maxStepMeanDiff = 0;
  for (let i = 0; i < SWEEP_FRAMES; i++) {
    const frac = i / (SWEEP_FRAMES - 1);
    const z = 1.0 + frac;
    const fr = await renderAndReadback(z, 0.5, 0.5, false, 0, 0, 0.35);
    if (prevFrame) {
      let sum = 0, cnt = 0;
      for (let y = 300; y < 780; y += 2) {
        for (let x = 400; x < 1520; x += 2) {
          const oi = y * bytesPerRow + x * 4;
          const l1 = 0.2126 * fr.rgba[oi] + 0.7152 * fr.rgba[oi + 1] + 0.0722 * fr.rgba[oi + 2];
          const l0 = 0.2126 * prevFrame[oi] + 0.7152 * prevFrame[oi + 1] + 0.0722 * prevFrame[oi + 2];
          sum += Math.abs(l1 - l0);
          cnt++;
        }
      }
      const meanDiff = sum / cnt;
      if (meanDiff > maxStepMeanDiff) maxStepMeanDiff = meanDiff;
    }
    prevFrame = fr.rgba;
  }

  async function bench(zoom, isStatic, upscaleModeNum) {
    const u = computeCompositorUniforms(SRC_W, SRC_H, OUT_W, OUT_H, zoom, 0.5, 0.5, isStatic, mipCount - 1, 0, upscaleModeNum, 0.35);
    device.queue.writeBuffer(uniformBuf, 0, u);
    const useRcas = Math.min(u[11], u[15]) < 1.0 - 1e-4 && upscaleModeNum >= 1.5;
    const N = 30;
    const t0 = performance.now();
    for (let i = 0; i < N; i++) {
      const enc = device.createCommandEncoder();
      encodePass0AndMips(enc, Math.max(u[11], u[15]));
      if (useRcas) {
        const pc = enc.beginRenderPass({ colorAttachments: [{ view: rcasTex.createView(), loadOp: "clear", storeOp: "store" }] });
        pc.setPipeline(compLinearPipe);
        pc.setBindGroup(0, device.createBindGroup({
          layout: compLinearPipe.getBindGroupLayout(0),
          entries: [{ binding: 0, resource: workingTex.createView() }, { binding: 1, resource: linearSampler }, { binding: 2, resource: { buffer: uniformBuf } }],
        }));
        pc.draw(3); pc.end();
        const pr = enc.beginRenderPass({ colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }] });
        pr.setPipeline(rcasPipe);
        pr.setBindGroup(0, device.createBindGroup({
          layout: rcasPipe.getBindGroupLayout(0),
          entries: [
            { binding: 0, resource: rcasTex.createView() },
            { binding: 1, resource: linearSampler },
            { binding: 2, resource: { buffer: uniformBuf } },
            { binding: 3, resource: defaultBgTex.createView() },
            { binding: 4, resource: defaultCursorTex.createView() },
          ],
        }));
        pr.draw(3); pr.end();
      } else {
        const pc = enc.beginRenderPass({ colorAttachments: [{ view: outTex.createView(), loadOp: "clear", storeOp: "store" }] });
        pc.setPipeline(compPipe);
        pc.setBindGroup(0, device.createBindGroup({
          layout: compPipe.getBindGroupLayout(0),
          entries: [
            { binding: 0, resource: workingTex.createView() },
            { binding: 1, resource: linearSampler },
            { binding: 2, resource: { buffer: uniformBuf } },
            { binding: 3, resource: defaultBgTex.createView() },
            { binding: 4, resource: defaultCursorTex.createView() },
          ],
        }));
        pc.draw(3); pc.end();
      }
      device.queue.submit([enc.finish()]);
    }
    await device.queue.onSubmittedWorkDone();
    return Number(((performance.now() - t0) / N).toFixed(3));
  }

  const avgMs1to1 = await bench(2.0, true, 0);
  const avgMsDown = await bench(1.333, false, 0);
  const avgMsFsrRcas = await bench(3.0, true, 2);

  vf.close();
  workingTex.destroy();
  rcasTex.destroy();
  outTex.destroy();
  uniformBuf.destroy();
  readBuf.destroy();

  return {
    ok: true,
    static1to1: {
      maxAbsErr: maxErr1,
      psnrDb: psnr1 === Infinity ? "Infinity" : Number(psnr1.toFixed(2)),
    },
    static1to1FractionalSnap: { maxAbsErr: maxErr2 },
    framedSinglePass: { borderPixel, contentNonBlack },
    downscale2to1: {
      maxAbsErr: maxErr3a,
      psnrDb: psnr3a === Infinity ? "Infinity" : Number(psnr3a.toFixed(2)),
    },
    staticHoldOutputGridSnap: { maxGridDrift },
    upscaleFsr1: {
      easuVsCrDiffPixels,
      rcasVsEasuDiffPixels,
      edgeEnergyCr: Number(edgeEnergyCr.toFixed(3)),
      edgeEnergyEasu: Number(edgeEnergyEasu.toFixed(3)),
      edgeEnergyRcas: Number(edgeEnergyRcas.toFixed(3)),
    },
    animatedSweep: {
      frames: SWEEP_FRAMES,
      maxStepMeanLumaDiff: Number(maxStepMeanDiff.toFixed(3)),
    },
    perfMs4kTo1080p: {
      static1to1Ms: avgMs1to1,
      downscaleCatmullRomMs: avgMsDown,
      upscaleFsr1EasuRcasMs: avgMsFsrRcas,
    },
  };
}

run()
  .then((res) => {
    document.getElementById("out").textContent = JSON.stringify(res, null, 2);
    return fetch("/report", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(res),
    });
  })
  .catch((err) => {
    const payload = { ok: false, error: String(err?.stack ?? err) };
    document.getElementById("out").textContent = JSON.stringify(payload, null, 2);
    return fetch("/report", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    });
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
    setTimeout(() => rej(new Error("M3.6 zoom fidelity test timed out")), 45_000),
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
  console.error("M3.6 Zoom Fidelity failed:", result.error);
  process.exit(1);
}

const failures = [];
if (result.static1to1.maxAbsErr !== 0 || result.static1to1.psnrDb !== "Infinity") {
  failures.push(`Static 1:1 must be bit-exact (got maxAbsErr=${result.static1to1.maxAbsErr}, psnr=${result.static1to1.psnrDb})`);
}
if (result.static1to1FractionalSnap.maxAbsErr !== 0) {
  failures.push(`Static 1:1 fractional center snap must be bit-exact (got maxAbsErr=${result.static1to1FractionalSnap.maxAbsErr})`);
}
if (
  result.framedSinglePass.borderPixel.some((v) => v !== 0) ||
  !result.framedSinglePass.contentNonBlack
) {
  failures.push(`Framed single-pass check failed: ${JSON.stringify(result.framedSinglePass)}`);
}
const psnrDown =
  result.downscale2to1.psnrDb === "Infinity"
    ? Infinity
    : Number(result.downscale2to1.psnrDb);
if (psnrDown < 45) {
  failures.push(`2:1 mip+Catmull-Rom downscale PSNR ${psnrDown} dB < 45 dB target`);
}
if (result.staticHoldOutputGridSnap.maxGridDrift !== 0) {
  failures.push(`Static hold output-grid snap drift=${result.staticHoldOutputGridSnap.maxGridDrift} != 0`);
}
if (result.upscaleFsr1.easuVsCrDiffPixels === 0) {
  failures.push("FSR 1 EASU produced identical output to Catmull-Rom (branch not executed)");
}
if (
  result.upscaleFsr1.rcasVsEasuDiffPixels === 0 ||
  result.upscaleFsr1.edgeEnergyRcas <= result.upscaleFsr1.edgeEnergyEasu
) {
  failures.push("FSR 1 RCAS sharpening did not increase edge contrast over EASU-only");
}
if (result.perfMs4kTo1080p.downscaleCatmullRomMs > 16.6) {
  failures.push(`4K->1080p Catmull-Rom frame time ${result.perfMs4kTo1080p.downscaleCatmullRomMs} ms > 16.6 ms`);
}

if (failures.length > 0) {
  console.error("M3.6 Zoom Fidelity acceptance checks failed:\n - " + failures.join("\n - "));
  process.exit(1);
}
