#!/usr/bin/env node

import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dirname, "..");
const preludeWebWgsl = readFileSync(join(repoRoot, "shaders/prelude_web.wgsl"), "utf8");
const compositorWgsl = readFileSync(join(repoRoot, "shaders/common/compositor.wgsl"), "utf8");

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

const workDir = mkdtempSync(join(tmpdir(), "recorder-m32-bench-"));
const profileDir = join(workDir, "profile");
const clip1440pPath = join(workDir, "src_1440p.mp4");

execFileSync(
  "ffmpeg",
  [
    "-y", "-hide_banner", "-loglevel", "error",
    "-f", "lavfi", "-i", "testsrc2=size=2560x1440:rate=60:duration=1.2",
    "-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p",
    "-preset", "ultrafast", "-g", "30", "-keyint_min", "30", "-sc_threshold", "0",
    "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
    "-movflags", "+faststart",
    clip1440pPath,
  ],
  { stdio: "pipe" },
);
const clip1440pBytes = readFileSync(clip1440pPath);

const html = `<!doctype html>
<html><head><meta charset="utf-8"><title>M3.2 Preview Benchmark</title></head>
<body>
<canvas id="c" width="1920" height="1080"></canvas>
<script type="module">
const PRELUDE_WEB_WGSL =${JSON.stringify(preludeWebWgsl)};
const COMPOSITOR_WGSL =${JSON.stringify(compositorWgsl)};
const MIP_WGSL = \`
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

async function run() {

  const h264Sup = await VideoDecoder.isConfigSupported({
    codec: "avc1.640034", codedWidth: 2560, codedHeight: 1440, hardwareAcceleration: "prefer-hardware"
  });
  const hevc444Sup = await VideoDecoder.isConfigSupported({
    codec: "hvc1.4.10.L153.B0", codedWidth: 2560, codedHeight: 1440, hardwareAcceleration: "prefer-hardware"
  });

  const v = document.createElement("video");
  v.muted = true;
  v.playsInline = true;
  v.src = "/clip1440p.mp4";
  await new Promise((res, rej) => {
    v.onloadeddata = res;
    v.onerror = () => rej(new Error("video load failed"));
    v.load();
  });

  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
  const device = await adapter.requestDevice();
  const canvas = document.getElementById("c");
  const ctx = canvas.getContext("webgpu");
  const fmt = navigator.gpu.getPreferredCanvasFormat();
  ctx.configure({ device, format: fmt, colorSpace: "srgb", alphaMode: "opaque" });

  const pass0Mod = device.createShaderModule({ code: PRELUDE_WEB_WGSL });
  const mipMod = device.createShaderModule({ code: MIP_WGSL });
  const compMod = device.createShaderModule({ code: COMPOSITOR_WGSL });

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
    fragment: { module: compMod, entryPoint: "fs_compositor", targets: [{ format: fmt }] },
  });

  const sampler = device.createSampler({ magFilter: "linear", minFilter: "linear", mipmapFilter: "linear" });
  const mipCount = Math.floor(Math.log2(2560)) + 1;
  const workingTex = device.createTexture({
    size: [2560, 1440],
    mipLevelCount: mipCount,
    format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  const uniformBuf = device.createBuffer({ size: 48, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });

  const FRAMES = 60;
  const tStart = performance.now();
  for (let i = 0; i < FRAMES; i++) {
    const vf = new VideoFrame(v, { timestamp: i * 16667 });
    const uniforms = new Float32Array([2560, 1440, 1920, 1080, 0, 0, 2560 / 1920, 1440 / 1080, 0.0, mipCount - 1, 0, 0]);
    device.queue.writeBuffer(uniformBuf, 0, uniforms);
    const enc = device.createCommandEncoder();
    const ext = device.importExternalTexture({ source: vf });
    const p0 = enc.beginRenderPass({ colorAttachments: [{ view: workingTex.createView({ baseMipLevel: 0, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
    p0.setPipeline(pass0Pipe);
    p0.setBindGroup(0, device.createBindGroup({ layout: pass0Pipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: ext }, { binding: 1, resource: sampler }] }));
    p0.draw(3); p0.end();

    for (let lvl = 1; lvl < 4; lvl++) {
      const pm = enc.beginRenderPass({ colorAttachments: [{ view: workingTex.createView({ baseMipLevel: lvl, mipLevelCount: 1 }), loadOp: "clear", storeOp: "store" }] });
      pm.setPipeline(mipPipe);
      pm.setBindGroup(0, device.createBindGroup({ layout: mipPipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: workingTex.createView({ baseMipLevel: lvl - 1, mipLevelCount: 1 }) }, { binding: 1, resource: sampler }] }));
      pm.draw(3); pm.end();
    }

    const pc = enc.beginRenderPass({ colorAttachments: [{ view: ctx.getCurrentTexture().createView(), loadOp: "clear", storeOp: "store" }] });
    pc.setPipeline(compPipe);
    pc.setBindGroup(0, device.createBindGroup({ layout: compPipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: workingTex.createView() }, { binding: 1, resource: sampler }, { binding: 2, resource: { buffer: uniformBuf } }] }));
    pc.draw(3); pc.end();
    device.queue.submit([enc.finish()]);
    vf.close();
  }
  await device.queue.onSubmittedWorkDone();
  const elapsedMs = performance.now() - tStart;
  const avgMs = elapsedMs / FRAMES;
  const fps = 1000 / avgMs;

  await fetch("/report", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      ok: true,
      h264_1440p_hw: Boolean(h264Sup.supported),
      hevc_444_hw: Boolean(hevc444Sup.supported),
      frames: FRAMES,
      elapsedMs: Number(elapsedMs.toFixed(2)),
      avgMsPerFrame: Number(avgMs.toFixed(3)),
      scrubFps: Number(fps.toFixed(1)),
    }),
  });
}

run().catch(async (err) => {
  await fetch("/report", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ok: false, error: String(err) }),
  });
});
</script>
</body></html>`;

let reportResolve;
const reportPromise = new Promise((r) => {
  reportResolve = r;
});

const server = http.createServer((req, res) => {
  if (req.url === "/clip1440p.mp4") {
    res.writeHead(200, { "Content-Type": "video/mp4", "Content-Length": clip1440pBytes.length });
    res.end(clip1440pBytes);
    return;
  }
  if (req.url === "/report" && req.method === "POST") {
    let body = "";
    req.on("data", (c) => {
      body += c;
    });
    req.on("end", () => {
      res.writeHead(200);
      res.end("ok");
      reportResolve(JSON.parse(body));
    });
    return;
  }
  res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
  res.end(html);
});

await new Promise((r) => server.listen(0, "127.0.0.1", r));
const port = server.address().port;

const child = spawn(
  browserExe,
  [
    "--headless=new",
    "--disable-gpu-sandbox",
    "--enable-unsafe-webgpu",
    "--autoplay-policy=no-user-gesture-required",
    `--user-data-dir=${profileDir}`,
    "--no-first-run",
    "--no-default-browser-check",
    `http://127.0.0.1:${port}/`,
  ],
  { stdio: "ignore" },
);

const result = await Promise.race([
  reportPromise,
  new Promise((_, rej) => setTimeout(() => rej(new Error("M3.2 browser benchmark timed out")), 20000)),
]);

try {
  child.kill();
} catch {

}
server.close();
try {
  rmSync(workDir, { recursive: true, force: true });
} catch {

}

console.log(JSON.stringify(result, null, 2));
if (!result.ok) {
  process.exit(1);
}
if (!result.h264_1440p_hw || result.hevc_444_hw !== false || result.scrubFps < 60) {
  console.error("M3.2 benchmark failed acceptance criteria");
  process.exit(1);
}
