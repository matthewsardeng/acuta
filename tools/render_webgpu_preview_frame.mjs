#!/usr/bin/env node

import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

function parseArgs(argv) {
  const args = {};
  for (let i = 2; i < argv.length; i++) {
    const key = argv[i];
    if (key.startsWith("--")) {
      args[key.slice(2)] = argv[i + 1];
      i++;
    }
  }
  return args;
}

const args = parseArgs(process.argv);
if (!args.video || !args["out-rgba"]) {
  console.error(
    "Usage: node tools/render_webgpu_preview_frame.mjs --video <in.mp4> --out-rgba <out.rgba> --width <w> --height <h> [--zoom 1.0] [--cx 0.5] [--cy 0.5] [--padding 0] [--radius 0] [--bg-color #141416]",
  );
  process.exit(2);
}

const videoPath = resolve(args.video);
const outRgbaPath = resolve(args["out-rgba"]);
const outW = Number(args.width ?? 1280);
const outH = Number(args.height ?? 720);
const zoomScale = Number(args.zoom ?? 1.0);
const centerNormX = Number(args.cx ?? 0.5);
const centerNormY = Number(args.cy ?? 0.5);
const paddingPx = Number(args.padding ?? 0);
const cornerRadiusPx = Number(args.radius ?? 0);
const bgColor = String(args["bg-color"] ?? "#141416");

const repoRoot = resolve(import.meta.dirname, "..");
const preludeWebWgsl = readFileSync(
  join(repoRoot, "shaders/prelude_web.wgsl"),
  "utf8",
);
const compositorWgsl = readFileSync(
  join(repoRoot, "shaders/common/compositor.wgsl"),
  "utf8",
);
const videoBytes = readFileSync(videoPath);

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
  console.error("Could not locate msedge.exe or chrome.exe for WebGPU preview parity");
  process.exit(1);
}

const workDir = mkdtempSync(join(tmpdir(), "recorder-m45-preview-"));
const profileDir = join(workDir, "profile");

const configJson = JSON.stringify({
  outW,
  outH,
  zoomScale,
  centerNormX,
  centerNormY,
  paddingPx,
  cornerRadiusPx,
  bgColor,
});

const html = `<!doctype html>
<html>
<head><meta charset="utf-8"><title>M4.5 Preview Parity</title></head>
<body>
<video id="vid" muted playsinline preload="auto"></video>
<pre id="out">Running...</pre>
<script type="module">
const PRELUDE_WEB_WGSL =${JSON.stringify(preludeWebWgsl)};
const COMPOSITOR_WGSL =${JSON.stringify(compositorWgsl)};
const CFG =${configJson};

const MIP_DOWNSAMPLE_WGSL = \`
@group(0) @binding(0) var prev_tex: texture_2d<f32>;
@group(0) @binding(1) var lin_samp: sampler;
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_mip(@builtin(vertex_index) idx: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VsOut; o.pos = vec4<f32>(p[idx], 0.0, 1.0); o.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5); return o;
}
@fragment fn fs_mip(in: VsOut) -> @location(0) vec4<f32> {
  let dims = max(vec2<f32>(textureDimensions(prev_tex, 0)), vec2<f32>(1.0));
  let half_px = 0.5 / dims;
  let c0 = textureSampleLevel(prev_tex, lin_samp, in.uv + vec2<f32>(-half_px.x, -half_px.y), 0.0);
  let c1 = textureSampleLevel(prev_tex, lin_samp, in.uv + vec2<f32>( half_px.x, -half_px.y), 0.0);
  let c2 = textureSampleLevel(prev_tex, lin_samp, in.uv + vec2<f32>(-half_px.x,  half_px.y), 0.0);
  let c3 = textureSampleLevel(prev_tex, lin_samp, in.uv + vec2<f32>( half_px.x,  half_px.y), 0.0);
  return (c0 + c1 + c2 + c3) * 0.25;
}\`;

function srgbToLinear(c) {
  const x = Math.min(1, Math.max(0, c));
  return x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
}

function parseHexLinear(hex) {
  const s = hex.trim().replace(/^#/, "");
  const r = Number.parseInt(s.slice(0, 2), 16) / 255;
  const g = Number.parseInt(s.slice(2, 4), 16) / 255;
  const b = Number.parseInt(s.slice(4, 6), 16) / 255;
  return [srgbToLinear(r), srgbToLinear(g), srgbToLinear(b)];
}

function computeCompositorUniforms(srcW, srcH, outW, outH, cfg, maxMip) {
  const maxPad = Math.max(0, (Math.min(outW, outH) - 2) * 0.5);
  const pad = Math.min(maxPad, Math.max(0, cfg.paddingPx));
  const availW = Math.max(1, outW - 2 * pad);
  const availH = Math.max(1, outH - 2 * pad);
  const fitScale = Math.min(availW / srcW, availH / srcH);
  const contentW = Math.min(outW, Math.max(1, Math.round(srcW * fitScale)));
  const contentH = Math.min(outH, Math.max(1, Math.round(srcH * fitScale)));
  const contentX = Math.floor((outW - contentW) * 0.5);
  const contentY = Math.floor((outH - contentH) * 0.5);

  const zoom = Math.max(1.0, cfg.zoomScale);
  const visW = srcW / zoom;
  const visH = srcH / zoom;
  const sx = visW / contentW;
  const sy = visH / contentH;

  const cx = Math.min(1, Math.max(0, cfg.centerNormX)) * srcW;
  const cy = Math.min(1, Math.max(0, cfg.centerNormY)) * srcH;
  const maxCropX = Math.max(0, srcW - visW);
  const maxCropY = Math.max(0, srcH - visH);
  const rawCropX = Math.min(maxCropX, Math.max(0, cx - visW * 0.5));
  const rawCropY = Math.min(maxCropY, Math.max(0, cy - visH * 0.5));

  const snapAxis = (raw, s, maxC) =>
    Math.abs(s - 1.0) < 1e-4
      ? Math.min(Math.floor(maxC), Math.max(0, Math.round(raw)))
      : Math.min(maxC, Math.max(0, Math.round(raw / s) * s));

  const cropX = snapAxis(rawCropX, sx, maxCropX);
  const cropY = snapAxis(rawCropY, sy, maxCropY);
  const tx = cropX - contentX * sx;
  const ty = cropY - contentY * sy;

  const [bgR, bgG, bgB] = parseHexLinear(cfg.bgColor);
  const radius = Math.min(Math.max(0, cfg.cornerRadiusPx), Math.min(contentW, contentH) * 0.5);

  const out = new Float32Array(64);
  out.set([
    srcW, srcH, outW, outH,
    contentX, contentY, contentW, contentH,
    sx, 0.0, tx, sx,
    0.0, sy, ty, sy,
    1.0, maxMip, 0.0, 0.35,
    radius, 0.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0,
    bgR, bgG, bgB, 0.0,
    0.0, 0.0, 0.0, 1.0,
    0.0, 0.0, 0.0, 1.0,
    0.0, 0.0, 0.0, 1.0,
    1.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 1.0,
    0.0, 0.0, 0.0, 0.0,
  ]);
  return out;
}

async function run() {
  const t0 = performance.now();
  if (!navigator.gpu) throw new Error("WebGPU unavailable");
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
  if (!adapter) throw new Error("WebGPU adapter unavailable");
  const device = await adapter.requestDevice();

  const vid = document.getElementById("vid");
  const loadedPromise = new Promise((resolve, reject) => {
    vid.addEventListener("loadeddata", resolve, { once: true });
    vid.addEventListener(
      "error",
      () => reject(new Error(\`video element failed to load MP4 (code=\${vid.error?.code ?? "?"})\`)),
      { once: true },
    );
  });
  vid.src = "/video.mp4";
  vid.load();
  await loadedPromise;

  if (typeof vid.requestVideoFrameCallback === "function") {
    vid.currentTime = 0;
    await new Promise((r) => setTimeout(r, 50));
  }
  const vf = new VideoFrame(vid);
  const srcW = vf.displayWidth || vf.codedWidth || vid.videoWidth;
  const srcH = vf.displayHeight || vf.codedHeight || vid.videoHeight;
  const cs = vf.colorSpace
    ? {
        primaries: vf.colorSpace.primaries ?? null,
        transfer: vf.colorSpace.transfer ?? null,
        matrix: vf.colorSpace.matrix ?? null,
        fullRange: vf.colorSpace.fullRange ?? null,
      }
    : null;

  const pass0Mod = device.createShaderModule({ code: PRELUDE_WEB_WGSL });
  const mipMod = device.createShaderModule({ code: MIP_DOWNSAMPLE_WGSL });
  const compMod = device.createShaderModule({ code: COMPOSITOR_WGSL });
  for (const [name, mod] of [["prelude_web", pass0Mod], ["mip", mipMod], ["compositor", compMod]]) {
    const ci = await mod.getCompilationInfo();
    const errs = ci.messages.filter((m) => m.type === "error");
    if (errs.length > 0) throw new Error(\`\${name} WGSL errors: \${errs.map((e) => e.message).join("; ")}\`);
  }

  const useBt709Comp = Boolean(
    cs &&
      cs.matrix === "bt709" &&
      cs.transfer !== "srgb" &&
      cs.transfer !== "iec61966-2-1",
  );
  const pass0Pipe = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: pass0Mod, entryPoint: "vs_fullscreen" },
    fragment: {
      module: pass0Mod,
      entryPoint: useBt709Comp ? "fs_pass0_web_bt709" : "fs_pass0_web",
      targets: [{ format: "rgba16float" }],
    },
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
  const mipCount = Math.floor(Math.log2(Math.max(srcW, srcH))) + 1;
  const workingTex = device.createTexture({
    size: [srcW, srcH], mipLevelCount: mipCount, format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });
  const outTex = device.createTexture({
    size: [CFG.outW, CFG.outH], format: "rgba8unorm",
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

  const uniforms = computeCompositorUniforms(srcW, srcH, CFG.outW, CFG.outH, CFG, mipCount - 1);
  device.queue.writeBuffer(uniformBuf, 0, uniforms);

  const bytesPerRow = Math.ceil((CFG.outW * 4) / 256) * 256;
  const readBuf = device.createBuffer({
    size: bytesPerRow * CFG.outH,
    usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  });

  const enc = device.createCommandEncoder();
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

  const maxRatio = Math.max(uniforms[11], uniforms[15]);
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

  enc.copyTextureToBuffer({ texture: outTex }, { buffer: readBuf, bytesPerRow }, [CFG.outW, CFG.outH]);
  device.queue.submit([enc.finish()]);
  await readBuf.mapAsync(GPUMapMode.READ);
  const mapped = new Uint8Array(readBuf.getMappedRange());
  const tight = new Uint8Array(CFG.outW * CFG.outH * 4);
  for (let y = 0; y < CFG.outH; y++) {
    tight.set(mapped.subarray(y * bytesPerRow, y * bytesPerRow + CFG.outW * 4), y * CFG.outW * 4);
  }
  readBuf.unmap();
  vf.close();

  await fetch("/frame", {
    method: "POST",
    headers: { "content-type": "application/octet-stream" },
    body: tight,
  });

  const meta = {
    ok: true,
    srcW,
    srcH,
    outW: CFG.outW,
    outH: CFG.outH,
    videoFrameColorSpace: cs,
    renderMs: Number((performance.now() - t0).toFixed(2)),
  };
  await fetch("/report", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(meta),
  });
}

run().catch((err) =>
  fetch("/report", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ ok: false, error: String(err?.stack ?? err) }),
  }),
);
</script>
</body>
</html>`;

let resolveReport;
const reportPromise = new Promise((r) => {
  resolveReport = r;
});
let capturedRgba = null;

const server = http.createServer((req, res) => {
  if (req.url === "/video.mp4") {
    const range = req.headers.range;
    if (range) {
      const m = /^bytes=(\d+)-(\d*)$/.exec(range);
      const start = m ? Number(m[1]) : 0;
      const end = m && m[2] ? Math.min(videoBytes.length - 1, Number(m[2])) : videoBytes.length - 1;
      const chunk = videoBytes.subarray(start, end + 1);
      res.writeHead(206, {
        "content-type": "video/mp4",
        "accept-ranges": "bytes",
        "content-range": `bytes ${start}-${end}/${videoBytes.length}`,
        "content-length": chunk.length,
      });
      res.end(chunk);
      return;
    }
    res.writeHead(200, {
      "content-type": "video/mp4",
      "accept-ranges": "bytes",
      "content-length": videoBytes.length,
    });
    res.end(videoBytes);
    return;
  }
  if (req.url === "/frame" && req.method === "POST") {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      capturedRgba = Buffer.concat(chunks);
      res.writeHead(200);
      res.end("ok");
    });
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
    setTimeout(() => rej(new Error("WebGPU preview parity helper timed out")), 45_000),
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

if (!result.ok || !capturedRgba) {
  console.error(JSON.stringify(result, null, 2));
  process.exit(1);
}

writeFileSync(outRgbaPath, capturedRgba);
console.log(JSON.stringify(result));
