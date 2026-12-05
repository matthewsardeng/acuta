#![cfg(target_os = "windows")]

use capture_win::{
    enumerate_audio_devices, qpc_freq, qpc_now, AudioCaptureError, AudioCaptureKind,
    AudioCaptureSource, AudioPacket, AudioPcmFormat, AudioStreamFormat,
};
use encode::{
    spawn_track_worker, AudioEncodeConfig, AudioEncoder, DualAudioConfig, DualAudioRecorder,
    FfmpegOpusEncoder,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use telemetry_format::{AudioTrackKind, RecordingManifest};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("recorder_m14_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct FfprobeAudioInfo {
    codec_name: String,
    sample_rate: u32,
    channels: u16,
    duration_secs: f64,
}

fn run_ffprobe_audio(path: &Path) -> FfprobeAudioInfo {
    let out = Command::new("ffprobe")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels:format=duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe must be installed on PATH");
    assert!(
        out.status.success(),
        "ffprobe failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );

    let text = String::from_utf8_lossy(&out.stdout);
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    FfprobeAudioInfo {
        codec_name: map.get("codec_name").cloned().unwrap_or_default(),
        sample_rate: map
            .get("sample_rate")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        channels: map
            .get("channels")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        duration_secs: map
            .get("duration")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0),
    }
}

#[test]
fn opus_encode_resamples_44k1_stereo_and_48k_mono_verified_by_ffprobe() {
    let dir = TempDir::new("opus_basic");

    let stereo_path = dir.path().join("stereo_44k1.opus");
    let mut stereo_enc = FfmpegOpusEncoder::new(AudioEncodeConfig::from_input(
        44_100,
        2,
        stereo_path.clone(),
    ))
    .expect("open 44.1kHz stereo Opus encoder");
    let total_44k1 = 44_100usize;
    let mut pcm = Vec::with_capacity(total_44k1 * 2);
    for i in 0..total_44k1 {
        let t = i as f32 / 44_100.0;
        let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.25;
        pcm.push(s);
        pcm.push(s);
    }
    for chunk in pcm.chunks(441 * 2) {
        stereo_enc
            .encode_interleaved_f32(chunk)
            .expect("encode 44.1kHz chunk");
    }
    let stereo_stats = stereo_enc.finish().expect("finish stereo Opus");
    assert!(stereo_stats.bytes_written > 0);
    assert_eq!(stereo_stats.output_sample_rate, 48_000);
    assert_eq!(stereo_stats.output_channels, 2);

    let stereo_probe = run_ffprobe_audio(&stereo_path);
    assert_eq!(stereo_probe.codec_name, "opus");
    assert_eq!(stereo_probe.sample_rate, 48_000);
    assert_eq!(stereo_probe.channels, 2);
    assert!(
        (stereo_probe.duration_secs - 1.0).abs() < 0.06,
        "expected ~1.0s duration, got {}",
        stereo_probe.duration_secs
    );

    let mono_path = dir.path().join("mono_48k.opus");
    let mut mono_enc =
        FfmpegOpusEncoder::new(AudioEncodeConfig::from_input(48_000, 1, mono_path.clone()))
            .expect("open 48kHz mono Opus encoder");
    let mut mono_pcm = Vec::with_capacity(48_000);
    for i in 0..48_000usize {
        let t = i as f32 / 48_000.0;
        mono_pcm.push((2.0 * std::f32::consts::PI * 880.0 * t).sin() * 0.25);
    }
    mono_enc
        .encode_interleaved_f32(&mono_pcm)
        .expect("encode 48kHz mono");
    let mono_stats = mono_enc.finish().expect("finish mono Opus");
    assert!(mono_stats.bytes_written > 0);
    assert_eq!(mono_stats.output_channels, 1);

    let mono_probe = run_ffprobe_audio(&mono_path);
    assert_eq!(mono_probe.codec_name, "opus");
    assert_eq!(mono_probe.sample_rate, 48_000);
    assert_eq!(mono_probe.channels, 1);
    assert!(
        (mono_probe.duration_secs - 1.0).abs() < 0.06,
        "expected ~1.0s mono duration, got {}",
        mono_probe.duration_secs
    );
}

static SIM_NOW_QPC: AtomicI64 = AtomicI64::new(0);

fn sim_now_qpc() -> i64 {
    SIM_NOW_QPC.load(Ordering::Acquire)
}

struct DriftingClapperSource {
    t0_qpc: u64,
    drift_ppm: f64,
    pkt_index: u64,
    total_packets: u64,
    gap_start_pkt: u64,
    gap_duration_secs: f64,
    started: bool,
    finished_flag: Arc<AtomicBool>,
}

impl AudioCaptureSource for DriftingClapperSource {
    fn format(&self) -> AudioStreamFormat {
        AudioStreamFormat {
            sample_rate: 48_000,
            channels: 2,
            pcm_format: AudioPcmFormat::F32,
        }
    }

    fn device_name(&self) -> &str {
        "Simulated +120ppm Loopback"
    }

    fn kind(&self) -> AudioCaptureKind {
        AudioCaptureKind::SystemLoopback
    }

    fn start(&mut self) -> Result<(), AudioCaptureError> {
        self.started = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), AudioCaptureError> {
        self.started = false;
        Ok(())
    }

    fn next_packet(
        &mut self,
        _timeout: Duration,
    ) -> Result<Option<AudioPacket>, AudioCaptureError> {
        if !self.started {
            return Err(AudioCaptureError::NotStarted);
        }
        if self.pkt_index >= self.total_packets {
            self.finished_flag.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(5));
            return Ok(None);
        }

        let pkt_frames = 480u32;
        let actual_rate = 48_000.0 * (1.0 + self.drift_ppm / 1_000_000.0);
        let gap_offset = if self.pkt_index >= self.gap_start_pkt {
            self.gap_duration_secs
        } else {
            0.0
        };
        let pkt_start_sec =
            (self.pkt_index as f64 * f64::from(pkt_frames)) / actual_rate + gap_offset;
        let qpc_pos_100ns = self.t0_qpc + (pkt_start_sec * 10_000_000.0).round() as u64;
        SIM_NOW_QPC.store((qpc_pos_100ns + 100_000) as i64, Ordering::Release);

        let mut samples = vec![0.0f32; (pkt_frames as usize) * 2];
        let mut silent = true;
        for f in 0..pkt_frames as usize {
            let t = pkt_start_sec + (f as f64) / actual_rate;
            let in_beep_1 = (1.000..1.050).contains(&t);
            let in_beep_2 = (599.000..599.050).contains(&t);
            if in_beep_1 || in_beep_2 {
                let s = (2.0 * std::f64::consts::PI * 1_000.0 * t).sin() as f32 * 0.5;
                samples[f * 2] = s;
                samples[f * 2 + 1] = s;
                silent = false;
            }
        }

        let discontinuity = self.pkt_index == self.gap_start_pkt;
        self.pkt_index += 1;

        Ok(Some(AudioPacket {
            samples_f32: samples,
            frames: pkt_frames,
            qpc_pos_100ns,
            silent,
            discontinuity,
            timestamp_error: false,
        }))
    }
}

fn find_beep_onset_secs(
    pcm: &[f32],
    channels: usize,
    search_start_s: f64,
    search_end_s: f64,
) -> f64 {
    let start_frame = (search_start_s * 48_000.0).max(0.0) as usize;
    let end_frame = ((search_end_s * 48_000.0) as usize).min(pcm.len() / channels);
    for frame in start_frame..end_frame {
        let amp = pcm[frame * channels].abs();
        if amp > 0.08 {
            return frame as f64 / 48_000.0;
        }
    }
    panic!("clapper beep not detected in [{search_start_s}, {search_end_s}] s");
}

#[test]
fn clapper_beep_av_sync_drift_under_one_frame_over_10_minutes() {
    let dir = TempDir::new("clapper_10min");
    let qpc_freq_hz = 10_000_000u64;
    let t0_qpc = 100_000_000u64;
    let opus_name = AudioTrackKind::System.default_filename().to_string();
    let opus_path = dir.path().join(&opus_name);
    let manifest_path = dir.path().join("recording.json");

    let done = Arc::new(AtomicBool::new(false));
    let source = DriftingClapperSource {
        t0_qpc,
        drift_ppm: 120.0,
        pkt_index: 0,

        total_packets: 59_800,
        gap_start_pkt: 30_000,
        gap_duration_secs: 2.0,
        started: false,
        finished_flag: Arc::clone(&done),
    };

    let encoder =
        FfmpegOpusEncoder::new(AudioEncodeConfig::from_input(48_000, 2, opus_path.clone()))
            .expect("open Opus encoder for 10-minute clapper test");

    let handle = spawn_track_worker(
        "test-clapper-10min",
        source,
        encoder,
        opus_name,
        t0_qpc,
        qpc_freq_hz,
        sim_now_qpc,
    )
    .expect("spawn clapper worker");

    let deadline = Instant::now() + Duration::from_secs(30);
    while !done.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "10-minute simulated clapper encode timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let track_meta = handle.stop().expect("stop clapper worker");
    let mut manifest = RecordingManifest::new(qpc_freq_hz, t0_qpc);
    manifest.upsert_audio_track(track_meta);
    manifest
        .write_to_file(&manifest_path)
        .expect("write recording.json");

    let loaded = RecordingManifest::read_from_file(&manifest_path).expect("read recording.json");
    assert_eq!(loaded.audio_tracks.len(), 1);
    let track = &loaded.audio_tracks[0];
    assert_eq!(track.kind, AudioTrackKind::System);
    assert_eq!(track.file, "audio_system.opus");
    assert_eq!(track.sample_rate, 48_000);
    assert_eq!(track.channels, 2);
    let diag = track
        .drift_diagnostics
        .as_ref()
        .expect("drift_diagnostics present");
    assert!(
        (diag.estimated_drift_ppm - 120.0).abs() < 15.0,
        "expected estimated_drift_ppm ~ 120, got {}",
        diag.estimated_drift_ppm
    );
    assert!(
        diag.silence_frames_inserted >= 90_000,
        "expected ~96,000 silence frames inserted for 2.0 s gap, got {}",
        diag.silence_frames_inserted
    );

    let decoded = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(&opus_path)
        .args([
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
        .expect("ffmpeg decode failed");
    assert!(
        decoded.status.success(),
        "ffmpeg decode stderr: {}",
        String::from_utf8_lossy(&decoded.stderr)
    );

    let pcm: Vec<f32> = decoded
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();

    let start_offset_s = track.start_us as f64 / 1_000_000.0;
    let t_beep1 = start_offset_s + find_beep_onset_secs(&pcm, 2, 0.5, 2.0);
    let t_beep2 = start_offset_s + find_beep_onset_secs(&pcm, 2, 598.0, 599.9);
    let err1_ms = (t_beep1 - 1.000) * 1_000.0;
    let err2_ms = (t_beep2 - 599.000) * 1_000.0;
    let drift_ms = (err2_ms - err1_ms).abs();

    eprintln!(
        "[M1.4 clapper 10-min] beep1={t_beep1:.4}s (err={err1_ms:+.2}ms), \
         beep2={t_beep2:.4}s (err={err2_ms:+.2}ms), 10-min drift={drift_ms:.2}ms, \
         raw_ppm={:.1}",
        diag.estimated_drift_ppm
    );

    assert!(
        err1_ms.abs() < 6.94,
        "start beep error {err1_ms:+.2} ms exceeds 1 frame @ 144 Hz"
    );
    assert!(
        err2_ms.abs() < 6.94,
        "end beep error {err2_ms:+.2} ms exceeds 1 frame @ 144 Hz"
    );
    assert!(
        drift_ms < 5.0,
        "10-minute drift {drift_ms:.2} ms exceeds 5 ms budget"
    );
}

#[test]
fn live_wasapi_dual_track_capture_and_recording_json() {
    let dir = TempDir::new("wasapi_live");
    let render_devs = enumerate_audio_devices(AudioCaptureKind::SystemLoopback)
        .expect("enumerate render devices");
    let capture_devs =
        enumerate_audio_devices(AudioCaptureKind::Microphone).expect("enumerate capture devices");

    eprintln!(
        "[M1.4 live WASAPI] render devices: {}, capture devices: {}",
        render_devs.len(),
        capture_devs.len()
    );
    if render_devs.is_empty() && capture_devs.is_empty() {
        eprintln!("[M1.4 live WASAPI] no active audio endpoints on host; skipping live capture");
        return;
    }

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let manifest_path = dir.path().join("recording.json");

    let cfg = DualAudioConfig {
        output_dir: dir.path().to_path_buf(),
        t0_qpc: t0,
        qpc_freq: freq,
        record_system: !render_devs.is_empty(),
        system_device_id: None,
        record_mic: !capture_devs.is_empty(),
        mic_device_id: None,
    };

    let recorder = match DualAudioRecorder::start(cfg.clone()) {
        Ok(r) => r,
        Err(err) if cfg.record_mic && cfg.record_system => {
            eprintln!("[M1.4 live WASAPI] mic open failed ({err}); retrying system loopback only");
            DualAudioRecorder::start(DualAudioConfig {
                record_mic: false,
                ..cfg
            })
            .expect("open system loopback WASAPI")
        }
        Err(err) => panic!("DualAudioRecorder::start failed: {err}"),
    };

    std::thread::sleep(Duration::from_millis(1200));

    let mut manifest = RecordingManifest::new(freq, t0);
    let tracks = recorder
        .stop_and_record_manifest(&mut manifest, Some(&manifest_path))
        .expect("stop dual audio recorder and write recording.json");

    assert!(
        !tracks.is_empty(),
        "expected at least one recorded audio track"
    );
    let loaded = RecordingManifest::read_from_file(&manifest_path).expect("read recording.json");
    assert_eq!(loaded.schema_version, 1);
    assert_eq!(loaded.qpc_freq, freq);
    assert_eq!(loaded.t0_qpc, t0);
    assert_eq!(loaded.audio_tracks.len(), tracks.len());

    for track in &loaded.audio_tracks {
        let opus_path = dir.path().join(&track.file);
        assert!(opus_path.is_file(), "missing {}", opus_path.display());
        let info = run_ffprobe_audio(&opus_path);
        assert_eq!(info.codec_name, "opus");
        assert_eq!(info.sample_rate, 48_000);
        assert_eq!(info.channels, track.channels);
        let diag = track.drift_diagnostics.as_ref().expect("diagnostics");
        eprintln!(
            "[M1.4 live WASAPI] {:?}: file={}, device='{}', {}Hz/{}ch -> 48kHz/{}ch, \
             start_us={}, dur={:.3}s, qpc_fallbacks={}, drift_ppm={:.1}",
            track.kind,
            track.file,
            diag.device_name,
            diag.device_sample_rate,
            diag.device_channels,
            track.channels,
            track.start_us,
            info.duration_secs,
            diag.qpc_fallbacks,
            diag.estimated_drift_ppm
        );
        assert_eq!(
            diag.qpc_fallbacks, 0,
            "expected hardware pu64QPCPosition to match QPC clock with zero fallbacks"
        );
    }
}
