#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("m5_1_perf_profile is Windows-only");
}

#[cfg(target_os = "windows")]
fn main() {
    use encode::{
        create_video_d3d11_device, find_dxgi_adapter, EncodeConfig, EncoderBackend,
        FfmpegVideoEncoder, VideoEncoder,
    };
    use export::{
        export_project, generate_4k_zoom_fidelity_bgra, generate_golden_parity_bgra,
        resample_pcm_drift_compensated, ExportPresetId, ExportRequest, EXPORT_AUDIO_SAMPLE_RATE,
    };
    use motion_core::{
        bake_camera_tracks_into, bake_cursor_motion, CameraZoomOrigin, CameraZoomSegment,
        CameraZoomTarget, CursorBakeConfig, EasingCurve as MotionEasingCurve, ZoomEaseSpec,
    };
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use telemetry_format::{
        EasingCurve, EditRange, ProjectFile, RecordingManifest, RecordingSegment, RectPxManifest,
        SizePxManifest, VideoTrackMetadata, ZoomEase, ZoomSegment, ZoomSegmentOrigin, ZoomTarget,
    };
    use telemetry_win::{qpc_freq, qpc_now, InputRecorder, InputRecorderConfig, WinInputRecorder};
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    fn filetime_to_100ns(ft: FILETIME) -> u64 {
        (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
    }

    fn process_cpu_time_100ns() -> u64 {
        let mut create = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            let _ = GetProcessTimes(
                GetCurrentProcess(),
                &mut create,
                &mut exit,
                &mut kernel,
                &mut user,
            );
        }
        filetime_to_100ns(kernel) + filetime_to_100ns(user)
    }

    fn process_memory_mb() -> (f64, f64) {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb);
        }
        let ws = pmc.WorkingSetSize as f64 / (1024.0 * 1024.0);
        let peak = pmc.PeakWorkingSetSize as f64 / (1024.0 * 1024.0);
        (ws, peak)
    }

    fn write_recording_clip(
        rec_dir: &Path,
        bgra: &[u8],
        width: u32,
        height: u32,
        fps: u32,
        duration_us: u64,
    ) {
        std::fs::create_dir_all(rec_dir).expect("create rec_dir");
        let screen_path = rec_dir.join("screen.mp4");
        let cfg = EncodeConfig::standard(width, height, f64::from(fps), screen_path);
        let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open clip encoder");
        let frame_step_us = 1_000_000u64 / u64::from(fps.max(1));
        let num_frames = (duration_us / frame_step_us).max(2);
        for i in 0..num_frames {
            enc.encode_bgra_bytes(bgra, width * 4, i * frame_step_us)
                .expect("encode clip frame");
        }
        let stats = enc.finish().expect("finish clip");

        let mut manifest = RecordingManifest::new(10_000_000, 0);
        manifest.segments = vec![RecordingSegment {
            start_us: 0,
            end_us: duration_us,
        }];
        manifest.video = Some(VideoTrackMetadata {
            file: "screen.mp4".to_string(),
            codec: stats.codec.as_str().to_string(),
            chroma: stats.chroma.as_str().to_string(),
            width,
            height,
            fps_cap: Some(f64::from(fps)),
            vfr: true,
            color_space: "bt709-limited".to_string(),
            dropped_frames: 0,
            encoder_telemetry: None,
        });
        manifest
            .write_to_file(&rec_dir.join("recording.json"))
            .expect("write manifest");
    }

    let work_dir = std::env::temp_dir().join(format!("recorder_m51_perf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).expect("create work_dir");

    println!("=== Recorder M5.1 Release-Mode Performance Profile (Architecture §10) ===");
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1) as f64;
    println!("Logical CPUs: {:.0}", logical_cores);

    {
        const REC_W: u32 = 2560;
        const REC_H: u32 = 1440;
        const REC_FPS: u32 = 144;
        const REC_SECS: u64 = 5;
        const TOTAL_FRAMES: u64 = REC_SECS * REC_FPS as u64;

        let adapter = find_dxgi_adapter(None, Some(encode::GpuVendor::Nvidia))
            .or_else(|| find_dxgi_adapter(None, None));
        let (d3d_dev, d3d_ctx) =
            create_video_d3d11_device(adapter.as_ref()).expect("create D3D11 device");

        let (pattern_bgra, _) = generate_golden_parity_bgra(REC_W, REC_H);
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: REC_W,
            Height: REC_H,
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
        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pattern_bgra.as_ptr().cast(),
            SysMemPitch: REC_W * 4,
            SysMemSlicePitch: 0,
        };
        let mut src_tex = None;
        unsafe {
            d3d_dev
                .CreateTexture2D(&tex_desc, Some(&init_data), Some(&mut src_tex))
                .expect("create 1440p source D3D11 texture");
        }
        let src_tex = src_tex.unwrap();
        drop(pattern_bgra);

        let rec_mp4 = work_dir.join("rec_1440p144.mp4");
        let rec_tel = work_dir.join("rec_1440p144_telemetry.bin");
        let mut cfg = EncodeConfig::standard(REC_W, REC_H, f64::from(REC_FPS), rec_mp4.clone());
        cfg.preferred_backend = Some(EncoderBackend::HevcNvenc);
        let mut enc = FfmpegVideoEncoder::open(cfg, Some((d3d_dev, d3d_ctx)))
            .expect("open 1440p144 hevc_nvenc");
        let mut tel = WinInputRecorder::new(InputRecorderConfig::new(
            &rec_tel,
            qpc_freq(),
            qpc_now().max(0) as u64,
        ));
        tel.start().expect("start WinInputRecorder");

        for i in 0..5u64 {
            enc.encode_frame(&src_tex, i * 6_944)
                .expect("warmup encode_frame");
        }

        let cpu_before = process_cpu_time_100ns();
        let t0 = Instant::now();
        for f in 0..TOTAL_FRAMES {
            let pts_us = (f + 5) * 1_000_000 / u64::from(REC_FPS);
            enc.encode_frame(&src_tex, pts_us)
                .expect("paced encode_frame");
            let target = Duration::from_micros((f + 1) * 1_000_000 / u64::from(REC_FPS));
            while t0.elapsed() < target {
                let rem = target.saturating_sub(t0.elapsed());
                if rem > Duration::from_millis(2) {
                    std::thread::sleep(Duration::from_millis(1));
                } else {
                    std::hint::spin_loop();
                }
            }
        }
        let wall_s = t0.elapsed().as_secs_f64();
        let cpu_after = process_cpu_time_100ns();
        let (ws_mb, peak_mb) = process_memory_mb();
        let stats = enc.finish().expect("finish 1440p144");
        let _ = tel.stop();
        let _ = std::fs::remove_file(&rec_mp4);
        let _ = std::fs::remove_file(&rec_tel);

        let cpu_s = (cpu_after.saturating_sub(cpu_before)) as f64 / 10_000_000.0;
        let cpu_pct = (cpu_s / (wall_s * logical_cores)) * 100.0;
        println!(
            "\n[Budget 1 & 2] Recording 1440p@144 ({}, zero_copy={}):\n  delivered={:.1} fps | wall={:.2}s | CPU={:.2}% (target < 5.0%) | RAM ws={:.1} MB peak={:.1} MB (target < 250 MB) | {}",
            stats.backend,
            stats.zero_copy_d3d11,
            TOTAL_FRAMES as f64 / wall_s,
            wall_s,
            cpu_pct,
            ws_mb,
            peak_mb,
            if cpu_pct < 5.0 && peak_mb < 250.0 {
                "PASS"
            } else {
                "CHECK"
            }
        );
    }

    {
        let cfg = CursorBakeConfig::default();
        let run_bake = |minutes: usize| -> f64 {
            let duration_ms = minutes * 60_000;
            let num_events = minutes * 60 * 120;
            let move_t: Vec<u64> = (0..num_events)
                .map(|i| (i as u64) * 1_000_000 / 120)
                .collect();
            let move_x: Vec<f32> = (0..num_events)
                .map(|i| 200.0 + ((i as f32) * 0.7).sin() * 600.0 + 600.0)
                .collect();
            let move_y: Vec<f32> = (0..num_events)
                .map(|i| 200.0 + ((i as f32) * 0.5).cos() * 300.0 + 300.0)
                .collect();
            let click_t: Vec<u64> = (0..minutes * 6)
                .map(|i| ((i as u64) * 10 + 3) * 1_000_000)
                .collect();
            let click_x: Vec<f32> = vec![960.0; click_t.len()];
            let click_y: Vec<f32> = vec![540.0; click_t.len()];
            let segs: Vec<CameraZoomSegment> = click_t
                .iter()
                .enumerate()
                .map(|(i, &t)| CameraZoomSegment {
                    id: format!("auto-{i}"),
                    origin: CameraZoomOrigin::Auto,
                    edited: false,
                    start_us: t,
                    end_us: t + 2_500_000,
                    scale: 1.8,
                    target: CameraZoomTarget::FollowCursor { dead_zone_px: 48.0 },
                    ease_in: ZoomEaseSpec {
                        duration_ms: 280,
                        curve: MotionEasingCurve::CubicOut,
                    },
                    ease_out: ZoomEaseSpec {
                        duration_ms: 360,
                        curve: MotionEasingCurve::CubicOut,
                    },
                })
                .collect();

            for _ in 0..2 {
                let mut tr = bake_cursor_motion(
                    &move_t,
                    &move_x,
                    &move_y,
                    &[],
                    &[],
                    &click_t,
                    &click_x,
                    &click_y,
                    duration_ms,
                    cfg,
                );
                bake_camera_tracks_into(
                    &tr.cursor_x,
                    &tr.cursor_y,
                    &segs,
                    2560.0,
                    1440.0,
                    10.0,
                    &mut tr.cam_cx,
                    &mut tr.cam_cy,
                    &mut tr.cam_zoom,
                );
                std::hint::black_box(&tr);
            }
            let mut times = Vec::with_capacity(9);
            for _ in 0..9 {
                let t0 = Instant::now();
                let mut tr = bake_cursor_motion(
                    &move_t,
                    &move_x,
                    &move_y,
                    &[],
                    &[],
                    &click_t,
                    &click_x,
                    &click_y,
                    duration_ms,
                    cfg,
                );
                bake_camera_tracks_into(
                    &tr.cursor_x,
                    &tr.cursor_y,
                    &segs,
                    2560.0,
                    1440.0,
                    10.0,
                    &mut tr.cam_cx,
                    &mut tr.cam_cy,
                    &mut tr.cam_zoom,
                );
                std::hint::black_box(&tr);
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(|a, b| a.total_cmp(b));
            times[times.len() / 2]
        };

        let ms_1m = run_bake(1);
        let ms_10m = run_bake(10);
        println!(
            "\n[Budget 6] motion-core 1 kHz Native Rebake (cursor + camera):\n  1-min (60k samples):  {:.3} ms median (target < 16.0 ms -> {})\n  10-min (600k samples): {:.3} ms median ({:.3} ms/min)",
            ms_1m,
            if ms_1m < 16.0 { "PASS" } else { "FAIL" },
            ms_10m,
            ms_10m / 10.0
        );
    }

    println!("\n[Budget 7] Export Throughput (Zero-Copy Shared NT-Handle vs CPU-Hop Fallback):");

    struct ExportCase {
        name: &'static str,
        src_w: u32,
        src_h: u32,
        src_fps: u32,
        out_w: u32,
        out_h: u32,
        out_fps: u32,
        duration_us: u64,
        preset: ExportPresetId,
        animated_zoom: bool,
    }

    let cases = [
        ExportCase {
            name: "1080p60 -> 1080p60 (Mp4Web H.264, 5s=300f)",
            src_w: 1920,
            src_h: 1080,
            src_fps: 60,
            out_w: 1920,
            out_h: 1080,
            out_fps: 60,
            duration_us: 5_000_000,
            preset: ExportPresetId::Mp4Web,
            animated_zoom: false,
        },
        ExportCase {
            name: "1080p60 -> 1080p60 (Mp4High HEVC, 5s=300f)",
            src_w: 1920,
            src_h: 1080,
            src_fps: 60,
            out_w: 1920,
            out_h: 1080,
            out_fps: 60,
            duration_us: 5_000_000,
            preset: ExportPresetId::Mp4High,
            animated_zoom: false,
        },
        ExportCase {
            name: "1440p60 -> 1080p60 (Mp4Web H.264, 5s=300f)",
            src_w: 2560,
            src_h: 1440,
            src_fps: 60,
            out_w: 1920,
            out_h: 1080,
            out_fps: 60,
            duration_us: 5_000_000,
            preset: ExportPresetId::Mp4Web,
            animated_zoom: false,
        },
        ExportCase {
            name: "4K30 -> 1080p60 Animated 2x Zoom (Mp4Web, 5s=300f)",
            src_w: 3840,
            src_h: 2160,
            src_fps: 30,
            out_w: 1920,
            out_h: 1080,
            out_fps: 60,
            duration_us: 5_000_000,
            preset: ExportPresetId::Mp4Web,
            animated_zoom: true,
        },
    ];

    let mut prepared_clips: std::collections::HashMap<(u32, u32, u32), PathBuf> =
        std::collections::HashMap::new();

    for (idx, c) in cases.iter().enumerate() {
        let key = (c.src_w, c.src_h, c.src_fps);
        let rec_dir = prepared_clips
            .entry(key)
            .or_insert_with(|| {
                let dir = work_dir.join(format!("clip_{}x{}_{}", c.src_w, c.src_h, c.src_fps));
                let bgra = if c.src_w >= 3840 {
                    generate_4k_zoom_fidelity_bgra(c.src_w, c.src_h)
                } else {
                    generate_golden_parity_bgra(c.src_w, c.src_h).0
                };
                write_recording_clip(&dir, &bgra, c.src_w, c.src_h, c.src_fps, c.duration_us);
                dir
            })
            .clone();

        let mut project = ProjectFile::new("bench");
        project.edits = vec![EditRange {
            src_in_us: 0,
            src_out_us: c.duration_us,
        }];
        project.frame.padding_px = 0;
        project.frame.corner_radius_px = 0;
        project.frame.shadow.opacity = 0.0;
        project.export.resolution = SizePxManifest {
            width: c.out_w,
            height: c.out_h,
        };
        project.export.fps = c.out_fps;
        if c.animated_zoom {
            project.zoom.segments.push(ZoomSegment {
                id: "zoom-2x".to_string(),
                origin: ZoomSegmentOrigin::Manual,
                edited: true,
                start_us: 0,
                end_us: c.duration_us,
                scale: 2.0,
                target: ZoomTarget::FixedRect {
                    rect: RectPxManifest {
                        x: (c.src_w / 4) as i32,
                        y: (c.src_h / 4) as i32,
                        width: c.out_w,
                        height: c.out_h,
                    },
                },
                ease_in: ZoomEase {
                    duration_ms: 800,
                    curve: EasingCurve::CubicOut,
                },
                ease_out: ZoomEase {
                    duration_ms: 600,
                    curve: EasingCurve::CubicOut,
                },
            });
        }

        let run_one = |force_cpu_hop: bool, tag: &str| {
            let out_path = work_dir.join(format!("out_{idx}_{tag}.mp4"));
            let mut req = ExportRequest::with_preset(
                rec_dir.clone(),
                project.clone(),
                out_path.clone(),
                c.preset,
            );
            req.force_cpu_hop = force_cpu_hop;
            let mut first_frame_ms: Option<u64> = None;
            let stats = export_project(&req, |prog| {
                if first_frame_ms.is_none() && prog.frames_rendered >= 1 {
                    first_frame_ms = Some(prog.elapsed_ms);
                }
            })
            .expect("export_project bench");
            let _ = std::fs::remove_file(&out_path);
            let e2e_s = (stats.elapsed_ms.max(1) as f64) / 1000.0;
            let e2e_fps = stats.frames_encoded as f64 / e2e_s;
            let steady_ms = stats
                .elapsed_ms
                .saturating_sub(first_frame_ms.unwrap_or(0))
                .max(1);
            let steady_fps = stats.frames_encoded as f64 / (steady_ms as f64 / 1000.0);
            (stats, e2e_fps, steady_fps)
        };

        let (zc, zc_e2e_fps, zc_steady_fps) = run_one(false, "zc");
        let (cpu, cpu_e2e_fps, cpu_steady_fps) = run_one(true, "cpu");
        let speedup = zc_e2e_fps / cpu_e2e_fps.max(0.001);
        println!(
            "  {}\n    Zero-Copy (dec={}, enc={}): {:.1} fps ({:.2}x RT e2e, {:.1} fps steady, {} ms)\n    CPU-Hop   (dec={}, enc={}): {:.1} fps ({:.2}x RT e2e, {:.1} fps steady, {} ms)\n    Speedup: {:.2}x | Target >= 1.0x RT: {}",
            c.name,
            zc.used_zero_copy_decode_interop,
            zc.used_zero_copy_encode_interop,
            zc_e2e_fps,
            zc_e2e_fps / f64::from(c.out_fps),
            zc_steady_fps,
            zc.elapsed_ms,
            cpu.used_zero_copy_decode_interop,
            cpu.used_zero_copy_encode_interop,
            cpu_e2e_fps,
            cpu_e2e_fps / f64::from(c.out_fps),
            cpu_steady_fps,
            cpu.elapsed_ms,
            speedup,
            if zc_e2e_fps >= f64::from(c.out_fps) {
                "PASS"
            } else {
                "BELOW 1.0x"
            }
        );
    }

    {
        const CHUNK_SECS: usize = 10;
        const CHUNKS: usize = 360;
        const DRIFT_PPM: f64 = 120.0;
        let nominal_chunk_frames = CHUNK_SECS * EXPORT_AUDIO_SAMPLE_RATE as usize;

        let skewed_chunk_frames =
            ((nominal_chunk_frames as f64) * (1.0 + DRIFT_PPM / 1_000_000.0)).round() as usize;
        let chunk_stereo = vec![0.05_f32; skewed_chunk_frames * 2];

        let mut total_out_frames = 0usize;
        let t0 = Instant::now();
        for _ in 0..CHUNKS {
            let resampled = resample_pcm_drift_compensated(
                &chunk_stereo,
                2,
                EXPORT_AUDIO_SAMPLE_RATE,
                EXPORT_AUDIO_SAMPLE_RATE,
                DRIFT_PPM,
            );
            total_out_frames += resampled.len() / 2;
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let expected_60m_frames = CHUNKS * nominal_chunk_frames;
        let residual_frames = (total_out_frames as i64 - expected_60m_frames as i64).abs();
        let residual_ms = (residual_frames as f64) * 1000.0 / f64::from(EXPORT_AUDIO_SAMPLE_RATE);
        println!(
            "\n[Budget 8] 60-Minute A/V Sync Drift Compensation (+120 ppm = 432 ms raw skew):\n  expected={} samples | resampled={} samples | residual={} samples ({:.3} ms, target < 16.67 ms @ 60fps / 6.94 ms @ 144fps) | processed in {:.1} ms -> {}",
            expected_60m_frames,
            total_out_frames,
            residual_frames,
            residual_ms,
            elapsed_ms,
            if residual_ms < 6.94 { "PASS" } else { "FAIL" }
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}
