#![cfg(target_os = "windows")]

use encode::{EncodeConfig, FfmpegVideoEncoder, VideoEncoder};
use export::{export_project, ExportRequest};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use telemetry_format::{
    ButtonAction, CursorShapeDef, EditRange, FrameBackground, GradientStop, MouseButton,
    ProjectFile, RecordingManifest, RecordingSegment, SizePxManifest, SystemCursorKind,
    TelemetryPayload, TelemetryWriter, VideoTrackMetadata, ZoomEase, ZoomSegment,
    ZoomSegmentOrigin, ZoomTarget,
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

fn make_bgra_pattern_frame(width: u32, height: u32, frame_idx: usize) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let r_base = ((frame_idx * 29 + 40) % 220) as u8;
    let g_base = ((frame_idx * 47 + 80) % 220) as u8;
    let b_base = ((frame_idx * 61 + 120) % 220) as u8;
    for y in 0..height {
        for x in 0..width {
            let off = ((y * width + x) * 4) as usize;
            let checker = ((x / 32) + (y / 32)) % 2 == 0;
            buf[off] = if checker { b_base } else { b_base / 2 };
            buf[off + 1] = if checker { g_base } else { g_base / 2 };
            buf[off + 2] = if checker { r_base } else { r_base / 2 };
            buf[off + 3] = 255;
        }
    }
    buf
}

fn synthesize_vfr_recording(rec_dir: &Path, src_w: u32, src_h: u32) {
    let screen_path = rec_dir.join("screen.mp4");
    let cfg = EncodeConfig::standard(src_w, src_h, 60.0, screen_path);
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open VFR synthetic encoder");

    let vfr_pts_us: &[u64] = &[
        0, 33_333, 120_000, 350_000, 700_000, 1_100_000, 1_500_000, 1_900_000, 2_300_000, 2_500_000,
    ];
    for (idx, &pts_us) in vfr_pts_us.iter().enumerate() {
        let bgra = make_bgra_pattern_frame(src_w, src_h, idx);
        enc.encode_bgra_bytes(&bgra, src_w * 4, pts_us)
            .expect("encode synthetic VFR frame");
    }
    let stats = enc.finish().expect("finish synthetic VFR video");

    let mut manifest = RecordingManifest::new(10_000_000, 1_000);
    manifest.segments.push(RecordingSegment {
        start_us: 0,
        end_us: 2_500_000,
    });
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: stats.codec.as_str().to_string(),
        chroma: stats.chroma.as_str().to_string(),
        width: src_w,
        height: src_h,
        fps_cap: Some(60.0),
        vfr: true,
        color_space: "bt709-limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");

    let tel_file =
        std::fs::File::create(rec_dir.join("telemetry.bin")).expect("create telemetry.bin");
    let mut writer = TelemetryWriter::create(std::io::BufWriter::new(tel_file), 10_000_000, 1_000)
        .expect("init telemetry writer");
    writer
        .write_record(
            0,
            &TelemetryPayload::CursorShapeDef(CursorShapeDef {
                id: 1,
                hash: "arrow".to_string(),
                hotspot_x: 6,
                hotspot_y: 4,
                w: 32,
                h: 32,
                system_kind: Some(SystemCursorKind::Arrow),
                png_file: None,
            }),
        )
        .unwrap();
    writer
        .write_record(
            0,
            &TelemetryPayload::CursorShapeDef(CursorShapeDef {
                id: 2,
                hash: "hand".to_string(),
                hotspot_x: 13,
                hotspot_y: 4,
                w: 32,
                h: 32,
                system_kind: Some(SystemCursorKind::Hand),
                png_file: None,
            }),
        )
        .unwrap();
    writer
        .write_record(
            0,
            &TelemetryPayload::CursorShape {
                shape_id: 1,
                visible: true,
            },
        )
        .unwrap();
    for step in 0..=25u64 {
        let t_us = step * 100_000;
        let x = 80 + (step as i32) * 18;
        let y = 60 + (step as i32) * 8;
        writer
            .write_record(t_us, &TelemetryPayload::Move { x, y })
            .unwrap();
    }
    writer
        .write_record(
            500_000,
            &TelemetryPayload::Button {
                x: 170,
                y: 100,
                button: MouseButton::Left,
                action: ButtonAction::Down,
            },
        )
        .unwrap();
    writer
        .write_record(
            560_000,
            &TelemetryPayload::Button {
                x: 170,
                y: 100,
                button: MouseButton::Left,
                action: ButtonAction::Up,
            },
        )
        .unwrap();
    writer
        .write_record(
            1_400_000,
            &TelemetryPayload::CursorShape {
                shape_id: 2,
                visible: true,
            },
        )
        .unwrap();
    writer.flush().unwrap();
}

#[test]
fn exports_trimmed_cut_vfr_recording_to_smooth_cfr_mp4_verified_by_ffprobe() {
    let work_dir = unique_temp_dir("recorder_m41_export");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();
    let out_mp4 = work_dir.join("exported_cfr.mp4");

    synthesize_vfr_recording(&rec_dir, 640, 360);

    let mut project = ProjectFile::new("recording");

    project.edits = vec![
        EditRange {
            src_in_us: 200_000,
            src_out_us: 900_000,
        },
        EditRange {
            src_in_us: 1_400_000,
            src_out_us: 2_200_000,
        },
    ];
    project.zoom.segments.push(ZoomSegment {
        id: "seg-1".to_string(),
        origin: ZoomSegmentOrigin::Manual,
        edited: true,
        start_us: 350_000,
        end_us: 1_900_000,
        scale: 1.5,
        target: ZoomTarget::FollowCursor { dead_zone: 32.0 },
        ease_in: ZoomEase::default(),
        ease_out: ZoomEase::default(),
    });
    project.frame.padding_px = 24;
    project.frame.corner_radius_px = 12;
    project.frame.background = FrameBackground::Gradient {
        angle_deg: 135.0,
        stops: vec![
            GradientStop {
                offset: 0.0,
                color: "#1B2432".to_string(),
            },
            GradientStop {
                offset: 1.0,
                color: "#2C1E38".to_string(),
            },
        ],
    };
    project.export.resolution = SizePxManifest {
        width: 1280,
        height: 720,
    };
    project.export.fps = 60;

    let req = ExportRequest::new(rec_dir, project, out_mp4.clone());
    let mut progress_updates = 0u64;
    let stats = export_project(&req, |p| {
        progress_updates += 1;
        assert_eq!(p.total_frames, 90);
    })
    .expect("native export_project should succeed");

    assert_eq!(stats.width, 1280);
    assert_eq!(stats.height, 720);
    assert_eq!(stats.fps, 60);
    assert_eq!(stats.total_frames, 90);
    assert_eq!(stats.frames_encoded, 90);
    assert!(progress_updates >= 90);
    assert!(out_mp4.is_file());

    let ffprobe = find_ffprobe();
    let stream_out = Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate,r_frame_rate,color_primaries,color_transfer,color_space,color_range",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(&out_mp4)
        .output()
        .expect("run ffprobe stream check");
    assert!(
        stream_out.status.success(),
        "ffprobe stream check failed: {}",
        String::from_utf8_lossy(&stream_out.stderr)
    );
    let stream_txt = String::from_utf8_lossy(&stream_out.stdout);
    assert!(stream_txt.contains("width=1280"), "stdout:\n{stream_txt}");
    assert!(stream_txt.contains("height=720"), "stdout:\n{stream_txt}");
    assert!(
        stream_txt.contains("avg_frame_rate=60/1"),
        "stdout:\n{stream_txt}"
    );
    assert!(
        stream_txt.contains("r_frame_rate=60/1"),
        "stdout:\n{stream_txt}"
    );
    assert!(
        stream_txt.contains("color_primaries=bt709"),
        "stdout:\n{stream_txt}"
    );
    assert!(
        stream_txt.contains("color_transfer=bt709"),
        "stdout:\n{stream_txt}"
    );
    assert!(
        stream_txt.contains("color_space=bt709"),
        "stdout:\n{stream_txt}"
    );
    assert!(
        stream_txt.contains("color_range=tv"),
        "stdout:\n{stream_txt}"
    );

    let frames_out = Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=pts",
            "-of",
            "csv=p=0",
        ])
        .arg(&out_mp4)
        .output()
        .expect("run ffprobe frames check");
    assert!(
        frames_out.status.success(),
        "ffprobe frames check failed: {}",
        String::from_utf8_lossy(&frames_out.stderr)
    );
    let pts_list: Vec<i64> = String::from_utf8_lossy(&frames_out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.trim().parse::<i64>().expect("integer frame pts"))
        .collect();
    assert_eq!(pts_list.len(), 90, "expected exactly 90 CFR frames");
    let step = pts_list[1] - pts_list[0];
    assert!(step > 0, "expected positive CFR PTS step, got {step}");
    for i in 1..pts_list.len() {
        assert_eq!(
            pts_list[i] - pts_list[i - 1],
            step,
            "non-uniform CFR PTS delta at frame {i}: prev={} cur={} expected_step={step}",
            pts_list[i - 1],
            pts_list[i]
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}
