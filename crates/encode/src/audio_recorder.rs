use crate::audio_encoder::AudioEncoder;
use crate::encoder::EncodeError;
use capture_win::{AudioCaptureKind, AudioCaptureSource, AudioSyncAnchor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use telemetry_format::{
    AudioDriftDiagnostics, AudioTrackKind, AudioTrackMetadata, RecordingManifest,
};

fn to_manifest_kind(kind: AudioCaptureKind) -> AudioTrackKind {
    match kind {
        AudioCaptureKind::SystemLoopback => AudioTrackKind::System,
        AudioCaptureKind::Microphone => AudioTrackKind::Mic,
    }
}

pub struct AudioTrackHandle {
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<Result<AudioTrackMetadata, EncodeError>>>,
}

impl AudioTrackHandle {
    pub fn set_paused(&self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Release);
    }

    pub fn request_stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
    }

    pub fn stop(mut self) -> Result<AudioTrackMetadata, EncodeError> {
        self.stop_flag.store(true, Ordering::Release);
        match self.join_handle.take() {
            Some(handle) => handle
                .join()
                .map_err(|_| EncodeError::Io("audio worker thread panicked".to_string()))?,
            None => Err(EncodeError::Finished),
        }
    }
}

impl Drop for AudioTrackHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn spawn_track_worker<S, E>(
    thread_name: &str,
    mut source: S,
    mut encoder: E,
    file_name: String,
    t0_qpc: u64,
    qpc_freq: u64,
    now_qpc_fn: fn() -> i64,
) -> Result<AudioTrackHandle, EncodeError>
where
    S: AudioCaptureSource + Send + 'static,
    E: AudioEncoder + Send + 'static,
{
    let stop_flag = Arc::new(AtomicBool::new(false));
    let paused_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);
    let paused_clone = Arc::clone(&paused_flag);

    let join_handle = thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || -> Result<AudioTrackMetadata, EncodeError> {
            let fmt = source.format();
            let device_name = source.device_name().to_string();
            let kind = to_manifest_kind(source.kind());
            let mut anchor = AudioSyncAnchor::new(t0_qpc, qpc_freq, fmt.sample_rate);

            source
                .start()
                .map_err(|e| EncodeError::Io(format!("audio source start failed: {e}")))?;

            let mut loop_err: Option<EncodeError> = None;

            while !stop_clone.load(Ordering::Acquire) {
                match source.next_packet(Duration::from_millis(20)) {
                    Ok(Some(pkt)) => {
                        if paused_clone.load(Ordering::Acquire) || pkt.frames == 0 {
                            continue;
                        }
                        let now_qpc = now_qpc_fn();
                        let action = anchor.process_packet(
                            pkt.qpc_pos_100ns,
                            now_qpc,
                            pkt.frames,
                            pkt.discontinuity,
                            pkt.timestamp_error,
                        );
                        if let Some((delta, dist)) = action.compensation {
                            if let Err(err) = encoder.set_drift_compensation(delta, dist) {
                                loop_err = Some(err);
                                break;
                            }
                        }
                        if action.insert_silence_48k > 0 {
                            match encoder.encode_silence_48k(action.insert_silence_48k) {
                                Ok(emitted) => anchor.record_emitted_output_frames_48k(emitted),
                                Err(err) => {
                                    loop_err = Some(err);
                                    break;
                                }
                            }
                        }
                        let trim = action.trim_leading_input_frames;
                        if trim < pkt.frames as usize {
                            let ch = usize::from(fmt.channels);
                            let start_idx = trim.saturating_mul(ch);
                            if start_idx < pkt.samples_f32.len() {
                                match encoder.encode_interleaved_f32(&pkt.samples_f32[start_idx..])
                                {
                                    Ok(emitted) => anchor.record_emitted_output_frames_48k(emitted),
                                    Err(err) => {
                                        loop_err = Some(err);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(capture_win::AudioCaptureError::DeviceInvalidated) => {
                        break;
                    }
                    Err(err) => {
                        loop_err = Some(EncodeError::Io(format!("audio capture error: {err}")));
                        break;
                    }
                }
            }

            let _ = source.stop();
            let encode_stats = encoder.finish()?;
            if let Some(err) = loop_err {
                return Err(err);
            }

            let sync = anchor.stats();
            Ok(AudioTrackMetadata {
                kind,
                file: file_name,
                sample_rate: encode_stats.output_sample_rate,
                channels: encode_stats.output_channels,
                start_us: sync.start_us.unwrap_or(0),
                drift_diagnostics: Some(AudioDriftDiagnostics {
                    device_name,
                    device_sample_rate: fmt.sample_rate,
                    device_channels: fmt.channels,
                    estimated_drift_ppm: sync.estimated_drift_ppm,
                    max_abs_offset_us: sync.max_abs_offset_us,
                    silence_frames_inserted: sync.silence_frames_inserted,
                    dropped_frames: sync.dropped_frames,
                    discontinuities: sync.discontinuities,
                    qpc_fallbacks: sync.qpc_fallbacks,
                    total_output_frames: encode_stats.output_frames_48k,
                }),
            })
        })
        .map_err(|e| EncodeError::Io(format!("failed to spawn {thread_name}: {e}")))?;

    Ok(AudioTrackHandle {
        stop_flag,
        paused_flag,
        join_handle: Some(join_handle),
    })
}

#[derive(Debug, Clone)]
pub struct DualAudioConfig {
    pub output_dir: PathBuf,
    pub t0_qpc: u64,
    pub qpc_freq: u64,
    pub record_system: bool,
    pub system_device_id: Option<String>,
    pub record_mic: bool,
    pub mic_device_id: Option<String>,
}

#[cfg(target_os = "windows")]
pub struct DualAudioRecorder {
    handles: Vec<AudioTrackHandle>,
}

#[cfg(target_os = "windows")]
impl DualAudioRecorder {
    pub fn start(config: DualAudioConfig) -> Result<Self, EncodeError> {
        use crate::audio_encoder::{AudioEncodeConfig, FfmpegOpusEncoder};
        use capture_win::{qpc_now, AudioCaptureConfig, AudioCaptureSource, WasapiAudioSource};

        std::fs::create_dir_all(&config.output_dir)
            .map_err(|e| EncodeError::Io(format!("create_dir_all failed: {e}")))?;

        let mut handles = Vec::new();

        if config.record_system {
            let cap_cfg = AudioCaptureConfig {
                kind: AudioCaptureKind::SystemLoopback,
                device_id: config.system_device_id.clone(),
                buffer_duration_ms: 100,
            };
            let source = WasapiAudioSource::open(cap_cfg)
                .map_err(|e| EncodeError::Io(format!("open system loopback WASAPI failed: {e}")))?;
            let fmt = source.format();
            let file_name = AudioTrackKind::System.default_filename().to_string();
            let enc_cfg = AudioEncodeConfig::from_input(
                fmt.sample_rate,
                fmt.channels,
                config.output_dir.join(&file_name),
            );
            let encoder = FfmpegOpusEncoder::new(enc_cfg)?;
            handles.push(spawn_track_worker(
                "recorder-audio-system",
                source,
                encoder,
                file_name,
                config.t0_qpc,
                config.qpc_freq,
                qpc_now,
            )?);
        }

        if config.record_mic {
            let cap_cfg = AudioCaptureConfig {
                kind: AudioCaptureKind::Microphone,
                device_id: config.mic_device_id.clone(),
                buffer_duration_ms: 100,
            };
            let source = match WasapiAudioSource::open(cap_cfg) {
                Ok(s) => s,
                Err(e) => {
                    for h in handles {
                        let _ = h.stop();
                    }
                    return Err(EncodeError::Io(format!("open mic WASAPI failed: {e}")));
                }
            };
            let fmt = source.format();
            let file_name = AudioTrackKind::Mic.default_filename().to_string();
            let enc_cfg = AudioEncodeConfig::from_input(
                fmt.sample_rate,
                fmt.channels,
                config.output_dir.join(&file_name),
            );
            let encoder = match FfmpegOpusEncoder::new(enc_cfg) {
                Ok(enc) => enc,
                Err(err) => {
                    for h in handles {
                        let _ = h.stop();
                    }
                    return Err(err);
                }
            };
            handles.push(spawn_track_worker(
                "recorder-audio-mic",
                source,
                encoder,
                file_name,
                config.t0_qpc,
                config.qpc_freq,
                qpc_now,
            )?);
        }

        Ok(Self { handles })
    }

    pub fn set_paused(&self, paused: bool) {
        for h in &self.handles {
            h.set_paused(paused);
        }
    }

    pub fn stop_and_record_manifest(
        mut self,
        manifest: &mut RecordingManifest,
        manifest_path: Option<&Path>,
    ) -> Result<Vec<AudioTrackMetadata>, EncodeError> {
        for h in &self.handles {
            h.request_stop();
        }
        let mut tracks = Vec::with_capacity(self.handles.len());
        for h in self.handles.drain(..) {
            let meta = h.stop()?;
            manifest.upsert_audio_track(meta.clone());
            tracks.push(meta);
        }
        if let Some(path) = manifest_path {
            manifest
                .write_to_file(path)
                .map_err(|e| EncodeError::Io(format!("write recording.json failed: {e}")))?;
        }
        Ok(tracks)
    }
}
