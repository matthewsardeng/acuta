#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("m5_2_soak_matrix is Windows-only");
}

#[cfg(target_os = "windows")]
fn main() {
    use capture_win::{
        enumerate_audio_devices, enumerate_displays, windows_build_number, AudioCaptureKind,
    };
    use encode::{
        create_video_d3d11_device, enumerate_hardware_adapters, find_dxgi_adapter,
        probe_or_load_profile, AudioEncodeConfig, AudioEncoder, EncodeConfig, FfmpegOpusEncoder,
        FfmpegVideoEncoder, ProbeOptions, VideoEncoder,
    };
    use export::{resample_pcm_drift_compensated, EXPORT_AUDIO_SAMPLE_RATE};
    use std::fs::File;
    use std::io::{BufReader, BufWriter};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};
    use telemetry_format::{TelemetryPayload, TelemetryReader, TelemetryWriter};
    use telemetry_win::{qpc_freq, qpc_now};
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Graphics::Direct3D11::{
        ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
        D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetThreadDesktop(dw_thread_id: u32) -> *mut std::ffi::c_void;
        fn GetUserObjectInformationW(
            h_obj: *mut std::ffi::c_void,
            n_index: i32,
            pv_info: *mut std::ffi::c_void,
            n_length: u32,
            lpn_length_needed: *mut u32,
        ) -> i32;
    }

    fn block_on<F: std::future::Future>(mut fut: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        unsafe fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        unsafe fn wake(_: *const ()) {}
        unsafe fn wake_by_ref(_: *const ()) {}
        unsafe fn drop_waker(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake_by_ref, drop_waker);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut fut = unsafe { std::pin::Pin::new_unchecked(&mut fut) };
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(val) => return val,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn current_desktop_name() -> String {
        const UOI_NAME: i32 = 2;
        unsafe {
            let hdesk = GetThreadDesktop(GetCurrentThreadId());
            if hdesk.is_null() {
                return String::new();
            }
            let mut buf = [0u16; 128];
            let mut needed = 0u32;
            let ok = GetUserObjectInformationW(
                hdesk,
                UOI_NAME,
                buf.as_mut_ptr().cast(),
                (buf.len() * std::mem::size_of::<u16>()) as u32,
                &mut needed,
            );
            if ok == 0 {
                return String::new();
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        }
    }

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

    fn process_memory_mb() -> (f64, f64, f64) {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb);
        }
        let mib = 1024.0 * 1024.0;
        (
            pmc.WorkingSetSize as f64 / mib,
            pmc.PeakWorkingSetSize as f64 / mib,
            pmc.PagefileUsage as f64 / mib,
        )
    }

    fn make_solid_bgra_texture(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        width: u32,
        height: u32,
        b: u8,
        g: u8,
        r: u8,
    ) -> ID3D11Texture2D {
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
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
            pSysMem: bgra.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)) }
            .expect("CreateTexture2D");
        tex.expect("texture")
    }

    fn ffprobe_duration_and_packets(path: &Path, stream_sel: &str) -> (String, f64, u64) {
        let out = Command::new("ffprobe")
            .args([
                "-hide_banner",
                "-v",
                "error",
                "-select_streams",
                stream_sel,
                "-show_entries",
                "stream=codec_name,nb_read_packets:format=duration",
                "-count_packets",
                "-of",
                "default=noprint_wrappers=1",
            ])
            .arg(path)
            .output()
            .expect("ffprobe must be on PATH");
        assert!(
            out.status.success(),
            "ffprobe failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let txt = String::from_utf8_lossy(&out.stdout);
        let mut codec = String::new();
        let mut dur = 0.0f64;
        let mut pkts = 0u64;
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "codec_name" => codec = v.trim().to_string(),
                    "duration" => dur = v.trim().parse().unwrap_or(0.0),
                    "nb_read_packets" => pkts = v.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        (codec, dur, pkts)
    }

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    println!("=== M5.2 Compatibility Matrix Probe ===");
    let os_build = windows_build_number();
    let desktop = current_desktop_name();
    println!(
        "OS Build: {os_build} (Win10_2004+={}, Win11_22000+={}) | Desktop: \"{desktop}\"",
        os_build >= 19041,
        os_build >= 22000
    );

    let displays = enumerate_displays().expect("enumerate_displays");
    println!("Displays ({}):", displays.len());
    for d in &displays {
        println!(
            "  {} | {}x{} @ ({},{}) | dpi={} ({:.2}x) | {} Hz ({}/{}) | luid=({:#x},{:#x})",
            d.id,
            d.bounds_px.width,
            d.bounds_px.height,
            d.bounds_px.x,
            d.bounds_px.y,
            d.dpi,
            d.dpi_scale,
            d.refresh_hz,
            d.refresh_hz.num,
            d.refresh_hz.den,
            d.adapter_luid.0,
            d.adapter_luid.1
        );
    }

    let loopback_devs =
        enumerate_audio_devices(AudioCaptureKind::SystemLoopback).unwrap_or_default();
    let mic_devs = enumerate_audio_devices(AudioCaptureKind::Microphone).unwrap_or_default();
    println!(
        "Audio Devices: {} total (loopback/render={}, mic/capture={})",
        loopback_devs.len() + mic_devs.len(),
        loopback_devs.len(),
        mic_devs.len()
    );

    let adapters = enumerate_hardware_adapters();
    println!("DXGI Hardware Adapters ({}):", adapters.len());
    for a in &adapters {
        println!(
            "  {:?} | {:04x}:{:04x} | drv={} | luid=({:#x},{:#x}) | {}",
            a.vendor, a.vendor_id, a.device_id, a.driver_version, a.luid.0, a.luid.1, a.name
        );
    }

    let tmp_dir =
        TempDir(std::env::temp_dir().join(format!("recorder_m5_2_{}", std::process::id())));
    std::fs::create_dir_all(&tmp_dir.0).expect("create temp dir");

    let probe_cache = tmp_dir.0.join("probe_matrix.json");
    let profile = probe_or_load_profile(
        &probe_cache,
        ProbeOptions {
            stop_after_first_hw_standard: false,
            ..ProbeOptions::default()
        },
    )
    .expect("probe_or_load_profile");
    println!("FFmpeg: {}", profile.ffmpeg_version);
    println!("Hardware Fingerprint: {}", profile.hardware_fingerprint);
    println!("Encoder Matrix (Standard 4:2:0):");
    for r in &profile.standard_results {
        println!(
            "  {:?} ({:?}) -> avail={} zero_copy={} fps={:.1} err={:?}",
            r.backend, r.codec, r.available, r.zero_copy_d3d11, r.measured_fps, r.error
        );
    }
    println!("Encoder Matrix (Pristine 4:4:4):");
    for r in &profile.pristine_results {
        println!(
            "  {:?} ({:?}) -> avail={} zero_copy={} fps={:.1} err={:?}",
            r.backend, r.codec, r.available, r.zero_copy_d3d11, r.measured_fps, r.error
        );
    }

    let wgpu_instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let dx12_adapters = block_on(wgpu_instance.enumerate_adapters(wgpu::Backends::DX12));
    println!("wgpu DX12 Adapters ({}):", dx12_adapters.len());
    for ad in &dx12_adapters {
        let info = ad.get_info();
        let nv12 = ad.features().contains(wgpu::Features::TEXTURE_FORMAT_NV12);
        println!(
            "  \"{}\" | {:04x}:{:04x} | {:?} | TEXTURE_FORMAT_NV12={}",
            info.name, info.vendor, info.device, info.device_type, nv12
        );
    }

    println!("\n=== M5.2 60-Minute Continuous Recording Soak (3,600.0 s) ===");
    let width = 1920u32;
    let height = 1080u32;
    let fps = 30u32;
    let total_secs = 3_600u64;
    let total_frames = total_secs * u64::from(fps);
    let frame_step_us = 1_000_000u64 / u64::from(fps);

    let screen_path = tmp_dir.0.join("screen.mp4");
    let opus_path = tmp_dir.0.join("system.opus");
    let ctlm_path = tmp_dir.0.join("telemetry.ctlm");

    let adapter = find_dxgi_adapter(None, None).expect("find_dxgi_adapter");
    let (d3d_device, d3d_ctx) = create_video_d3d11_device(Some(&adapter)).expect("d3d11 device");
    let tex_base = make_solid_bgra_texture(&d3d_device, width, height, 24, 32, 48);
    let tex_clapper = make_solid_bgra_texture(&d3d_device, width, height, 240, 240, 240);

    let mut video_enc = FfmpegVideoEncoder::open(
        EncodeConfig::standard(width, height, f64::from(fps), screen_path.clone()),
        Some((d3d_device, d3d_ctx)),
    )
    .expect("open video encoder");
    let mut audio_enc =
        FfmpegOpusEncoder::new(AudioEncodeConfig::stereo(48_000, 2, opus_path.clone()))
            .expect("open opus encoder");

    let t0_qpc = qpc_now().max(0) as u64;
    let mut ctlm_writer = TelemetryWriter::create(
        BufWriter::with_capacity(64 * 1024, File::create(&ctlm_path).expect("create ctlm")),
        qpc_freq(),
        t0_qpc,
    )
    .expect("create TelemetryWriter");

    let mut silence_pkt = vec![0.0f32; 960 * 2];
    let mut clapper_pkt = vec![0.0f32; 960 * 2];
    for (i, lr) in clapper_pkt.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let s = (2.0 * std::f32::consts::PI * 1000.0 * (i as f32 / 48_000.0)).sin() * 0.25;
        lr[0] = s;
        lr[1] = s;
    }

    let soak_start = Instant::now();
    let mut prev_wall = soak_start;
    let mut prev_cpu = process_cpu_time_100ns();
    let (ws0, _, priv0) = process_memory_mb();
    println!("  t=00m | WS={ws0:.2} MB | Private={priv0:.2} MB | baseline");

    let mut ws_5m = 0.0f64;
    let mut priv_5m = 0.0f64;
    let mut ws_60m = 0.0f64;
    let mut priv_60m = 0.0f64;
    let mut peak_ws_seen = ws0;

    let mut total_audio_packets = 0u64;
    let mut move_t_us = 0u64;

    for sec in 0..total_secs {
        let is_clapper_sec = sec == 0 || sec == 1800 || sec == 3599;

        for f in 0..u64::from(fps) {
            let frame_idx = sec * u64::from(fps) + f;
            let pts_us = frame_idx * frame_step_us;
            let tex = if is_clapper_sec && f < 2 {
                &tex_clapper
            } else {
                &tex_base
            };
            video_enc.encode_frame(tex, pts_us).expect("encode_frame");
        }

        for p in 0..50u64 {
            let pkt = if is_clapper_sec && p < 2 {
                &clapper_pkt
            } else {
                &silence_pkt
            };
            audio_enc
                .encode_interleaved_f32(pkt)
                .expect("encode_interleaved_f32");
            total_audio_packets += 1;
        }

        silence_pkt[0] = 0.0;

        for ms in 0..1_000u64 {
            let x = ((sec * 17 + ms) % 1920) as i32;
            let y = ((sec * 13 + ms) % 1080) as i32;
            ctlm_writer
                .write_record(move_t_us, &TelemetryPayload::Move { x, y })
                .expect("write Move");
            move_t_us += 1_000;
        }
        ctlm_writer
            .write_heartbeat((sec + 1) * 1_000_000, sec as u32)
            .expect("write Heartbeat");

        if (sec + 1) % 300 == 0 {
            let now = Instant::now();
            let cpu_now = process_cpu_time_100ns();
            let wall_dt_100ns = now.duration_since(prev_wall).as_nanos() as f64 / 100.0;
            let cpu_pct = if wall_dt_100ns > 0.0 {
                (cpu_now.saturating_sub(prev_cpu) as f64 / wall_dt_100ns) * 100.0
            } else {
                0.0
            };
            prev_wall = now;
            prev_cpu = cpu_now;

            let (ws, peak_ws, priv_mb) = process_memory_mb();
            peak_ws_seen = peak_ws_seen.max(peak_ws);
            let mins = (sec + 1) / 60;
            if mins == 5 {
                ws_5m = ws;
                priv_5m = priv_mb;
            }
            if mins == 60 {
                ws_60m = ws;
                priv_60m = priv_mb;
            }
            println!(
                "  t={mins:02}m | WS={ws:.2} MB | Private={priv_mb:.2} MB | PeakWS={peak_ws:.2} MB | CPU={cpu_pct:.1}% | wall={:.1}s",
                now.duration_since(soak_start).as_secs_f64()
            );
        }
    }

    let video_stats = video_enc.finish().expect("finish video");
    let audio_stats = audio_enc.finish().expect("finish audio");
    ctlm_writer.flush().expect("flush ctlm");
    drop(ctlm_writer);
    let soak_wall = soak_start.elapsed();

    let ws_drift_mb = ws_60m - ws_5m;
    let priv_drift_mb = priv_60m - priv_5m;
    println!(
        "Soak Encode Complete: wall={:.2}s ({:.2}x RT) | video_frames={} | audio_pkts={} ({} 48k frames) | WS_5m->60m={ws_drift_mb:+.2} MB | Priv_5m->60m={priv_drift_mb:+.2} MB | PeakWS={peak_ws_seen:.2} MB",
        soak_wall.as_secs_f64(),
        total_secs as f64 / soak_wall.as_secs_f64(),
        video_stats.frames_encoded,
        total_audio_packets,
        audio_stats.output_frames_48k
    );

    assert_eq!(video_stats.frames_encoded, total_frames);
    assert!(
        priv_drift_mb.abs() < 16.0,
        "possible memory leak: Private bytes drifted {priv_drift_mb:+.2} MB from 5m to 60m"
    );

    let (v_codec, v_dur, v_pkts) = ffprobe_duration_and_packets(&screen_path, "v:0");
    let (a_codec, a_dur, a_pkts) = ffprobe_duration_and_packets(&opus_path, "a:0");
    println!(
        "ffprobe: video=({v_codec}, dur={v_dur:.3}s, pkts={v_pkts}) | audio=({a_codec}, dur={a_dur:.3}s, pkts={a_pkts})"
    );
    assert_eq!(v_pkts, total_frames);
    assert!(
        (v_dur - 3600.0).abs() < 0.25,
        "unexpected video dur {v_dur}"
    );
    assert!(
        (a_dur - 3600.0).abs() < 0.25,
        "unexpected audio dur {a_dur}"
    );

    let mut reader =
        TelemetryReader::open(BufReader::new(File::open(&ctlm_path).expect("open ctlm")))
            .expect("open TelemetryReader");
    let mut moves_read = 0u64;
    let mut heartbeats_read = 0u64;
    while let Some(rec) = reader.next_record().expect("read record") {
        match rec.payload {
            TelemetryPayload::Move { .. } => moves_read += 1,
            TelemetryPayload::Heartbeat { .. } => heartbeats_read += 1,
            _ => {}
        }
    }
    println!("CTLM Verify: moves={moves_read} (expected 3600000), heartbeats={heartbeats_read} (expected 3600)");
    assert_eq!(moves_read, 3_600_000);
    assert_eq!(heartbeats_read, 3_600);

    let raw_60m_frames =
        ((3_600.0 * f64::from(EXPORT_AUDIO_SAMPLE_RATE)) * 1.000_120).round() as usize;
    let expected_60m_frames = 3_600usize * EXPORT_AUDIO_SAMPLE_RATE as usize;
    let raw_mono = vec![0.0f32; raw_60m_frames];
    let resampled = resample_pcm_drift_compensated(
        &raw_mono,
        1,
        EXPORT_AUDIO_SAMPLE_RATE,
        EXPORT_AUDIO_SAMPLE_RATE,
        120.0,
    );
    let residual_ms = ((resampled.len() as f64 - expected_60m_frames as f64)
        / f64::from(EXPORT_AUDIO_SAMPLE_RATE))
        * 1000.0;
    println!(
        "60-min +120 ppm A/V Drift Check: raw_skew=+432.000 ms -> compensated residual={residual_ms:.4} ms (< 16.67 ms budget)"
    );
    assert!(residual_ms.abs() < 16.67);

    let _ = Duration::from_secs(0);
    println!("\nALL M5.2 SOAK & MATRIX CHECKS PASSED!");
}
