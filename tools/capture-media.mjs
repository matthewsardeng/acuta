import { execFileSync, spawn } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  statSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(__dirname, "..");
const uiDir = join(repoRoot, "ui");
const mediaDir = join(repoRoot, "docs", "media");
const ffmpegExe = join(repoRoot, "vendor", "ffmpeg", "bin", "ffmpeg.exe");

const require = createRequire(import.meta.url);
const { chromium } = require(join(uiDir, "node_modules", "@playwright", "test"));

const PORT = 4174;
const BASE_URL = `http://127.0.0.1:${PORT}`;

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitForServer(url, timeoutMs = 45000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
    } catch {
      // server still starting
    }
    await sleep(300);
  }
  throw new Error(`Timed out waiting for Vite dev server at ${url}`);
}

async function installMockTauri(page) {
  await page.addInitScript(() => {
    const listeners = new Map();
    let settings = {
      global_hotkey: "Ctrl+Shift+R",
      countdown_seconds: 0,
      recordings_dir: "C:\\Users\\Demo\\Videos\\Acuta",
      show_debug_stats: false,
      first_run_completed: true,
    };

    const mockSources = {
      displays: [
        {
          id: "\\\\.\\DISPLAY1",
          friendly_name: "Primary Display (2560×1440)",
          hmonitor: 1,
          adapter_luid: [0, 1],
          is_primary: true,
          bounds_px: { x: 0, y: 0, width: 2560, height: 1440 },
          work_area_px: { x: 0, y: 0, width: 2560, height: 1400 },
          dpi: 144,
          dpi_scale: 1.5,
          refresh_hz: { num: 165000, den: 1000 },
          supported_hz: [
            { num: 60000, den: 1000 },
            { num: 120000, den: 1000 },
            { num: 144000, den: 1000 },
            { num: 165000, den: 1000 },
          ],
          hdr_active: false,
        },
      ],
      windows: [
        {
          hwnd: 1001,
          title: "Acuta — Visual Studio Code",
          process_name: "Code.exe",
          pid: 4000,
          bounds_px: { x: 120, y: 80, width: 1920, height: 1080 },
          monitor_id: "\\\\.\\DISPLAY1",
          is_minimized: false,
        },
      ],
      mic_devices: [
        { id: "default-mic", name: "Studio USB Microphone", is_default: true },
      ],
      system_devices: [
        { id: "default-sys", name: "Speakers (Realtek Audio)", is_default: true },
      ],
    };

    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args) => {
          switch (cmd) {
            case "list_capture_sources":
              return mockSources;
            case "get_settings":
              return { settings };
            case "update_settings":
              settings = { ...settings, ...(args?.patch ?? {}) };
              return { settings };
            case "get_encoder_profile":
              return {
                ready: true,
                best_standard_backend: "hevc_nvenc",
                best_standard_fps_1080p: 240,
                pristine_available: true,
              };
            case "get_first_run_guidance":
              return {
                mic_device_count: 1,
                is_elevated: false,
                ffmpeg_ready: true,
                updater_configured: false,
                license_spdx: "GPL-3.0-only",
                app_version: "1.0.0",
              };
            case "check_preflight":
              return {
                can_start: true,
                disk: {
                  free_bytes: 128_000_000_000,
                  total_bytes: 512_000_000_000,
                },
                throughput: {
                  sustainable: true,
                  suggested_fps_cap: null,
                },
                notices: [],
              };
            case "start_recording":
              return {
                phase: "recording",
                elapsed_ms: 0,
                segment_count: 1,
              };
            default:
              return null;
          }
        },
      },
      event: {
        listen: async (event, handler) => {
          const list = listeners.get(event) ?? [];
          list.push(handler);
          listeners.set(event, list);
          return () => {
            const cur = listeners.get(event) ?? [];
            listeners.set(
              event,
              cur.filter((fn) => fn !== handler),
            );
          };
        },
      },
    };
  });
}

async function captureScreenshots(browser) {
  // 1. Floating Capture Bar (780x320 @ 2x)
  {
    const context = await browser.newContext({
      viewport: { width: 780, height: 320 },
      deviceScaleFactor: 2,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    await installMockTauri(page);
    await page.goto(`${BASE_URL}/`, { waitUntil: "networkidle" });
    await page.getByRole("button", { name: "Start recording" }).waitFor();
    await sleep(400);
    await page.screenshot({ path: join(mediaDir, "01-capture-bar.png") });
    await context.close();
  }

  // 2. Region Selection Overlay (1280x720 @ 2x)
  {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 720 },
      deviceScaleFactor: 2,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    await page.goto(`${BASE_URL}/?view=region&x=0&y=0&w=1280&h=720&dpi=1`, {
      waitUntil: "networkidle",
    });
    await page.mouse.move(220, 110);
    await page.mouse.down();
    await page.mouse.move(1060, 590, { steps: 12 });
    await page.mouse.up();
    await page.locator(".region-overlay__dims").waitFor();
    await sleep(250);
    await page.screenshot({ path: join(mediaDir, "02-region-selection.png") });
    await context.close();
  }

  // 3. Active Recording Pill with live diagnostics strip (480x160 @ 2x)
  {
    const context = await browser.newContext({
      viewport: { width: 480, height: 160 },
      deviceScaleFactor: 2,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    await page.goto(`${BASE_URL}/?view=pill`, { waitUntil: "networkidle" });
    await page.getByRole("timer").waitFor();
    await page.getByRole("button", { name: "Toggle debug stats overlay" }).click();
    await page
      .getByRole("complementary", { name: "Live recording diagnostics" })
      .waitFor();
    await sleep(300);
    await page.screenshot({ path: join(mediaDir, "03-recording-pill.png") });
    await context.close();
  }

  // 4 & 5. Non-Destructive Editor + Export Dialog (1280x800 @ 2x)
  {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      deviceScaleFactor: 2,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    await page.goto(`${BASE_URL}/?view=editor`, { waitUntil: "networkidle" });
    await page.getByRole("heading", { level: 1 }).waitFor();
    await sleep(500);

    // Step playhead into active motion & add/select a zoom segment for rich preview
    await page.keyboard.press("Shift+ArrowRight");
    await page.keyboard.press("Shift+ArrowRight");
    await page.keyboard.press("z");
    await sleep(450);
    await page.screenshot({ path: join(mediaDir, "04-editor-workspace.png") });

    // Open Export Dialog and select High MP4 preset
    await page.keyboard.press("Control+e");
    const dlg = page.getByRole("dialog", { name: /Export/i });
    await dlg.waitFor();
    await dlg.getByRole("button", { name: /High MP4/i }).click();
    await dlg.locator(".export-filename-input").fill("acuta_release_demo");
    await sleep(350);
    await page.screenshot({ path: join(mediaDir, "05-export-dialog.png") });
    await context.close();
  }

  // 6. Telemetry Debug Viewer (1280x800 @ 2x)
  {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      deviceScaleFactor: 2,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    await page.goto(`${BASE_URL}/?view=debug-viewer`, {
      waitUntil: "networkidle",
    });
    await page.getByRole("heading", { level: 1 }).waitFor();
    await sleep(350);
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press("ArrowRight");
    }
    await sleep(350);
    await page.screenshot({
      path: join(mediaDir, "06-telemetry-debug-viewer.png"),
    });
    await context.close();
  }
}

async function captureDemoVideo(browser, tempVideoDir) {
  const context = await browser.newContext({
    viewport: { width: 1280, height: 720 },
    colorScheme: "dark",
    recordVideo: {
      dir: tempVideoDir,
      size: { width: 1280, height: 720 },
    },
  });
  const page = await context.newPage();

  // Scene 1: Floating Capture Bar -> FPS selection -> Record -> Active Pill + Stats
  await page.goto(`${BASE_URL}/`, { waitUntil: "networkidle" });
  await page.getByRole("button", { name: "Start recording" }).waitFor();
  await sleep(1400);

  await page.getByRole("button", { name: "Frame rate cap" }).click();
  await sleep(750);
  await page.keyboard.press("ArrowDown");
  await sleep(350);
  await page.keyboard.press("Enter");
  await sleep(700);

  await page.getByRole("button", { name: "Start recording" }).click();
  await sleep(600);

  // Show active Recording Pill with live diagnostics strip
  await page.goto(`${BASE_URL}/?view=pill`, { waitUntil: "networkidle" });
  await page.getByRole("timer").waitFor();
  await sleep(600);
  await page.getByRole("button", { name: "Toggle debug stats overlay" }).click();
  await page
    .getByRole("complementary", { name: "Live recording diagnostics" })
    .waitFor();
  await sleep(1400);

  // Scene 2: Region Selection Overlay
  await page.goto(`${BASE_URL}/?view=region&x=0&y=0&w=1280&h=720&dpi=1`, {
    waitUntil: "networkidle",
  });
  await sleep(500);
  await page.mouse.move(260, 120);
  await page.mouse.down();
  await page.mouse.move(1020, 580, { steps: 20 });
  await page.mouse.up();
  await sleep(1400);

  // Scene 3: Non-Destructive Editor (Play synthetic timeline + auto-zoom + inspector tabs)
  await page.goto(`${BASE_URL}/?view=editor`, { waitUntil: "networkidle" });
  await page.getByRole("heading", { level: 1 }).waitFor();
  await sleep(900);

  const playBtn = page.getByRole("button", { name: /^Play \(Space\)$/i });
  await playBtn.click();
  await sleep(3200);
  const pauseBtn = page.getByRole("button", { name: /^Pause \(Space\)$/i });
  if (await pauseBtn.isVisible().catch(() => false)) {
    await pauseBtn.click();
  }
  await sleep(500);

  await page.keyboard.press("z");
  await sleep(900);

  for (const tabName of ["Cursor", "Frame", "Audio"]) {
    await page.getByRole("button", { name: tabName, exact: true }).click();
    await sleep(800);
  }

  // Scene 4: Export Dialog -> Preset switching -> Demo export
  await page.keyboard.press("Control+e");
  const dlg = page.getByRole("dialog", { name: /Export/i });
  await dlg.waitFor();
  await sleep(800);
  await dlg.getByRole("button", { name: /High MP4/i }).click();
  await sleep(650);
  await dlg.getByRole("button", { name: /Pristine 4:4:4/i }).click();
  await sleep(650);
  await dlg.getByRole("button", { name: /GIF/i }).click();
  await sleep(650);
  await dlg.getByRole("button", { name: /High MP4/i }).click();
  await dlg.locator(".export-filename-input").fill("acuta_release_demo");
  await sleep(600);
  await dlg.getByRole("button", { name: /Start Export/i }).click();
  await dlg
    .getByRole("button", { name: /Export Another|Close/i })
    .first()
    .waitFor({ timeout: 15000 });
  await sleep(1200);
  await page.keyboard.press("Escape");
  await sleep(500);

  // Scene 5: Telemetry Debug Viewer
  await page.goto(`${BASE_URL}/?view=debug-viewer`, {
    waitUntil: "networkidle",
  });
  await page.getByRole("heading", { level: 1 }).waitFor();
  await sleep(700);
  for (let i = 0; i < 8; i++) {
    await page.keyboard.press("ArrowRight");
    await sleep(160);
  }
  await sleep(1200);

  const videoPath = await page.video().path();
  await context.close();
  await sleep(400);
  return videoPath;
}

function transcodeDemoMedia(webmPath, tempDir) {
  if (!existsSync(ffmpegExe)) {
    throw new Error(`Vendored ffmpeg.exe not found at ${ffmpegExe}`);
  }
  const mp4Out = join(mediaDir, "acuta-demo.mp4");
  const gifOut = join(mediaDir, "acuta-demo.gif");
  const palettePath = join(tempDir, "palette.png");

  // H.264 web-ready MP4
  execFileSync(
    ffmpegExe,
    [
      "-y",
      "-i",
      webmPath,
      "-c:v",
      "libx264",
      "-pix_fmt",
      "yuv420p",
      "-crf",
      "21",
      "-preset",
      "slow",
      "-movflags",
      "+faststart",
      "-an",
      mp4Out,
    ],
    { stdio: "inherit" },
  );

  // Two-pass high-quality GIF for inline GitHub README playback
  execFileSync(
    ffmpegExe,
    [
      "-y",
      "-i",
      mp4Out,
      "-vf",
      "fps=12,scale=960:-1:flags=lanczos,palettegen=stats_mode=diff",
      palettePath,
    ],
    { stdio: "inherit" },
  );

  execFileSync(
    ffmpegExe,
    [
      "-y",
      "-i",
      mp4Out,
      "-i",
      palettePath,
      "-lavfi",
      "fps=12,scale=960:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=3",
      gifOut,
    ],
    { stdio: "inherit" },
  );
}

async function main() {
  mkdirSync(mediaDir, { recursive: true });
  const tempDir = mkdtempSync(join(tmpdir(), "acuta-media-"));

  const vite = spawn(
    "pnpm",
    ["exec", "vite", "--host", "127.0.0.1", "--port", String(PORT), "--strictPort"],
    {
      cwd: uiDir,
      shell: true,
      stdio: "ignore",
    },
  );

  try {
    await waitForServer(BASE_URL);
    const browser = await chromium.launch({
      channel: "msedge",
      headless: true,
    });
    try {
      console.log("[capture-media] Capturing 6 high-DPI screenshots...");
      await captureScreenshots(browser);

      console.log("[capture-media] Recording interactive walkthrough demo video...");
      const webmPath = await captureDemoVideo(browser, tempDir);

      console.log("[capture-media] Transcoding MP4 + inline README GIF with FFmpeg...");
      transcodeDemoMedia(webmPath, tempDir);
    } finally {
      await browser.close();
    }

    console.log("[capture-media] Generated media assets:");
    for (const name of readdirSync(mediaDir).sort()) {
      const p = join(mediaDir, name);
      const kb = (statSync(p).size / 1024).toFixed(1);
      console.log(`  - docs/media/${name} (${kb} KB)`);
    }
  } finally {
    if (process.platform === "win32" && vite.pid) {
      try {
        execFileSync("taskkill", ["/pid", String(vite.pid), "/T", "/F"], {
          stdio: "ignore",
        });
      } catch {
        // already exited
      }
    } else {
      vite.kill();
    }
    try {
      rmSync(tempDir, { recursive: true, force: true });
    } catch {
      // ignore Windows transient handle lock on temp dir
    }
  }
}

main().catch((err) => {
  console.error("[capture-media] Failed:", err);
  process.exit(1);
});
