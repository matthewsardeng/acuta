#![cfg(target_os = "windows")]

use encode::{EncodeConfig, FfmpegVideoEncoder, VideoEncoder};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use telemetry_format::{
    EnvironmentMetadata, RecordingManifest, VideoEncoderTelemetry, VideoTrackMetadata,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

const ENV_OUT_DIR: &str = "RECORDER_M16_CRASH_OUT_DIR";
const ENV_MODE: &str = "RECORDER_M16_CRASH_MODE";

static CRASH_TEST_LOCK: Mutex<()> = Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new(stem: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "recorder_m16_{stem}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp crash recovery dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_pattern_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    phase: u8,
) -> ID3D11Texture2D {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = ((x as u8).wrapping_add(phase)) ^ 0x2A;
            pixels[idx + 1] = ((y as u8).wrapping_add(phase.wrapping_mul(3))) ^ 0x54;
            pixels[idx + 2] = (((x + y) as u8).wrapping_add(phase.wrapping_mul(5))) ^ 0x7E;
            pixels[idx + 3] = 255;
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: width * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
            .expect("CreateTexture2D pattern");
    }
    tex.unwrap()
}

fn write_manifest_checkpoint(folder: &Path, enc: &FfmpegVideoEncoder, avg_latency_ms: f64) {
    let stats = enc.stats();
    let mut manifest = RecordingManifest::new(10_000_000, 123_456);
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: stats.codec.as_str().to_string(),
        chroma: stats.chroma.as_str().to_string(),
        width: 1280,
        height: 720,
        fps_cap: Some(60.0),
        vfr: true,
        color_space: "bt709_limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: Some(VideoEncoderTelemetry {
            backend: stats.backend.ffmpeg_name().to_string(),
            zero_copy_d3d11: stats.zero_copy_d3d11,
            frames_received: stats.frames_encoded,
            frames_encoded: stats.frames_encoded,
            capture_dropped_frames: 0,
            encoder_dropped_frames: 0,
            keyframes_written: stats.keyframes_written,
            fragments_flushed: stats.fragments_flushed,
            bytes_written: stats.bytes_written,
            avg_delivered_fps: 60.0,
            avg_encode_latency_ms: avg_latency_ms,
            p95_encode_latency_ms: avg_latency_ms,
            max_encode_latency_ms: avg_latency_ms,
            clean_shutdown: false,
        }),
    });
    manifest.environment = Some(EnvironmentMetadata {
        encoder_used: stats.backend.ffmpeg_name().to_string(),
        gpu_name: "CrashRecoveryTestGPU".to_string(),
        os_build: 26_200,
    });
    manifest
        .write_to_file(&folder.join("recording.json"))
        .expect("write recording.json checkpoint");
}

#[test]
#[ignore = "spawned as child process by crash-recovery tests"]
fn crash_recovery_worker() {
    let out_dir = PathBuf::from(
        std::env::var(ENV_OUT_DIR).expect("RECORDER_M16_CRASH_OUT_DIR must be set for worker"),
    );
    let mode = std::env::var(ENV_MODE).unwrap_or_else(|_| "continuous".to_string());
    let video_path = out_dir.join("screen.mp4");

    let cfg = EncodeConfig::standard(1280, 720, 60.0, video_path);
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open encoder in crash worker");
    let tex_a = create_pattern_texture(enc.device(), 1280, 720, 12);
    let tex_b = create_pattern_texture(enc.device(), 1280, 720, 96);

    write_manifest_checkpoint(&out_dir, &enc, 0.0);

    if mode == "static_single_gop" {
        let mut total_ms = 0.0f64;
        for i in 0..15u64 {
            let tex = if i.is_multiple_of(2) { &tex_a } else { &tex_b };
            let t0 = Instant::now();
            enc.encode_frame(tex, i * 16_667)
                .expect("encode static-gop frame");
            total_ms += t0.elapsed().as_secs_f64() * 1000.0;
        }
        enc.flush_fragment()
            .expect("flush_fragment before second keyframe");
        write_manifest_checkpoint(&out_dir, &enc, total_ms / 15.0);
        println!("WORKER_READY:{}", enc.stats().fragments_flushed);
        let _ = std::io::stdout().flush();

        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    let mut frame_idx = 0u64;
    let mut signaled = false;
    let mut total_ms = 0.0f64;
    loop {
        let tex = if frame_idx.is_multiple_of(2) {
            &tex_a
        } else {
            &tex_b
        };
        let t0 = Instant::now();
        enc.encode_frame(tex, frame_idx * 16_667)
            .expect("encode continuous frame");
        total_ms += t0.elapsed().as_secs_f64() * 1000.0;
        frame_idx += 1;

        if frame_idx.is_multiple_of(30) {
            enc.flush_fragment().expect("periodic flush_fragment");
            write_manifest_checkpoint(&out_dir, &enc, total_ms / (frame_idx as f64));
        }

        let stats = enc.stats();
        if !signaled && stats.fragments_flushed >= 2 {
            write_manifest_checkpoint(&out_dir, &enc, total_ms / (frame_idx as f64));
            println!("WORKER_READY:{}", stats.fragments_flushed);
            let _ = std::io::stdout().flush();
            signaled = true;
        }

        if signaled {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
}

fn spawn_and_force_kill(out_dir: &Path, mode: &str, post_ready_delay: Duration) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(exe)
        .args([
            "crash_recovery_worker",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env(ENV_OUT_DIR, out_dir)
        .env(ENV_MODE, mode)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn crash recovery child worker");

    let pid = child.id();
    let stdout = child.stdout.take().expect("child stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let mut got_ready = false;
    let deadline = Instant::now() + Duration::from_secs(20);

    while Instant::now() < deadline {
        ready_line.clear();
        let n = reader
            .read_line(&mut ready_line)
            .expect("read child stdout");
        if n == 0 {
            break;
        }
        if ready_line.trim().starts_with("WORKER_READY:") {
            got_ready = true;
            break;
        }
    }

    if !got_ready {
        let _ = child.kill();
        let output = child.wait_with_output().expect("collect failed child");
        panic!(
            "crash worker ({mode}) failed to reach WORKER_READY; stderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    if !post_ready_delay.is_zero() {
        std::thread::sleep(post_ready_delay);
    }

    let kill_status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Stop-Process -Id {pid} -Force"),
        ])
        .status()
        .expect("run Stop-Process -Force");
    assert!(
        kill_status.success(),
        "PowerShell Stop-Process -Id {pid} -Force failed"
    );

    let exit_status = child.wait().expect("wait for force-killed child");
    assert!(
        !exit_status.success(),
        "expected non-zero abnormal exit after Stop-Process -Force, got {exit_status}"
    );
}

#[derive(Debug)]
struct RecoveredProbe {
    codec_name: String,
    width: u32,
    height: u32,
    color_range: String,
    color_space: String,
    color_primaries: String,
    color_transfer: String,
    nb_read_frames: u64,
}

fn verify_recovered_mp4(mp4_path: &Path, min_frames: u64) -> RecoveredProbe {
    let raw = std::fs::read(mp4_path).expect("read surviving screen.mp4");
    assert!(!raw.is_empty(), "surviving screen.mp4 is empty");
    assert!(
        raw.windows(4).any(|w| w == b"ftyp"),
        "surviving screen.mp4 missing ftyp box"
    );
    assert!(
        raw.windows(4).any(|w| w == b"moov"),
        "surviving screen.mp4 missing moov box"
    );
    assert!(
        raw.windows(4).any(|w| w == b"moof"),
        "surviving screen.mp4 missing flushed moof fragment"
    );
    assert!(
        raw.windows(4).any(|w| w == b"mdat"),
        "surviving screen.mp4 missing mdat box"
    );

    let probe_out = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,color_range,color_space,color_primaries,color_transfer,nb_read_frames",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(mp4_path)
        .output()
        .expect("ffprobe must be on PATH");
    assert!(
        probe_out.status.success(),
        "ffprobe failed on force-killed screen.mp4: {}",
        String::from_utf8_lossy(&probe_out.stderr)
    );

    let mut map = std::collections::HashMap::new();
    for line in String::from_utf8_lossy(&probe_out.stdout).lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    let probe = RecoveredProbe {
        codec_name: map.remove("codec_name").unwrap_or_default(),
        width: map
            .remove("width")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        height: map
            .remove("height")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        color_range: map.remove("color_range").unwrap_or_default(),
        color_space: map.remove("color_space").unwrap_or_default(),
        color_primaries: map.remove("color_primaries").unwrap_or_default(),
        color_transfer: map.remove("color_transfer").unwrap_or_default(),
        nb_read_frames: map
            .remove("nb_read_frames")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    };

    assert!(
        matches!(probe.codec_name.as_str(), "hevc" | "av1" | "h264"),
        "unexpected codec_name in recovered fMP4: {}",
        probe.codec_name
    );
    assert_eq!((probe.width, probe.height), (1280, 720));
    assert_eq!(probe.color_range, "tv");
    assert_eq!(probe.color_space, "bt709");
    assert_eq!(probe.color_primaries, "bt709");
    assert_eq!(probe.color_transfer, "bt709");
    assert!(
        probe.nb_read_frames >= min_frames,
        "expected >= {min_frames} playable frames in force-killed fMP4, got {probe:?}"
    );

    let decode_out = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(mp4_path)
        .args(["-f", "null", "-"])
        .output()
        .expect("ffmpeg must be on PATH for playback decode verification");
    assert!(
        decode_out.status.success(),
        "ffmpeg full decode playback check failed: {}",
        String::from_utf8_lossy(&decode_out.stderr)
    );
    let decode_stderr = String::from_utf8_lossy(&decode_out.stderr);
    assert!(
        decode_stderr.trim().is_empty(),
        "expected zero decode errors during playback check, got: {decode_stderr}"
    );

    probe
}

#[test]
fn force_killed_recording_remains_valid_and_playable() {
    let _guard = CRASH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempDir::new("continuous_kill");

    spawn_and_force_kill(dir.path(), "continuous", Duration::from_millis(120));

    let probe = verify_recovered_mp4(&dir.path().join("screen.mp4"), 30);
    println!("Force-killed continuous fMP4 verified playable: {probe:?}");

    let manifest = RecordingManifest::read_from_file(&dir.path().join("recording.json"))
        .expect("recording.json checkpoint must remain valid JSON after Stop-Process -Force");
    let video = manifest.video.as_ref().expect("video metadata present");
    let telem = video
        .encoder_telemetry
        .as_ref()
        .expect("encoder telemetry checkpoint present");
    assert!(!telem.clean_shutdown);
    assert!(telem.fragments_flushed >= 2);
    assert!(telem.frames_encoded > 0);
}

#[test]
fn static_screen_flush_fragment_survives_forced_kill_before_second_keyframe() {
    let _guard = CRASH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempDir::new("static_gop_kill");

    spawn_and_force_kill(dir.path(), "static_single_gop", Duration::from_millis(50));

    let probe = verify_recovered_mp4(&dir.path().join("screen.mp4"), 8);
    println!("Force-killed single-GOP static-flush fMP4 verified playable: {probe:?}");

    let manifest = RecordingManifest::read_from_file(&dir.path().join("recording.json"))
        .expect("recording.json checkpoint must remain valid JSON after Stop-Process -Force");
    let telem = manifest
        .video
        .as_ref()
        .unwrap()
        .encoder_telemetry
        .as_ref()
        .unwrap();
    assert!(!telem.clean_shutdown);
    assert!(telem.fragments_flushed >= 1);
}
