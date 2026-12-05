#![cfg(target_os = "windows")]

use encode::{
    AudioEncodeConfig, AudioEncoder, EncodeConfig, FfmpegOpusEncoder, FfmpegVideoEncoder,
    VideoEncoder,
};
use export::{export_project, us_to_samples_48k, ExportPresetId, ExportRequest};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use telemetry_format::{
    AudioTrackKind, AudioTrackMetadata, EditRange, ProjectFile, RecordingManifest,
    RecordingSegment, SizePxManifest, VideoTrackMetadata,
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

fn find_ffmpeg_tool(name: &str) -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors().take(5) {
        let candidate = ancestor
            .join("vendor")
            .join("ffmpeg")
            .join("bin")
            .join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(name)
}

fn ffprobe_query(args: &[&str], path: &Path) -> String {
    let out = Command::new(find_ffmpeg_tool("ffprobe.exe"))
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

fn decode_media_audio_f32_stereo(path: &Path) -> Vec<f32> {
    let out = Command::new(find_ffmpeg_tool("ffmpeg.exe"))
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-f",
            "f32le",
            "-acodec",
            "pcm_f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "pipe:1",
        ])
        .output()
        .expect("run ffmpeg audio decode");
    assert!(
        out.status.success(),
        "ffmpeg audio decode failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn synthesize_video_only(
    rec_dir: &Path,
    width: u32,
    height: u32,
    duration_us: u64,
) -> RecordingManifest {
    let screen_path = rec_dir.join("screen.mp4");
    let cfg = EncodeConfig::standard(width, height, 30.0, screen_path);
    let mut enc = FfmpegVideoEncoder::open(cfg, None).expect("open synthetic video encoder");
    let bgra = vec![48u8; (width * height * 4) as usize];

    let mut pts = 0u64;
    while pts <= duration_us {
        enc.encode_bgra_bytes(&bgra, width * 4, pts)
            .expect("encode synthetic frame");
        pts = pts.saturating_add(250_000);
    }
    let stats = enc.finish().expect("finish synthetic video");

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
        fps_cap: Some(30.0),
        vfr: true,
        color_space: "bt709-limited".to_string(),
        dropped_frames: 0,
        encoder_telemetry: None,
    });
    manifest
}

fn write_opus_track(path: &Path, channels: u16, pcm: &[f32]) {
    let mut enc = FfmpegOpusEncoder::new(AudioEncodeConfig::from_input(
        48_000,
        channels,
        path.to_path_buf(),
    ))
    .expect("open Opus encoder");
    enc.encode_interleaved_f32(pcm).expect("encode Opus pcm");
    enc.finish().expect("finish Opus track");
}

fn rms_left(stereo: &[f32], start_frame: usize, end_frame: usize) -> f32 {
    let total = stereo.len() / 2;
    let a = start_frame.min(total);
    let b = end_frame.min(total);
    if b <= a {
        return 0.0;
    }
    let mut sum_sq = 0.0f64;
    for f in a..b {
        let s = f64::from(stereo[f * 2]);
        sum_sq += s * s;
    }
    (sum_sq / (b - a) as f64).sqrt() as f32
}

fn dbfs(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn tone_magnitude_left(stereo: &[f32], start_frame: usize, end_frame: usize, freq_hz: f64) -> f64 {
    let total = stereo.len() / 2;
    let a = start_frame.min(total);
    let b = end_frame.min(total);
    if b <= a {
        return 0.0;
    }
    let n = (b - a) as f64;
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    for f in a..b {
        let s = f64::from(stereo[f * 2]);
        let phase = 2.0 * std::f64::consts::PI * freq_hz * (f as f64) / 48_000.0;
        re += s * phase.cos();
        im -= s * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / n
}

#[test]
fn exports_multitrack_mp4_webm_webloop_with_aligned_click_free_cuts() {
    let work_dir = unique_temp_dir("recorder_m43_multitrack");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();

    let duration_us = 2_500_000u64;
    let total_frames = us_to_samples_48k(duration_us);
    let mut manifest = synthesize_video_only(&rec_dir, 320, 180, duration_us);

    let cut_a = us_to_samples_48k(900_000);
    let cut_b = us_to_samples_48k(1_400_000);
    let mut sys_pcm = vec![0.0f32; total_frames * 2];
    for f in 0..total_frames {
        let t = f as f32 / 48_000.0;
        let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.25;
        sys_pcm[f * 2] = s;
        sys_pcm[f * 2 + 1] = s;
    }
    write_opus_track(&rec_dir.join("audio_system.opus"), 2, &sys_pcm);
    manifest.upsert_audio_track(AudioTrackMetadata {
        kind: AudioTrackKind::System,
        file: "audio_system.opus".to_string(),
        sample_rate: 48_000,
        channels: 2,
        start_us: 0,
        drift_diagnostics: None,
    });

    let mut mic_pcm = vec![0.0f32; total_frames];
    for (f, slot) in mic_pcm.iter_mut().enumerate() {
        let t = f as f32 / 48_000.0;
        *slot = if (cut_a..cut_b).contains(&f) {
            (2.0 * std::f32::consts::PI * 2_400.0 * t).sin() * 0.45
        } else {
            (2.0 * std::f32::consts::PI * 880.0 * t).sin() * 0.20
        };
    }
    write_opus_track(&rec_dir.join("audio_mic.opus"), 1, &mic_pcm);
    manifest.upsert_audio_track(AudioTrackMetadata {
        kind: AudioTrackKind::Mic,
        file: "audio_mic.opus".to_string(),
        sample_rate: 48_000,
        channels: 1,
        start_us: 0,
        drift_diagnostics: None,
    });

    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");

    let make_project = || {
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
        project.frame.padding_px = 0;
        project.frame.corner_radius_px = 0;
        project.frame.shadow.opacity = 0.0;
        project.export.resolution = SizePxManifest {
            width: 320,
            height: 180,
        };
        project.export.fps = 60;
        project
    };

    let out_mp4 = work_dir.join("out_mix.mp4");
    let req_mp4 = ExportRequest::with_preset(
        rec_dir.clone(),
        make_project(),
        out_mp4.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats_mp4 = export_project(&req_mp4, |_| {}).expect("MP4 export with audio");
    assert!(stats_mp4.has_audio);
    assert!(!stats_mp4.audio_rnnoise_applied);
    assert_eq!(stats_mp4.frames_encoded, 90);

    let probe_mp4 = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels,duration",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &out_mp4,
    );
    assert!(
        probe_mp4.contains("codec_name=aac")
            && probe_mp4.contains("sample_rate=48000")
            && probe_mp4.contains("channels=2"),
        "MP4 audio probe:\n{probe_mp4}"
    );

    let pcm_mp4 = decode_media_audio_f32_stereo(&out_mp4);
    let decoded_dur_s = (pcm_mp4.len() / 2) as f64 / 48_000.0;
    assert!(
        (decoded_dur_s - 1.500).abs() < 0.06,
        "exported MP4 audio duration {decoded_dur_s:.3} s drifted from 1.500 s"
    );

    let a = us_to_samples_48k(150_000);
    let b = us_to_samples_48k(550_000);
    let mag_440 = tone_magnitude_left(&pcm_mp4, a, b, 440.0);
    let mag_880 = tone_magnitude_left(&pcm_mp4, a, b, 880.0);
    let mag_2400_all = tone_magnitude_left(
        &pcm_mp4,
        us_to_samples_48k(50_000),
        us_to_samples_48k(1_450_000),
        2_400.0,
    );
    assert!(
        mag_440 > 0.15 && mag_880 > 0.12,
        "expected both system (440Hz={mag_440:.3}) and mic (880Hz={mag_880:.3}) in mixed MP4"
    );
    assert!(
        mag_2400_all < 0.01,
        "deleted cut range 2400 Hz canary leaked into export (mag={mag_2400_all:.4})"
    );

    let out_webm = work_dir.join("out_mix.webm");
    let req_webm = ExportRequest::with_preset(
        rec_dir.clone(),
        make_project(),
        out_webm.clone(),
        ExportPresetId::WebmVp9,
    );
    let stats_webm = export_project(&req_webm, |_| {}).expect("WebM export with audio");
    assert!(stats_webm.has_audio);
    let probe_webm = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels",
            "-of",
            "default=noprint_wrappers=1",
        ],
        &out_webm,
    );
    assert!(
        probe_webm.contains("codec_name=opus")
            && probe_webm.contains("sample_rate=48000")
            && probe_webm.contains("channels=2"),
        "WebM audio probe:\n{probe_webm}"
    );

    let out_loop = work_dir.join("out_loop.mp4");
    let req_loop = ExportRequest::with_preset(
        rec_dir.clone(),
        make_project(),
        out_loop.clone(),
        ExportPresetId::WebLoop,
    );
    let stats_loop = export_project(&req_loop, |_| {}).expect("WebLoop export");
    assert!(stats_loop.muted && !stats_loop.has_audio);
    let probe_loop_audio = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ],
        &out_loop,
    );
    assert!(
        probe_loop_audio.trim().is_empty(),
        "WebLoop must contain zero audio streams, got: {probe_loop_audio}"
    );

    let out_all_muted = work_dir.join("out_muted.mp4");
    let mut muted_proj = make_project();
    muted_proj.audio.tracks.system.muted = true;
    muted_proj.audio.tracks.mic.muted = true;
    let req_muted = ExportRequest::with_preset(
        rec_dir,
        muted_proj,
        out_all_muted.clone(),
        ExportPresetId::Mp4Web,
    );
    let stats_muted = export_project(&req_muted, |_| {}).expect("all-muted export");
    assert!(!stats_muted.has_audio);
    let probe_muted_audio = ffprobe_query(
        &[
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ],
        &out_all_muted,
    );
    assert!(
        probe_muted_audio.trim().is_empty(),
        "all-muted project must omit audio stream, got: {probe_muted_audio}"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn rnnoise_export_visibly_reduces_stationary_noise_and_improves_snr_end_to_end() {
    let work_dir = unique_temp_dir("recorder_m43_rnnoise");
    let rec_dir = work_dir.join("recording");
    std::fs::create_dir_all(&rec_dir).unwrap();

    let duration_us = 2_500_000u64;
    let total_frames = us_to_samples_48k(duration_us);
    let mut manifest = synthesize_video_only(&rec_dir, 320, 180, duration_us);

    let speech_start = us_to_samples_48k(1_000_000);
    let speech_end = us_to_samples_48k(1_800_000);
    let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
    let mut next_noise = || -> f32 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (((seed >> 33) as f32) / (u32::MAX as f32) - 0.5) * 0.14
    };
    let mut mic_pcm = vec![0.0f32; total_frames];
    for (i, slot) in mic_pcm.iter_mut().enumerate() {
        let n = next_noise();
        let speech = if (speech_start..speech_end).contains(&i) {
            let t = (i - speech_start) as f32 / 48_000.0;
            let f0 = 160.0 + 14.0 * (2.0 * std::f32::consts::PI * 2.5 * t).sin();
            let env = (t / 0.02).min(1.0) * (((0.8 - t) / 0.02).clamp(0.0, 1.0));
            (0.22 * (2.0 * std::f32::consts::PI * f0 * t).sin()
                + 0.16 * (2.0 * std::f32::consts::PI * 2.0 * f0 * t).sin()
                + 0.12 * (2.0 * std::f32::consts::PI * 3.0 * f0 * t).sin()
                + 0.08 * (2.0 * std::f32::consts::PI * 4.0 * f0 * t).sin())
                * env
        } else {
            0.0
        };
        *slot = (speech + n).clamp(-1.0, 1.0);
    }

    write_opus_track(&rec_dir.join("audio_mic.opus"), 1, &mic_pcm);
    manifest.upsert_audio_track(AudioTrackMetadata {
        kind: AudioTrackKind::Mic,
        file: "audio_mic.opus".to_string(),
        sample_rate: 48_000,
        channels: 1,
        start_us: 0,
        drift_diagnostics: None,
    });
    manifest
        .write_to_file(&rec_dir.join("recording.json"))
        .expect("write recording.json");

    let make_project = |denoise: bool| {
        let mut project = ProjectFile::new("recording");
        project.edits = vec![EditRange {
            src_in_us: 0,
            src_out_us: duration_us,
        }];
        project.frame.padding_px = 0;
        project.frame.corner_radius_px = 0;
        project.frame.shadow.opacity = 0.0;
        project.audio.tracks.mic.denoise_rnnoise = denoise;
        project.export.resolution = SizePxManifest {
            width: 320,
            height: 180,
        };
        project.export.fps = 30;
        project
    };

    let raw_mp4 = work_dir.join("mic_raw.mp4");
    let clean_mp4 = work_dir.join("mic_rnnoise.mp4");

    let stats_raw = export_project(
        &ExportRequest::with_preset(
            rec_dir.clone(),
            make_project(false),
            raw_mp4.clone(),
            ExportPresetId::Mp4Web,
        ),
        |_| {},
    )
    .expect("raw mic export");
    assert!(stats_raw.has_audio && !stats_raw.audio_rnnoise_applied);

    let stats_clean = export_project(
        &ExportRequest::with_preset(
            rec_dir,
            make_project(true),
            clean_mp4.clone(),
            ExportPresetId::Mp4Web,
        ),
        |_| {},
    )
    .expect("RNNoise mic export");
    assert!(stats_clean.has_audio && stats_clean.audio_rnnoise_applied);

    let raw_pcm = decode_media_audio_f32_stereo(&raw_mp4);
    let clean_pcm = decode_media_audio_f32_stereo(&clean_mp4);

    let n1_a = us_to_samples_48k(350_000);
    let n1_b = us_to_samples_48k(900_000);
    let n2_a = us_to_samples_48k(1_950_000);
    let n2_b = us_to_samples_48k(2_400_000);
    let s_a = us_to_samples_48k(1_100_000);
    let s_b = us_to_samples_48k(1_700_000);

    let raw_noise = 0.5 * (rms_left(&raw_pcm, n1_a, n1_b) + rms_left(&raw_pcm, n2_a, n2_b));
    let clean_noise = 0.5 * (rms_left(&clean_pcm, n1_a, n1_b) + rms_left(&clean_pcm, n2_a, n2_b));
    let raw_speech = rms_left(&raw_pcm, s_a, s_b);
    let clean_speech = rms_left(&clean_pcm, s_a, s_b);

    let noise_drop_db = dbfs(raw_noise) - dbfs(clean_noise);
    let snr_raw_db = dbfs(raw_speech) - dbfs(raw_noise);
    let snr_clean_db = dbfs(clean_speech) - dbfs(clean_noise);
    let snr_gain_db = snr_clean_db - snr_raw_db;

    eprintln!(
        "[M4.3 RNNoise E2E MP4] noise_drop={noise_drop_db:.1} dB, \
         SNR raw={snr_raw_db:.1} dB -> rnnoise={snr_clean_db:.1} dB (gain={snr_gain_db:+.1} dB)"
    );

    assert!(
        noise_drop_db >= 8.0,
        "end-to-end RNNoise export must reduce stationary noise by >= 8 dB, got {noise_drop_db:.1} dB"
    );
    assert!(
        snr_gain_db >= 6.0,
        "end-to-end RNNoise export must improve SNR by >= 6 dB, got {snr_gain_db:+.1} dB"
    );
    assert!(
        clean_speech >= raw_speech * 0.45,
        "end-to-end RNNoise export must preserve voiced speech ({clean_speech:.3} vs {raw_speech:.3})"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
