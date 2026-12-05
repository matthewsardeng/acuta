#![cfg(target_os = "windows")]

use encode::{EncodeConfig, EncoderBackend, FfmpegVideoEncoder, VideoEncoder};
use recorder_app_lib::debug_viewer::{handle_media_request, load_preview_index, MediaRegistry};
use recorder_app_lib::demux::demux_mp4_file;
use recorder_app_lib::proxy::{generate_proxy_sync, proxy_path_for_recording, ProxyManager};
use std::path::Path;
use std::process::Command;
use telemetry_format::{RecordingManifest, RecordingSegment, VideoTrackMetadata};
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
    panic!("failed to create D3D11 device");
}

fn create_solid_texture(device: &ID3D11Device, w: u32, h: u32, shade: u8) -> ID3D11Texture2D {
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for px in bgra.as_chunks_mut::<4>().0 {
        px[0] = shade;
        px[1] = shade.wrapping_add(40);
        px[2] = shade.wrapping_add(80);
        px[3] = 255;
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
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
        SysMemPitch: w * 4,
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

fn snapshot_dir_entries(dir: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().map(|m| m.len()).unwrap_or(0),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn demuxes_real_vfr_fmp4_and_serves_binary_sample_batches() {
    let root = std::env::temp_dir().join(format!("recorder_m32_demux_{}", std::process::id()));
    let rec = root.join("rec_2026-12-05_101500");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&rec).unwrap();

    let video_path = rec.join("screen.mp4");
    let (device, context) = create_d3d11_device();
    let mut cfg = EncodeConfig::standard(640, 360, 60.0, video_path.clone());
    cfg.preferred_backend = Some(EncoderBackend::LibX264);
    let mut enc = FfmpegVideoEncoder::open(cfg, Some((device.clone(), context))).unwrap();

    for i in 0..60u64 {
        let tex = create_solid_texture(&device, 640, 360, (i * 4) as u8);
        enc.encode_frame(&tex, i * 16_667).unwrap();
    }
    enc.finish().unwrap();

    let mut manifest = RecordingManifest::new(10_000_000, 1);
    manifest.segments.push(RecordingSegment {
        start_us: 0,
        end_us: 1_000_000,
    });
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: "h264".to_string(),
        chroma: "4:2:0".to_string(),
        width: 640,
        height: 360,
        fps_cap: Some(60.0),
        vfr: true,
        color_space: "bt709_limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest.write_to_file(&rec.join("recording.json")).unwrap();

    let registry = MediaRegistry::default();
    let proxy_mgr = ProxyManager::default();
    let idx = load_preview_index(&rec, &root, false, &registry, &proxy_mgr).unwrap();

    assert!(!idx.is_proxy);
    assert!(
        idx.codec.starts_with("avc1."),
        "expected RFC 6381 avc1 codec string, got {}",
        idx.codec
    );
    assert!(!idx.description_b64.is_empty());
    assert_eq!(idx.width, 640);
    assert_eq!(idx.height, 360);
    assert_eq!(idx.sample_count, 60);
    assert!(idx.samples[0].is_keyframe);
    let kf_count = idx.samples.iter().filter(|s| s.is_keyframe).count();
    assert!(
        kf_count >= 2,
        "expected >= 2 keyframes in 1.0 s clip, got {kf_count}"
    );

    let token = idx.samples_base_url.rsplit('/').next().unwrap();
    let req = tauri::http::Request::builder()
        .uri(format!(
            "http://recorder-media.localhost/samples/{token}?start=0&count=10"
        ))
        .body(Vec::new())
        .unwrap();
    let resp = handle_media_request(&registry, &req);
    assert_eq!(resp.status(), 200);
    let body = resp.body();
    assert_eq!(u32::from_le_bytes(body[0..4].try_into().unwrap()), 10);
    assert!(body.len() > 4 + 10 * 28);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn forced_unsupported_pristine_444_triggers_h264_proxy_without_mutating_recording() {
    let root = std::env::temp_dir().join(format!("recorder_m32_proxy_{}", std::process::id()));
    let rec = root.join("rec_2026-12-05_103000");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&rec).unwrap();

    let src_video = rec.join("screen.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30:duration=0.6",
            "-c:v",
            "libx265",
            "-tag:v",
            "hvc1",
            "-pix_fmt",
            "yuv444p",
            "-x265-params",
            "log-level=error:profile=main444-8:keyint=15:min-keyint=15:colorprim=bt709:transfer=bt709:colormatrix=bt709",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
        ])
        .arg(&src_video)
        .status()
        .expect("ffmpeg must be on PATH");
    assert!(
        status.success(),
        "ffmpeg failed generating Pristine HEVC 4:4:4 test clip"
    );

    let mut manifest = RecordingManifest::new(10_000_000, 1);
    manifest.video = Some(VideoTrackMetadata {
        file: "screen.mp4".to_string(),
        codec: "hevc".to_string(),
        chroma: "4:4:4".to_string(),
        width: 640,
        height: 360,
        fps_cap: Some(30.0),
        vfr: true,
        color_space: "bt709_limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest.write_to_file(&rec.join("recording.json")).unwrap();

    let orig_demux = demux_mp4_file(&src_video).expect("demux original 4:4:4");
    assert!(
        orig_demux.codec.starts_with("hvc1.4."),
        "expected HEVC Rext 4:4:4 codec string (hvc1.4.*), got {}",
        orig_demux.codec
    );

    let before_rec = snapshot_dir_entries(&rec);

    let proxy_path = proxy_path_for_recording(&rec, &root).expect("proxy path");
    assert!(!proxy_path.starts_with(&rec));
    generate_proxy_sync(&src_video, &proxy_path).expect("generate H.264 preview proxy");

    assert_eq!(snapshot_dir_entries(&rec), before_rec);

    let probe = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt,color_range,color_space,color_primaries,color_transfer",
            "-of",
            "csv=p=0",
        ])
        .arg(&proxy_path)
        .output()
        .expect("ffprobe proxy");
    assert!(probe.status.success());
    let probe_str = String::from_utf8_lossy(&probe.stdout);
    assert!(
        probe_str.contains("h264"),
        "proxy must be h264: {probe_str}"
    );
    assert!(
        probe_str.contains("yuv420p"),
        "proxy must be yuv420p: {probe_str}"
    );
    assert!(
        probe_str.contains("bt709"),
        "proxy must preserve bt709: {probe_str}"
    );

    let registry = MediaRegistry::default();
    let proxy_mgr = ProxyManager::default();
    let proxy_idx = load_preview_index(&rec, &root, true, &registry, &proxy_mgr).unwrap();
    assert!(proxy_idx.is_proxy);
    assert!(
        proxy_idx.codec.starts_with("avc1."),
        "expected H.264 proxy codec string (avc1.*), got {}",
        proxy_idx.codec
    );
    assert!(proxy_idx.sample_count >= 15);

    let _ = std::fs::remove_dir_all(&root);
}
