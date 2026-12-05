#![cfg(target_os = "windows")]

use encode::{EncodeConfig, FfmpegVideoEncoder, VideoEncoder};
use export::{
    export_project, parse_gif_frame_delays_cs, ExportPresetId, ExportRequest, FfmpegVideoDecoder,
    GifFps, SourceChroma,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use telemetry_format::{
    EasingCurve, EditRange, ProjectFile, RecordingManifest, RecordingSegment, SizePxManifest,
    VideoTrackMetadata, ZoomEase, ZoomSegment, ZoomSegmentOrigin, ZoomTarget,
};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn find_ffprobe() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors().take(5) {
        let candidate = ancestor
            .join("vendor")
            .join("ffmpeg")
            .join("bin")
            .join("ffprobe.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("ffprobe.exe")
}

fn ffprobe_query(args: &[&str], path: &Path) -> String {
    let out = Command::new(find_ffprobe())
        .args(args)
        .arg(path)
        .output()
        .expect("run ffprobe");
    assert!(
        out.status.success(),
        "ffprobe failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn make_coloured_ui_text_frame(width: u32, height: u32, frame_idx: usize) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let bar_x = ((frame_idx * 40) % width as usize) as u32;
    for y in 0..height {
        for x in 0..width {
            let off = ((y * width + x) * 4) as usize;
            let in_text_band = (height / 3..2 * height / 3).contains(&y)
                && (width / 4..3 * width / 4).contains(&x);
            if in_text_band {
                if x % 2 == 0 {
                    buf[off] = 0;
                    buf[off + 1] = 0;
                    buf[off + 2] = 255;
                } else {
                    buf[off] = 255;
                    buf[off + 1] = 0;
                    buf[off + 2] = 0;
                }
            } else if x >= bar_x && x < bar_x + 24 {
                buf[off] = 220;
                buf[off + 1] = 240;
                buf[off + 2] = 200;
            } else {
                buf[off] = 24;
                buf[off + 1] = 20;
                buf[off + 2] = 18;
            }
            buf[off + 3] = 255;
        }
    }
    buf
}

fn synthesize_pristine_recording(rec_dir: &Path, src_w: u32, src_h: u32) {
    let screen_path = rec_dir.join("screen.mp4");

    let cfg = EncodeConfig::pristine(src_w, src_h, 30.0, screen_path);
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open pristine synthetic encoder");

    let pts_list: &[u64] = &[0, 100_000, 200_000, 350_000, 500_000, 600_000];
    for (idx, &pts_us) in pts_list.iter().enumerate() {
        let bgra = make_coloured_ui_text_frame(src_w, src_h, idx);
        enc.encode_bgra_bytes(&bgra, src_w * 4, pts_us)
            .expect("encode synthetic pristine frame");
    }
    let stats = enc.finish().expect("finish synthetic pristine video");

    let mut manifest = RecordingManifest::new(10_000_000, 1_000);
    manifest.segments.push(RecordingSegment {
        start_us: 0,
        end_us: 600_000,
    });
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: stats.codec.as_str().to_string(),
        chroma: stats.chroma.as_str().to_string(),
        width: src_w,
        height: src_h,
        fps_cap: Some(30.0),
        vfr: true,
        color_space: "bt709-limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");
}

fn base_project(width: u32, height: u32, fps: u32) -> ProjectFile {
    let mut project = ProjectFile::new("recording");
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: 600_000,
    }];

    project.frame.padding_px = 0;
    project.frame.corner_radius_px = 0;
    project.frame.shadow.opacity = 0.0;
    project.export.resolution = SizePxManifest { width, height };
    project.export.fps = fps;
    project
}

fn measure_1px_chroma_contrast(mp4_path: &Path) -> (SourceChroma, f64) {
    let mut dec = FfmpegVideoDecoder::open(mp4_path).expect("open decoded export");
    let frame = dec
        .next_frame()
        .expect("decode first frame")
        .expect("at least one frame");
    let w = frame.width as usize;
    let h = frame.height as usize;
    let y_mid = h / 2;
    let x_start = w / 4 + 4;
    let x_end = (3 * w / 4).saturating_sub(4);

    let mut sum_diff = 0.0f64;
    let mut count = 0usize;
    match frame.chroma {
        SourceChroma::Yuv444 => {
            for x in x_start..x_end {
                let cr0 = frame.uv_plane[(y_mid * w + x) * 2 + 1] as f64;
                let cr1 = frame.uv_plane[(y_mid * w + x + 1) * 2 + 1] as f64;
                sum_diff += (cr0 - cr1).abs();
                count += 1;
            }
        }
        SourceChroma::Nv12 => {
            let uv_w = w / 2;
            let uv_y = y_mid / 2;
            for x in x_start..x_end {
                let cr0 = frame.uv_plane[(uv_y * uv_w + x / 2) * 2 + 1] as f64;
                let cr1 = frame.uv_plane[(uv_y * uv_w + x.div_ceil(2)) * 2 + 1] as f64;
                sum_diff += (cr0 - cr1).abs();
                count += 1;
            }
        }
    }
    (frame.chroma, sum_diff / (count.max(1) as f64))
}

#[test]
fn verifies_mp4_webm_webloop_and_pristine_444_presets_with_ffprobe() {
    let work_dir = unique_temp_dir("recorder_m42_presets");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();

    let src_w = 640;
    let src_h = 360;
    synthesize_pristine_recording(&rec_dir, src_w, src_h);

    let web_mp4 = work_dir.join("out_web.mp4");
    let req_web = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        web_mp4.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats_web = export_project(&req_web, |_| {}).expect("Mp4Web export");
    assert_eq!(stats_web.frames_encoded, 18);
    assert!(!stats_web.muted && !stats_web.looping);
    let probe_web = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt,color_primaries,color_transfer,color_space,color_range",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &web_mp4,
    );
    assert!(
        probe_web.contains("codec_name=h264"),
        "Mp4Web probe:\n{probe_web}"
    );
    assert!(
        probe_web.contains("pix_fmt=yuv420p"),
        "Mp4Web probe:\n{probe_web}"
    );
    assert!(
        probe_web.contains("color_primaries=bt709") && probe_web.contains("color_range=tv"),
        "Mp4Web VUI:\n{probe_web}"
    );

    let high_mp4 = work_dir.join("out_high.mp4");
    let req_high = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        high_mp4.clone(),
        ExportPresetId::Mp4High,
    );
    let stats_high = export_project(&req_high, |_| {}).expect("Mp4High export");
    assert_eq!(stats_high.frames_encoded, 18);
    let probe_high = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,color_primaries,color_range",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &high_mp4,
    );
    assert!(
        probe_high.contains("codec_name=hevc") || probe_high.contains("codec_name=av1"),
        "Mp4High probe:\n{probe_high}"
    );
    assert!(
        probe_high.contains("color_primaries=bt709") && probe_high.contains("color_range=tv"),
        "Mp4High VUI:\n{probe_high}"
    );

    let pristine_mp4 = work_dir.join("out_pristine.mp4");
    let req_pristine = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        pristine_mp4.clone(),
        ExportPresetId::Mp4Pristine,
    );
    let stats_pristine = export_project(&req_pristine, |_| {}).expect("Mp4Pristine export");
    assert_eq!(stats_pristine.frames_encoded, 18);
    let probe_pristine = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt,color_primaries,color_range",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &pristine_mp4,
    );
    assert!(
        probe_pristine.contains("pix_fmt=yuv444p"),
        "Mp4Pristine must output yuv444p:\n{probe_pristine}"
    );
    assert!(
        probe_pristine.contains("color_primaries=bt709")
            && probe_pristine.contains("color_range=tv"),
        "Mp4Pristine VUI:\n{probe_pristine}"
    );
    let (pristine_chroma, pristine_contrast) = measure_1px_chroma_contrast(&pristine_mp4);
    let (_web_chroma, web_contrast) = measure_1px_chroma_contrast(&web_mp4);
    assert_eq!(pristine_chroma, SourceChroma::Yuv444);
    assert!(
        pristine_contrast > 60.0 && pristine_contrast > web_contrast * 3.0,
        "Pristine 4:4:4 must preserve 1px coloured text chroma (pristine={pristine_contrast:.1}, web_420={web_contrast:.1})"
    );

    let vp9_webm = work_dir.join("out_vp9.webm");
    let req_vp9 = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        vp9_webm.clone(),
        ExportPresetId::WebmVp9,
    );
    let stats_vp9 = export_project(&req_vp9, |_| {}).expect("WebmVp9 export");
    assert_eq!(stats_vp9.frames_encoded, 18);
    let probe_vp9 = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "format=format_name:stream=codec_name,pix_fmt",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &vp9_webm,
    );
    assert!(
        probe_vp9.contains("webm") && probe_vp9.contains("codec_name=vp9"),
        "WebmVp9 probe:\n{probe_vp9}"
    );

    let av1_webm = work_dir.join("out_av1.webm");
    let req_av1 = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        av1_webm.clone(),
        ExportPresetId::WebmAv1,
    );
    let stats_av1 = export_project(&req_av1, |_| {}).expect("WebmAv1 export");
    assert_eq!(stats_av1.frames_encoded, 18);
    let probe_av1 = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "format=format_name:stream=codec_name",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &av1_webm,
    );
    assert!(
        probe_av1.contains("webm") && probe_av1.contains("codec_name=av1"),
        "WebmAv1 probe:\n{probe_av1}"
    );

    let loop_mp4 = work_dir.join("out_loop.mp4");
    let req_loop = ExportRequest::with_preset(
        rec_dir.clone(),
        base_project(src_w, src_h, 30),
        loop_mp4.clone(),
        ExportPresetId::WebLoop,
    );
    let stats_loop = export_project(&req_loop, |_| {}).expect("WebLoop export");
    assert!(stats_loop.muted && stats_loop.looping);
    assert_eq!(stats_loop.frames_encoded, 18);
    assert!(loop_mp4.is_file());

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn verifies_gifski_gif_export_delays_duration_and_1280_max_width_clamp() {
    let work_dir = unique_temp_dir("recorder_m42_gif");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();

    synthesize_pristine_recording(&rec_dir, 640, 360);

    for (gif_fps, req_w, req_h, exp_w, exp_h) in [
        (GifFps::Fps50, 1920u32, 1080u32, 1280u32, 720u32),
        (GifFps::Fps33, 640, 360, 640, 360),
        (GifFps::Fps25, 640, 360, 640, 360),
    ] {
        let out_gif = work_dir.join(format!("out_{}fps.gif", gif_fps.nominal_fps()));
        let mut project = base_project(req_w, req_h, gif_fps.nominal_fps());

        project.zoom.segments.push(ZoomSegment {
            id: "gif-zoom".to_string(),
            origin: ZoomSegmentOrigin::Manual,
            edited: true,
            start_us: 0,
            end_us: 600_000,
            scale: 1.4,
            target: ZoomTarget::FollowCursor { dead_zone: 0.0 },
            ease_in: ZoomEase {
                duration_ms: 600,
                curve: EasingCurve::Linear,
            },
            ease_out: ZoomEase {
                duration_ms: 0,
                curve: EasingCurve::Linear,
            },
        });
        let req = ExportRequest::with_preset(
            rec_dir.clone(),
            project,
            out_gif.clone(),
            ExportPresetId::Gif,
        );
        let stats = export_project(&req, |_| {}).expect("GIF export should succeed");
        assert!(stats.muted && stats.looping);
        assert_eq!((stats.width, stats.height), (exp_w, exp_h));
        assert!(stats.width <= 1280);
        assert!(stats.bytes_written > 0);

        let bytes = std::fs::read(&out_gif).expect("read exported GIF");
        let delays_cs = parse_gif_frame_delays_cs(&bytes).expect("parse GIF GCE delays");
        assert!(!delays_cs.is_empty());

        let expected_cs = gif_fps.centiseconds();
        for (i, &d) in delays_cs.iter().enumerate() {
            assert!(
                d >= expected_cs && d.is_multiple_of(expected_cs),
                "GIF frame {i} delay {d} cs is not a multiple of {expected_cs} cs for {gif_fps:?}"
            );
        }

        let total_gif_us: u64 = delays_cs.iter().map(|&d| u64::from(d) * 10_000).sum();
        let diff_us = total_gif_us.abs_diff(600_000);
        assert!(
            diff_us <= gif_fps.frame_duration_us(),
            "GIF duration {total_gif_us} us drifted > 1 frame from 600_000 us for {gif_fps:?} (delays={delays_cs:?})"
        );

        let probe_gif = ffprobe_query(
            &[
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height",
                "-of",
                "default=noprint_wrappers=1",
            ],
            &out_gif,
        );
        assert!(
            probe_gif.contains("codec_name=gif")
                && probe_gif.contains(&format!("width={exp_w}"))
                && probe_gif.contains(&format!("height={exp_h}")),
            "GIF ffprobe:\n{probe_gif}"
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}
