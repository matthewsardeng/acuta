#!/usr/bin/env node

import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dirname, "../..");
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

const workDir = mkdtempSync(join(tmpdir(), "recorder-s3s4-"));
const profileDir = join(workDir, "profile");

const clips = {};
const clipSpecs = [
  {
    name: "h264_420",
    args: [
      "-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p",
      "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
      "-movflags", "+faststart",
    ],
  },
  {
    name: "hevc_420",
    args: [
      "-c:v", "libx265", "-tag:v", "hvc1", "-pix_fmt", "yuv420p",
      "-x265-params", "log-level=error:colorprim=bt709:transfer=bt709:colormatrix=bt709",
      "-movflags", "+faststart",
    ],
  },
  {
    name: "hevc_444",
    args: [
      "-c:v", "libx265", "-tag:v", "hvc1", "-pix_fmt", "yuv444p",
      "-x265-params", "log-level=error:profile=main444-8:colorprim=bt709:transfer=bt709:colormatrix=bt709",
      "-movflags", "+faststart",
    ],
  },
  {
    name: "av1_420",
    args: [
      "-c:v", "libsvtav1", "-preset", "10", "-pix_fmt", "yuv420p",
      "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
      "-movflags", "+faststart",
    ],
  },
];

for (const spec of clipSpecs) {
  const outPath = join(workDir, `${spec.name}.mp4`);
  try {
    execFileSync(
      "ffmpeg",
      [
        "-y", "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=0.4",
        ...spec.args,
        outPath,
      ],
      { stdio: "pipe" },
    );
    clips[spec.name] = readFileSync(outPath);
  } catch (err) {
    clips[spec.name] = null;
    console.error(`Warning: failed generating ${spec.name}: ${err.message}`);
  }
}

const probeHtml = `<!doctype html>
<html>
<head><meta charset="utf-8"><title>Recorder S3/S4 Probe</title></head>
<body>
<pre id="log">Running S3/S4...</pre>
<script type="module">
const PRELUDE_WEB_WGSL =${JSON.stringify(preludeWebWgsl)};
const COMPOSITOR_WGSL =${JSON.stringify(compositorWgsl)};

const MIP_DOWNSAMPLE_WGSL = \`
@group(0) @binding(0) var prev_tex: texture_2d<f32>;
@group(0) @binding(1) var lin_samp: sampler;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_mip(@builtin(vertex_index) idx: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VsOut;
  o.pos = vec4<f32>(p[idx], 0.0, 1.0);
  o.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5);
  return o;
}

@fragment
fn fs_mip(in: VsOut) -> @location(0) vec4<f32> {
  return textureSampleLevel(prev_tex, lin_samp, in.uv, 0.0);
}
\`;

async function runS3() {
  const hasVideoDecoder = typeof VideoDecoder !== "undefined";
  const matrix = [];
  const codecs = [
    { label: "H.264 High (4:2:0)", codec: "avc1.640034" },
    { label: "HEVC Main (hvc1 4:2:0)", codec: "hvc1.1.6.L153.B0" },
    { label: "HEVC Main (hev1 4:2:0)", codec: "hev1.1.6.L153.B0" },
    { label: "HEVC Main10 (4:2:0)", codec: "hvc1.2.4.L153.B0" },
    { label: "HEVC Rext (hvc1 4:4:4)", codec: "hvc1.4.10.L153.B0" },
    { label: "HEVC Rext (hev1 4:4:4)", codec: "hev1.4.10.L153.B0" },
    { label: "AV1 Main (4:2:0)", codec: "av01.0.12M.08" },
  ];
  const modes = [
    { name: "1080p60", width: 1920, height: 1080, framerate: 60 },
    { name: "1440p144", width: 2560, height: 1440, framerate: 144 },
    { name: "4K60", width: 3840, height: 2160, framerate: 60 },
  ];

  if (hasVideoDecoder) {
    for (const c of codecs) {
      const row = { label: c.label, codec: c.codec, modes: {} };
      for (const m of modes) {
        const hw = await VideoDecoder.isConfigSupported({
          codec: c.codec,
          codedWidth: m.width,
          codedHeight: m.height,
          hardwareAcceleration: "prefer-hardware",
        }).catch((e) => ({ supported: false, error: String(e) }));
        const sw = await VideoDecoder.isConfigSupported({
          codec: c.codec,
          codedWidth: m.width,
          codedHeight: m.height,
          hardwareAcceleration: "prefer-software",
        }).catch((e) => ({ supported: false, error: String(e) }));
        row.modes[m.name] = { hw: Boolean(hw.supported), sw: Boolean(sw.supported) };
      }
      matrix.push(row);
    }
  }

  const realDecode = {};
  for (const name of ["h264_420", "hevc_420", "hevc_444", "av1_420"]) {
    realDecode[name] = await new Promise((resolveClip) => {
      const v = document.createElement("video");
      v.muted = true;
      v.playsInline = true;
      const timer = setTimeout(() => {
        v.src = "";
        resolveClip({ decoded: false, error: "timeout" });
      }, 4000);
      v.onerror = () => {
        clearTimeout(timer);
        resolveClip({ decoded: false, error: v.error ? v.error.message || \`code \${v.error.code}\` : "media error" });
      };
      v.onloadeddata = () => {
        clearTimeout(timer);
        try {
          const vf = new VideoFrame(v);
          const info = {
            decoded: true,
            codedWidth: vf.codedWidth,
            codedHeight: vf.codedHeight,
            format: vf.format,
            colorSpace: vf.colorSpace ? {
              primaries: vf.colorSpace.primaries,
              transfer: vf.colorSpace.transfer,
              matrix: vf.colorSpace.matrix,
              fullRange: vf.colorSpace.fullRange,
            } : null,
          };
          vf.close();
          resolveClip(info);
        } catch (err) {
          resolveClip({ decoded: false, error: String(err) });
        }
      };
      v.src = \`/clip/\${name}.mp4\`;
      v.load();
    });
  }

  return {
    userAgent: navigator.userAgent,
    hasVideoDecoder,
    matrix,
    realDecode,
  };
}

async function runS4() {
  if (!navigator.gpu) {
    return { supported: false, error: "navigator.gpu missing" };
  }
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
  if (!adapter) {
    return { supported: false, error: "requestAdapter returned null" };
  }
  const info = adapter.info || (adapter.requestAdapterInfo ? await adapter.requestAdapterInfo() : {});
  const device = await adapter.requestDevice();

  const SRC_W = 2560;
  const SRC_H = 1440;
  const OUT_W = 1920;
  const OUT_H = 1080;
  const canvas = new OffscreenCanvas(SRC_W, SRC_H);
  const ctx = canvas.getContext("2d");
  const imgData = ctx.createImageData(SRC_W, SRC_H);
  const d = imgData.data;
  for (let y = 0; y < SRC_H; y++) {
    for (let x = 0; x < SRC_W; x++) {
      const idx = (y * SRC_W + x) * 4;
      let r, g, b;
      if (x < 640 && y < 360) {

        const v = ((x + y) & 1) ? 235 : 20;
        r = g = b = v;
      } else if (x % 32 === 0 || y % 32 === 0) {

        r = 240; g = 240; b = 240;
      } else {

        r = (x * 255 / SRC_W) | 0;
        g = (y * 255 / SRC_H) | 0;
        b = (((x + y) * 127) / (SRC_W + SRC_H)) | 0;
      }
      d[idx] = r;
      d[idx + 1] = g;
      d[idx + 2] = b;
      d[idx + 3] = 255;
    }
  }
  ctx.putImageData(imgData, 0, 0);
  const vf = new VideoFrame(canvas, { timestamp: 0 });

  let realVideoExternalOk = false;
  try {
    const v = document.createElement("video");
    v.muted = true;
    v.src = "/clip/h264_420.mp4";
    await new Promise((res, rej) => {
      v.onloadeddata = res;
      v.onerror = () => rej(new Error("video load error"));
      v.load();
    });
    const realVf = new VideoFrame(v);
    const ext = device.importExternalTexture({ source: realVf });
    realVideoExternalOk = Boolean(ext);
    realVf.close();
  } catch (e) {
    realVideoExternalOk = false;
  }

  const mipCount = Math.floor(Math.log2(Math.max(SRC_W, SRC_H))) + 1;
  const workingTex = device.createTexture({
    size: [SRC_W, SRC_H],
    mipLevelCount: mipCount,
    format: "rgba16float",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING,
  });

  const outTex = device.createTexture({
    size: [OUT_W, OUT_H],
    format: "rgba8unorm",
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
  });

  const linearSampler = device.createSampler({
    magFilter: "linear",
    minFilter: "linear",
    mipmapFilter: "linear",
    addressModeU: "clamp-to-edge",
    addressModeV: "clamp-to-edge",
  });

  const pass0Mod = device.createShaderModule({ code: PRELUDE_WEB_WGSL });
  const mipMod = device.createShaderModule({ code: MIP_DOWNSAMPLE_WGSL });
  const compMod = device.createShaderModule({ code: COMPOSITOR_WGSL });

  const checkMod = async (mod, name) => {
    const ci = await mod.getCompilationInfo();
    const errs = ci.messages.filter((m) => m.type === "error");
    if (errs.length > 0) throw new Error(\`\${name} WGSL errors: \${errs.map((e) => e.message).join("; ")}\`);
  };
  await checkMod(pass0Mod, "prelude_web.wgsl");
  await checkMod(mipMod, "mip_downsample");
  await checkMod(compMod, "compositor.wgsl");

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

  const uniformBuf = device.createBuffer({
    size: 48,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });

  function encodeFullFrame(cropX, cropY, ratioX, ratioY, isStatic) {
    const uniforms = new Float32Array([
      SRC_W, SRC_H,
      OUT_W, OUT_H,
      cropX, cropY,
      ratioX, ratioY,
      isStatic ? 1.0 : 0.0,
      mipCount - 1,
      0.0, 0.0,
    ]);
    device.queue.writeBuffer(uniformBuf, 0, uniforms);

    const enc = device.createCommandEncoder();

    const extTex = device.importExternalTexture({ source: vf });
    const bg0 = device.createBindGroup({
      layout: pass0Pipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: extTex },
        { binding: 1, resource: linearSampler },
      ],
    });
    const r0 = enc.beginRenderPass({
      colorAttachments: [{
        view: workingTex.createView({ baseMipLevel: 0, mipLevelCount: 1 }),
        loadOp: "clear",
        storeOp: "store",
      }],
    });
    r0.setPipeline(pass0Pipe);
    r0.setBindGroup(0, bg0);
    r0.draw(3);
    r0.end();

    for (let level = 1; level < mipCount; level++) {
      const bgMip = device.createBindGroup({
        layout: mipPipe.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: workingTex.createView({ baseMipLevel: level - 1, mipLevelCount: 1 }) },
          { binding: 1, resource: linearSampler },
        ],
      });
      const rm = enc.beginRenderPass({
        colorAttachments: [{
          view: workingTex.createView({ baseMipLevel: level, mipLevelCount: 1 }),
          loadOp: "clear",
          storeOp: "store",
        }],
      });
      rm.setPipeline(mipPipe);
      rm.setBindGroup(0, bgMip);
      rm.draw(3);
      rm.end();
    }

    const bgComp = device.createBindGroup({
      layout: compPipe.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: workingTex.createView() },
        { binding: 1, resource: linearSampler },
        { binding: 2, resource: { buffer: uniformBuf } },
      ],
    });
    const rc = enc.beginRenderPass({
      colorAttachments: [{
        view: outTex.createView(),
        loadOp: "clear",
        storeOp: "store",
      }],
    });
    rc.setPipeline(compPipe);
    rc.setBindGroup(0, bgComp);
    rc.draw(3);
    rc.end();

    return enc;
  }

  const CROP_X = 200;
  const CROP_Y = 120;
  const bytesPerRow = Math.ceil((OUT_W * 4) / 256) * 256;
  const readBuf = device.createBuffer({
    size: bytesPerRow * OUT_H,
    usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  });

  const enc1 = encodeFullFrame(CROP_X, CROP_Y, 1.0, 1.0, true);
  enc1.copyTextureToBuffer({ texture: outTex }, { buffer: readBuf, bytesPerRow }, [OUT_W, OUT_H]);
  device.queue.submit([enc1.finish()]);
  await readBuf.mapAsync(GPUMapMode.READ);
  const outBytes = new Uint8Array(readBuf.getMappedRange());

  let maxAbsErr = 0;
  let sumSqErr = 0;
  let count = 0;
  for (let y = 0; y < OUT_H; y++) {
    for (let x = 0; x < OUT_W; x++) {
      const oIdx = y * bytesPerRow + x * 4;
      const sIdx = ((y + CROP_Y) * SRC_W + (x + CROP_X)) * 4;
      for (let c = 0; c < 3; c++) {
        const diff = Math.abs(outBytes[oIdx + c] - d[sIdx + c]);
        if (diff > maxAbsErr) maxAbsErr = diff;
        sumSqErr += diff * diff;
        count++;
      }
    }
  }
  readBuf.unmap();
  const mse = sumSqErr / count;
  const psnrDb = mse === 0 ? Infinity : 10 * Math.log10((255 * 255) / mse);

  for (let i = 0; i < 5; i++) {
    device.queue.submit([encodeFullFrame(0, 0, SRC_W / OUT_W, SRC_H / OUT_H, false).finish()]);
  }
  await device.queue.onSubmittedWorkDone();

  const FRAMES = 60;
  const t0 = performance.now();
  for (let i = 0; i < FRAMES; i++) {
    device.queue.submit([encodeFullFrame(0, 0, SRC_W / OUT_W, SRC_H / OUT_H, false).finish()]);
  }
  await device.queue.onSubmittedWorkDone();
  const totalMs = performance.now() - t0;
  const avgFrameMs = totalMs / FRAMES;

  vf.close();
  workingTex.destroy();
  outTex.destroy();
  uniformBuf.destroy();
  readBuf.destroy();

  return {
    supported: true,
    adapter: {
      vendor: info.vendor || "",
      architecture: info.architecture || "",
      device: info.device || "",
      description: info.description || "",
    },
    realVideoExternalOk,
    srcSize: [SRC_W, SRC_H],
    outSize: [OUT_W, OUT_H],
    mipCount,
    static1to1MaxAbsErr: maxAbsErr,
    static1to1PsnrDb: psnrDb === Infinity ? "Infinity (bit-exact)" : Number(psnrDb.toFixed(2)),
    catmullRom60FramesTotalMs: Number(totalMs.toFixed(2)),
    catmullRomAvgFrameMs: Number(avgFrameMs.toFixed(3)),
    impliedFps: Number((1000 / avgFrameMs).toFixed(1)),
  };
}

(async () => {
  let payload;
  try {
    const s3 = await runS3();
    const s4 = await runS4();
    payload = { ok: true, s3, s4 };
  } catch (err) {
    payload = { ok: false, error: String(err && err.stack ? err.stack : err) };
  }
  document.getElementById("log").textContent = JSON.stringify(payload, null, 2);
  await fetch("/result", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
})();
</script>
</body>
</html>`;

let resolveResult;
const resultPromise = new Promise((res) => {
  resolveResult = res;
});

const server = http.createServer((req, res) => {
  if (req.method === "GET" && req.url === "/") {
    res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    res.end(probeHtml);
    return;
  }
  if (req.method === "GET" && req.url?.startsWith("/clip/")) {
    const name = req.url.replace("/clip/", "").replace(".mp4", "");
    const buf = clips[name];
    if (!buf) {
      res.writeHead(404);
      res.end();
      return;
    }
    res.writeHead(200, { "content-type": "video/mp4", "content-length": buf.length });
    res.end(buf);
    return;
  }
  if (req.method === "POST" && req.url === "/result") {
    let body = "";
    req.on("data", (chunk) => {
      body += chunk;
    });
    req.on("end", () => {
      res.writeHead(200, { "content-type": "text/plain" });
      res.end("ok");
      resolveResult(JSON.parse(body));
    });
    return;
  }
  res.writeHead(404);
  res.end();
});

await new Promise((res) => server.listen(0, "127.0.0.1", res));
const { port } = server.address();
const url = `http://127.0.0.1:${port}/`;

const child = spawn(
  browserExe,
  [
    "--headless=new",
    "--enable-unsafe-webgpu",
    "--ignore-gpu-blocklist",
    "--no-first-run",
    "--no-default-browser-check",
    `--user-data-dir=${profileDir}`,
    url,
  ],
  { stdio: "ignore" },
);

const timeout = setTimeout(() => {
  resolveResult({ ok: false, error: "Timed out waiting for browser probe result (30s)" });
}, 30_000);

const result = await resultPromise;
clearTimeout(timeout);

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
}, 500);

console.log(JSON.stringify({ browserExe, ...result }, null, 2));
if (!result.ok) {
  process.exitCode = 1;
}
