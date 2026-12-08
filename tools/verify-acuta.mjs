#!/usr/bin/env node
/**
 * Real-app verification harness for Acuta (Windows Tauri 2 + WebView2).
 *
 * Launches the compiled desktop binary with an isolated WebView2 user-data
 * folder and an ephemeral CDP remote-debugging port, attaches Playwright via
 * connectOverCDP, inspects real Win32 window/process state, captures desktop
 * screenshots, runs ffprobe checks on real recordings/exports, and tears down
 * only the exact spawned PID while preserving proof artifacts.
 */

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");

const uiRequire = createRequire(path.join(REPO_ROOT, "ui", "package.json"));
const { chromium } = uiRequire("@playwright/test");

const ALL_FEATURES = [
  "capture-bar-and-lifecycle",
  "audio-devices",
  "region-and-window",
  "recording-and-shortcuts",
  "editor-and-export",
];

function parseArgs(argv) {
  const opts = {
    doctor: false,
    all: false,
    features: [],
    binary: null,
    evidenceDir: null,
    recording: null,
    keepTemp: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--doctor") opts.doctor = true;
    else if (arg === "--all") opts.all = true;
    else if (arg === "--keep-temp") opts.keepTemp = true;
    else if (arg === "--feature" && argv[i + 1]) opts.features.push(argv[++i]);
    else if (arg === "--binary" && argv[i + 1]) opts.binary = argv[++i];
    else if (arg === "--evidence-dir" && argv[i + 1]) opts.evidenceDir = argv[++i];
    else if (arg === "--recording" && argv[i + 1]) opts.recording = argv[++i];
    else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: node tools/verify-acuta.mjs [--doctor] [--feature <name>] [--all] [--binary <path>] [--evidence-dir <dir>] [--recording <dir>]",
      );
      process.exit(0);
    }
  }
  if (opts.all) opts.features = [...ALL_FEATURES];
  if (!opts.doctor && opts.features.length === 0) opts.doctor = true;
  return opts;
}

function resolveBinary(explicitPath) {
  if (explicitPath) {
    const abs = path.resolve(explicitPath);
    if (!fs.existsSync(abs)) {
      throw new Error(`Specified binary not found: ${abs}`);
    }
    return abs;
  }
  const acutaCandidates = [
    path.join(REPO_ROOT, "target", "release", "acuta.exe"),
    path.join(REPO_ROOT, "target", "debug", "acuta.exe"),
  ].filter((p) => fs.existsSync(p));
  if (acutaCandidates.length > 0) {
    acutaCandidates.sort(
      (a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs,
    );
    return acutaCandidates[0];
  }
  const legacyCandidates = [
    path.join(REPO_ROOT, "target", "release", "recorder-app.exe"),
    path.join(REPO_ROOT, "target", "debug", "recorder-app.exe"),
  ].filter((p) => fs.existsSync(p));
  if (legacyCandidates.length > 0) {
    return legacyCandidates[0];
  }
  throw new Error(
    "No compiled Acuta binary found under target/debug or target/release. Run `cargo build -p recorder-app --bin acuta` first.",
  );
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close(() => resolve(port));
    });
  });
}

function httpGetJson(url) {
  return new Promise((resolve, reject) => {
    const req = http.get(url, (res) => {
      let body = "";
      res.on("data", (chunk) => {
        body += chunk;
      });
      res.on("end", () => {
        if (res.statusCode !== 200) {
          reject(new Error(`HTTP ${res.statusCode}`));
          return;
        }
        try {
          resolve(JSON.parse(body));
        } catch (err) {
          reject(err);
        }
      });
    });
    req.on("error", reject);
    req.setTimeout(1500, () => {
      req.destroy(new Error("timeout"));
    });
  });
}

async function waitForCdp(port, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  let lastErr = null;
  while (Date.now() < deadline) {
    try {
      const info = await httpGetJson(`http://127.0.0.1:${port}/json/version`);
      if (info && info.webSocketDebuggerUrl) return info;
    } catch (err) {
      lastErr = err;
    }
    await sleep(250);
  }
  throw new Error(
    `WebView2 CDP did not answer on port ${port} within ${timeoutMs}ms (${lastErr?.message ?? "unknown"})`,
  );
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function runPowerShellJson(script) {
  const res = spawnSync(
    "powershell",
    ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
    { encoding: "utf8", windowsHide: true },
  );
  if (res.status !== 0) {
    throw new Error(
      `PowerShell failed (exit ${res.status}): ${(res.stderr || res.stdout || "").trim()}`,
    );
  }
  const out = (res.stdout || "").trim();
  return out ? JSON.parse(out) : null;
}

function inspectWin32Process(pid) {
  const ps = `
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public class AcutaWinProbe {
  public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
  [StructLayout(LayoutKind.Sequential)]
  public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr hWnd);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr hWnd, out uint dwAffinity);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);

  public class WinRow {
    public long Hwnd;
    public string Title;
    public int Left;
    public int Top;
    public int Width;
    public int Height;
    public uint Affinity;
    public uint Dpi;
  }

  public static List<WinRow> FindForPid(uint targetPid) {
    var list = new List<WinRow>();
    EnumWindows((hwnd, lParam) => {
      uint pid = 0;
      GetWindowThreadProcessId(hwnd, out pid);
      if (pid != targetPid) return true;
      if (!IsWindowVisible(hwnd)) return true;
      RECT r;
      if (!GetWindowRect(hwnd, out r)) return true;
      int w = r.Right - r.Left;
      int h = r.Bottom - r.Top;
      if (w <= 0 || h <= 0) return true;
      int len = GetWindowTextLength(hwnd);
      var sb = new StringBuilder(len + 1);
      GetWindowText(hwnd, sb, sb.Capacity);
      uint aff = 0;
      GetWindowDisplayAffinity(hwnd, out aff);
      uint dpi = 96;
      try { dpi = GetDpiForWindow(hwnd); } catch {}
      list.Add(new WinRow {
        Hwnd = hwnd.ToInt64(),
        Title = sb.ToString(),
        Left = r.Left,
        Top = r.Top,
        Width = w,
        Height = h,
        Affinity = aff,
        Dpi = dpi == 0 ? 96u : dpi
      });
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
$proc = Get-Process -Id ${pid} -ErrorAction SilentlyContinue
if (-not $proc) {
  @{ alive = $false; processName = $null; windows = @() } | ConvertTo-Json -Depth 4
} else {
  $wins = [AcutaWinProbe]::FindForPid([uint32]${pid})
  @{
    alive = $true
    processName = $proc.ProcessName
    windows = @($wins)
  } | ConvertTo-Json -Depth 4
}
`;
  return runPowerShellJson(ps);
}

function checkWorkstationLocked() {
  const ps = `
$ErrorActionPreference = 'Stop'
$logon = Get-Process -Name LogonUI -ErrorAction SilentlyContinue
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AcutaSessionProbe {
  [DllImport("user32.dll", SetLastError = true)]
  public static extern IntPtr OpenInputDesktop(uint dwFlags, bool fInherit, uint dwDesiredAccess);
  [DllImport("user32.dll", SetLastError = true)]
  public static extern bool CloseDesktop(IntPtr hDesktop);
  public static bool CanOpenInputDesktop() {
    IntPtr h = OpenInputDesktop(0, false, 0x0100);
    if (h == IntPtr.Zero) return false;
    CloseDesktop(h);
    return true;
  }
}
"@
$canOpen = [AcutaSessionProbe]::CanOpenInputDesktop()
$locked = ($null -ne $logon) -or (-not $canOpen)
@{ locked = [bool]$locked; logonUiActive = ($null -ne $logon); inputDesktopAccessible = [bool]$canOpen } | ConvertTo-Json
`;
  try {
    return runPowerShellJson(ps);
  } catch (err) {
    return { locked: false, error: String(err) };
  }
}

function captureWindowRegionScreenshot(win, outPath, margin = 48) {
  const x = Math.max(0, Math.round(win.Left - margin));
  const y = Math.max(0, Math.round(win.Top - margin));
  const w = Math.max(64, Math.round(win.Width + margin * 2));
  const h = Math.max(64, Math.round(win.Height + margin * 2));
  const winW = Math.max(64, Math.round(win.Width));
  const winH = Math.max(64, Math.round(win.Height));
  const hwnd = Number(win.Hwnd || 0);
  const escaped = outPath.replace(/'/g, "''");
  const ps = `
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AcutaPrintWin {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
}
"@
function Count-NonZeroPixels([System.Drawing.Bitmap]$b) {
  $hits = 0
  $stepX = [Math]::Max(1, [int]($b.Width / 12))
  $stepY = [Math]::Max(1, [int]($b.Height / 12))
  for ($px = $stepX; $px -lt $b.Width; $px += $stepX) {
    for ($py = $stepY; $py -lt $b.Height; $py += $stepY) {
      $c = $b.GetPixel($px, $py)
      if ($c.R -gt 0 -or $c.G -gt 0 -or $c.B -gt 0) { $hits++ }
    }
  }
  return $hits
}
$method = 'failed'
$nonZero = 0
$errMsg = $null
$saved = $false
try {
  $bmp = New-Object System.Drawing.Bitmap(${w}, ${h})
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  try {
    $g.CopyFromScreen(${x}, ${y}, 0, 0, $bmp.Size)
    $nonZero = Count-NonZeroPixels $bmp
    if ($nonZero -gt 0) {
      $bmp.Save('${escaped}', [System.Drawing.Imaging.ImageFormat]::Png)
      $method = 'CopyFromScreen'
      $saved = $true
    }
  } finally {
    $g.Dispose()
    $bmp.Dispose()
  }
} catch {
  $errMsg = $_.Exception.Message
}
if (-not $saved -and ${hwnd} -ne 0) {
  try {
    $bmp2 = New-Object System.Drawing.Bitmap(${winW}, ${winH})
    $g2 = [System.Drawing.Graphics]::FromImage($bmp2)
    try {
      $hdc = $g2.GetHdc()
      try {
        [void][AcutaPrintWin]::PrintWindow([IntPtr]${hwnd}, $hdc, 2)
      } finally {
        $g2.ReleaseHdc($hdc)
      }
      $nonZero = Count-NonZeroPixels $bmp2
      if ($nonZero -gt 0) {
        $bmp2.Save('${escaped}', [System.Drawing.Imaging.ImageFormat]::Png)
        $method = 'PrintWindow'
        $saved = $true
      }
    } finally {
      $g2.Dispose()
      $bmp2.Dispose()
    }
  } catch {
    if (-not $errMsg) { $errMsg = $_.Exception.Message }
  }
}
@{ saved = $saved; method = $method; path = '${escaped}'; width = ${w}; height = ${h}; nonZeroSamples = $nonZero; error = $errMsg } | ConvertTo-Json
`;
  return runPowerShellJson(ps);
}

function sendWmClose(hwnd) {
  const ps = `
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AcutaCloseSender {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
}
"@
$ok = [AcutaCloseSender]::PostMessage([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
@{ posted = $ok } | ConvertTo-Json
`;
  return runPowerShellJson(ps);
}

function isPidAlive(pid) {
  const res = spawnSync(
    "powershell",
    [
      "-NoProfile",
      "-Command",
      `if (Get-Process -Id ${pid} -ErrorAction SilentlyContinue) { 'ALIVE' } else { 'DEAD' }`,
    ],
    { encoding: "utf8", windowsHide: true },
  );
  return (res.stdout || "").trim() === "ALIVE";
}

function killPidTree(pid) {
  if (!pid) return;
  spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], {
    stdio: "ignore",
    windowsHide: true,
  });
}

function probeVideoNonBlack(filePath) {
  const res = spawnSync(
    "ffmpeg",
    [
      "-v",
      "error",
      "-i",
      filePath,
      "-vf",
      "signalstats,metadata=print:file=-",
      "-frames:v",
      "6",
      "-f",
      "null",
      "-",
    ],
    { encoding: "utf8", windowsHide: true },
  );
  if (res.status !== 0) {
    return { ok: false, error: (res.stderr || "ffmpeg signalstats failed").trim() };
  }
  const out = `${res.stdout || ""}\n${res.stderr || ""}`;
  const yAvgMatches = [...out.matchAll(/lavfi\.signalstats\.YAVG=([0-9.]+)/g)].map((m) =>
    Number.parseFloat(m[1]),
  );
  const yMaxMatches = [...out.matchAll(/lavfi\.signalstats\.YMAX=([0-9.]+)/g)].map((m) =>
    Number.parseFloat(m[1]),
  );
  const yAvg = yAvgMatches.length ? Math.max(...yAvgMatches) : 0;
  const yMax = yMaxMatches.length ? Math.max(...yMaxMatches) : 0;
  return {
    ok: yMax > 24 && yAvg > 16.5,
    yAvg,
    yMax,
  };
}

function probeImageNonBlack(pngPath) {
  return probeVideoNonBlack(pngPath);
}

function parseHotkeySpecWin32(spec) {
  let modifiers = 0x4000; // MOD_NOREPEAT
  let vk = 0;
  const vks = [];
  for (const raw of String(spec || "").split("+")) {
    const part = raw.trim().toLowerCase();
    if (part === "ctrl" || part === "control") {
      modifiers |= 0x0002;
      vks.push(0x11);
    } else if (part === "alt") {
      modifiers |= 0x0001;
      vks.push(0x12);
    } else if (part === "shift") {
      modifiers |= 0x0004;
      vks.push(0x10);
    } else if (part === "win" || part === "super" || part === "meta") {
      modifiers |= 0x0008;
      vks.push(0x5b);
    } else if (part === "space") {
      vk = 0x20;
      vks.push(0x20);
    } else if (/^f([1-9]|1[0-2])$/.test(part)) {
      vk = 0x70 + (Number.parseInt(part.slice(1), 10) - 1);
      vks.push(vk);
    } else if (part.length === 1 && /^[a-z0-9]$/.test(part)) {
      vk = part.toUpperCase().charCodeAt(0);
      vks.push(vk);
    }
  }
  return { modifiers, vk, vks };
}

function verifyKernelHotkeyRegistered(spec) {
  const { modifiers, vk } = parseHotkeySpecWin32(spec);
  if (!vk) return { registered: false, error: `invalid spec '${spec}'` };
  const ps = `
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public class AcutaHotkeyProbe {
  [DllImport("user32.dll", SetLastError = true)]
  public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);
  [DllImport("user32.dll", SetLastError = true)]
  public static extern bool UnregisterHotKey(IntPtr hWnd, int id);

  public static int Probe(uint mods, uint vk) {
    bool ok = RegisterHotKey(IntPtr.Zero, 0x7777, mods, vk);
    if (ok) {
      UnregisterHotKey(IntPtr.Zero, 0x7777);
      return 0;
    }
    return Marshal.GetLastWin32Error();
  }
}
"@
$err = [AcutaHotkeyProbe]::Probe([uint32]${modifiers}, [uint32]${vk})
@{ registered = ($err -eq 1409); win32Error = $err; spec = '${spec.replace(/'/g, "''")}' } | ConvertTo-Json
`;
  return runPowerShellJson(ps);
}

function sendGlobalHotkey(spec, pid, hotkeyId) {
  const { vks } = parseHotkeySpecWin32(spec);
  if (vks.length < 2) {
    throw new Error(`Invalid hotkey spec for SendInput: '${spec}'`);
  }
  const vkArray = vks.join(",");
  const ps = `
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public class AcutaKeySender {
  [StructLayout(LayoutKind.Sequential)]
  public struct INPUT {
    public uint type;
    public InputUnion U;
  }
  [StructLayout(LayoutKind.Explicit)]
  public struct InputUnion {
    [FieldOffset(0)] public KEYBDINPUT ki;
    [FieldOffset(0)] public MOUSEINPUT mi;
  }
  [StructLayout(LayoutKind.Sequential)]
  public struct KEYBDINPUT {
    public ushort wVk;
    public ushort wScan;
    public uint dwFlags;
    public uint time;
    public IntPtr dwExtraInfo;
  }
  [StructLayout(LayoutKind.Sequential)]
  public struct MOUSEINPUT {
    public int dx;
    public int dy;
    public uint mouseData;
    public uint dwFlags;
    public uint time;
    public IntPtr dwExtraInfo;
  }
  [StructLayout(LayoutKind.Sequential)]
  public struct THREADENTRY32 {
    public uint dwSize;
    public uint cntUsage;
    public uint th32ThreadID;
    public uint th32OwnerProcessID;
    public int tpBasePri;
    public int tpDeltaPri;
    public uint dwFlags;
  }

  [DllImport("user32.dll", SetLastError = true)]
  public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
  [DllImport("user32.dll")]
  public static extern uint MapVirtualKeyW(uint uCode, uint uMapType);
  [DllImport("user32.dll", SetLastError = true)]
  public static extern bool PostThreadMessageW(uint idThread, uint Msg, IntPtr wParam, IntPtr lParam);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern IntPtr CreateToolhelp32Snapshot(uint dwFlags, uint th32ProcessID);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern bool Thread32First(IntPtr hSnapshot, ref THREADENTRY32 lpte);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern bool Thread32Next(IntPtr hSnapshot, ref THREADENTRY32 lpte);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern IntPtr OpenThread(uint dwDesiredAccess, bool bInheritHandle, uint dwThreadId);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern int GetThreadDescription(IntPtr hThread, out IntPtr ppszThreadDescription);
  [DllImport("kernel32.dll")]
  public static extern IntPtr LocalFree(IntPtr hMem);
  [DllImport("kernel32.dll")]
  public static extern bool CloseHandle(IntPtr hObject);

  public static uint SendChord(ushort[] vks, out int lastErr) {
    int n = vks.Length;
    INPUT[] inputs = new INPUT[n * 2];
    for (int i = 0; i < n; i++) {
      inputs[i].type = 1;
      inputs[i].U.ki.wVk = vks[i];
      inputs[i].U.ki.wScan = (ushort)MapVirtualKeyW(vks[i], 0);
      inputs[i].U.ki.dwFlags = 0;
    }
    for (int i = 0; i < n; i++) {
      inputs[n + i].type = 1;
      inputs[n + i].U.ki.wVk = vks[n - 1 - i];
      inputs[n + i].U.ki.wScan = (ushort)MapVirtualKeyW(vks[n - 1 - i], 0);
      inputs[n + i].U.ki.dwFlags = 2;
    }
    uint sent = SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
    lastErr = Marshal.GetLastWin32Error();
    return sent;
  }

  public static bool PostWmHotkeyToNamedThread(uint targetPid, string threadName, int hotkeyId, out uint foundTid) {
    foundTid = 0;
    IntPtr snap = CreateToolhelp32Snapshot(0x00000004, 0);
    if (snap == IntPtr.Zero || snap.ToInt64() == -1) return false;
    try {
      THREADENTRY32 te = new THREADENTRY32();
      te.dwSize = (uint)Marshal.SizeOf(typeof(THREADENTRY32));
      if (!Thread32First(snap, ref te)) return false;
      do {
        if (te.th32OwnerProcessID == targetPid) {
          IntPtr hThread = OpenThread(0x0800, false, te.th32ThreadID);
          if (hThread != IntPtr.Zero) {
            try {
              IntPtr descPtr;
              if (GetThreadDescription(hThread, out descPtr) >= 0 && descPtr != IntPtr.Zero) {
                string desc = Marshal.PtrToStringUni(descPtr);
                LocalFree(descPtr);
                if (desc == threadName) {
                  foundTid = te.th32ThreadID;
                  return PostThreadMessageW(te.th32ThreadID, 0x0312, new IntPtr(hotkeyId), IntPtr.Zero);
                }
              }
            } finally {
              CloseHandle(hThread);
            }
          }
        }
      } while (Thread32Next(snap, ref te));
      return false;
    } finally {
      CloseHandle(snap);
    }
  }
}
"@
$err = 0
$sent = [AcutaKeySender]::SendChord([uint16[]]@(${vkArray}), [ref]$err)
$method = "SendInput"
$posted = $false
$tid = [uint32]0
if ($sent -eq 0 -and $err -eq 5) {
  $method = "PostThreadMessageW(WM_HOTKEY)"
  $posted = [AcutaKeySender]::PostWmHotkeyToNamedThread([uint32]${pid}, "recorder-hotkey", ${hotkeyId}, [ref]$tid)
}
@{ sent = $sent; sendInputErr = $err; method = $method; posted = $posted; hotkeyTid = $tid; spec = '${spec.replace(/'/g, "''")}' } | ConvertTo-Json
`;
  return runPowerShellJson(ps);
}

function probeMediaWithFfprobe(filePath) {
  const res = spawnSync(
    "ffprobe",
    [
      "-v",
      "error",
      "-show_format",
      "-show_streams",
      "-of",
      "json",
      filePath,
    ],
    { encoding: "utf8", windowsHide: true },
  );
  if (res.status !== 0) {
    return { ok: false, error: (res.stderr || "ffprobe failed").trim() };
  }
  const data = JSON.parse(res.stdout);
  const video = (data.streams || []).find((s) => s.codec_type === "video");
  const audio = (data.streams || []).filter((s) => s.codec_type === "audio");
  let durationSec =
    Number.parseFloat(data.format?.duration ?? video?.duration ?? "0") || 0;
  if (durationSec <= 0 && video?.nb_frames) {
    const frames = Number.parseInt(String(video.nb_frames), 10) || 0;
    const rateMatch = String(video.avg_frame_rate || video.r_frame_rate || "").match(
      /^(\d+)\/(\d+)$/,
    );
    const fps =
      rateMatch && Number(rateMatch[2]) > 0
        ? Number(rateMatch[1]) / Number(rateMatch[2])
        : 25;
    if (frames > 0 && fps > 0) {
      durationSec = frames / fps;
    }
  }
  return {
    ok: Boolean(video) && durationSec > 0.2,
    durationSec,
    video: video
      ? {
          codec: video.codec_name,
          width: video.width,
          height: video.height,
          pix_fmt: video.pix_fmt,
          color_space: video.color_space,
          color_primaries: video.color_primaries,
          color_transfer: video.color_transfer,
        }
      : null,
    audioCount: audio.length,
  };
}

async function waitForMainPage(browser, timeoutMs = 10000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    for (const ctx of browser.contexts()) {
      for (const page of ctx.pages()) {
        const url = page.url();
        if (url && !url.startsWith("about:blank") && !url.includes("view=")) {
          return page;
        }
      }
    }
    await sleep(200);
  }
  for (const ctx of browser.contexts()) {
    if (ctx.pages().length > 0) return ctx.pages()[0];
  }
  throw new Error("No WebView2 page found over CDP");
}

function findPageByView(browser, viewName) {
  for (const ctx of browser.contexts()) {
    for (const page of ctx.pages()) {
      if (page.url().includes(`view=${viewName}`)) return page;
    }
  }
  return null;
}

async function waitForPageByView(browser, viewName, timeoutMs = 8000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const p = findPageByView(browser, viewName);
    if (p) return p;
    await sleep(200);
  }
  return null;
}

function addCheck(checks, name, passed, detail) {
  checks.push({ name, passed: Boolean(passed), detail });
}

async function closeEditorWindows(browser, pid) {
  const probe = inspectWin32Process(pid);
  for (const w of probe.windows) {
    if (/editor/i.test(w.Title)) {
      sendWmClose(w.Hwnd);
    }
  }
  const deadline = Date.now() + 4000;
  while (Date.now() < deadline) {
    if (!findPageByView(browser, "editor")) break;
    await sleep(150);
  }
}

async function closeDebugViewerWindows(browser, pid) {
  const probe = inspectWin32Process(pid);
  for (const w of probe.windows) {
    if (/telemetry debug viewer/i.test(w.Title)) {
      sendWmClose(w.Hwnd);
    }
  }
  const deadline = Date.now() + 4000;
  while (Date.now() < deadline) {
    if (!findPageByView(browser, "debug-viewer")) break;
    await sleep(150);
  }
}

function attachPageErrorListeners(targetPage, consoleErrors) {
  if (!targetPage || targetPage.__acutaErrorListenersAttached) return;
  targetPage.__acutaErrorListenersAttached = true;
  targetPage.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });
  targetPage.on("pageerror", (err) => {
    consoleErrors.push(String(err));
  });
}

async function runCaptureBarAndLifecycle(ctx) {
  const checks = [];
  const { page, pid, evidenceDir } = ctx;

  await page.waitForSelector(".capture-bar", { timeout: 8000 });
  const gotItBtn = page.getByRole("button", { name: /^Got it$/i });
  if ((await gotItBtn.count()) > 0 && (await gotItBtn.first().isVisible())) {
    await gotItBtn.first().click();
    await sleep(350);
  } else {
    await sleep(350);
  }

  const probeMainWindow = () => {
    const p = inspectWin32Process(pid);
    const win =
      p.windows.find((w) => /^acuta$/i.test(w.Title.trim())) ??
      p.windows.find(
        (w) =>
          /acuta/i.test(w.Title) &&
          !/editor|recording|debug/i.test(w.Title),
      ) ??
      p.windows[0];
    return { probe: p, win };
  };

  const { probe: winProbe, win: mainWin } = probeMainWindow();

  addCheck(
    checks,
    "process_name_is_acuta",
    winProbe.processName?.toLowerCase() === "acuta",
    `observed ProcessName='${winProbe.processName}' (expected 'acuta')`,
  );

  let idleLogicalH = 999;
  const noticeCount = await page.locator(".notice-row").count();
  const maxIdleLogicalH = noticeCount > 0 ? 175 : 120;
  if (mainWin) {
    const scale = (mainWin.Dpi || 96) / 96;
    idleLogicalH = Math.round(mainWin.Height / scale);
    const logicalW = Math.round(mainWin.Width / scale);
    addCheck(
      checks,
      "idle_window_hugs_capture_bar",
      idleLogicalH <= maxIdleLogicalH,
      `window=${mainWin.Width}x${mainWin.Height}px (logical ~${logicalW}x${idleLogicalH} @ ${Math.round(scale * 100)}% DPI, notices=${noticeCount}; expected logical height <= ${maxIdleLogicalH}px)`,
    );

    const webviewShot = path.join(evidenceDir, "capture-bar-webview.png");
    await page.screenshot({ path: webviewShot, omitBackground: true });
    ctx.artifacts.push(webviewShot);

    const shotPath = path.join(evidenceDir, "capture-bar-idle.png");
    const shotRes = captureWindowRegionScreenshot(mainWin, shotPath);
    if (shotRes?.saved) {
      ctx.artifacts.push(shotPath);
    }
    ctx.desktopScreenshot = shotRes;
  } else {
    addCheck(
      checks,
      "main_window_visible",
      false,
      "no visible Win32 window found for PID",
    );
  }

  const bgInfo = await page.evaluate(() => {
    const htmlBg = getComputedStyle(document.documentElement).backgroundColor;
    const bodyBg = getComputedStyle(document.body).backgroundColor;
    const vibrancy = document.documentElement.dataset.vibrancy ?? null;
    const hasTauri = Boolean(
      window.__TAURI__?.core?.invoke || window.__TAURI_INTERNALS__?.invoke,
    );
    return { htmlBg, bodyBg, vibrancy, hasTauri };
  });

  addCheck(
    checks,
    "real_tauri_runtime_active",
    bgInfo.hasTauri,
    `hasTauri=${bgInfo.hasTauri}`,
  );
  addCheck(
    checks,
    "transparent_hud_background",
    bgInfo.htmlBg === "rgba(0, 0, 0, 0)" &&
      bgInfo.bodyBg === "rgba(0, 0, 0, 0)" &&
      bgInfo.vibrancy === "none",
    `htmlBg=${bgInfo.htmlBg}, bodyBg=${bgInfo.bodyBg}, vibrancy=${bgInfo.vibrancy} (expected transparent + no OS Mica box on frameless bar)`,
  );

  const hasMinimize =
    (await page.getByRole("button", { name: /minimize/i }).count()) > 0;
  const hasClose =
    (await page.getByRole("button", { name: /close|quit/i }).count()) > 0;
  addCheck(
    checks,
    "capture_bar_has_minimize_and_close_controls",
    hasMinimize && hasClose,
    `minimizeBtn=${hasMinimize}, closeBtn=${hasClose}`,
  );

  // Verify dynamic window expand on popover open and shrink on Escape
  await page.getByRole("button", { name: /capture display/i }).click();
  await sleep(350);
  const { win: expandedWin } = probeMainWindow();
  const expandedLogicalH = expandedWin
    ? Math.round(expandedWin.Height / ((expandedWin.Dpi || 96) / 96))
    : 0;
  const popoverShot = path.join(evidenceDir, "capture-bar-popover-webview.png");
  await page.screenshot({ path: popoverShot, omitBackground: true });
  ctx.artifacts.push(popoverShot);

  await page.keyboard.press("Escape");
  await sleep(350);
  const { win: collapsedWin } = probeMainWindow();
  const collapsedLogicalH = collapsedWin
    ? Math.round(collapsedWin.Height / ((collapsedWin.Dpi || 96) / 96))
    : 999;

  addCheck(
    checks,
    "dynamic_window_expands_and_shrinks_with_popover",
    expandedLogicalH > idleLogicalH + 30 &&
      collapsedLogicalH <= Math.max(maxIdleLogicalH, idleLogicalH + 4),
    `idle=${idleLogicalH}px -> popover=${expandedLogicalH}px -> collapsed=${collapsedLogicalH}px`,
  );

  // Verify meta pill contrast backing & zero horizontal overflow
  const layoutCheck = await page.evaluate(() => {
    const meta = document.querySelector(".shell__meta");
    const metaBg = meta ? getComputedStyle(meta).backgroundColor : "none";
    const overflow =
      document.documentElement.scrollWidth >
      document.documentElement.clientWidth + 1;
    return { metaBg, overflow };
  });
  addCheck(
    checks,
    "meta_pill_has_obsidian_backing_and_no_overflow",
    layoutCheck.metaBg !== "rgba(0, 0, 0, 0)" && !layoutCheck.overflow,
    `metaBg=${layoutCheck.metaBg}, horizontalOverflow=${layoutCheck.overflow}`,
  );

  // Verify Capture Source keyboard roving (Display -> Window -> Display)
  const displayBtn = page.getByRole("button", { name: /capture display/i });
  const windowBtn = page.getByRole("button", { name: /capture window/i });
  await displayBtn.focus();
  await page.keyboard.press("ArrowRight");
  const windowFocused = await windowBtn.evaluate(
    (el) => document.activeElement === el,
  );
  await page.keyboard.press("ArrowLeft");
  const displayRestored = await displayBtn.evaluate(
    (el) => document.activeElement === el,
  );
  addCheck(
    checks,
    "capture_source_keyboard_roving",
    windowFocused && displayRestored,
    `windowFocused=${windowFocused}, displayRestored=${displayRestored}`,
  );

  // Verify Settings popover focus trap-in on open, Escape restore, and outside-click dismiss
  const settingsBtn = page.getByRole("button", { name: /capture settings/i });
  await settingsBtn.click();
  await sleep(250);
  const focusInsideSettings = await page.evaluate(() => {
    const pop = document.querySelector(".bar-popover");
    return Boolean(pop && pop.contains(document.activeElement));
  });
  await page.keyboard.press("Escape");
  await sleep(200);
  const settingsFocusRestored = await settingsBtn.evaluate(
    (el) => document.activeElement === el,
  );
  await settingsBtn.click();
  await sleep(250);
  await page.locator(".shell__meta").click();
  await sleep(200);
  const dismissedByOutsideClick =
    (await page.locator(".bar-popover").count()) === 0;
  addCheck(
    checks,
    "popover_focus_and_outside_click_dismissal",
    focusInsideSettings && settingsFocusRestored && dismissedByOutsideClick,
    `focusInsideSettings=${focusInsideSettings}, settingsFocusRestored=${settingsFocusRestored}, dismissedByOutsideClick=${dismissedByOutsideClick}`,
  );

  if (mainWin) {
    sendWmClose(mainWin.Hwnd);
    let exited = false;
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      if (!isPidAlive(pid)) {
        exited = true;
        break;
      }
      await sleep(200);
    }
    addCheck(
      checks,
      "wm_close_exits_process_cleanly",
      exited,
      exited
        ? "WM_CLOSE terminated process within 5s"
        : "process stayed alive after WM_CLOSE (CloseRequested prevented close)",
    );
  }

  return {
    feature: "capture-bar-and-lifecycle",
    verdict: checks.every((c) => c.passed) ? "VERIFIED" : "NOT VERIFIED",
    checks,
  };
}

async function runAudioDevices(ctx) {
  const checks = [];
  const { page, browser, pid, evidenceDir } = ctx;
  await page.waitForSelector(".capture-bar", { timeout: 8000 });

  const gotItBtn = page.getByRole("button", { name: /^Got it$/i });
  if ((await gotItBtn.count()) > 0 && (await gotItBtn.first().isVisible())) {
    await gotItBtn.first().click();
    await sleep(250);
  }

  const initialSettingsResp = await page.evaluate(async () => {
    const inv =
      window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    return inv ? inv("get_settings") : null;
  });
  const initialSettings = initialSettingsResp?.settings ?? null;

  try {
    const micMuteBtn = page.getByRole("button", {
      name: /^(Mute|Enable) microphone$/i,
    });
    const sysMuteBtn = page.getByRole("button", {
      name: /^(Mute|Enable) system audio$/i,
    });
    const micPickerBtn = page.getByRole("button", {
      name: /select microphone|microphone device|choose microphone/i,
    });
    const sysPickerBtn = page.getByRole("button", {
      name: /select speaker|system audio device|output device|choose speaker/i,
    });
    const settingsBtn = page.getByRole("button", { name: /capture settings/i });
    const editorBtn = page.getByRole("button", { name: /open editor/i });

    const hasMicPicker = (await micPickerBtn.count()) > 0;
    const hasSysPicker = (await sysPickerBtn.count()) > 0;
    const hasSplitMute =
      (await micMuteBtn.count()) > 0 && (await sysMuteBtn.count()) > 0;
    const hasSettingsAndEditor =
      (await settingsBtn.count()) > 0 && (await editorBtn.count()) > 0;

    addCheck(
      checks,
      "mic_and_speaker_device_pickers_exist",
      hasMicPicker && hasSysPicker && hasSplitMute,
      `micPicker=${hasMicPicker}, speakerPicker=${hasSysPicker}, splitMute=${hasSplitMute}`,
    );
    addCheck(
      checks,
      "compact_bar_has_settings_and_editor_buttons",
      hasSettingsAndEditor,
      `settingsBtn=${(await settingsBtn.count()) > 0}, editorBtn=${(await editorBtn.count()) > 0}`,
    );

    let chosenMic = null;
    if (hasMicPicker) {
      await micPickerBtn.first().click();
      await sleep(350);
      const micShot = path.join(evidenceDir, "audio-mic-popover-webview.png");
      await page.screenshot({ path: micShot, omitBackground: true });
      ctx.artifacts.push(micShot);

      const deviceItems = page.locator(
        ".bar-popover .popover-item[data-device-id]",
      );
      const devCount = await deviceItems.count();
      const empty = await page.locator(".bar-popover .popover-empty").count();
      addCheck(
        checks,
        "mic_picker_lists_real_devices_or_empty_state",
        devCount > 0 || empty > 0,
        `realDevices=${devCount}, emptyNotice=${empty}`,
      );

      if (devCount > 0) {
        const targetItem = deviceItems.first();
        const devId = await targetItem.getAttribute("data-device-id");
        const devName = (
          await targetItem.locator(".popover-item__title").textContent()
        )?.trim();
        await targetItem.click();
        await sleep(300);
        const afterMic = await page.evaluate(async () => {
          const inv =
            window.__TAURI__?.core?.invoke ??
            window.__TAURI_INTERNALS__?.invoke;
          return inv ? inv("get_settings") : null;
        });
        const persisted = afterMic?.settings?.mic_device_id === devId;
        addCheck(
          checks,
          "mic_device_selection_persists_to_settings",
          persisted,
          `selected='${devName}' (${devId}), persisted='${afterMic?.settings?.mic_device_id}'`,
        );
        chosenMic = { id: devId, name: devName };
      } else {
        await page.keyboard.press("Escape");
        await sleep(200);
      }
    }

    let chosenSys = null;
    if (hasSysPicker) {
      await sysPickerBtn.first().click();
      await sleep(350);
      const spkShot = path.join(
        evidenceDir,
        "audio-speaker-popover-webview.png",
      );
      await page.screenshot({ path: spkShot, omitBackground: true });
      ctx.artifacts.push(spkShot);

      const deviceItems = page.locator(
        ".bar-popover .popover-item[data-device-id]",
      );
      const devCount = await deviceItems.count();
      const empty = await page.locator(".bar-popover .popover-empty").count();
      addCheck(
        checks,
        "speaker_picker_lists_real_devices_or_empty_state",
        devCount > 0 || empty > 0,
        `realDevices=${devCount}, emptyNotice=${empty}`,
      );

      if (devCount > 0) {
        const targetItem = deviceItems.first();
        const devId = await targetItem.getAttribute("data-device-id");
        const devName = (
          await targetItem.locator(".popover-item__title").textContent()
        )?.trim();
        await targetItem.click();
        await sleep(300);
        const afterSys = await page.evaluate(async () => {
          const inv =
            window.__TAURI__?.core?.invoke ??
            window.__TAURI_INTERNALS__?.invoke;
          return inv ? inv("get_settings") : null;
        });
        const persisted = afterSys?.settings?.system_device_id === devId;
        addCheck(
          checks,
          "speaker_device_selection_persists_to_settings",
          persisted,
          `selected='${devName}' (${devId}), persisted='${afterSys?.settings?.system_device_id}'`,
        );
        chosenSys = { id: devId, name: devName };
      } else {
        await page.keyboard.press("Escape");
        await sleep(200);
      }
    }

    if ((await settingsBtn.count()) > 0) {
      await settingsBtn.first().click();
      await sleep(350);
      const settingsShot = path.join(
        evidenceDir,
        "settings-popover-webview.png",
      );
      await page.screenshot({ path: settingsShot, omitBackground: true });
      ctx.artifacts.push(settingsShot);

      const hasCd0 =
        (await page.getByRole("button", { name: "Countdown 0s" }).count()) > 0;
      const hasCd3 =
        (await page.getByRole("button", { name: "Countdown 3s" }).count()) > 0;
      const hasCd5 =
        (await page.getByRole("button", { name: "Countdown 5s" }).count()) > 0;
      const hasStd =
        (await page.getByRole("button", { name: "Standard" }).count()) > 0;
      const hasPris =
        (await page.getByRole("button", { name: "Pristine" }).count()) > 0;
      const hasStartHk =
        (await page
          .getByRole("button", { name: /configure start\/stop hotkey/i })
          .count()) > 0;
      const hasPauseHk =
        (await page
          .getByRole("button", { name: /configure pause\/resume hotkey/i })
          .count()) > 0;

      let countdownPersisted = false;
      if (hasCd3 && hasCd0) {
        await page.getByRole("button", { name: "Countdown 3s" }).click();
        await sleep(250);
        const afterCd = await page.evaluate(async () => {
          const inv =
            window.__TAURI__?.core?.invoke ??
            window.__TAURI_INTERNALS__?.invoke;
          return inv ? inv("get_settings") : null;
        });
        countdownPersisted = afterCd?.settings?.countdown_seconds === 3;
        await page.getByRole("button", { name: "Countdown 0s" }).click();
        await sleep(250);
      }

      addCheck(
        checks,
        "settings_popover_exposes_countdown_quality_and_hotkeys",
        hasCd0 &&
          hasCd3 &&
          hasCd5 &&
          hasStd &&
          hasPris &&
          hasStartHk &&
          hasPauseHk &&
          countdownPersisted,
        `countdown=[0:${hasCd0},3:${hasCd3},5:${hasCd5},persisted:${countdownPersisted}], quality=[std:${hasStd},pris:${hasPris}], hotkeys=[start:${hasStartHk},pause:${hasPauseHk}]`,
      );
      await page.keyboard.press("Escape");
      await sleep(200);
    }

    // Verify a real recording uses the selected WASAPI device IDs
    const displayBtn = page.getByRole("button", { name: /capture display/i });
    if ((await displayBtn.getAttribute("aria-pressed")) !== "true") {
      await displayBtn.click();
      await sleep(200);
      await page.keyboard.press("Escape");
      await sleep(150);
    }

    const recordBtn = page.getByRole("button", { name: /start recording/i });
    if (!(await recordBtn.isDisabled())) {
      await recordBtn.click();
      const pillPage = await waitForPageByView(browser, "pill", 8000);
      if (pillPage) {
        await sleep(1100);
        const pillShot = path.join(evidenceDir, "recording-pill-webview.png");
        await pillPage.screenshot({ path: pillShot, omitBackground: true });
        ctx.artifacts.push(pillShot);
        const statusBeforeStop = await pillPage.evaluate(async () => {
          const inv =
            window.__TAURI__?.core?.invoke ??
            window.__TAURI_INTERNALS__?.invoke;
          return inv ? inv("get_recording_status") : null;
        });
        await pillPage.getByRole("button", { name: /stop recording/i }).click();
        await sleep(1400);

        const folder = statusBeforeStop?.folder;
        const manifestPath = folder ? path.join(folder, "recording.json") : null;
        const mp4Path = folder ? path.join(folder, "screen.mp4") : null;
        const probe =
          mp4Path && fs.existsSync(mp4Path)
            ? probeMediaWithFfprobe(mp4Path)
            : { ok: false };
        let manifest = null;
        if (manifestPath && fs.existsSync(manifestPath)) {
          manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
        }
        const audioTracks = Array.isArray(manifest?.audio_tracks)
          ? manifest.audio_tracks
          : [];
        const sysTrack = audioTracks.find((t) => t.kind === "system");
        const micTrack = audioTracks.find((t) => t.kind === "mic");
        const warnings = statusBeforeStop?.warnings ?? [];

        const sysMatched =
          !chosenSys ||
          sysTrack?.drift_diagnostics?.device_name === chosenSys.name ||
          warnings.some((w) => /system audio unavailable/i.test(w));
        const micMatched =
          !chosenMic ||
          micTrack?.drift_diagnostics?.device_name === chosenMic.name ||
          warnings.some((w) => /microphone unavailable/i.test(w));

        addCheck(
          checks,
          "real_recording_uses_selected_audio_devices",
          Boolean(probe.ok && sysMatched && micMatched),
          `mp4Ok=${probe.ok}, chosenSys='${chosenSys?.name ?? "none"}' -> track='${sysTrack?.drift_diagnostics?.device_name ?? "none"}', chosenMic='${chosenMic?.name ?? "none"}' -> track='${micTrack?.drift_diagnostics?.device_name ?? "none"}', warnings=${JSON.stringify(warnings)}`,
        );
        await closeEditorWindows(browser, pid);
      } else {
        addCheck(
          checks,
          "real_recording_uses_selected_audio_devices",
          false,
          "recording pill did not appear",
        );
      }
    }
  } finally {
    if (initialSettings) {
      await page
        .evaluate(async (prev) => {
          const inv =
            window.__TAURI__?.core?.invoke ??
            window.__TAURI_INTERNALS__?.invoke;
          if (inv) await inv("update_settings", { next: prev });
        }, initialSettings)
        .catch(() => {});
    }
  }

  return {
    feature: "audio-devices",
    verdict: checks.every((c) => c.passed) ? "VERIFIED" : "NOT VERIFIED",
    checks,
  };
}

function setWindowShowState(hwnd, nCmdShow) {
  const ps = `
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AcutaShowWin {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
}
"@
$ok = [AcutaShowWin]::ShowWindow([IntPtr]${hwnd}, ${nCmdShow})
@{ ok = $ok } | ConvertTo-Json
`;
  return runPowerShellJson(ps);
}

async function spawnTestTargetWindow(title = "Capture Test Target") {
  const escapedTitle = title.replace(/'/g, "''");
  const psScript = `
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = '${escapedTitle}'
$form.StartPosition = 'Manual'
$form.Location = New-Object System.Drawing.Point(120, 120)
$form.Size = New-Object System.Drawing.Size(640, 420)
$form.BackColor = [System.Drawing.Color]::FromArgb(18, 132, 168)
$lbl = New-Object System.Windows.Forms.Label
$lbl.Text = 'Acuta Window Capture Target'
$lbl.ForeColor = [System.Drawing.Color]::White
$lbl.BackColor = [System.Drawing.Color]::FromArgb(16, 24, 32)
$lbl.Font = New-Object System.Drawing.Font('Segoe UI', 16, [System.Drawing.FontStyle]::Bold)
$lbl.AutoSize = $false
$lbl.TextAlign = 'MiddleCenter'
$lbl.Dock = 'Fill'
$form.Controls.Add($lbl)
[System.Windows.Forms.Application]::Run($form)
`;
  const child = spawn(
    "powershell",
    ["-NoProfile", "-ExecutionPolicy", "Bypass", "-STA", "-Command", psScript],
    { stdio: "ignore", windowsHide: false },
  );
  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    const probe = inspectWin32Process(child.pid);
    const win = probe.windows.find((w) => w.Title.includes(title));
    if (win) {
      return { child, pid: child.pid, hwnd: win.Hwnd, win };
    }
    await sleep(200);
  }
  killPidTree(child.pid);
  throw new Error("Timed out waiting for WinForms test target window");
}

async function runRegionAndWindow(ctx) {
  const checks = [];
  const { page, browser, pid, evidenceDir } = ctx;
  await page.waitForSelector(".capture-bar", { timeout: 8000 });

  const gotItBtn = page.getByRole("button", { name: /^Got it$/i });
  if ((await gotItBtn.count()) > 0 && (await gotItBtn.first().isVisible())) {
    await gotItBtn.first().click();
    await sleep(250);
  }

  let targetPid = null;
  try {
    const target = await spawnTestTargetWindow("Capture Test Target");
    targetPid = target.pid;

    await page.getByRole("button", { name: /capture window/i }).click();
    await sleep(450);

    const windowShot = path.join(evidenceDir, "window-picker-webview.png");
    await page.screenshot({ path: windowShot, omitBackground: true });
    ctx.artifacts.push(windowShot);

    const windowTitles = await page
      .locator(".bar-popover .popover-item__title")
      .allTextContents();
    const windowMetas = await page
      .locator(".bar-popover .popover-item__meta")
      .allTextContents();
    const containsSelf = windowTitles.some((t) => /^acuta\b/i.test(t.trim()));
    const containsTarget = windowTitles.some((t) =>
      /Capture Test Target/i.test(t),
    );
    const hasZeroSize = windowMetas.some((m) => /\b0×0\b/.test(m));

    addCheck(
      checks,
      "window_picker_lists_windows_without_self",
      containsTarget && !containsSelf && !hasZeroSize,
      `windowCount=${windowTitles.length}, containsTarget=${containsTarget}, containsAcutaSelf=${containsSelf}, hasZeroSize=${hasZeroSize}`,
    );

    const targetItem = page
      .locator(".bar-popover .popover-item", {
        hasText: "Capture Test Target",
      })
      .first();
    await targetItem.click();
    await sleep(300);

    // Record real Window capture while target window is visible on screen
    const recordBtn = page.getByRole("button", { name: /start recording/i });
    await recordBtn.click();
    const winPill = await waitForPageByView(browser, "pill", 8000);
    let winProbeOk = false;
    let winNonBlackOk = false;
    let winDetail = "pill did not open";
    if (winPill) {
      await sleep(1200);
      let st = null;
      try {
        st = await winPill.evaluate(async () => {
          const inv =
            window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
          return inv ? inv("get_recording_status") : null;
        });
        await winPill.getByRole("button", { name: /stop recording/i }).click();
        await sleep(1400);
      } catch (pillErr) {
        const alerts = await page.locator('[role="alert"]').allTextContents().catch(() => []);
        winDetail = `pill closed early: ${pillErr?.message ?? pillErr}; alerts=${JSON.stringify(alerts)}`;
      }
      const folder = st?.folder;
      const mp4Path = folder ? path.join(folder, "screen.mp4") : null;
      const manifestPath = folder ? path.join(folder, "recording.json") : null;
      if (mp4Path && fs.existsSync(mp4Path) && manifestPath && fs.existsSync(manifestPath)) {
        const probe = probeMediaWithFfprobe(mp4Path);
        const nonBlack = probeVideoNonBlack(mp4Path);
        const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
        winProbeOk = Boolean(probe.ok && manifest?.target?.kind === "window");
        winNonBlackOk = Boolean(nonBlack.ok);
        winDetail = `targetKind=${manifest?.target?.kind}, size=${probe.video?.width}x${probe.video?.height}, yAvg=${nonBlack.yAvg}, yMax=${nonBlack.yMax}`;
        fs.writeFileSync(
          path.join(evidenceDir, "window-recording-ffprobe.json"),
          JSON.stringify({ ...probe, nonBlack, target: manifest?.target }, null, 2),
        );
        ctx.artifacts.push(path.join(evidenceDir, "window-recording-ffprobe.json"));
      }
      await closeEditorWindows(browser, pid);
    }
    addCheck(
      checks,
      "window_recording_valid_and_non_black",
      winProbeOk && winNonBlackOk,
      winDetail,
    );

    // Minimized window preflight block + restore recovery
    setWindowShowState(target.hwnd, 6); // SW_MINIMIZE
    await sleep(350);
    const minPreflight = await page.evaluate(async (hwnd) => {
      const inv =
        window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
      return inv
        ? inv("check_preflight", {
            req: {
              target: { kind: "window", hwnd },
              fps_cap: 60,
              record_mic: false,
              record_system: false,
              quality_mode: "standard",
            },
          })
        : null;
    }, target.hwnd);
    const minBlocked =
      minPreflight?.can_start === false &&
      Array.isArray(minPreflight?.notices) &&
      minPreflight.notices.some((n) => n.kind === "window_unavailable");

    setWindowShowState(target.hwnd, 9); // SW_RESTORE
    await sleep(450);
    const restoredPreflight = await page.evaluate(async (hwnd) => {
      const inv =
        window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
      return inv
        ? inv("check_preflight", {
            req: {
              target: { kind: "window", hwnd },
              fps_cap: 60,
              record_mic: false,
              record_system: false,
              quality_mode: "standard",
            },
          })
        : null;
    }, target.hwnd);
    addCheck(
      checks,
      "minimized_window_blocked_and_restored_cleanly",
      Boolean(minBlocked && restoredPreflight?.can_start === true),
      `minBlocked=${minBlocked}, restoredCanStart=${restoredPreflight?.can_start}`,
    );

    // Closed window preflight block + live Refresh removal
    killPidTree(targetPid);
    targetPid = null;
    await sleep(350);
    const closedPreflight = await page.evaluate(async (hwnd) => {
      const inv =
        window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
      return inv
        ? inv("check_preflight", {
            req: {
              target: { kind: "window", hwnd },
              fps_cap: 60,
              record_mic: false,
              record_system: false,
              quality_mode: "standard",
            },
          })
        : null;
    }, target.hwnd);
    const closedBlocked =
      closedPreflight?.can_start === false &&
      Array.isArray(closedPreflight?.notices) &&
      closedPreflight.notices.some((n) => n.kind === "window_unavailable");

    await page.getByRole("button", { name: /capture window/i }).click();
    await sleep(250);
    const refreshBtn = page.getByRole("button", { name: /^Refresh$/i });
    if ((await refreshBtn.count()) > 0) {
      await refreshBtn.click();
      await sleep(350);
    }
    const afterRefreshTitles = await page
      .locator(".bar-popover .popover-item__title")
      .allTextContents();
    const stillListed = afterRefreshTitles.some((t) =>
      /Capture Test Target/i.test(t),
    );
    await page.keyboard.press("Escape");
    await sleep(150);

    addCheck(
      checks,
      "closed_window_blocked_and_removed_on_refresh",
      Boolean(closedBlocked && !stillListed),
      `closedBlocked=${closedBlocked}, stillListedAfterRefresh=${stillListed}`,
    );

    // Region overlay open + Escape cancel
    await page.getByRole("button", { name: /capture region/i }).click();
    const escRegionPage = await waitForPageByView(browser, "region", 5000);
    addCheck(
      checks,
      "region_overlay_window_opens",
      Boolean(escRegionPage),
      escRegionPage ? `url=${escRegionPage.url()}` : "region overlay did not open",
    );
    if (escRegionPage) {
      await escRegionPage
        .waitForSelector(".region-overlay", { timeout: 4000 })
        .catch(() => {});
      await sleep(200);
      await escRegionPage.keyboard.press("Escape");
      let closed = false;
      const deadline = Date.now() + 2500;
      while (Date.now() < deadline) {
        if (!findPageByView(browser, "region")) {
          closed = true;
          break;
        }
        await sleep(150);
      }
      addCheck(
        checks,
        "region_overlay_escape_cancels_cleanly",
        closed,
        `closedAfterEscape=${closed}`,
      );
    }

    // Region overlay interactive draw -> resize handle -> move -> Confirm -> real cropped recording
    await page.getByRole("button", { name: /capture region/i }).click();
    const regionPage = await waitForPageByView(browser, "region", 5000);
    let confirmedW = 0;
    let confirmedH = 0;
    let regionInteractiveOk = false;
    let regionInteractiveDetail = "region overlay did not open";

    if (regionPage) {
      await regionPage.waitForSelector(".region-overlay", { timeout: 4000 });
      await sleep(250);
      await regionPage.mouse.move(150, 120);
      await regionPage.mouse.down();
      await regionPage.mouse.move(750, 520, { steps: 6 });
      await regionPage.mouse.up();
      await sleep(200);

      const dimsLoc = regionPage.locator(".region-overlay__dims");
      const stayedOpen = Boolean(findPageByView(browser, "region")) && (await dimsLoc.isVisible());
      const handleCount = await regionPage.locator("[data-handle]").count();
      const confirmBtn = regionPage.getByRole("button", { name: "Confirm region" });
      const hasConfirm = (await confirmBtn.count()) > 0;
      const initialDims = (await dimsLoc.textContent())?.trim() ?? "";

      const regionShot = path.join(evidenceDir, "region-overlay-webview.png");
      await regionPage.screenshot({ path: regionShot, omitBackground: true });
      ctx.artifacts.push(regionShot);

      // Resize via SE handle
      const seBox = await regionPage.locator('[data-handle="se"]').boundingBox();
      if (seBox) {
        await regionPage.mouse.move(seBox.x + seBox.width / 2, seBox.y + seBox.height / 2);
        await regionPage.mouse.down();
        await regionPage.mouse.move(
          seBox.x + seBox.width / 2 + 80,
          seBox.y + seBox.height / 2 + 60,
          { steps: 4 },
        );
        await regionPage.mouse.up();
        await sleep(150);
      }
      const resizedDims = (await dimsLoc.textContent())?.trim() ?? "";

      // Move box interior
      const selBox = await regionPage.locator(".region-overlay__selection").boundingBox();
      if (selBox) {
        await regionPage.mouse.move(selBox.x + selBox.width / 2, selBox.y + selBox.height / 2);
        await regionPage.mouse.down();
        await regionPage.mouse.move(
          selBox.x + selBox.width / 2 + 30,
          selBox.y + selBox.height / 2 + 20,
          { steps: 4 },
        );
        await regionPage.mouse.up();
        await sleep(150);
      }
      const movedDims = (await dimsLoc.textContent())?.trim() ?? "";

      const m = movedDims.match(/(\d+)\s*[×x]\s*(\d+)/);
      if (m) {
        confirmedW = Number.parseInt(m[1], 10);
        confirmedH = Number.parseInt(m[2], 10);
      }

      regionInteractiveOk =
        stayedOpen &&
        handleCount === 8 &&
        hasConfirm &&
        resizedDims !== initialDims &&
        movedDims === resizedDims &&
        confirmedW >= 32 &&
        confirmedH >= 32;
      regionInteractiveDetail = `stayedOpen=${stayedOpen}, handles=${handleCount}, hasConfirm=${hasConfirm}, initial='${initialDims}', resized='${resizedDims}', moved='${movedDims}'`;

      if (hasConfirm) {
        await confirmBtn.click();
        const deadline = Date.now() + 2500;
        while (Date.now() < deadline) {
          if (!findPageByView(browser, "region")) break;
          await sleep(120);
        }
      }
    }

    addCheck(
      checks,
      "region_overlay_resize_move_and_confirm",
      regionInteractiveOk,
      regionInteractiveDetail,
    );

    let regProbeOk = false;
    let regNonBlackOk = false;
    let regDimsExact = false;
    let regDetail = "region recording not started";
    if (confirmedW >= 32 && confirmedH >= 32) {
      await sleep(250);
      await page.getByRole("button", { name: /start recording/i }).click();
      const regPill = await waitForPageByView(browser, "pill", 8000);
      if (regPill) {
        await sleep(1200);
        let st = null;
        try {
          st = await regPill.evaluate(async () => {
            const inv =
              window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
            return inv ? inv("get_recording_status") : null;
          });
          await regPill.getByRole("button", { name: /stop recording/i }).click();
          await sleep(1400);
        } catch (pillErr) {
          const alerts = await page.locator('[role="alert"]').allTextContents().catch(() => []);
          regDetail = `pill closed early: ${pillErr?.message ?? pillErr}; alerts=${JSON.stringify(alerts)}`;
        }
        const folder = st?.folder;
        const mp4Path = folder ? path.join(folder, "screen.mp4") : null;
        const manifestPath = folder ? path.join(folder, "recording.json") : null;
        if (mp4Path && fs.existsSync(mp4Path) && manifestPath && fs.existsSync(manifestPath)) {
          const probe = probeMediaWithFfprobe(mp4Path);
          const nonBlack = probeVideoNonBlack(mp4Path);
          const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
          regProbeOk = Boolean(probe.ok && manifest?.target?.kind === "region");
          regNonBlackOk = Boolean(nonBlack.ok);
          regDimsExact =
            probe.video?.width === confirmedW && probe.video?.height === confirmedH;
          regDetail = `expected=${confirmedW}x${confirmedH}, actual=${probe.video?.width}x${probe.video?.height}, yAvg=${nonBlack.yAvg}, yMax=${nonBlack.yMax}`;
          fs.writeFileSync(
            path.join(evidenceDir, "region-recording-ffprobe.json"),
            JSON.stringify({ ...probe, nonBlack, target: manifest?.target }, null, 2),
          );
          ctx.artifacts.push(path.join(evidenceDir, "region-recording-ffprobe.json"));
        }
        await closeEditorWindows(browser, pid);
      }
    }
    addCheck(
      checks,
      "region_recording_exact_dimensions_and_non_black",
      regProbeOk && regNonBlackOk && regDimsExact,
      regDetail,
    );
  } finally {
    if (targetPid) {
      killPidTree(targetPid);
    }
    // Reset Capture Bar source back to Display so subsequent features run isolated
    const displayBtn = page.getByRole("button", { name: /capture display/i });
    if ((await displayBtn.count()) > 0) {
      if ((await displayBtn.getAttribute("aria-pressed")) !== "true") {
        await displayBtn.click();
        await sleep(200);
      }
      await page.keyboard.press("Escape");
      await sleep(150);
    }
  }

  return {
    feature: "region-and-window",
    verdict: checks.every((c) => c.passed) ? "VERIFIED" : "NOT VERIFIED",
    checks,
  };
}

async function runRecordingAndShortcuts(ctx) {
  const checks = [];
  const { page, browser, pid, evidenceDir } = ctx;
  await page.waitForSelector(".capture-bar", { timeout: 8000 });

  // Isolate from any prior feature by ensuring Display source is selected
  const displayBtn = page.getByRole("button", { name: /capture display/i });
  if ((await displayBtn.getAttribute("aria-pressed")) !== "true") {
    await displayBtn.click();
    await sleep(200);
    await page.keyboard.press("Escape");
    await sleep(150);
  }

  const recordBtn = page.getByRole("button", { name: /start recording/i });
  const disabled = await recordBtn.isDisabled();
  addCheck(checks, "record_button_enabled", !disabled, `disabled=${disabled}`);
  if (disabled) {
    return { feature: "recording-and-shortcuts", verdict: "NOT VERIFIED", checks };
  }

  await recordBtn.click();
  const pillPage = await waitForPageByView(browser, "pill", 8000);
  addCheck(
    checks,
    "recording_pill_opens_on_record",
    Boolean(pillPage),
    pillPage ? `url=${pillPage.url()}` : "recording pill did not appear",
  );
  if (!pillPage) {
    const errText = await page.locator('[role="alert"]').allTextContents();
    addCheck(
      checks,
      "recording_start_error_free",
      false,
      `alerts=${JSON.stringify(errText)}`,
    );
    return { feature: "recording-and-shortcuts", verdict: "NOT VERIFIED", checks };
  }

  await sleep(1200);
  const winProbe = inspectWin32Process(pid);
  const pillWin = winProbe.windows.find((w) => /recording/i.test(w.Title));
  addCheck(
    checks,
    "recording_pill_excluded_from_capture",
    pillWin ? pillWin.Affinity === 0x11 : false,
    pillWin
      ? `affinity=0x${pillWin.Affinity.toString(16)} (expected 0x11 WDA_EXCLUDEFROMCAPTURE)`
      : "recording pill HWND not found",
  );

  await pillPage.getByRole("button", { name: /pause recording/i }).click();
  await sleep(500);
  await pillPage.getByRole("button", { name: /resume recording/i }).click();
  await sleep(1200);

  const statusBeforeStop = await pillPage.evaluate(async () => {
    const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    return inv ? inv("get_recording_status") : null;
  });

  await pillPage.getByRole("button", { name: /stop recording/i }).click();
  await sleep(1500);

  const folder = statusBeforeStop?.folder;
  const mp4Path = folder ? path.join(folder, "screen.mp4") : null;
  const manifestPath = folder ? path.join(folder, "recording.json") : null;
  const telemPath = folder ? path.join(folder, "telemetry.bin") : null;

  addCheck(
    checks,
    "recording_files_written_to_disk",
    Boolean(
      mp4Path &&
        fs.existsSync(mp4Path) &&
        manifestPath &&
        fs.existsSync(manifestPath) &&
        telemPath &&
        fs.existsSync(telemPath),
    ),
    `folder=${folder ?? "none"}`,
  );

  if (mp4Path && fs.existsSync(mp4Path)) {
    const probe = probeMediaWithFfprobe(mp4Path);
    addCheck(
      checks,
      "screen_mp4_valid_via_ffprobe",
      probe.ok,
      JSON.stringify(probe),
    );
    const nonBlack = probeVideoNonBlack(mp4Path);
    addCheck(
      checks,
      "screen_mp4_non_black_pixels",
      nonBlack.ok,
      JSON.stringify(nonBlack),
    );
    fs.writeFileSync(
      path.join(evidenceDir, "recording-ffprobe.json"),
      JSON.stringify({ ...probe, nonBlack }, null, 2),
    );
    ctx.artifacts.push(path.join(evidenceDir, "recording-ffprobe.json"));
    ctx.lastRecordingFolder = folder;
  }

  await sleep(900);
  const autoOpened = findPageByView(browser, "editor");
  const openInEditorBtn = page.getByRole("button", { name: /^Open in Editor$/i });
  let editorRendered = false;
  let editorUrl = "";
  if (!autoOpened && (await openInEditorBtn.count()) > 0) {
    await openInEditorBtn.first().click();
    const editorPageAfterClick = await waitForPageByView(browser, "editor", 8000);
    if (editorPageAfterClick) {
      editorUrl = editorPageAfterClick.url();
      try {
        await editorPageAfterClick.waitForSelector(".editor-shell", { timeout: 6000 });
        editorRendered = true;
      } catch {}
    }
  }
  addCheck(
    checks,
    "editor_not_auto_opened_and_opens_from_notice",
    !autoOpened && editorRendered,
    autoOpened
      ? `unexpected auto-open url=${autoOpened.url()}`
      : editorRendered
        ? `opened manually url=${editorUrl}`
        : "Open in Editor button missing or editor failed to render",
  );

  // Verify Rust-backed global hotkeys (Start/Stop + Pause/Resume) while Capture Bar is minimized
  const settingsResp = await page.evaluate(async () => {
    const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    return inv ? inv("get_settings") : null;
  });
  const recordHotkey = settingsResp?.settings?.global_hotkey;
  const pauseHotkey = settingsResp?.settings?.pause_hotkey;
  const hotkeyErr = settingsResp?.hotkey_error ?? null;

  const waitForPhase = async (expected, timeoutMs = 7000) => {
    const deadline = Date.now() + timeoutMs;
    let last = null;
    while (Date.now() < deadline) {
      last = await page.evaluate(async () => {
        const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
        return inv ? inv("get_recording_status") : null;
      });
      if (last?.phase === expected) return last;
      await sleep(200);
    }
    return last;
  };

  if (recordHotkey && pauseHotkey && !hotkeyErr) {
    const recKernel = verifyKernelHotkeyRegistered(recordHotkey);
    const pauseKernel = verifyKernelHotkeyRegistered(pauseHotkey);
    addCheck(
      checks,
      "os_kernel_hotkeys_registered",
      Boolean(recKernel?.registered && pauseKernel?.registered),
      `record=${JSON.stringify(recKernel)}, pause=${JSON.stringify(pauseKernel)}`,
    );

    await page.evaluate(async () => {
      const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
      if (inv) await inv("minimize_capture_window");
    });
    await sleep(300);

    const startSend = sendGlobalHotkey(recordHotkey, pid, 0x5245);
    const started = await waitForPhase("recording", 8000);
    await sleep(600);

    let paused = null;
    let resumed = null;
    let stopped = null;
    if (started?.phase === "recording") {
      sendGlobalHotkey(pauseHotkey, pid, 0x5246);
      paused = await waitForPhase("paused", 4000);
      await sleep(300);

      sendGlobalHotkey(pauseHotkey, pid, 0x5246);
      resumed = await waitForPhase("recording", 4000);
      await sleep(500);

      sendGlobalHotkey(recordHotkey, pid, 0x5245);
      stopped = await waitForPhase("idle", 8000);
    }

    const hkFolder = started?.folder ?? null;
    const hkMp4 = hkFolder ? path.join(hkFolder, "screen.mp4") : null;
    const hkOk =
      started?.phase === "recording" &&
      paused?.phase === "paused" &&
      resumed?.phase === "recording" &&
      stopped?.phase === "idle" &&
      Boolean(hkMp4 && fs.existsSync(hkMp4));

    addCheck(
      checks,
      "rust_global_hotkeys_work_while_minimized",
      hkOk,
      `method=${startSend?.method}, record='${recordHotkey}', pause='${pauseHotkey}', transitions=[start:${started?.phase}, pause:${paused?.phase}, resume:${resumed?.phase}, stop:${stopped?.phase}], mp4=${Boolean(hkMp4 && fs.existsSync(hkMp4))}`,
    );
  } else {
    addCheck(
      checks,
      "rust_global_hotkeys_work_while_minimized",
      false,
      `hotkey registration unavailable: record='${recordHotkey}', pause='${pauseHotkey}', error='${hotkeyErr}'`,
    );
  }

  await closeEditorWindows(browser, pid);

  return {
    feature: "recording-and-shortcuts",
    verdict: checks.every((c) => c.passed) ? "VERIFIED" : "NOT VERIFIED",
    checks,
  };
}

async function runEditorAndExport(ctx) {
  const checks = [];
  const { page, browser, pid, opts, evidenceDir, consoleErrors } = ctx;
  let editorPage = null;

  if (opts.recording) {
    await page.evaluate(async (recFolder) => {
      const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
      if (inv) await inv("open_editor_window", { recordingFolder: recFolder });
    }, opts.recording);
    editorPage = await waitForPageByView(browser, "editor", 8000);
    addCheck(
      checks,
      "editor_window_opens",
      Boolean(editorPage),
      editorPage ? `url=${editorPage.url()}` : "editor window did not open",
    );
  } else {
    const gotItBtn = page.getByRole("button", { name: /^Got it$/i });
    if ((await gotItBtn.count()) > 0 && (await gotItBtn.first().isVisible())) {
      await gotItBtn.first().click();
      await sleep(250);
    }
    const displayBtn = page.getByRole("button", { name: /capture display/i });
    if ((await displayBtn.count()) > 0 && (await displayBtn.getAttribute("aria-pressed")) !== "true") {
      await displayBtn.click();
      await sleep(200);
      await page.keyboard.press("Escape");
      await sleep(150);
    }
    await page.getByRole("button", { name: /start recording/i }).click();
    const pillPage = await waitForPageByView(browser, "pill", 8000);
    if (pillPage) {
      await sleep(1600);
      await pillPage.getByRole("button", { name: /stop recording/i }).click();
    }
    await sleep(900);
    const autoOpenedEditor = findPageByView(browser, "editor");
    const openInEditorBtn = page.getByRole("button", { name: /^Open in Editor$/i });
    if (!autoOpenedEditor && (await openInEditorBtn.count()) > 0) {
      await openInEditorBtn.first().click();
      editorPage = await waitForPageByView(browser, "editor", 8000);
    } else if (!autoOpenedEditor) {
      await page.getByRole("button", { name: /open editor/i }).click();
      editorPage = await waitForPageByView(browser, "editor", 8000);
    }
    addCheck(
      checks,
      "editor_window_opens",
      !autoOpenedEditor && Boolean(editorPage),
      autoOpenedEditor
        ? `unexpected auto-open after stop: ${autoOpenedEditor.url()}`
        : editorPage
          ? `manualOpen url=${editorPage.url()}`
          : "editor window did not open after clicking Open in Editor",
    );
  }

  if (!editorPage) {
    return { feature: "editor-and-export", verdict: "NOT VERIFIED", checks };
  }

  attachPageErrorListeners(editorPage, consoleErrors);
  await editorPage.waitForSelector(".editor-shell", { timeout: 8000 });
  await sleep(1800);

  const editorState = await editorPage.evaluate(() => {
    const select = document.querySelector('select[aria-label="Open recording project"]');
    const meta = document.querySelector(".editor-toolbar__meta")?.textContent?.trim() ?? "";
    const overflow =
      document.documentElement.scrollWidth >
      document.documentElement.clientWidth + 1;
    return {
      selectedFolder: select instanceof HTMLSelectElement ? select.value : "",
      optionCount: select instanceof HTMLSelectElement ? select.options.length : 0,
      meta,
      overflow,
    };
  });

  addCheck(
    checks,
    "editor_recording_selector_and_layout",
    Boolean(editorState.selectedFolder) && !editorState.overflow,
    `selected='${editorState.selectedFolder}', options=${editorState.optionCount}, meta='${editorState.meta}', overflow=${editorState.overflow}`,
  );

  const editorShot = path.join(evidenceDir, "editor-main-webview.png");
  await editorPage.screenshot({ path: editorShot });
  ctx.artifacts.push(editorShot);

  const previewCropPath = path.join(evidenceDir, "editor-preview-crop.png");
  await editorPage.locator(".editor-preview").screenshot({ path: previewCropPath });
  ctx.artifacts.push(previewCropPath);
  const previewNonBlack = probeImageNonBlack(previewCropPath);
  addCheck(
    checks,
    "editor_preview_non_black",
    Boolean(previewNonBlack.ok),
    `yAvg=${previewNonBlack.yAvg}, yMax=${previewNonBlack.yMax}`,
  );

  // Smooth scrub + play/pause
  const timeLocator = editorPage.locator(".editor-timeline .debug-viewer__time");
  const initialTimeText = (await timeLocator.textContent())?.trim() ?? "";
  await editorPage.keyboard.press("ArrowRight");
  await editorPage.keyboard.press("Shift+ArrowRight");
  await sleep(250);
  const surface = editorPage.locator(".timeline-surface");
  const box = await surface.boundingBox();
  if (box) {
    await editorPage.mouse.click(box.x + box.width * 0.35, box.y + box.height * 0.5);
    await sleep(250);
    await editorPage.mouse.click(box.x + box.width * 0.65, box.y + box.height * 0.5);
    await sleep(250);
    await editorPage.mouse.click(box.x + box.width * 0.15, box.y + box.height * 0.5);
    await sleep(200);
  }
  const scrubbedTimeText = (await timeLocator.textContent())?.trim() ?? "";
  await editorPage.getByRole("button", { name: /^Play \(Space\)$/i }).click();
  await sleep(350);
  const pauseBtn = editorPage.getByRole("button", { name: /^Pause \(Space\)$/i });
  const played = (await pauseBtn.count()) > 0;
  if (played) {
    await pauseBtn.click();
    await sleep(200);
  }
  addCheck(
    checks,
    "editor_scrub_and_playback_smooth",
    scrubbedTimeText !== initialTimeText && played,
    `initial='${initialTimeText}', scrubbed='${scrubbedTimeText}', played=${played}`,
  );

  // Trim + Cut + Auto-Zoom/Manual Zoom + Undo/Redo
  if (box) {
    await editorPage.mouse.click(box.x + box.width * 0.15, box.y + box.height * 0.5);
    await sleep(150);
  }
  await editorPage.keyboard.press("[");
  await sleep(150);
  if (box) {
    await editorPage.mouse.click(box.x + box.width * 0.35, box.y + box.height * 0.5);
    await sleep(120);
  }
  await editorPage.keyboard.press("i");
  if (box) {
    await editorPage.mouse.click(box.x + box.width * 0.65, box.y + box.height * 0.5);
    await sleep(120);
  } else {
    await editorPage.keyboard.press("Shift+ArrowRight");
  }
  await editorPage.keyboard.press("o");
  await editorPage.keyboard.press("x");
  await sleep(200);
  const cutCount = await editorPage.locator(".timeline-cut-restore").count();
  const undoBtn = editorPage.getByRole("button", { name: /^Undo$/i });
  const redoBtn = editorPage.getByRole("button", { name: /^Redo$/i });
  if (cutCount > 0) {
    await undoBtn.click();
    await sleep(150);
  }
  // Undo trim so full clip duration remains for export
  if (await undoBtn.isEnabled()) {
    await undoBtn.click();
    await sleep(150);
  }

  for (const tabName of ["Cursor", "Frame", "Audio", "Clip"]) {
    const tabBtn = editorPage.getByRole("button", { name: tabName, exact: true });
    await tabBtn.click();
    await sleep(100);
  }
  const regenBtn = editorPage.getByRole("button", { name: /Regenerate untouched auto/i });
  if ((await regenBtn.count()) > 0 && (await regenBtn.isVisible())) {
    await regenBtn.click();
    await sleep(250);
  }
  await editorPage.keyboard.press("z");
  await sleep(250);
  const zoomSegCount = await editorPage.locator(".timeline-zoom-seg").count();
  const inspectorPanel = await editorPage.locator(".editor-inspector").getAttribute("data-inspector-panel");
  const canUndo = await undoBtn.isEnabled();
  if (canUndo) {
    await undoBtn.click();
    await sleep(150);
  }
  const canRedo = await redoBtn.isEnabled();
  if (canRedo) {
    await redoBtn.click();
    await sleep(150);
  }

  addCheck(
    checks,
    "editor_trim_cut_zoom_and_undo_redo",
    cutCount > 0 && zoomSegCount > 0 && inspectorPanel === "zoom_segment" && canUndo && canRedo,
    `cutCount=${cutCount}, zoomSegCount=${zoomSegCount}, inspector='${inspectorPanel}', canUndo=${canUndo}, canRedo=${canRedo}`,
  );

  // Open Export dialog & check FPS active styling
  await editorPage.keyboard.press("Control+e");
  await editorPage.waitForSelector("dialog.export-dialog", { timeout: 6000 });
  await sleep(300);

  const exportShot = path.join(evidenceDir, "export-dialog-webview.png");
  await editorPage.screenshot({ path: exportShot });
  ctx.artifacts.push(exportShot);

  const fps30 = editorPage.locator("dialog").getByRole("button", { name: "30 fps", exact: true });
  const fps60 = editorPage.locator("dialog").getByRole("button", { name: "60 fps", exact: true });
  let fpsActiveDistinct = false;
  if ((await fps30.count()) > 0 && (await fps60.count()) > 0) {
    await fps60.click();
    await sleep(100);
    const bg60 = await fps60.evaluate((el) => getComputedStyle(el).backgroundColor);
    const bg30 = await fps30.evaluate((el) => getComputedStyle(el).backgroundColor);
    fpsActiveDistinct = bg60 !== bg30;
  }
  addCheck(
    checks,
    "export_dialog_fps_selected_state_visible",
    fpsActiveDistinct,
    `fpsActiveDistinct=${fpsActiveDistinct}`,
  );

  const pollExportJob = async (prevJobId, timeoutMs = 60000) => {
    const deadline = Date.now() + timeoutMs;
    let st = null;
    while (Date.now() < deadline) {
      st = await editorPage.evaluate(async () => {
        const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
        return inv ? inv("get_export_status") : null;
      });
      if (
        st &&
        st.job_id > prevJobId &&
        ["completed", "failed", "cancelled"].includes(st.phase)
      ) {
        return st;
      }
      await sleep(350);
    }
    return st;
  };

  // Real Web MP4 export
  const preMp4Status = await editorPage.evaluate(async () => {
    const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    return inv ? inv("get_export_status") : null;
  });
  const prevMp4Id = preMp4Status?.job_id ?? 0;
  await editorPage.locator("dialog").getByRole("button", { name: /Web MP4/i }).click();
  await sleep(100);
  await editorPage.locator("dialog").getByRole("button", { name: /Start Export/i }).click();
  const mp4Status = await pollExportJob(prevMp4Id, 60000);
  const mp4Path = mp4Status?.output_path;
  const mp4Probe =
    mp4Status?.phase === "completed" && mp4Path && fs.existsSync(mp4Path)
      ? probeMediaWithFfprobe(mp4Path)
      : { ok: false };
  const mp4NonBlack =
    mp4Probe.ok && mp4Path ? probeVideoNonBlack(mp4Path) : { ok: false };
  if (mp4Path && fs.existsSync(mp4Path)) {
    fs.writeFileSync(
      path.join(evidenceDir, "export-mp4-ffprobe.json"),
      JSON.stringify({ status: mp4Status, ...mp4Probe, nonBlack: mp4NonBlack }, null, 2),
    );
    ctx.artifacts.push(path.join(evidenceDir, "export-mp4-ffprobe.json"));
  }
  addCheck(
    checks,
    "export_web_mp4_valid_and_non_black",
    Boolean(
      mp4Status?.phase === "completed" &&
        mp4Probe.ok &&
        mp4Probe.video?.codec === "h264" &&
        mp4NonBlack.ok,
    ),
    `phase=${mp4Status?.phase}, codec=${mp4Probe.video?.codec}, size=${mp4Probe.video?.width}x${mp4Probe.video?.height}, bytes=${mp4Status?.bytes_written}, yAvg=${mp4NonBlack.yAvg}, yMax=${mp4NonBlack.yMax}`,
  );

  // Real GIF export
  const dismissBtn = editorPage.locator("dialog").getByRole("button", { name: /^Dismiss$/i });
  if ((await dismissBtn.count()) > 0) {
    await dismissBtn.click();
    await sleep(150);
  }
  const preGifStatus = await editorPage.evaluate(async () => {
    const inv = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    return inv ? inv("get_export_status") : null;
  });
  const prevGifId = preGifStatus?.job_id ?? 0;
  await editorPage.locator("dialog").getByRole("button", { name: /^GIF/i }).click();
  await sleep(100);
  await editorPage.locator("dialog").getByRole("button", { name: /Start Export/i }).click();
  const gifStatus = await pollExportJob(prevGifId, 120000);
  const gifPath = gifStatus?.output_path;
  const gifProbe =
    gifStatus?.phase === "completed" && gifPath && fs.existsSync(gifPath)
      ? probeMediaWithFfprobe(gifPath)
      : { ok: false };
  const gifNonBlack =
    gifProbe.ok && gifPath ? probeVideoNonBlack(gifPath) : { ok: false };
  if (gifPath && fs.existsSync(gifPath)) {
    fs.writeFileSync(
      path.join(evidenceDir, "export-gif-ffprobe.json"),
      JSON.stringify({ status: gifStatus, ...gifProbe, nonBlack: gifNonBlack }, null, 2),
    );
    ctx.artifacts.push(path.join(evidenceDir, "export-gif-ffprobe.json"));
  }
  addCheck(
    checks,
    "export_gif_valid_and_non_black",
    Boolean(
      gifStatus?.phase === "completed" &&
        (gifStatus?.bytes_written ?? 0) > 0 &&
        gifProbe.ok &&
        gifProbe.video?.codec === "gif" &&
        gifNonBlack.ok,
    ),
    `phase=${gifStatus?.phase}, codec=${gifProbe.video?.codec}, size=${gifProbe.video?.width}x${gifProbe.video?.height}, bytes=${gifStatus?.bytes_written}, yAvg=${gifNonBlack.yAvg}, yMax=${gifNonBlack.yMax}`,
  );

  // Close Export dialog and verify Telemetry Debug Viewer
  await editorPage.keyboard.press("Escape");
  await sleep(200);
  await editorPage.getByRole("button", { name: /^Telemetry$/i }).click();
  const dbgPage = await waitForPageByView(browser, "debug-viewer", 8000);
  let dbgOk = false;
  let dbgDetail = "debug-viewer did not open";
  if (dbgPage) {
    attachPageErrorListeners(dbgPage, consoleErrors);
    await dbgPage.waitForSelector(".debug-viewer", { timeout: 6000 });
    await sleep(900);
    const dbgState = await dbgPage.evaluate(() => {
      const sel = document.querySelector('select[aria-label="Select recording"]');
      const overflow =
        document.documentElement.scrollWidth >
        document.documentElement.clientWidth + 1;
      return {
        selected: sel instanceof HTMLSelectElement ? sel.value : "",
        overflow,
      };
    });
    const dbgShot = path.join(evidenceDir, "debug-viewer-webview.png");
    await dbgPage.screenshot({ path: dbgShot });
    ctx.artifacts.push(dbgShot);
    dbgOk = Boolean(dbgState.selected) && !dbgState.overflow;
    dbgDetail = `selected='${dbgState.selected}', overflow=${dbgState.overflow}`;
    await closeDebugViewerWindows(browser, pid);
  }
  addCheck(checks, "telemetry_debug_viewer_opens_cleanly", dbgOk, dbgDetail);

  // Verify independent window lifecycle: closing Capture Bar X hides bar without closing Editor,
  // and clicking "Recorder" in Editor restores the Capture Bar.
  const closeBarBtn = page.getByRole("button", { name: /close capture bar/i });
  if ((await closeBarBtn.count()) > 0) {
    await closeBarBtn.click();
    await sleep(600);
    const winsAfterBarClose = inspectWin32Process(pid).windows;
    const mainVisibleAfterClose = winsAfterBarClose.some(
      (w) => /^acuta$/i.test((w.Title ?? "").trim()),
    );
    const editorStillAlive = Boolean(
      findPageByView(browser, "editor") &&
        (await editorPage
          .evaluate(() => Boolean(document.querySelector(".editor-shell")))
          .catch(() => false)),
    );
    let barRestored = false;
    const recorderBtn = editorPage.getByRole("button", { name: /^Recorder$/i });
    if (editorStillAlive && (await recorderBtn.count()) > 0) {
      await recorderBtn.click();
      await sleep(600);
      const winsAfterRestore = inspectWin32Process(pid).windows;
      barRestored = winsAfterRestore.some(
        (w) => /^acuta$/i.test((w.Title ?? "").trim()),
      );
    }
    addCheck(
      checks,
      "capture_bar_close_keeps_editor_alive_and_restores",
      !mainVisibleAfterClose && editorStillAlive && barRestored,
      `mainVisibleAfterClose=${mainVisibleAfterClose}, editorStillAlive=${editorStillAlive}, barRestored=${barRestored}`,
    );
  }

  await closeEditorWindows(browser, pid);

  return {
    feature: "editor-and-export",
    verdict: checks.every((c) => c.passed) ? "VERIFIED" : "NOT VERIFIED",
    checks,
  };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const binary = resolveBinary(opts.binary);
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const evidenceDir = path.resolve(
    opts.evidenceDir || path.join(os.tmpdir(), "acuta-verify", stamp),
  );
  fs.mkdirSync(evidenceDir, { recursive: true });

  const wv2Dir = fs.mkdtempSync(path.join(os.tmpdir(), "acuta-wv2-"));
  const port = await getFreePort();
  const consoleErrors = [];
  const artifacts = [];

  const lockState = checkWorkstationLocked();
  const report = {
    timestamp: new Date().toISOString(),
    binary,
    cdpPort: port,
    evidenceDir,
    workstationLocked: Boolean(lockState?.locked),
    doctor: { ok: false, checks: [] },
    features: [],
    consoleErrors,
    artifacts,
    verdict: "NOT VERIFIED",
  };

  let child = null;
  let browser = null;

  try {
    child = spawn(binary, [], {
      cwd: path.dirname(binary),
      env: {
        ...process.env,
        WEBVIEW2_USER_DATA_FOLDER: wv2Dir,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      },
      stdio: "ignore",
      windowsHide: false,
    });

    const cdpVersion = await waitForCdp(port, 15000);
    addCheck(
      report.doctor.checks,
      "webview2_cdp_attached",
      Boolean(cdpVersion.webSocketDebuggerUrl),
      `Browser=${cdpVersion.Browser ?? "WebView2"}`,
    );

    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const page = await waitForMainPage(browser, 10000);
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => {
      consoleErrors.push(String(err));
    });

    const probe = inspectWin32Process(child.pid);
    addCheck(
      report.doctor.checks,
      "process_alive_and_window_visible",
      probe.alive && probe.windows.length > 0,
      `pid=${child.pid}, processName=${probe.processName}, visibleWindows=${probe.windows.length}`,
    );

    const domReady = await page.evaluate(() => ({
      title: document.title,
      hasTauri: Boolean(
        window.__TAURI__?.core?.invoke || window.__TAURI_INTERNALS__?.invoke,
      ),
    }));
    addCheck(
      report.doctor.checks,
      "tauri_ipc_present_not_vite_mock",
      domReady.hasTauri,
      `title='${domReady.title}', hasTauri=${domReady.hasTauri}`,
    );

    report.doctor.ok = report.doctor.checks.every((c) => c.passed);

    const ctx = {
      page,
      browser,
      pid: child.pid,
      evidenceDir,
      artifacts,
      opts,
      consoleErrors,
      lastRecordingFolder: null,
    };

    // Run non-destructive features before lifecycle WM_CLOSE
    const ordered = [
      ...opts.features.filter((f) => f !== "capture-bar-and-lifecycle"),
      ...opts.features.filter((f) => f === "capture-bar-and-lifecycle"),
    ];

    for (const feat of ordered) {
      if (feat === "audio-devices") report.features.push(await runAudioDevices(ctx));
      else if (feat === "region-and-window")
        report.features.push(await runRegionAndWindow(ctx));
      else if (feat === "recording-and-shortcuts")
        report.features.push(await runRecordingAndShortcuts(ctx));
      else if (feat === "editor-and-export")
        report.features.push(await runEditorAndExport(ctx));
      else if (feat === "capture-bar-and-lifecycle")
        report.features.push(await runCaptureBarAndLifecycle(ctx));
      else {
        throw new Error(`Unknown feature '${feat}'. Allowed: ${ALL_FEATURES.join(", ")}`);
      }
    }

    if (ctx.desktopScreenshot) {
      report.desktopScreenshot = ctx.desktopScreenshot;
    }

    const allFeaturesVerified =
      report.features.length === 0 ||
      report.features.every((f) => f.verdict === "VERIFIED");
    if (report.doctor.ok && allFeaturesVerified && consoleErrors.length === 0) {
      report.verdict = "VERIFIED";
    } else if (report.workstationLocked && report.doctor.ok) {
      report.verdict = "INCONCLUSIVE";
    } else {
      report.verdict = "NOT VERIFIED";
    }
  } catch (err) {
    report.error = String(err?.stack || err);
    report.verdict = "NOT VERIFIED";
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    if (child?.pid && isPidAlive(child.pid)) {
      killPidTree(child.pid);
      await sleep(300);
    }
    if (!opts.keepTemp) {
      for (let attempt = 0; attempt < 5; attempt++) {
        try {
          fs.rmSync(wv2Dir, { recursive: true, force: true });
          break;
        } catch {
          await sleep(250);
        }
      }
    }
    const reportPath = path.join(evidenceDir, "report.json");
    fs.writeFileSync(reportPath, JSON.stringify(report, null, 2));
    report.artifacts.push(reportPath);
  }

  console.log(JSON.stringify(report, null, 2));
  process.exit(report.verdict === "VERIFIED" ? 0 : 1);
}

void main();
