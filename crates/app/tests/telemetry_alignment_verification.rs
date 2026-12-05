#![cfg(target_os = "windows")]

use encode::{EncodeConfig, EncoderBackend, FfmpegVideoEncoder, VideoEncoder};
use recorder_app_lib::debug_viewer::{handle_media_request, load_debug_session, MediaRegistry};
use std::fs::File;
use std::path::Path;
use std::process::Command;
use telemetry_format::{
    ButtonAction, CaptureTargetKind, CaptureTargetManifest, CaretRect, FocusRect, MouseButton,
    RecordingManifest, RecordingSegment, RectPxManifest, SizePxManifest, TelemetryPayload,
    TelemetryWriter, UiaControlType, VideoTrackMetadata, WindowBounds, WindowManifest, WindowState,
    DEFAULT_CLICK_MARKER_WINDOW_US,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const FPS: f64 = 60.0;
const FRAME_US: u64 = 16_667;
const TARGET_HWND: u64 = 0x55AA;

fn create_d3d11_device() -> (ID3D11Device, ID3D11DeviceContext) {
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        let mut context = None;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let res = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if res.is_ok() {
            if let (Some(d), Some(c)) = (device, context) {
                return (d, c);
            }
        }
    }
    panic!("failed to create D3D11 device for alignment test");
}

fn create_cursor_marker_texture(device: &ID3D11Device, cx: i32, cy: i32) -> ID3D11Texture2D {
    let mut bgra = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    for px in bgra.as_chunks_mut::<4>().0 {
        px[0] = 20;
        px[1] = 16;
        px[2] = 16;
        px[3] = 255;
    }

    for dy in -4..=4 {
        for dx in -4..=4 {
            let x = cx + dx;
            let y = cy + dy;
            if x >= 0 && x < WIDTH as i32 && y >= 0 && y < HEIGHT as i32 {
                let idx = ((y as u32 * WIDTH + x as u32) * 4) as usize;
                bgra[idx] = 255;
                bgra[idx + 1] = 255;
                bgra[idx + 2] = 255;
                bgra[idx + 3] = 255;
            }
        }
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: bgra.as_ptr().cast(),
        SysMemPitch: WIDTH * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
            .expect("CreateTexture2D");
    }
    tex.expect("texture")
}

fn probe_frame_pts_us(video_path: &Path) -> Vec<u64> {
    let out = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp_time",
            "-of",
            "csv=p=0",
        ])
        .arg(video_path)
        .output()
        .expect("ffprobe must be on PATH");
    assert!(
        out.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim().trim_end_matches(',');
            trimmed
                .parse::<f64>()
                .ok()
                .map(|secs| (secs * 1_000_000.0).round().max(0.0) as u64)
        })
        .collect()
}

fn decode_rgb24_frames(video_path: &Path) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(video_path)
        .args(["-vsync", "0", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg must be on PATH");
    assert!(
        out.status.success(),
        "ffmpeg decode failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn measure_bright_marker_centroid(rgb: &[u8]) -> (f64, f64) {
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    let mut weight = 0.0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let idx = ((y * WIDTH + x) * 3) as usize;
            let luma =
                (u16::from(rgb[idx]) + u16::from(rgb[idx + 1]) + u16::from(rgb[idx + 2])) / 3;
            if luma > 180 {
                let w = f64::from(luma);
                sum_x += f64::from(x) * w;
                sum_y += f64::from(y) * w;
                weight += w;
            }
        }
    }
    assert!(
        weight > 0.0,
        "burned-in cursor marker not found in decoded frame"
    );
    (sum_x / weight, sum_y / weight)
}

#[test]
fn side_by_side_cursor_enabled_vfr_video_matches_telemetry_overlay_over_10_min_with_moving_window()
{
    let root = std::env::temp_dir().join(format!("recorder_m25_align_{}", std::process::id()));
    let rec_dir = root.join("rec_2026-12-05_090000");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&rec_dir).expect("create rec_dir");

    let video_path = rec_dir.join("screen.mp4");
    let telemetry_path = rec_dir.join("telemetry.bin");
    let manifest_path = rec_dir.join("recording.json");

    let windows_sec: [u64; 3] = [0, 300, 599];
    let frames_per_window = 30u64;

    let (device, context) = create_d3d11_device();
    let mut enc_cfg = EncodeConfig::standard(WIDTH, HEIGHT, FPS, video_path.clone());
    enc_cfg.preferred_backend = Some(EncoderBackend::LibX264);
    let mut encoder =
        FfmpegVideoEncoder::open(enc_cfg, Some((device.clone(), context))).expect("open encoder");

    let mut writer =
        TelemetryWriter::create(File::create(&telemetry_path).unwrap(), 10_000_000, 123_456)
            .expect("create telemetry.bin");

    for sec in 0..=600u64 {
        writer
            .write_record(
                sec * 1_000_000,
                &TelemetryPayload::Heartbeat { seq: sec as u32 },
            )
            .unwrap();
    }

    let mut expected_frame_ts = Vec::new();
    for (win_idx, &base_sec) in windows_sec.iter().enumerate() {
        let base_us = base_sec * 1_000_000;

        for step in (0..=frames_per_window).step_by(2) {
            let t_us = base_us + step * FRAME_US;
            let wx = 120 + (win_idx as i32) * 140 + (step as i32) * 4;
            let wy = 80 + (win_idx as i32) * 60 + (step as i32) * 2;
            writer
                .write_record(
                    t_us,
                    &TelemetryPayload::WindowBounds(WindowBounds {
                        window_id: TARGET_HWND,
                        rect_px: RectPxManifest {
                            x: wx,
                            y: wy,
                            width: WIDTH,
                            height: HEIGHT,
                        },
                        is_foreground: true,
                        state: WindowState::Normal,
                    }),
                )
                .unwrap();
        }

        let click_wx = 120 + (win_idx as i32) * 140 + 40;
        let click_wy = 80 + (win_idx as i32) * 60 + 20;
        writer
            .write_record(
                base_us + 10 * FRAME_US,
                &TelemetryPayload::Button {
                    x: click_wx + 100,
                    y: click_wy + 100,
                    button: MouseButton::Left,
                    action: ButtonAction::Down,
                },
            )
            .unwrap();
        writer
            .write_record(
                base_us + 12 * FRAME_US,
                &TelemetryPayload::Button {
                    x: click_wx + 100,
                    y: click_wy + 100,
                    button: MouseButton::Left,
                    action: ButtonAction::Up,
                },
            )
            .unwrap();
        writer
            .write_record(
                base_us,
                &TelemetryPayload::FocusRect(FocusRect {
                    rect_px: RectPxManifest {
                        x: click_wx + 40,
                        y: click_wy + 40,
                        width: 120,
                        height: 36,
                    },
                    uia_control_type: UiaControlType::Button,
                }),
            )
            .unwrap();
        writer
            .write_record(
                base_us,
                &TelemetryPayload::CaretRect(CaretRect {
                    rect_px: RectPxManifest {
                        x: click_wx + 60,
                        y: click_wy + 50,
                        width: 2,
                        height: 18,
                    },
                }),
            )
            .unwrap();

        for f in 0..frames_per_window {
            let t_us = base_us + f * FRAME_US;

            let wx = 120 + (win_idx as i32) * 140 + (f as i32) * 4;
            let wy = 80 + (win_idx as i32) * 60 + (f as i32) * 2;

            let local_x = 40 + (f as i32) * 7;
            let local_y = 40 + (f as i32) * 5;

            let tex = create_cursor_marker_texture(&device, local_x, local_y);
            encoder.encode_frame(&tex, t_us).expect("encode VFR frame");
            expected_frame_ts.push(t_us);

            writer
                .write_record(
                    t_us.saturating_sub(250),
                    &TelemetryPayload::Move {
                        x: wx + local_x,
                        y: wy + local_y,
                    },
                )
                .unwrap();
        }
    }

    encoder.finish().expect("finish encoder");
    writer.flush().expect("flush telemetry");
    drop(writer);

    let mut manifest = RecordingManifest::new(10_000_000, 123_456);
    manifest.segments.push(RecordingSegment {
        start_us: 0,
        end_us: 600_000_000,
    });
    manifest.target = Some(CaptureTargetManifest {
        kind: CaptureTargetKind::Window,
        monitor: None,
        window: Some(WindowManifest {
            hwnd_token: format!("0x{TARGET_HWND:X}"),
            title: "Moving Alignment Target".to_string(),
            process: "align.exe".to_string(),
        }),
        crop_rect_px: None,
        output_size_px: SizePxManifest {
            width: WIDTH,
            height: HEIGHT,
        },
    });
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: "h264".to_string(),
        chroma: "4:2:0".to_string(),
        width: WIDTH,
        height: HEIGHT,
        fps_cap: Some(FPS),
        vfr: true,
        color_space: "bt709_limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
        .write_to_file(&manifest_path)
        .expect("write recording.json");

    let registry = MediaRegistry::default();
    let session = load_debug_session(&rec_dir, &root, &registry).expect("load_debug_session");
    assert!(session.has_telemetry);
    assert_eq!(session.timeline.duration_us, 600_000_000);
    assert_eq!(session.timeline.derived_gestures.len(), 3);

    let token = session
        .media_url
        .as_deref()
        .expect("media_url")
        .rsplit('/')
        .next()
        .unwrap();
    let range_req = tauri::http::Request::builder()
        .uri(format!("http://recorder-media.localhost/video/{token}"))
        .header("range", "bytes=0-15")
        .body(Vec::new())
        .unwrap();
    let range_resp = handle_media_request(&registry, &range_req);
    assert_eq!(range_resp.status(), 206);
    assert_eq!(&range_resp.body()[4..8], b"ftyp");

    let decoded_pts = probe_frame_pts_us(&video_path);
    let raw_rgb = decode_rgb24_frames(&video_path);
    let frame_bytes = (WIDTH * HEIGHT * 3) as usize;
    assert_eq!(
        decoded_pts.len(),
        expected_frame_ts.len(),
        "decoded frame count must match encoded VFR frame count"
    );
    assert_eq!(raw_rgb.len(), decoded_pts.len() * frame_bytes);

    let mut max_spatial_err_px = 0.0f64;
    let mut max_temporal_err_us = 0u64;
    let mut interpolated_frames_checked = 0usize;

    for (i, &pts_us) in decoded_pts.iter().enumerate() {
        let frame_rgb = &raw_rgb[i * frame_bytes..(i + 1) * frame_bytes];
        let (vid_x, vid_y) = measure_bright_marker_centroid(frame_rgb);

        let snap = session.timeline.sample_at(
            pts_us,
            session.manifest.target.as_ref(),
            DEFAULT_CLICK_MARKER_WINDOW_US,
        );
        let cur = snap.cursor_capture.expect("cursor_capture");
        let sample_t = snap.cursor_sample_t_us.expect("cursor_sample_t_us");

        let temporal_err_us = pts_us.abs_diff(sample_t);
        let spatial_err_px = ((vid_x - cur.x).powi(2) + (vid_y - cur.y).powi(2)).sqrt();

        max_temporal_err_us = max_temporal_err_us.max(temporal_err_us);
        max_spatial_err_px = max_spatial_err_px.max(spatial_err_px);
        if snap.window_bounds.map(|w| w.interpolated).unwrap_or(false) {
            interpolated_frames_checked += 1;
        }
    }

    println!(
        "M2.5 side-by-side 10-min alignment verified: frames={}, interpolated_window_frames={}, max_temporal_err_us={}, max_spatial_err_px={:.3}",
        decoded_pts.len(),
        interpolated_frames_checked,
        max_temporal_err_us,
        max_spatial_err_px
    );

    assert!(
        interpolated_frames_checked >= 30,
        "expected interpolated moving-window frames to be verified, got {interpolated_frames_checked}"
    );
    assert!(
        max_temporal_err_us <= FRAME_US,
        "temporal misalignment {max_temporal_err_us} us exceeded +/-1 frame ({FRAME_US} us) across 10-minute recording"
    );
    assert!(
        max_spatial_err_px <= 1.5,
        "spatial cursor misalignment {max_spatial_err_px:.3} px exceeded 1.5 px tolerance across moving window"
    );

    let _ = std::fs::remove_dir_all(&root);
}
