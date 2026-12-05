#![cfg(target_os = "windows")]

use capture_win::{
    enumerate_displays, CaptureConfig, CaptureSource, CapturedFrameView, WgcCaptureSource,
};
use encode::{
    probe_or_load_profile, ChromaFormat, CodecKind, EncodeConfig, EncoderBackend,
    FfmpegVideoEncoder, ProbeOptions, QualityMode, VideoEncoder,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ENCODE_TEST_LOCK: Mutex<()> = Mutex::new(());
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

struct TempFile(PathBuf);

impl TempFile {
    fn new(stem: &str, ext: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self(std::env::temp_dir().join(format!(
            "recorder_m13_{stem}_{}_{nanos}.{ext}",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Debug)]
struct FfprobeStream {
    codec_name: String,
    width: u32,
    height: u32,
    pix_fmt: String,
    color_range: String,
    color_space: String,
    color_primaries: String,
    color_transfer: String,
    keyframe_pts_secs: Vec<f64>,
}

fn run_ffprobe(path: &Path) -> FfprobeStream {
    let out = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,pix_fmt,color_range,color_space,color_primaries,color_transfer",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe must be installed on PATH");
    assert!(
        out.status.success(),
        "ffprobe stream inspection failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let text = String::from_utf8_lossy(&out.stdout);
    let mut map = std::collections::HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    let kf_out = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-skip_frame",
            "nokey",
            "-show_entries",
            "frame=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("ffprobe keyframe inspection failed");
    assert!(
        kf_out.status.success(),
        "ffprobe keyframe stderr: {}",
        String::from_utf8_lossy(&kf_out.stderr)
    );
    let keyframe_pts_secs: Vec<f64> = String::from_utf8_lossy(&kf_out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .collect();

    FfprobeStream {
        codec_name: map.remove("codec_name").unwrap_or_default(),
        width: map
            .remove("width")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        height: map
            .remove("height")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        pix_fmt: map.remove("pix_fmt").unwrap_or_default(),
        color_range: map.remove("color_range").unwrap_or_default(),
        color_space: map.remove("color_space").unwrap_or_default(),
        color_primaries: map.remove("color_primaries").unwrap_or_default(),
        color_transfer: map.remove("color_transfer").unwrap_or_default(),
        keyframe_pts_secs,
    }
}

fn create_test_pattern_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    phase: u8,
) -> ID3D11Texture2D {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = ((x as u8).wrapping_add(phase)) ^ 0x33;
            pixels[idx + 1] = ((y as u8).wrapping_add(phase.wrapping_mul(2))) ^ 0x55;
            pixels[idx + 2] = (((x + y) as u8).wrapping_add(phase.wrapping_mul(3))) ^ 0x77;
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
            .expect("CreateTexture2D test pattern");
    }
    tex.unwrap()
}

fn assert_bt709_limited_vui(probe: &FfprobeStream, label: &str) {
    assert_eq!(
        probe.color_range, "tv",
        "{label}: expected limited range (tv)"
    );
    assert_eq!(
        probe.color_space, "bt709",
        "{label}: expected bt709 colorspace"
    );
    assert_eq!(
        probe.color_primaries, "bt709",
        "{label}: expected bt709 color_primaries"
    );
    assert_eq!(
        probe.color_transfer, "bt709",
        "{label}: expected bt709 color_transfer"
    );
}

#[test]
fn zero_copy_d3d11_standard_encode_writes_vfr_fmp4_with_bt709_vui_and_half_second_gop() {
    let _guard = ENCODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let out = TempFile::new("standard_vfr", "mp4");
    let cfg = EncodeConfig::standard(1920, 1080, 120.0, out.path().to_path_buf());
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open standard encoder");

    let tex_a = create_test_pattern_texture(enc.device(), 1920, 1080, 10);
    let tex_b = create_test_pattern_texture(enc.device(), 1920, 1080, 80);

    let mut pts_us = 0u64;
    let mut frame_count = 0u64;
    while pts_us <= 1_550_000 {
        let tex = if frame_count.is_multiple_of(2) {
            &tex_a
        } else {
            &tex_b
        };
        enc.encode_frame(tex, pts_us).expect("encode VFR frame");
        let step = match frame_count % 5 {
            0 => 8_333,
            1 => 16_667,
            2 => 33_333,
            3 => 50_000,
            _ => 10_000,
        };
        pts_us += step;
        frame_count += 1;
    }

    let stats = enc.finish().expect("finish standard encode");
    assert_eq!(stats.frames_encoded, frame_count);
    assert_eq!(stats.chroma, ChromaFormat::Yuv420);
    assert!(stats.bytes_written > 0);
    if stats
        .backend
        .supports_d3d11_zero_copy(QualityMode::Standard)
    {
        assert!(
            stats.zero_copy_d3d11,
            "expected zero-copy D3D11 path on hardware encoder {}",
            stats.backend
        );
    }

    let bytes = std::fs::read(out.path()).expect("read output fMP4");
    assert!(
        bytes.windows(4).any(|w| w == b"moof"),
        "expected fragmented MP4 `moof` box"
    );
    assert!(
        bytes.windows(4).any(|w| w == b"mdat"),
        "expected MP4 `mdat` box"
    );

    let probe = run_ffprobe(out.path());
    println!(
        "Standard VFR fMP4 verified: backend={} zero_copy={} probe={probe:?}",
        stats.backend, stats.zero_copy_d3d11
    );
    assert_eq!(probe.codec_name, stats.codec.as_str());
    assert_eq!((probe.width, probe.height), (1920, 1080));
    assert_bt709_limited_vui(&probe, "Standard 4:2:0");

    assert!(
        probe.keyframe_pts_secs.len() >= 3,
        "expected >= 3 keyframes over 1.55 s, got {:?}",
        probe.keyframe_pts_secs
    );
    for pair in probe.keyframe_pts_secs.windows(2) {
        let dt = pair[1] - pair[0];
        assert!(
            (0.45..=0.60).contains(&dt),
            "expected ~0.5 s GOP interval, got {dt:.4}s (kfs={:?})",
            probe.keyframe_pts_secs
        );
    }
}

#[test]
fn pristine_hevc_444_encode_preserves_yuv444p_and_bt709_vui() {
    let _guard = ENCODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let out = TempFile::new("pristine_444", "mp4");
    let cfg = EncodeConfig::pristine(1280, 720, 60.0, out.path().to_path_buf());
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open pristine 4:4:4 encoder");

    let tex = create_test_pattern_texture(enc.device(), 1280, 720, 42);
    for i in 0..72u64 {
        enc.encode_frame(&tex, i * 16_667)
            .expect("encode pristine frame");
    }

    let stats = enc.finish().expect("finish pristine encode");
    assert_eq!(stats.codec, CodecKind::Hevc);
    assert_eq!(stats.chroma, ChromaFormat::Yuv444);

    let probe = run_ffprobe(out.path());
    println!(
        "Pristine HEVC 4:4:4 verified: backend={} probe={probe:?}",
        stats.backend
    );
    assert_eq!(probe.codec_name, "hevc");
    assert_eq!(probe.pix_fmt, "yuv444p");
    assert_eq!((probe.width, probe.height), (1280, 720));
    assert_bt709_limited_vui(&probe, "Pristine 4:4:4");
    assert!(
        probe.keyframe_pts_secs.len() >= 2,
        "expected >= 2 keyframes in 1.2s clip, got {:?}",
        probe.keyframe_pts_secs
    );
}

#[test]
fn software_x264_fallback_encodes_bt709_limited_fmp4_with_half_second_gop() {
    let _guard = ENCODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let out = TempFile::new("sw_x264", "mp4");
    let mut cfg = EncodeConfig::standard(640, 360, 60.0, out.path().to_path_buf());
    cfg.preferred_backend = Some(EncoderBackend::LibX264);

    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open libx264 fallback");
    let tex = create_test_pattern_texture(enc.device(), 640, 360, 7);
    for i in 0..66u64 {
        enc.encode_frame(&tex, i * 16_667)
            .expect("encode x264 frame");
    }

    let stats = enc.finish().expect("finish x264");
    assert_eq!(stats.backend, EncoderBackend::LibX264);
    assert_eq!(stats.codec, CodecKind::H264);

    let probe = run_ffprobe(out.path());
    println!("libx264 fallback verified: probe={probe:?}");
    assert_eq!(probe.codec_name, "h264");
    assert_eq!((probe.width, probe.height), (640, 360));
    assert_bt709_limited_vui(&probe, "libx264 fallback");
    assert!(
        probe.keyframe_pts_secs.len() >= 2,
        "expected >= 2 keyframes, got {:?}",
        probe.keyframe_pts_secs
    );
}

#[test]
fn wgc_capture_feeds_ffmpeg_encoder_end_to_end() {
    let _guard = ENCODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let displays = enumerate_displays().expect("enumerate_displays");
    let primary = displays
        .iter()
        .find(|d| d.is_primary)
        .or_else(|| displays.first())
        .expect("at least one display");

    let mut source =
        WgcCaptureSource::new(CaptureConfig::for_display(&primary.id)).expect("WGC source");
    source.start().expect("WGC start");
    let frame = source
        .next_frame(Duration::from_secs(3))
        .expect("WGC next_frame")
        .expect("expected live WGC display frame");

    let out = TempFile::new("wgc_e2e", "mp4");
    let cfg = EncodeConfig::standard(
        frame.width(),
        frame.height(),
        primary.refresh_hz.as_hz().max(60.0),
        out.path().to_path_buf(),
    );
    let cap_ctx = unsafe { frame.device().GetImmediateContext() }.expect("capture context");
    let mut enc = FfmpegVideoEncoder::open(cfg, Some((frame.device().clone(), cap_ctx)))
        .expect("open encoder for WGC frame");

    enc.encode_frame(frame.texture(), frame.timestamp_us())
        .expect("encode WGC frame 0");
    enc.encode_frame(frame.texture(), frame.timestamp_us() + 500_000)
        .expect("encode WGC frame 1");
    let stats = enc.finish().expect("finish WGC e2e");
    source.stop().expect("WGC stop");

    let probe = run_ffprobe(out.path());
    println!(
        "WGC -> FFmpeg e2e verified: backend={} {}x{} probe={probe:?}",
        stats.backend, probe.width, probe.height
    );
    assert_eq!(
        (probe.width, probe.height),
        (primary.bounds_px.width, primary.bounds_px.height)
    );
    assert_bt709_limited_vui(&probe, "WGC e2e");
}

#[test]
fn startup_capability_probe_caches_profile_and_measures_1440p_throughput() {
    let _guard = ENCODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cache = TempFile::new("probe_cache", "json");
    let opts = ProbeOptions {
        probe_width: 1280,
        probe_height: 720,
        probe_frames: 15,
        per_encoder_timeout: Duration::from_secs(5),
        stop_after_first_hw_standard: true,
    };

    let t0 = Instant::now();
    let profile = probe_or_load_profile(cache.path(), opts).expect("initial capability probe");
    let probe_elapsed = t0.elapsed();

    let best_std = profile
        .best_standard()
        .expect("at least one Standard encoder must be available");
    println!(
        "Startup probe ({:.2}s): best_standard={} ({:.1} fps, zero_copy={}), best_pristine={:?}",
        probe_elapsed.as_secs_f64(),
        best_std.backend,
        best_std.measured_fps,
        best_std.zero_copy_d3d11,
        profile
            .best_pristine()
            .map(|r| format!("{} ({:.1} fps)", r.backend, r.measured_fps))
    );
    assert!(best_std.measured_fps > 10.0);

    let t1 = Instant::now();
    let cached = probe_or_load_profile(cache.path(), opts).expect("cached profile load");
    assert_eq!(cached, profile);
    assert!(
        t1.elapsed() < Duration::from_millis(250),
        "expected fast cache hit, took {:?}",
        t1.elapsed()
    );

    let out_1440p = TempFile::new("throughput_1440p", "mp4");
    let mut cfg = EncodeConfig::standard(2560, 1440, 144.0, out_1440p.path().to_path_buf());
    cfg.preferred_backend = Some(best_std.backend);
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open 1440p throughput encoder");
    let tex = create_test_pattern_texture(enc.device(), 2560, 1440, 99);

    const BURST: u64 = 90;
    let b0 = Instant::now();
    for i in 0..BURST {
        enc.encode_frame(&tex, i * 6_944)
            .expect("encode 1440p burst frame");
    }
    let stats = enc.finish().expect("finish 1440p burst");
    let wall = b0.elapsed().as_secs_f64().max(1e-6);
    let fps = (stats.frames_encoded as f64) / wall;
    println!(
        "1440p throughput verified: backend={} zero_copy={} {BURST} frames in {wall:.3}s = {fps:.1} fps",
        stats.backend, stats.zero_copy_d3d11
    );
    if stats.backend.is_hardware() {
        assert!(
            fps >= 60.0,
            "expected >= 60 fps on hardware encoder {}, got {fps:.1} fps",
            stats.backend
        );
    }
}
