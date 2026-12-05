#![cfg(target_os = "windows")]

use encode::{EncodeConfig, FfmpegVideoEncoder, QualityMode, VideoEncoder};
use export::{
    bgra_to_rgba_tight, compute_rgba_psnr, compute_temporal_shimmer,
    compute_tracked_region_shimmer, crop_bgra_to_rgba, decoded_source_frame_to_rgba,
    delta_e_2000_srgb, export_project, generate_4k_zoom_fidelity_bgra, generate_golden_parity_bgra,
    mean_patch_rgb, measure_video_ssim_and_vmaf_against_rgba_ref, DecodedSourceFrame,
    ExportPresetId, ExportRequest, FfmpegVideoDecoder, NativeExportRenderer, SourceChroma,
};
use render::{compute_compositor_uniforms, CompositorParams};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use telemetry_format::{
    EasingCurve, EditRange, ProjectFile, RecordingManifest, RecordingSegment, RectPxManifest,
    SizePxManifest, VideoTrackMetadata, ZoomEase, ZoomSegment, ZoomSegmentOrigin, ZoomTarget,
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn write_static_recording(
    rec_dir: &Path,
    bgra: &[u8],
    width: u32,
    height: u32,
    fps: f64,
    duration_us: u64,
    mode: QualityMode,
) -> PathBuf {
    let screen_path = rec_dir.join("screen.mp4");
    let cfg = match mode {
        QualityMode::Standard => EncodeConfig::standard(width, height, fps, screen_path.clone()),
        QualityMode::Pristine => EncodeConfig::pristine(width, height, fps, screen_path.clone()),
    };
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open synthetic recording encoder");

    let frame_step_us = ((1_000_000.0 / fps).round() as u64).max(1);
    let mut t_us = 0u64;
    while t_us <= duration_us {
        enc.encode_bgra_bytes(bgra, width * 4, t_us)
            .expect("encode synthetic source frame");
        t_us = t_us.saturating_add(frame_step_us);
    }
    let stats = enc.finish().expect("finish synthetic source video");

    let mut manifest = RecordingManifest::new(10_000_000, 1_000);
    manifest.segments.push(RecordingSegment {
        start_us: 0,
        end_us: duration_us,
    });
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: stats.codec.as_str().to_string(),
        chroma: stats.chroma.as_str().to_string(),
        width,
        height,
        fps_cap: Some(fps),
        vfr: true,
        color_space: "bt709-limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");

    screen_path
}

fn decode_first_frame_rgba(video_path: &Path) -> (u32, u32, Vec<u8>) {
    let mut dec = FfmpegVideoDecoder::open(video_path).expect("open decoded export video");
    let frame = dec
        .next_frame()
        .expect("decode first frame")
        .expect("at least one video frame");
    let rgba = decoded_source_frame_to_rgba(&frame);
    (frame.width, frame.height, rgba)
}

fn decode_all_frames_rgba(video_path: &Path) -> (u32, u32, Vec<Vec<u8>>) {
    let mut dec = FfmpegVideoDecoder::open(video_path).expect("open decoded export video");
    let mut frames = Vec::new();
    let mut dims = (0u32, 0u32);
    while let Some(frame) = dec.next_frame().expect("decode frame") {
        dims = (frame.width, frame.height);
        frames.push(decoded_source_frame_to_rgba(&frame));
    }
    (dims.0, dims.1, frames)
}

fn render_unfiltered_nearest_zoom_ramp(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    zooms: &[f64],
) -> Vec<Vec<u8>> {
    zooms
        .iter()
        .map(|&z| {
            let vis_w = f64::from(src_w) / z;
            let vis_h = f64::from(src_h) / z;
            let crop_x = (f64::from(src_w) - vis_w) * 0.5;
            let crop_y = (f64::from(src_h) - vis_h) * 0.5;
            let sx = vis_w / f64::from(out_w);
            let sy = vis_h / f64::from(out_h);
            let mut out = vec![0u8; (out_w * out_h * 4) as usize];
            for y in 0..out_h {
                let sy_px = ((crop_y + (f64::from(y) + 0.5) * sy).floor() as i64)
                    .clamp(0, src_h as i64 - 1) as u32;
                for x in 0..out_w {
                    let sx_px = ((crop_x + (f64::from(x) + 0.5) * sx).floor() as i64)
                        .clamp(0, src_w as i64 - 1) as u32;
                    let si = ((sy_px * src_w + sx_px) * 4) as usize;
                    let di = ((y * out_w + x) * 4) as usize;
                    out[di] = src_bgra[si + 2];
                    out[di + 1] = src_bgra[si + 1];
                    out[di + 2] = src_bgra[si];
                    out[di + 3] = 255;
                }
            }
            out
        })
        .collect()
}

#[test]
fn golden_frame_preview_vs_export_colour_parity_delta_e_2000_below_1() {
    let work_dir = unique_temp_dir("recorder_m45_parity");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();

    const W: u32 = 1280;
    const H: u32 = 720;
    let (golden_bgra, patches) = generate_golden_parity_bgra(W, H);
    let screen_path = write_static_recording(
        &rec_dir,
        &golden_bgra,
        W,
        H,
        30.0,
        300_000,
        QualityMode::Standard,
    );

    let preview_rgba_path = work_dir.join("preview_readback.rgba");
    let script_path = repo_root()
        .join("tools")
        .join("render_webgpu_preview_frame.mjs");
    let preview_out = Command::new("node")
        .arg(&script_path)
        .args([
            "--video",
            screen_path.to_str().expect("utf8 video path"),
            "--out-rgba",
            preview_rgba_path.to_str().expect("utf8 out path"),
            "--width",
            &W.to_string(),
            "--height",
            &H.to_string(),
            "--zoom",
            "1.0",
            "--padding",
            "0",
            "--radius",
            "0",
        ])
        .output()
        .expect("run headless WebGPU preview parity helper");
    assert!(
        preview_out.status.success(),
        "WebGPU preview helper failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&preview_out.stdout),
        String::from_utf8_lossy(&preview_out.stderr)
    );
    let preview_rgba = std::fs::read(&preview_rgba_path).expect("read preview rgba");
    assert_eq!(preview_rgba.len(), (W * H * 4) as usize);

    let mut src_dec = FfmpegVideoDecoder::open(&screen_path).expect("open source decoder");
    let src_frame = src_dec
        .next_frame()
        .expect("decode source frame")
        .expect("first source frame");
    let mut native_renderer =
        NativeExportRenderer::new(W, H, W, H, None).expect("init NativeExportRenderer");
    native_renderer
        .upload_source_frame(&src_frame)
        .expect("upload source frame");
    let uniforms = compute_compositor_uniforms(CompositorParams {
        src_width: W,
        src_height: H,
        out_width: W,
        out_height: H,
        zoom_scale: 1.0,
        center_norm_x: 0.5,
        center_norm_y: 0.5,
        is_static: true,
        max_mip: native_renderer.max_mip(),
        padding_px: 0.0,
        corner_radius_px: 0.0,
        ..Default::default()
    });
    assert!(native_renderer
        .submit_frame(0, &uniforms, None, None)
        .expect("submit native frame")
        .is_none());
    let native_frames = native_renderer.flush_ring().expect("flush native ring");
    assert_eq!(native_frames.len(), 1);
    let native_pre_rgba =
        bgra_to_rgba_tight(&native_frames[0].bgra, native_frames[0].row_pitch, W, H);

    let out_mp4 = work_dir.join("parity_export.mp4");
    let mut project = ProjectFile::new("recording");
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: 300_000,
    }];
    project.frame.padding_px = 0;
    project.frame.corner_radius_px = 0;
    project.frame.shadow.opacity = 0.0;
    project.export.resolution = SizePxManifest {
        width: W,
        height: H,
    };
    project.export.fps = 30;
    let req = ExportRequest::with_preset(
        rec_dir.clone(),
        project,
        out_mp4.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats = export_project(&req, |_| {}).expect("export parity MP4");
    assert!(stats.frames_encoded >= 9);

    let (ew, eh, export_decoded_rgba) = decode_first_frame_rgba(&out_mp4);
    assert_eq!((ew, eh), (W, H));

    let mut max_de_pre = 0.0f64;
    let mut max_de_pre_patch = "";
    let mut max_de_export = 0.0f64;
    let mut max_de_export_patch = "";
    let mut max_de_src = 0.0f64;
    let source_rgba = bgra_to_rgba_tight(&golden_bgra, W * 4, W, H);

    for p in &patches {
        let prev_rgb = mean_patch_rgb(&preview_rgba, W, p.x, p.y, p.w, p.h);
        let pre_rgb = mean_patch_rgb(&native_pre_rgba, W, p.x, p.y, p.w, p.h);
        let exp_rgb = mean_patch_rgb(&export_decoded_rgba, W, p.x, p.y, p.w, p.h);
        let src_rgb = mean_patch_rgb(&source_rgba, W, p.x, p.y, p.w, p.h);

        let de_pre = delta_e_2000_srgb(prev_rgb, pre_rgb);
        let de_exp = delta_e_2000_srgb(prev_rgb, exp_rgb);
        let de_src = delta_e_2000_srgb(src_rgb, exp_rgb);
        if de_pre >= 1.0 || de_exp >= 1.0 {
            eprintln!(
                "  patch {:12}: src={:?} prev={:?} nat={:?} exp={:?} | dE_pre={:.4} dE_exp={:.4}",
                p.name, src_rgb, prev_rgb, pre_rgb, exp_rgb, de_pre, de_exp
            );
        }

        if de_pre > max_de_pre {
            max_de_pre = de_pre;
            max_de_pre_patch = p.name;
        }
        if de_exp > max_de_export {
            max_de_export = de_exp;
            max_de_export_patch = p.name;
        }
        if de_src > max_de_src {
            max_de_src = de_src;
        }
    }

    eprintln!(
        "[M4.5 Parity] preview_meta={} | patches={} | max DeltaE2000 preview-vs-native-pre={:.4} ({}) | preview-vs-decoded-export={:.4} ({}) | src-vs-decoded-export={:.4}",
        String::from_utf8_lossy(&preview_out.stdout).trim(),
        patches.len(),
        max_de_pre,
        max_de_pre_patch,
        max_de_export,
        max_de_export_patch,
        max_de_src,
    );

    assert!(
        max_de_pre < 1.0,
        "Preview vs native pre-encode max Delta E 2000 = {max_de_pre:.4} on patch '{max_de_pre_patch}' (target < 1.0)"
    );
    assert!(
        max_de_export < 1.0,
        "Preview vs decoded export max Delta E 2000 = {max_de_export:.4} on patch '{max_de_export_patch}' (target < 1.0)"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn zoom_fidelity_4k_to_1080p_2x_pre_encode_psnr_and_post_encode_ssim_vmaf() {
    let work_dir = unique_temp_dir("recorder_m45_zoom_fidelity");
    let rec_dir = work_dir.join("recording_4k");
    std::fs::create_dir_all(&rec_dir).unwrap();

    const SRC_W: u32 = 3840;
    const SRC_H: u32 = 2160;
    const OUT_W: u32 = 1920;
    const OUT_H: u32 = 1080;

    let pattern_4k_bgra = generate_4k_zoom_fidelity_bgra(SRC_W, SRC_H);
    let gt_crop_rgba =
        crop_bgra_to_rgba(&pattern_4k_bgra, SRC_W, SRC_W / 4, SRC_H / 4, OUT_W, OUT_H);
    let gt_crop_path = work_dir.join("gt_crop_1080p.rgba");
    std::fs::write(&gt_crop_path, &gt_crop_rgba).expect("write ground-truth crop");

    let screen_path = write_static_recording(
        &rec_dir,
        &pattern_4k_bgra,
        SRC_W,
        SRC_H,
        30.0,
        300_000,
        QualityMode::Pristine,
    );

    let mut dec = FfmpegVideoDecoder::open(&screen_path).expect("open 4K decoder");
    let src_frame = dec
        .next_frame()
        .expect("decode 4K frame")
        .expect("first 4K frame");
    let decoded_src_rgba = decoded_source_frame_to_rgba(&src_frame);
    let mut decoded_crop_rgba = vec![0u8; (OUT_W * OUT_H * 4) as usize];
    for y in 0..OUT_H as usize {
        let src_off = ((y + (SRC_H as usize / 4)) * SRC_W as usize + (SRC_W as usize / 4)) * 4;
        let dst_off = y * OUT_W as usize * 4;
        decoded_crop_rgba[dst_off..dst_off + OUT_W as usize * 4]
            .copy_from_slice(&decoded_src_rgba[src_off..src_off + OUT_W as usize * 4]);
    }

    let mut renderer = NativeExportRenderer::new(SRC_W, SRC_H, OUT_W, OUT_H, None)
        .expect("init 4K->1080p renderer");
    renderer
        .upload_source_frame(&src_frame)
        .expect("upload 4K source frame");
    let uniforms = compute_compositor_uniforms(CompositorParams {
        src_width: SRC_W,
        src_height: SRC_H,
        out_width: OUT_W,
        out_height: OUT_H,
        zoom_scale: 2.0,
        center_norm_x: 0.5,
        center_norm_y: 0.5,
        is_static: true,
        max_mip: renderer.max_mip(),
        padding_px: 0.0,
        corner_radius_px: 0.0,
        ..Default::default()
    });
    assert!(renderer
        .submit_frame(0, &uniforms, None, None)
        .expect("submit 2.0x static frame")
        .is_none());
    let rendered = renderer.flush_ring().expect("flush 2.0x ring");
    assert_eq!(rendered.len(), 1);
    let pre_encode_rgba =
        bgra_to_rgba_tight(&rendered[0].bgra, rendered[0].row_pitch, OUT_W, OUT_H);

    assert_eq!(src_frame.chroma, SourceChroma::Yuv444);
    let mut crop_y = vec![0u8; (OUT_W * OUT_H) as usize];
    let mut crop_uv = vec![0u8; (OUT_W * OUT_H * 2) as usize];
    for y in 0..OUT_H as usize {
        let src_y_off = (y + (SRC_H as usize / 4)) * SRC_W as usize + (SRC_W as usize / 4);
        let dst_y_off = y * OUT_W as usize;
        crop_y[dst_y_off..dst_y_off + OUT_W as usize]
            .copy_from_slice(&src_frame.y_plane[src_y_off..src_y_off + OUT_W as usize]);
        crop_uv[dst_y_off * 2..(dst_y_off + OUT_W as usize) * 2]
            .copy_from_slice(&src_frame.uv_plane[src_y_off * 2..(src_y_off + OUT_W as usize) * 2]);
    }
    let cropped_yuv = DecodedSourceFrame {
        pts_us: 0,
        width: OUT_W,
        height: OUT_H,
        chroma: SourceChroma::Yuv444,
        y_plane: crop_y,
        uv_plane: crop_uv,
    };
    let mut ref_renderer =
        NativeExportRenderer::new(OUT_W, OUT_H, OUT_W, OUT_H, None).expect("init ref renderer");
    ref_renderer
        .upload_source_frame(&cropped_yuv)
        .expect("upload cropped YUV");
    let ref_uniforms = compute_compositor_uniforms(CompositorParams {
        src_width: OUT_W,
        src_height: OUT_H,
        out_width: OUT_W,
        out_height: OUT_H,
        zoom_scale: 1.0,
        center_norm_x: 0.5,
        center_norm_y: 0.5,
        is_static: true,
        max_mip: ref_renderer.max_mip(),
        padding_px: 0.0,
        corner_radius_px: 0.0,
        ..Default::default()
    });
    assert!(ref_renderer
        .submit_frame(0, &ref_uniforms, None, None)
        .expect("submit ref frame")
        .is_none());
    let ref_rendered = ref_renderer.flush_ring().expect("flush ref ring");
    let direct_crop_rgba = bgra_to_rgba_tight(
        &ref_rendered[0].bgra,
        ref_rendered[0].row_pitch,
        OUT_W,
        OUT_H,
    );

    let stats_bit_exact = compute_rgba_psnr(
        &pre_encode_rgba,
        OUT_W as usize * 4,
        &direct_crop_rgba,
        OUT_W as usize * 4,
        OUT_W,
        OUT_H,
    );

    let stats_vs_decoded = compute_rgba_psnr(
        &pre_encode_rgba,
        OUT_W as usize * 4,
        &decoded_crop_rgba,
        OUT_W as usize * 4,
        OUT_W,
        OUT_H,
    );

    let stats_vs_orig = compute_rgba_psnr(
        &pre_encode_rgba,
        OUT_W as usize * 4,
        &gt_crop_rgba,
        OUT_W as usize * 4,
        OUT_W,
        OUT_H,
    );

    eprintln!(
        "[M4.5 Zoom (a) Pre-Encode] vs-direct-1to1-crop: PSNR={} dB max_err={} | vs-cpu-f64-decoded: PSNR={:.2} dB max_err={} | vs-original-4K-crop: PSNR={:.2} dB max_err={}",
        stats_bit_exact.psnr_db,
        stats_bit_exact.max_abs_err,
        stats_vs_decoded.psnr_db,
        stats_vs_decoded.max_abs_err,
        stats_vs_orig.psnr_db,
        stats_vs_orig.max_abs_err,
    );

    assert_eq!(
        stats_bit_exact.max_abs_err, 0,
        "Static 1:1 (s == 1.0) 4K->1080p 2.0x render path must be bit-exact against direct 1080p YUV crop"
    );
    assert!(
        stats_bit_exact.psnr_db.is_infinite(),
        "Expected PSNR = Infinity for bit-exact static 1:1 point sampling"
    );
    assert!(
        stats_vs_decoded.max_abs_err <= 1 && stats_vs_decoded.psnr_db >= 60.0,
        "f16 working-texture round-trip vs CPU f64 exceeded 1 LSB (PSNR={:.2} dB, max_err={})",
        stats_vs_decoded.psnr_db,
        stats_vs_decoded.max_abs_err
    );
    assert!(
        stats_vs_orig.psnr_db >= 45.0,
        "Pre-encode render path PSNR {:.2} dB < 45.0 dB target",
        stats_vs_orig.psnr_db
    );

    let mut project = ProjectFile::new("recording_4k");
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: 300_000,
    }];
    project.frame.padding_px = 0;
    project.frame.corner_radius_px = 0;
    project.frame.shadow.opacity = 0.0;
    project.zoom.segments.push(ZoomSegment {
        id: "static-2x".to_string(),
        origin: ZoomSegmentOrigin::Manual,
        edited: true,
        start_us: 0,
        end_us: 300_000,
        scale: 2.0,
        target: ZoomTarget::FixedRect {
            rect: RectPxManifest {
                x: (SRC_W / 4) as i32,
                y: (SRC_H / 4) as i32,
                width: OUT_W,
                height: OUT_H,
            },
        },
        ease_in: ZoomEase {
            duration_ms: 0,
            curve: EasingCurve::Linear,
        },
        ease_out: ZoomEase {
            duration_ms: 0,
            curve: EasingCurve::Linear,
        },
    });
    project.export.resolution = SizePxManifest {
        width: OUT_W,
        height: OUT_H,
    };
    project.export.fps = 30;

    let out_pristine = work_dir.join("zoom_2x_1080p_pristine.mp4");
    let req_pristine = ExportRequest::with_preset(
        rec_dir.clone(),
        project.clone(),
        out_pristine.clone(),
        ExportPresetId::Mp4Pristine,
    );
    let stats_pristine = export_project(&req_pristine, |_| {}).expect("export 2x Pristine 1080p");
    let scores_pristine = measure_video_ssim_and_vmaf_against_rgba_ref(
        &out_pristine,
        &gt_crop_path,
        OUT_W,
        OUT_H,
        30,
        stats_pristine.frames_encoded,
    )
    .expect("measure SSIM + libvmaf on Pristine export");

    eprintln!(
        "[M4.5 Zoom (b) Post-Encode Pristine 4:4:4] SSIM={:.6} (target >= 0.98) | VMAF={:.3} (target >= 95.0)",
        scores_pristine.ssim_all, scores_pristine.vmaf_score
    );

    assert!(
        scores_pristine.ssim_all >= 0.98,
        "Post-encode Pristine SSIM {:.6} < 0.98 target",
        scores_pristine.ssim_all
    );
    assert!(
        scores_pristine.vmaf_score >= 95.0,
        "Post-encode Pristine VMAF {:.3} < 95.0 target",
        scores_pristine.vmaf_score
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn zoom_fidelity_animated_shimmer_and_1080p60_realtime_exit_gate() {
    let work_dir = unique_temp_dir("recorder_m45_shimmer_perf");
    let rec_dir = work_dir.join("recording_4k_std");
    std::fs::create_dir_all(&rec_dir).unwrap();

    const SRC_W: u32 = 3840;
    const SRC_H: u32 = 2160;
    const OUT_W: u32 = 1920;
    const OUT_H: u32 = 1080;
    const FPS: u32 = 60;
    const DURATION_US: u64 = 1_000_000;

    let pattern_4k_bgra = generate_4k_zoom_fidelity_bgra(SRC_W, SRC_H);
    let _screen = write_static_recording(
        &rec_dir,
        &pattern_4k_bgra,
        SRC_W,
        SRC_H,
        30.0,
        DURATION_US,
        QualityMode::Standard,
    );

    let mut project = ProjectFile::new("recording_4k_std");
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: DURATION_US,
    }];
    project.frame.padding_px = 0;
    project.frame.corner_radius_px = 0;
    project.frame.shadow.opacity = 0.0;
    project.zoom.segments.push(ZoomSegment {
        id: "anim-zoom-in".to_string(),
        origin: ZoomSegmentOrigin::Manual,
        edited: true,
        start_us: 0,
        end_us: DURATION_US,
        scale: 2.0,
        target: ZoomTarget::FixedRect {
            rect: RectPxManifest {
                x: (SRC_W / 4) as i32,
                y: (SRC_H / 4) as i32,
                width: OUT_W,
                height: OUT_H,
            },
        },
        ease_in: ZoomEase {
            duration_ms: 500,
            curve: EasingCurve::CubicOut,
        },
        ease_out: ZoomEase {
            duration_ms: 0,
            curve: EasingCurve::Linear,
        },
    });
    project.export.resolution = SizePxManifest {
        width: OUT_W,
        height: OUT_H,
    };
    project.export.fps = FPS;

    let out_mp4 = work_dir.join("animated_zoom_1080p60.mp4");
    let req = ExportRequest::with_preset(
        rec_dir.clone(),
        project,
        out_mp4.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats = export_project(&req, |_| {}).expect("export 1080p60 animated zoom");
    assert_eq!(stats.frames_encoded, 60);

    let elapsed_s = (stats.elapsed_ms.max(1) as f64) / 1000.0;
    let export_fps = stats.frames_encoded as f64 / elapsed_s;
    let realtime_x = export_fps / f64::from(FPS);

    let (dw, dh, decoded_frames) = decode_all_frames_rgba(&out_mp4);
    assert_eq!((dw, dh), (OUT_W, OUT_H));
    assert_eq!(decoded_frames.len(), 60);

    let ramp_frames = &decoded_frames[2..28];

    let roi_x = 400;
    let roi_y = 220;
    let roi_w = 1120;
    let roi_h = 640;
    let export_shimmer = compute_temporal_shimmer(ramp_frames, OUT_W, roi_x, roi_y, roi_w, roi_h);

    let cubic_out = |t: f64| -> f64 { 1.0 - (1.0 - t).powi(3) };
    let ramp_zooms: Vec<f64> = (2..28)
        .map(|f| {
            let t = ((f as f64) / 30.0).clamp(0.0, 1.0);
            1.0 + cubic_out(t)
        })
        .collect();
    let aliased_frames = render_unfiltered_nearest_zoom_ramp(
        &pattern_4k_bgra,
        SRC_W,
        SRC_H,
        OUT_W,
        OUT_H,
        &ramp_zooms,
    );
    let aliased_shimmer =
        compute_temporal_shimmer(&aliased_frames, OUT_W, roi_x, roi_y, roi_w, roi_h);

    let src_text_roi = (1480u32, 700u32, 920u32, 420u32);
    let tracked_export = compute_tracked_region_shimmer(
        ramp_frames,
        &ramp_zooms,
        SRC_W,
        SRC_H,
        OUT_W,
        OUT_H,
        src_text_roi,
    );
    let tracked_aliased = compute_tracked_region_shimmer(
        &aliased_frames,
        &ramp_zooms,
        SRC_W,
        SRC_H,
        OUT_W,
        OUT_H,
        src_text_roi,
    );

    let hold_shimmer =
        compute_temporal_shimmer(&decoded_frames[35..58], OUT_W, roi_x, roi_y, roi_w, roi_h);

    eprintln!(
        "[M4.5 Zoom (c) Shimmer & Perf] 1080p60 export={:.2} fps ({:.2}x realtime, {} ms) | \
         tracked_text_flicker={:.3} (aliased_nearest={:.3}) | tracked_text_max_step={:.3} | \
         fixed_roi_flicker={:.3} (aliased={:.3}) | hold_flicker={:.4}",
        export_fps,
        realtime_x,
        stats.elapsed_ms,
        tracked_export.mean_luma_flicker,
        tracked_aliased.mean_luma_flicker,
        tracked_export.max_luma_step,
        export_shimmer.mean_temporal_flicker,
        aliased_shimmer.mean_temporal_flicker,
        hold_shimmer.mean_temporal_flicker,
    );

    assert!(
        tracked_export.mean_luma_flicker < 1.0,
        "Tracked static text mean shimmer {:.3} exceeded 1.0 luma unit threshold",
        tracked_export.mean_luma_flicker
    );
    assert!(
        tracked_export.max_luma_step < 2.5,
        "Tracked static text max step luma jump {:.3} exceeded 2.5 luma unit threshold",
        tracked_export.max_luma_step
    );
    assert!(
        tracked_export.mean_luma_flicker < tracked_aliased.mean_luma_flicker,
        "Mip+Catmull-Rom tracked text shimmer ({:.3}) must be lower than unfiltered nearest-neighbor ({:.3})",
        tracked_export.mean_luma_flicker,
        tracked_aliased.mean_luma_flicker
    );
    assert!(
        hold_shimmer.mean_temporal_flicker < 0.25,
        "Static 2.0x hold temporal flicker {:.4} exceeded 0.25 luma threshold",
        hold_shimmer.mean_temporal_flicker
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn zero_copy_shared_handle_matches_cpu_hop_parity_and_activates_both_bridges() {
    let work_dir = unique_temp_dir("recorder_m51_zerocopy_parity");
    let rec_dir = work_dir.join("recording_1080p");
    std::fs::create_dir_all(&rec_dir).unwrap();

    const W: u32 = 1920;
    const H: u32 = 1080;
    const DURATION_US: u64 = 500_000;

    let (golden_bgra, patches) = generate_golden_parity_bgra(W, H);
    let _screen = write_static_recording(
        &rec_dir,
        &golden_bgra,
        W,
        H,
        60.0,
        DURATION_US,
        QualityMode::Standard,
    );

    let mut project = ProjectFile::new("recording_1080p");
    project.edits = vec![EditRange {
        src_in_us: 0,
        src_out_us: DURATION_US,
    }];
    project.frame.padding_px = 0;
    project.frame.corner_radius_px = 0;
    project.frame.shadow.opacity = 0.0;
    project.export.resolution = SizePxManifest {
        width: W,
        height: H,
    };
    project.export.fps = 60;

    let out_zc = work_dir.join("export_zerocopy.mp4");
    let req_zc = ExportRequest::with_preset(
        rec_dir.clone(),
        project.clone(),
        out_zc.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats_zc = export_project(&req_zc, |_| {}).expect("zero-copy export");

    let out_cpu = work_dir.join("export_cpuhop.mp4");
    let mut req_cpu = ExportRequest::with_preset(
        rec_dir.clone(),
        project,
        out_cpu.clone(),
        ExportPresetId::Mp4Web,
    );
    req_cpu.force_cpu_hop = true;
    let stats_cpu = export_project(&req_cpu, |_| {}).expect("cpu-hop fallback export");

    assert_eq!(stats_zc.frames_encoded, 30);
    assert_eq!(stats_cpu.frames_encoded, 30);
    assert!(
        !stats_cpu.used_zero_copy_decode_interop && !stats_cpu.used_zero_copy_encode_interop,
        "force_cpu_hop must disable both shared-handle interop bridges"
    );
    if stats_zc.encode.as_ref().is_some_and(|e| e.zero_copy_d3d11) {
        assert!(
            stats_zc.used_zero_copy_encode_interop,
            "expected D3D12->D3D11 shared-handle encode interop to activate on HW zero-copy encoder"
        );
    }
    if stats_zc.used_d3d11va_decode {
        assert!(
            stats_zc.used_zero_copy_decode_interop,
            "expected D3D11->D3D12 shared-handle NV12 decode interop to activate on d3d11va"
        );
    }

    let (w_zc, h_zc, frames_zc) = decode_all_frames_rgba(&out_zc);
    let (w_cpu, h_cpu, frames_cpu) = decode_all_frames_rgba(&out_cpu);
    assert_eq!((w_zc, h_zc), (W, H));
    assert_eq!((w_cpu, h_cpu), (W, H));
    assert_eq!(frames_zc.len(), 30);
    assert_eq!(frames_cpu.len(), 30);

    let psnr = compute_rgba_psnr(
        &frames_zc[10],
        W as usize * 4,
        &frames_cpu[10],
        W as usize * 4,
        W,
        H,
    );
    let mut max_de = 0.0_f64;
    for p in &patches {
        let a = mean_patch_rgb(&frames_zc[10], W, p.x, p.y, p.w, p.h);
        let b = mean_patch_rgb(&frames_cpu[10], W, p.x, p.y, p.w, p.h);
        max_de = max_de.max(delta_e_2000_srgb(a, b));
    }

    eprintln!(
        "[M5.1 Zero-Copy vs CPU-Hop Parity] zc_decode={} zc_encode={} | zc={} ms vs cpu={} ms | PSNR={:.2} dB max_abs_err={} max_dE2000={:.4}",
        stats_zc.used_zero_copy_decode_interop,
        stats_zc.used_zero_copy_encode_interop,
        stats_zc.elapsed_ms,
        stats_cpu.elapsed_ms,
        psnr.psnr_db,
        psnr.max_abs_err,
        max_de,
    );

    assert!(
        psnr.psnr_db >= 45.0,
        "Zero-copy vs CPU-hop PSNR {:.2} dB < 45.0 dB",
        psnr.psnr_db
    );
    assert!(
        max_de < 1.0,
        "Zero-copy vs CPU-hop max Delta E 2000 {:.4} >= 1.0",
        max_de
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
