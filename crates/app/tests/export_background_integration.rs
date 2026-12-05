#![cfg(target_os = "windows")]

use encode::{EncodeConfig, FfmpegVideoEncoder, VideoEncoder};
use recorder_app_lib::export_manager::{
    ExportJobPhase, ExportJobStatus, ExportManager, StartExportRequest,
};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use telemetry_format::{
    EditRange, ProjectFile, RecordingManifest, RecordingSegment, SizePxManifest, VideoTrackMetadata,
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

fn create_synthetic_recording(root: &Path, name: &str, duration_ms: u64) -> PathBuf {
    let rec_dir = root.join(name);
    std::fs::create_dir_all(&rec_dir).expect("create recording dir");
    let width = 320u32;
    let height = 180u32;
    let fps = 30u32;
    let video_path = rec_dir.join("screen.mp4");

    let cfg = EncodeConfig::standard(width, height, f64::from(fps), video_path.clone());
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open synthetic encoder");

    let total_frames = ((duration_ms * u64::from(fps)) / 1000).max(6);
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    for idx in 0..total_frames {
        let bar_x = ((idx * 11) % u64::from(width)) as u32;
        for y in 0..height {
            for x in 0..width {
                let off = ((y * width + x) * 4) as usize;
                let lit = x >= bar_x && x < bar_x + 24;
                bgra[off] = if lit { 220 } else { 28 };
                bgra[off + 1] = if lit { 220 } else { 28 };
                bgra[off + 2] = if lit { 230 } else { 32 };
                bgra[off + 3] = 255;
            }
        }
        let pts_us = (idx * 1_000_000) / u64::from(fps);
        enc.encode_bgra_bytes(&bgra, width * 4, pts_us)
            .expect("encode frame");
    }
    enc.finish().expect("finish synthetic recording");

    let mut manifest = RecordingManifest::new(10_000_000, 1_000_000);
    manifest.segments = vec![RecordingSegment {
        start_us: 0,
        end_us: duration_ms * 1000,
    }];
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: "h264".to_string(),
        chroma: "4:2:0".to_string(),
        width,
        height,
        fps_cap: Some(f64::from(fps)),
        vfr: true,
        color_space: "bt709_limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");

    rec_dir
}

#[test]
fn background_export_completes_playable_mp4_and_validates_open_folder_path() {
    let root = unique_temp_dir("recorder_m44_bg_ok");
    let rec_dir = create_synthetic_recording(&root, "rec_bg_ok", 600);

    let mut project = ProjectFile::new(rec_dir.to_string_lossy().into_owned());
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: 600_000,
    }];
    project.export.resolution = SizePxManifest {
        width: 320,
        height: 180,
    };
    project.export.fps = 30;

    let mgr = Arc::new(ExportManager::default());
    let (tx, rx) = mpsc::channel::<ExportJobStatus>();
    let t0 = Instant::now();
    let started = mgr
        .start(
            StartExportRequest {
                recording_folder: rec_dir.to_string_lossy().into_owned(),
                project,
                preset: "web_loop".to_string(),
                output_width: Some(320),
                output_height: Some(180),
                fps: Some(30),
                quality: Some(22),
                gif_max_width: None,
                file_name: Some("bg_complete_test".to_string()),
            },
            &root,
            move |status| {
                let _ = tx.send(status);
            },
        )
        .expect("start background export");

    assert_eq!(started.phase, ExportJobPhase::Running);

    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "start() should be non-blocking"
    );

    let mut saw_progress = false;
    let mut final_status: Option<ExportJobStatus> = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(ev) => {
                if ev.phase == ExportJobPhase::Running && ev.frames_rendered > 0 {
                    saw_progress = true;
                }
                if matches!(
                    ev.phase,
                    ExportJobPhase::Completed | ExportJobPhase::Failed | ExportJobPhase::Cancelled
                ) {
                    final_status = Some(ev);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let done = final_status.expect("expected terminal export event");
    assert_eq!(
        done.phase,
        ExportJobPhase::Completed,
        "export failed: {:?}",
        done.error
    );
    assert!(saw_progress, "expected at least one live progress update");
    assert_eq!(done.progress_pct, 100.0);
    assert!(done.bytes_written.unwrap_or(0) > 0);

    let out_path = PathBuf::from(&done.output_path);
    assert!(
        out_path.is_file(),
        "exported MP4 missing at {}",
        out_path.display()
    );
    assert!(
        mgr.validate_reveal_path(&out_path, &root).is_ok(),
        "Open Folder validator must accept completed export output"
    );
    assert!(
        mgr.validate_reveal_path(&std::env::temp_dir(), &root)
            .is_err(),
        "Open Folder validator must reject arbitrary paths"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn real_pipeline_cancel_stops_cleanly_and_removes_partial_output_file() {
    let root = unique_temp_dir("recorder_m44_cancel");
    let rec_dir = create_synthetic_recording(&root, "rec_cancel_test", 1_000);

    let mut project = ProjectFile::new(rec_dir.to_string_lossy().into_owned());

    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: 10_000_000,
    }];
    project.export.resolution = SizePxManifest {
        width: 640,
        height: 360,
    };
    project.export.fps = 60;

    let mgr = Arc::new(ExportManager::default());
    let (tx, rx) = mpsc::channel::<ExportJobStatus>();

    let started = mgr
        .start(
            StartExportRequest {
                recording_folder: rec_dir.to_string_lossy().into_owned(),
                project,
                preset: "web_loop".to_string(),
                output_width: Some(640),
                output_height: Some(360),
                fps: Some(60),
                quality: Some(20),
                gif_max_width: None,
                file_name: Some("cancelled_partial".to_string()),
            },
            &root,
            move |status| {
                let _ = tx.send(status);
            },
        )
        .expect("start background export for cancel test");

    let expected_output = PathBuf::from(&started.output_path);
    let mut cancelled_requested = false;
    let mut terminal: Option<ExportJobStatus> = None;

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => {
                if !cancelled_requested
                    && ev.phase == ExportJobPhase::Running
                    && ev.frames_rendered >= 1
                {
                    cancelled_requested = true;
                    let c_status = mgr.cancel(|_| {}).expect("cancel running export");
                    assert_eq!(c_status.phase, ExportJobPhase::Cancelling);
                }
                if matches!(
                    ev.phase,
                    ExportJobPhase::Cancelled | ExportJobPhase::Completed | ExportJobPhase::Failed
                ) {
                    terminal = Some(ev);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let final_ev = terminal.expect("expected terminal status after cancel");
    assert!(
        cancelled_requested,
        "cancel should have been triggered mid-flight"
    );
    assert_eq!(
        final_ev.phase,
        ExportJobPhase::Cancelled,
        "expected Cancelled phase, got {:?} (error={:?})",
        final_ev.phase,
        final_ev.error
    );
    assert!(
        !expected_output.exists(),
        "partial output file must be removed after cancel: {}",
        expected_output.display()
    );

    let _ = std::fs::remove_dir_all(&root);
}
