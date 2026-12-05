use crate::preflight::{query_available_disk_bytes, DISK_CRITICAL_BYTES};
use capture_win::{
    create_capture_source, enumerate_displays, enumerate_windows, qpc_delta_to_us, qpc_freq,
    qpc_now, windows_build_number, CaptureConfig, CaptureSource, CaptureTarget, CapturedFrameView,
    DisplayInfo, RectPx, WindowInfo,
};
use encode::{
    DualAudioConfig, DualAudioRecorder, EncodeConfig, EncodeStats, FfmpegVideoEncoder, QualityMode,
    VideoEncoder,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use telemetry_format::{
    CaptureTargetKind, CaptureTargetManifest, EnvironmentMetadata, Marker, MarkerKind,
    MonitorManifest, RationalHz, RecordingManifest, RecordingSegment, RectPxManifest,
    SizePxManifest, VideoEncoderTelemetry, VideoTrackMetadata, WindowManifest,
};
#[cfg(target_os = "windows")]
use telemetry_win::{InputRecorder, InputRecorderConfig, WinInputRecorder};

#[derive(Debug, Clone, Default)]
pub struct SegmentTimeline {
    closed_segments: Vec<RecordingSegment>,
    active_start_us: Option<u64>,
    last_ts_us: u64,
}

impl SegmentTimeline {
    pub fn start(start_us: u64) -> Self {
        Self {
            closed_segments: Vec::new(),
            active_start_us: Some(start_us),
            last_ts_us: start_us,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.active_start_us.is_none()
    }

    pub fn pause(&mut self, now_us: u64) -> bool {
        let Some(start) = self.active_start_us.take() else {
            return false;
        };
        let end = now_us.max(start).max(self.last_ts_us);
        self.last_ts_us = end;
        if end > start {
            self.closed_segments.push(RecordingSegment {
                start_us: start,
                end_us: end,
            });
        }
        true
    }

    pub fn resume(&mut self, now_us: u64) -> bool {
        if self.active_start_us.is_some() {
            return false;
        }
        let start = now_us.max(self.last_ts_us);
        self.last_ts_us = start;
        self.active_start_us = Some(start);
        true
    }

    pub fn finish(&mut self, now_us: u64) -> Vec<RecordingSegment> {
        if let Some(start) = self.active_start_us.take() {
            let end = now_us.max(start).max(self.last_ts_us);
            self.last_ts_us = end;
            if end > start {
                self.closed_segments.push(RecordingSegment {
                    start_us: start,
                    end_us: end,
                });
            }
        }
        self.closed_segments.clone()
    }

    pub fn active_duration_us(&self, now_us: u64) -> u64 {
        let closed: u64 = self
            .closed_segments
            .iter()
            .map(|s| s.end_us.saturating_sub(s.start_us))
            .sum();
        match self.active_start_us {
            Some(start) => closed.saturating_add(now_us.saturating_sub(start)),
            None => closed,
        }
    }

    pub fn segment_count(&self) -> usize {
        self.closed_segments.len() + usize::from(self.active_start_us.is_some())
    }

    pub fn snapshot_segments(&self, now_us: u64) -> Vec<RecordingSegment> {
        let mut out = self.closed_segments.clone();
        if let Some(start) = self.active_start_us {
            let end = now_us.max(start).max(self.last_ts_us);
            if end > start {
                out.push(RecordingSegment {
                    start_us: start,
                    end_us: end,
                });
            }
        }
        out
    }
}

const DIAGNOSTICS_FPS_WINDOW_US: u64 = 1_000_000;
const DIAGNOSTICS_LATENCY_WINDOW: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveDiagnostics {
    pub delivered_fps: f64,
    pub target_fps: f64,
    pub encode_latency_ms: f64,
    pub avg_encode_latency_ms: f64,
    pub p95_encode_latency_ms: f64,
    pub max_encode_latency_ms: f64,
    pub frames_received: u64,
    pub frames_encoded: u64,
    pub capture_dropped_frames: u64,
    pub encoder_dropped_frames: u64,
    pub total_dropped_frames: u64,
    pub fragments_flushed: u64,
    pub bytes_written: u64,
    pub backend: String,
    pub zero_copy_d3d11: bool,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsAccumulator {
    backend: String,
    zero_copy_d3d11: bool,
    target_fps: f64,
    first_frame_ts_us: Option<u64>,
    recent_frame_ts_us: VecDeque<u64>,
    recent_latencies_ms: VecDeque<f64>,
    latency_sum_ms: f64,
    latency_samples: u64,
    last_latency_ms: f64,
    max_latency_ms: f64,
    frames_received: u64,
    frames_encoded: u64,
    capture_dropped_frames: u64,
    encoder_dropped_frames: u64,
    keyframes_written: u64,
    fragments_flushed: u64,
    bytes_written: u64,
}

impl DiagnosticsAccumulator {
    pub fn new(backend: impl Into<String>, zero_copy_d3d11: bool, target_fps: f64) -> Self {
        Self {
            backend: backend.into(),
            zero_copy_d3d11,
            target_fps: if target_fps.is_finite() && target_fps > 0.0 {
                target_fps
            } else {
                60.0
            },
            first_frame_ts_us: None,
            recent_frame_ts_us: VecDeque::with_capacity(256),
            recent_latencies_ms: VecDeque::with_capacity(DIAGNOSTICS_LATENCY_WINDOW),
            latency_sum_ms: 0.0,
            latency_samples: 0,
            last_latency_ms: 0.0,
            max_latency_ms: 0.0,
            frames_received: 0,
            frames_encoded: 0,
            capture_dropped_frames: 0,
            encoder_dropped_frames: 0,
            keyframes_written: 0,
            fragments_flushed: 0,
            bytes_written: 0,
        }
    }

    pub fn record_encoded_frame(
        &mut self,
        frame_ts_us: u64,
        encode_latency_ms: f64,
        capture_dropped_frames: u64,
        encode_stats: EncodeStats,
    ) {
        let latency = if encode_latency_ms.is_finite() && encode_latency_ms >= 0.0 {
            encode_latency_ms
        } else {
            0.0
        };
        if self.first_frame_ts_us.is_none() {
            self.first_frame_ts_us = Some(frame_ts_us);
        }
        self.frames_received = self.frames_received.saturating_add(1);
        self.recent_frame_ts_us.push_back(frame_ts_us);
        self.prune_fps_window(frame_ts_us);

        self.last_latency_ms = latency;
        self.latency_sum_ms += latency;
        self.latency_samples = self.latency_samples.saturating_add(1);
        if latency > self.max_latency_ms {
            self.max_latency_ms = latency;
        }
        if self.recent_latencies_ms.len() >= DIAGNOSTICS_LATENCY_WINDOW {
            self.recent_latencies_ms.pop_front();
        }
        self.recent_latencies_ms.push_back(latency);

        self.sync_counters(capture_dropped_frames, encode_stats);
    }

    pub fn record_encoder_drop(&mut self, now_us: u64, capture_dropped_frames: u64) {
        self.frames_received = self.frames_received.saturating_add(1);
        self.encoder_dropped_frames = self.encoder_dropped_frames.saturating_add(1);
        self.capture_dropped_frames = capture_dropped_frames;
        self.prune_fps_window(now_us);
    }

    pub fn sync_idle(
        &mut self,
        now_us: u64,
        capture_dropped_frames: u64,
        encode_stats: EncodeStats,
    ) {
        self.prune_fps_window(now_us);
        self.sync_counters(capture_dropped_frames, encode_stats);
    }

    fn sync_counters(&mut self, capture_dropped_frames: u64, encode_stats: EncodeStats) {
        self.capture_dropped_frames = capture_dropped_frames;
        self.frames_encoded = encode_stats.frames_encoded;
        self.keyframes_written = encode_stats.keyframes_written;
        self.fragments_flushed = encode_stats.fragments_flushed;
        self.bytes_written = encode_stats.bytes_written;
        self.zero_copy_d3d11 = encode_stats.zero_copy_d3d11;
    }

    fn prune_fps_window(&mut self, now_us: u64) {
        let cutoff = now_us.saturating_sub(DIAGNOSTICS_FPS_WINDOW_US);
        while let Some(&oldest) = self.recent_frame_ts_us.front() {
            if oldest < cutoff {
                self.recent_frame_ts_us.pop_front();
            } else {
                break;
            }
        }
    }

    fn avg_latency_ms(&self) -> f64 {
        if self.latency_samples == 0 {
            0.0
        } else {
            self.latency_sum_ms / (self.latency_samples as f64)
        }
    }

    fn p95_latency_ms(&self) -> f64 {
        if self.recent_latencies_ms.is_empty() {
            return 0.0;
        }
        let mut sorted: Vec<f64> = self.recent_latencies_ms.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let idx = ((sorted.len() - 1) * 95) / 100;
        sorted[idx]
    }

    fn delivered_fps_at(&self, now_us: u64) -> f64 {
        let cutoff = now_us.saturating_sub(DIAGNOSTICS_FPS_WINDOW_US);
        let count = self
            .recent_frame_ts_us
            .iter()
            .filter(|&&ts| ts >= cutoff)
            .count();
        if count == 0 {
            return 0.0;
        }
        let Some(first) = self.first_frame_ts_us else {
            return 0.0;
        };
        let elapsed_since_start = now_us.saturating_sub(first);
        if elapsed_since_start >= DIAGNOSTICS_FPS_WINDOW_US {
            count as f64
        } else {
            let denom_secs = (elapsed_since_start.max(100_000) as f64) / 1_000_000.0;
            (count as f64) / denom_secs
        }
    }

    pub fn total_dropped_frames(&self) -> u64 {
        self.capture_dropped_frames
            .saturating_add(self.encoder_dropped_frames)
    }

    pub fn snapshot(&self, now_us: u64) -> LiveDiagnostics {
        LiveDiagnostics {
            delivered_fps: round_2dp(self.delivered_fps_at(now_us)),
            target_fps: round_2dp(self.target_fps),
            encode_latency_ms: round_2dp(self.last_latency_ms),
            avg_encode_latency_ms: round_2dp(self.avg_latency_ms()),
            p95_encode_latency_ms: round_2dp(self.p95_latency_ms()),
            max_encode_latency_ms: round_2dp(self.max_latency_ms),
            frames_received: self.frames_received,
            frames_encoded: self.frames_encoded,
            capture_dropped_frames: self.capture_dropped_frames,
            encoder_dropped_frames: self.encoder_dropped_frames,
            total_dropped_frames: self.total_dropped_frames(),
            fragments_flushed: self.fragments_flushed,
            bytes_written: self.bytes_written,
            backend: self.backend.clone(),
            zero_copy_d3d11: self.zero_copy_d3d11,
        }
    }

    pub fn to_manifest_telemetry(
        &self,
        active_duration_us: u64,
        clean_shutdown: bool,
    ) -> VideoEncoderTelemetry {
        let avg_delivered_fps = if active_duration_us > 0 && self.frames_encoded > 0 {
            (self.frames_encoded as f64) / ((active_duration_us as f64) / 1_000_000.0)
        } else {
            0.0
        };
        VideoEncoderTelemetry {
            backend: self.backend.clone(),
            zero_copy_d3d11: self.zero_copy_d3d11,
            frames_received: self.frames_received,
            frames_encoded: self.frames_encoded,
            capture_dropped_frames: self.capture_dropped_frames,
            encoder_dropped_frames: self.encoder_dropped_frames,
            keyframes_written: self.keyframes_written,
            fragments_flushed: self.fragments_flushed,
            bytes_written: self.bytes_written,
            avg_delivered_fps: round_2dp(avg_delivered_fps),
            avg_encode_latency_ms: round_2dp(self.avg_latency_ms()),
            p95_encode_latency_ms: round_2dp(self.p95_latency_ms()),
            max_encode_latency_ms: round_2dp(self.max_latency_ms),
            clean_shutdown,
        }
    }
}

fn round_2dp(v: f64) -> f64 {
    if v.is_finite() {
        (v * 100.0).round() / 100.0
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingPhase {
    Idle,
    Recording,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StartTargetRequest {
    Display { display_id: String },
    Window { hwnd: isize },
    Region { rect_px: RectPx },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartRecordingRequest {
    pub target: StartTargetRequest,
    pub fps_cap: Option<f64>,
    pub record_mic: bool,
    pub record_system: bool,
    #[serde(default)]
    pub quality_mode: QualityMode,

    #[serde(default)]
    pub include_cursor_for_debug: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingStatusPayload {
    pub phase: RecordingPhase,
    pub elapsed_ms: u64,
    pub segment_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_stop_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<LiveDiagnostics>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletedRecording {
    pub folder: String,
    pub manifest_path: String,
    pub video_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_path: Option<String>,
    pub segments: Vec<RecordingSegment>,
    pub active_duration_ms: u64,
    pub frames_encoded: u64,
    pub dropped_frames: u64,
    pub audio_tracks: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
}

struct VideoWorkerSummary {
    encode_stats: EncodeStats,
    capture_dropped_frames: u64,
    auto_stop_reason: Option<String>,
}

struct ActiveSession {
    folder: PathBuf,
    qpc_freq: u64,
    t0_qpc: u64,
    timeline: SegmentTimeline,
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    auto_stop_reason: Arc<Mutex<Option<String>>>,
    diagnostics: Arc<Mutex<DiagnosticsAccumulator>>,
    checkpoint_manifest: Arc<Mutex<Option<RecordingManifest>>>,
    video_thread: Option<JoinHandle<Result<VideoWorkerSummary, String>>>,
    audio: Option<DualAudioRecorder>,
    #[cfg(target_os = "windows")]
    telemetry: Option<WinInputRecorder>,
    manifest: RecordingManifest,
}

#[derive(Default)]
pub struct RecordingManager {
    active: Mutex<Option<ActiveSession>>,
}

impl RecordingManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn phase(&self) -> RecordingPhase {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            None => RecordingPhase::Idle,
            Some(s) if s.timeline.is_paused() => RecordingPhase::Paused,
            Some(_) => RecordingPhase::Recording,
        }
    }

    pub fn status(&self) -> RecordingStatusPayload {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            None => RecordingStatusPayload {
                phase: RecordingPhase::Idle,
                elapsed_ms: 0,
                segment_count: 0,
                folder: None,
                auto_stop_reason: None,
                diagnostics: None,
            },
            Some(s) => {
                let now_us = qpc_delta_to_us(qpc_now().saturating_sub(s.t0_qpc as i64), s.qpc_freq);
                let reason = s.auto_stop_reason.lock().ok().and_then(|r| r.clone());
                let diagnostics = s.diagnostics.lock().ok().map(|d| d.snapshot(now_us));
                RecordingStatusPayload {
                    phase: if s.timeline.is_paused() {
                        RecordingPhase::Paused
                    } else {
                        RecordingPhase::Recording
                    },
                    elapsed_ms: s.timeline.active_duration_us(now_us) / 1_000,
                    segment_count: s.timeline.segment_count(),
                    folder: Some(s.folder.to_string_lossy().into_owned()),
                    auto_stop_reason: reason,
                    diagnostics,
                }
            }
        }
    }

    pub fn start(
        &self,
        req: StartRecordingRequest,
        recordings_root: &Path,
    ) -> Result<RecordingStatusPayload, String> {
        {
            let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if guard.is_some() {
                return Err("a recording session is already active".to_string());
            }
        }

        if let Ok(free) = query_available_disk_bytes(recordings_root) {
            if free < DISK_CRITICAL_BYTES {
                return Err(format!(
                    "critically low disk space ({} MiB free); free disk space before recording",
                    free / (1024 * 1024)
                ));
            }
        }

        let displays = enumerate_displays()?;
        let windows = if matches!(req.target, StartTargetRequest::Window { .. }) {
            enumerate_windows().unwrap_or_default()
        } else {
            Vec::new()
        };

        let resolved = resolve_target_metadata(&req.target, &displays, &windows)?;
        let capture_target = resolved.capture_target;
        let target_manifest = resolved.target_manifest;
        let adapter_luid = resolved.adapter_luid;
        let default_fps = resolved.default_fps;

        let target_window_hwnd = match capture_target {
            CaptureTarget::Window { hwnd } => Some(hwnd as usize as u64),
            _ => None,
        };
        let mut cap_cfg = match capture_target {
            CaptureTarget::Display { display_id } => CaptureConfig::for_display(display_id),
            CaptureTarget::Window { hwnd } => CaptureConfig::for_window(hwnd),
            CaptureTarget::Region { rect_px } => {
                let even = clamp_even_rect(rect_px);
                CaptureConfig::for_region(even)
            }
        };
        cap_cfg.fps_cap = req.fps_cap;
        cap_cfg.exclude_cursor = !req.include_cursor_for_debug;

        let folder = create_unique_recording_folder(recordings_root)?;
        let video_path = folder.join("screen.mp4");

        let stop_flag = Arc::new(AtomicBool::new(false));
        let paused_flag = Arc::new(AtomicBool::new(false));
        let auto_stop_reason = Arc::new(Mutex::new(None::<String>));
        let diagnostics = Arc::new(Mutex::new(DiagnosticsAccumulator::new(
            "initializing",
            false,
            req.fps_cap.unwrap_or(default_fps).max(1.0),
        )));
        let checkpoint_manifest = Arc::new(Mutex::new(None::<RecordingManifest>));

        let stop_c = Arc::clone(&stop_flag);
        let paused_c = Arc::clone(&paused_flag);
        let reason_c = Arc::clone(&auto_stop_reason);
        let diag_c = Arc::clone(&diagnostics);
        let checkpoint_c = Arc::clone(&checkpoint_manifest);
        let folder_c = folder.clone();
        let fps_cap = req.fps_cap;
        let quality_mode = req.quality_mode;

        #[derive(Debug)]
        struct VideoWorkerInit {
            qpc_freq: u64,
            t0_qpc: u64,
            enc_w: u32,
            enc_h: u32,
            codec: String,
            chroma: String,
            encoder_used: String,
            zero_copy_d3d11: bool,
        }

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<VideoWorkerInit, String>>();

        let video_thread = thread::Builder::new()
            .name("recorder-video".to_string())
            .spawn(move || -> Result<VideoWorkerSummary, String> {
                let mut source = match create_capture_source(cap_cfg) {
                    Ok(s) => s,
                    Err(e) => {
                        let msg = format!("capture init: {e}");
                        let _ = init_tx.send(Err(msg.clone()));
                        return Err(msg);
                    }
                };
                if let Err(e) = source.start() {
                    let msg = format!("capture start failed: {e}");
                    let _ = init_tx.send(Err(msg.clone()));
                    return Err(msg);
                }

                let cap_meta = source.metadata().clone();
                let enc_w = even_floor(cap_meta.output_width);
                let enc_h = even_floor(cap_meta.output_height);
                let target_fps = fps_cap.unwrap_or(default_fps).max(1.0);

                let mut enc_cfg = match quality_mode {
                    QualityMode::Standard => {
                        EncodeConfig::standard(enc_w, enc_h, target_fps, video_path)
                    }
                    QualityMode::Pristine => {
                        EncodeConfig::pristine(enc_w, enc_h, target_fps, video_path)
                    }
                };
                enc_cfg.adapter_luid = adapter_luid;

                let capture_device = source.d3d11_device_and_context();
                let mut encoder = match FfmpegVideoEncoder::open(enc_cfg, capture_device) {
                    Ok(enc) => enc,
                    Err(err) => {
                        let _ = source.stop();
                        let msg = format!("video encoder init failed: {err}");
                        let _ = init_tx.send(Err(msg.clone()));
                        return Err(msg);
                    }
                };

                let initial_enc_stats = encoder.stats();
                let worker_qpc_freq = cap_meta.qpc_freq.max(qpc_freq());
                let worker_t0_qpc = cap_meta.t0_qpc;
                if let Ok(mut d) = diag_c.lock() {
                    *d = DiagnosticsAccumulator::new(
                        encoder.backend().ffmpeg_name(),
                        initial_enc_stats.zero_copy_d3d11,
                        target_fps,
                    );
                }

                let init_info = VideoWorkerInit {
                    qpc_freq: worker_qpc_freq,
                    t0_qpc: worker_t0_qpc,
                    enc_w,
                    enc_h,
                    codec: encoder.codec().as_str().to_string(),
                    chroma: encoder.chroma().as_str().to_string(),
                    encoder_used: encoder.backend().ffmpeg_name().to_string(),
                    zero_copy_d3d11: initial_enc_stats.zero_copy_d3d11,
                };
                if init_tx.send(Ok(init_info)).is_err() {
                    let _ = source.stop();
                    let _ = encoder.finish();
                    return Err("session aborted during startup".to_string());
                }

                let manifest_path = folder_c.join("recording.json");
                let mut last_flush = Instant::now();
                let mut last_disk_check = Instant::now();
                let mut auto_reason: Option<String> = None;

                while !stop_c.load(Ordering::Acquire) {
                    match source.next_frame(Duration::from_millis(25)) {
                        Ok(Some(frame)) => {
                            if paused_c.load(Ordering::Acquire) {
                                continue;
                            }
                            let meta = frame.metadata();
                            let enc_start = Instant::now();
                            if let Err(err) = encoder.encode_frame(frame.texture(), meta.timestamp_us) {
                                if let Ok(mut d) = diag_c.lock() {
                                    d.record_encoder_drop(
                                        meta.timestamp_us,
                                        source.stats().frames_dropped,
                                    );
                                }
                                auto_reason = Some(format!("encoder error: {err}"));
                                break;
                            }
                            let encode_latency_ms = enc_start.elapsed().as_secs_f64() * 1_000.0;
                            let cap_dropped = source.stats().frames_dropped;
                            let enc_stats = encoder.stats();
                            if let Ok(mut d) = diag_c.lock() {
                                d.record_encoded_frame(
                                    meta.timestamp_us,
                                    encode_latency_ms,
                                    cap_dropped,
                                    enc_stats,
                                );
                            }
                        }
                        Ok(None) => {
                            let now_us = qpc_delta_to_us(
                                qpc_now().saturating_sub(worker_t0_qpc as i64),
                                worker_qpc_freq,
                            );
                            let cap_dropped = source.stats().frames_dropped;
                            let enc_stats = encoder.stats();
                            if let Ok(mut d) = diag_c.lock() {
                                d.sync_idle(now_us, cap_dropped, enc_stats);
                            }
                        }
                        Err(err) => {
                            auto_reason = Some(format!("capture stopped: {err}"));
                            break;
                        }
                    }

                    if last_flush.elapsed() >= Duration::from_secs(1) {
                        last_flush = Instant::now();
                        let _ = encoder.flush_fragment();
                        let now_us = qpc_delta_to_us(
                            qpc_now().saturating_sub(worker_t0_qpc as i64),
                            worker_qpc_freq,
                        );
                        let cap_dropped = source.stats().frames_dropped;
                        let enc_stats = encoder.stats();
                        let telemetry = diag_c.lock().ok().map(|mut d| {
                            d.sync_idle(now_us, cap_dropped, enc_stats);
                            d.to_manifest_telemetry(now_us, false)
                        });
                        if let (Some(telem), Ok(mut m_guard)) = (telemetry, checkpoint_c.lock()) {
                            if let Some(ref mut m) = *m_guard {
                                if let Some(ref mut v) = m.video {
                                    v.dropped_frames = telem
                                        .capture_dropped_frames
                                        .saturating_add(telem.encoder_dropped_frames);
                                    v.encoder_telemetry = Some(telem);
                                }
                                let _ = m.write_to_file(&manifest_path);
                            }
                        }
                    }

                    if last_disk_check.elapsed() >= Duration::from_secs(5) {
                        last_disk_check = Instant::now();
                        if let Ok(free) = query_available_disk_bytes(&folder_c) {
                            if free < DISK_CRITICAL_BYTES {
                                auto_reason = Some(
                                    "Recording stopped automatically: disk free space reached critical reserve."
                                        .to_string(),
                                );
                                break;
                            }
                        }
                    }
                }

                if let Some(ref reason) = auto_reason {
                    if let Ok(mut slot) = reason_c.lock() {
                        *slot = Some(reason.clone());
                    }
                }

                let cap_stats = source.stats();
                let _ = source.stop();
                let encode_stats = encoder
                    .finish()
                    .map_err(|e| format!("video encoder finish failed: {e}"))?;

                let end_us = qpc_delta_to_us(
                    qpc_now().saturating_sub(worker_t0_qpc as i64),
                    worker_qpc_freq,
                );
                if let Ok(mut d) = diag_c.lock() {
                    d.sync_idle(end_us, cap_stats.frames_dropped, encode_stats);
                }

                Ok(VideoWorkerSummary {
                    encode_stats,
                    capture_dropped_frames: cap_stats.frames_dropped,
                    auto_stop_reason: auto_reason,
                })
            })
            .map_err(|e| format!("failed to spawn video worker: {e}"))?;

        let init = match init_rx.recv() {
            Ok(Ok(info)) => info,
            Ok(Err(err)) => {
                let _ = video_thread.join();
                return Err(err);
            }
            Err(_) => {
                let _ = video_thread.join();
                return Err("video worker exited before completing initialization".to_string());
            }
        };

        let freq = init.qpc_freq;
        let t0_qpc = init.t0_qpc;

        let audio = if req.record_system || req.record_mic {
            match DualAudioRecorder::start(DualAudioConfig {
                output_dir: folder.clone(),
                t0_qpc,
                qpc_freq: freq,
                record_system: req.record_system,
                system_device_id: None,
                record_mic: req.record_mic,
                mic_device_id: None,
            }) {
                Ok(rec) => Some(rec),
                Err(err) => {
                    stop_flag.store(true, Ordering::Release);
                    let _ = video_thread.join();
                    return Err(format!("audio capture init failed: {err}"));
                }
            }
        } else {
            None
        };

        #[cfg(target_os = "windows")]
        let telemetry = {
            let mut tel_cfg = InputRecorderConfig::new(folder.join("telemetry.bin"), freq, t0_qpc);
            tel_cfg.focus.target_window_hwnd = target_window_hwnd;
            let mut rec = WinInputRecorder::new(tel_cfg);
            match rec.start() {
                Ok(()) => Some(rec),
                Err(_) => None,
            }
        };

        let mut manifest = RecordingManifest::new(freq, t0_qpc);
        let mut target_manifest = target_manifest;
        target_manifest.output_size_px = SizePxManifest {
            width: init.enc_w,
            height: init.enc_h,
        };
        manifest.target = Some(target_manifest);
        manifest.video = Some(VideoTrackMetadata {
            file: "screen.mp4".to_string(),
            codec: init.codec,
            chroma: init.chroma,
            width: init.enc_w,
            height: init.enc_h,
            fps_cap: req.fps_cap,
            vfr: true,
            color_space: "bt709_limited".to_string(),
            dropped_frames: 0,
            encoder_telemetry: Some(VideoEncoderTelemetry {
                backend: init.encoder_used.clone(),
                zero_copy_d3d11: init.zero_copy_d3d11,
                frames_received: 0,
                frames_encoded: 0,
                capture_dropped_frames: 0,
                encoder_dropped_frames: 0,
                keyframes_written: 0,
                fragments_flushed: 0,
                bytes_written: 0,
                avg_delivered_fps: 0.0,
                avg_encode_latency_ms: 0.0,
                p95_encode_latency_ms: 0.0,
                max_encode_latency_ms: 0.0,
                clean_shutdown: false,
            }),
        });
        manifest.environment = Some(EnvironmentMetadata {
            encoder_used: init.encoder_used,
            gpu_name: adapter_name_for_luid(adapter_luid),
            os_build: windows_build_number(),
        });

        let _ = manifest.write_to_file(&folder.join("recording.json"));
        if let Ok(mut slot) = checkpoint_manifest.lock() {
            *slot = Some(manifest.clone());
        }

        let session = ActiveSession {
            folder,
            qpc_freq: freq,
            t0_qpc,
            timeline: SegmentTimeline::start(0),
            stop_flag,
            paused_flag,
            auto_stop_reason,
            diagnostics,
            checkpoint_manifest,
            video_thread: Some(video_thread),
            audio,
            #[cfg(target_os = "windows")]
            telemetry,
            manifest,
        };

        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(session);
        drop(guard);

        Ok(self.status())
    }

    pub fn pause(&self) -> Result<RecordingStatusPayload, String> {
        {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let session = guard
                .as_mut()
                .ok_or_else(|| "no active recording to pause".to_string())?;
            let now_us = qpc_delta_to_us(
                qpc_now().saturating_sub(session.t0_qpc as i64),
                session.qpc_freq,
            );
            if session.timeline.pause(now_us) {
                session.paused_flag.store(true, Ordering::Release);
                if let Some(ref audio) = session.audio {
                    audio.set_paused(true);
                }
                #[cfg(target_os = "windows")]
                if let Some(ref telemetry) = session.telemetry {
                    let _ = telemetry.emit_marker(Marker {
                        kind: MarkerKind::Pause,
                        metadata: BTreeMap::new(),
                    });
                }
                if let Ok(mut slot) = session.checkpoint_manifest.lock() {
                    if let Some(ref mut m) = *slot {
                        m.segments = session.timeline.snapshot_segments(now_us);
                        let _ = m.write_to_file(&session.folder.join("recording.json"));
                    }
                }
            }
        }
        Ok(self.status())
    }

    pub fn resume(&self) -> Result<RecordingStatusPayload, String> {
        {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let session = guard
                .as_mut()
                .ok_or_else(|| "no active recording to resume".to_string())?;
            let now_us = qpc_delta_to_us(
                qpc_now().saturating_sub(session.t0_qpc as i64),
                session.qpc_freq,
            );
            if session.timeline.resume(now_us) {
                session.paused_flag.store(false, Ordering::Release);
                if let Some(ref audio) = session.audio {
                    audio.set_paused(false);
                }
                #[cfg(target_os = "windows")]
                if let Some(ref telemetry) = session.telemetry {
                    let _ = telemetry.emit_marker(Marker {
                        kind: MarkerKind::Resume,
                        metadata: BTreeMap::new(),
                    });
                }
                if let Ok(mut slot) = session.checkpoint_manifest.lock() {
                    if let Some(ref mut m) = *slot {
                        m.segments = session.timeline.snapshot_segments(now_us);
                    }
                }
            }
        }
        Ok(self.status())
    }

    pub fn stop(&self) -> Result<CompletedRecording, String> {
        let mut session = {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .take()
                .ok_or_else(|| "no active recording to stop".to_string())?
        };

        let now_us = qpc_delta_to_us(
            qpc_now().saturating_sub(session.t0_qpc as i64),
            session.qpc_freq,
        );
        let segments = session.timeline.finish(now_us);
        let active_duration_us = session.timeline.active_duration_us(now_us);
        let active_duration_ms = active_duration_us / 1_000;

        session.stop_flag.store(true, Ordering::Release);

        #[cfg(target_os = "windows")]
        let has_telemetry = if let Some(mut telemetry) = session.telemetry.take() {
            let _ = telemetry.stop();
            session.folder.join("telemetry.bin").is_file()
        } else {
            false
        };
        #[cfg(not(target_os = "windows"))]
        let has_telemetry = false;

        let video_summary = match session.video_thread.take() {
            Some(handle) => handle
                .join()
                .map_err(|_| "video recording thread panicked".to_string())??,
            None => return Err("video thread missing".to_string()),
        };

        let final_telemetry = session
            .diagnostics
            .lock()
            .ok()
            .map(|d| d.to_manifest_telemetry(active_duration_us, true));
        let total_dropped_frames = final_telemetry
            .as_ref()
            .map(|t| {
                t.capture_dropped_frames
                    .saturating_add(t.encoder_dropped_frames)
            })
            .unwrap_or(video_summary.capture_dropped_frames);

        session.manifest.segments = segments.clone();
        if let Some(ref mut video) = session.manifest.video {
            video.dropped_frames = total_dropped_frames;
            video.encoder_telemetry = final_telemetry;
        }

        let manifest_path = session.folder.join("recording.json");
        let audio_tracks = if let Some(audio) = session.audio.take() {
            audio
                .stop_and_record_manifest(&mut session.manifest, Some(&manifest_path))
                .map_err(|e| format!("audio finalize failed: {e}"))?
                .len()
        } else {
            session
                .manifest
                .write_to_file(&manifest_path)
                .map_err(|e| format!("write recording.json failed: {e}"))?;
            0
        };

        Ok(CompletedRecording {
            folder: session.folder.to_string_lossy().into_owned(),
            manifest_path: manifest_path.to_string_lossy().into_owned(),
            video_path: session
                .folder
                .join("screen.mp4")
                .to_string_lossy()
                .into_owned(),
            telemetry_path: has_telemetry.then(|| {
                session
                    .folder
                    .join("telemetry.bin")
                    .to_string_lossy()
                    .into_owned()
            }),
            segments,
            active_duration_ms,
            frames_encoded: video_summary.encode_stats.frames_encoded,
            dropped_frames: total_dropped_frames,
            audio_tracks,
            stop_reason: video_summary.auto_stop_reason,
        })
    }
}

fn even_floor(v: u32) -> u32 {
    let clamped = v.max(16);
    clamped - (clamped % 2)
}

fn clamp_even_rect(r: RectPx) -> RectPx {
    RectPx {
        x: r.x,
        y: r.y,
        width: even_floor(r.width),
        height: even_floor(r.height),
    }
}

fn monitor_manifest(d: &DisplayInfo) -> MonitorManifest {
    MonitorManifest {
        id: d.id.clone(),
        bounds_px: RectPxManifest {
            x: d.bounds_px.x,
            y: d.bounds_px.y,
            width: d.bounds_px.width,
            height: d.bounds_px.height,
        },
        dpi_scale: d.dpi_scale,
        refresh_hz: RationalHz {
            num: d.refresh_hz.num,
            den: d.refresh_hz.den,
        },
        supported_hz: d.supported_hz.iter().map(|r| r.as_hz()).collect(),
    }
}

struct ResolvedTarget {
    capture_target: CaptureTarget,
    target_manifest: CaptureTargetManifest,
    adapter_luid: Option<(i32, u32)>,
    default_fps: f64,
}

fn resolve_target_metadata(
    req: &StartTargetRequest,
    displays: &[DisplayInfo],
    windows: &[WindowInfo],
) -> Result<ResolvedTarget, String> {
    match req {
        StartTargetRequest::Display { display_id } => {
            let d = displays
                .iter()
                .find(|d| d.id.eq_ignore_ascii_case(display_id))
                .or_else(|| displays.first())
                .ok_or_else(|| format!("display '{display_id}' not found"))?;
            Ok(ResolvedTarget {
                capture_target: CaptureTarget::Display {
                    display_id: d.id.clone(),
                },
                target_manifest: CaptureTargetManifest {
                    kind: CaptureTargetKind::Display,
                    monitor: Some(monitor_manifest(d)),
                    window: None,
                    crop_rect_px: None,
                    output_size_px: SizePxManifest {
                        width: d.bounds_px.width,
                        height: d.bounds_px.height,
                    },
                },
                adapter_luid: Some(d.adapter_luid),
                default_fps: d.refresh_hz.as_hz().max(60.0),
            })
        }
        StartTargetRequest::Window { hwnd } => {
            let win = windows.iter().find(|w| w.hwnd == *hwnd);
            let mon = win
                .and_then(|w| w.monitor_id.as_deref())
                .and_then(|mid| displays.iter().find(|d| d.id.eq_ignore_ascii_case(mid)))
                .or_else(|| displays.first());
            let (width, height) = win
                .map(|w| (w.bounds_px.width, w.bounds_px.height))
                .unwrap_or((1920, 1080));
            Ok(ResolvedTarget {
                capture_target: CaptureTarget::Window { hwnd: *hwnd },
                target_manifest: CaptureTargetManifest {
                    kind: CaptureTargetKind::Window,
                    monitor: mon.map(monitor_manifest),
                    window: Some(WindowManifest {
                        hwnd_token: format!("0x{:X}", *hwnd as usize),
                        title: win.map(|w| w.title.clone()).unwrap_or_default(),
                        process: win.map(|w| w.process_name.clone()).unwrap_or_default(),
                    }),
                    crop_rect_px: None,
                    output_size_px: SizePxManifest { width, height },
                },
                adapter_luid: mon.map(|d| d.adapter_luid),
                default_fps: mon.map(|d| d.refresh_hz.as_hz().max(60.0)).unwrap_or(60.0),
            })
        }
        StartTargetRequest::Region { rect_px } => {
            let even = clamp_even_rect(*rect_px);
            let mon = capture_win::monitor_for_single_monitor_region(displays, even).ok_or_else(
                || "region must lie completely within a single physical monitor".to_string(),
            )?;
            Ok(ResolvedTarget {
                capture_target: CaptureTarget::Region { rect_px: even },
                target_manifest: CaptureTargetManifest {
                    kind: CaptureTargetKind::Region,
                    monitor: Some(monitor_manifest(mon)),
                    window: None,
                    crop_rect_px: Some(RectPxManifest {
                        x: even.x,
                        y: even.y,
                        width: even.width,
                        height: even.height,
                    }),
                    output_size_px: SizePxManifest {
                        width: even.width,
                        height: even.height,
                    },
                },
                adapter_luid: Some(mon.adapter_luid),
                default_fps: mon.refresh_hz.as_hz().max(60.0),
            })
        }
    }
}

fn adapter_name_for_luid(luid: Option<(i32, u32)>) -> String {
    let adapters = encode::enumerate_hardware_adapters();
    if let Some(target) = luid {
        if let Some(found) = adapters.iter().find(|a| a.luid == target) {
            return found.name.clone();
        }
    }
    adapters
        .first()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Unknown GPU".to_string())
}

pub fn format_recording_folder_name(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("rec_{year:04}-{m:02}-{d:02}_{hour:02}{min:02}{sec:02}")
}

fn create_unique_recording_folder(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create recordings dir failed: {e}"))?;
    let base = format_recording_folder_name(SystemTime::now());
    let mut candidate = root.join(&base);
    let mut suffix = 1u32;
    while candidate.exists() {
        candidate = root.join(format!("{base}_{suffix}"));
        suffix += 1;
    }
    std::fs::create_dir_all(&candidate)
        .map_err(|e| format!("create recording folder failed: {e}"))?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_timeline_produces_clean_non_overlapping_segments_across_pause_resume() {
        let mut tl = SegmentTimeline::start(0);
        assert!(!tl.is_paused());
        assert_eq!(tl.active_duration_us(5_000_000), 5_000_000);
        assert_eq!(tl.segment_count(), 1);

        assert!(tl.pause(5_000_000));
        assert!(tl.is_paused());
        assert!(!tl.pause(6_000_000));
        assert_eq!(tl.active_duration_us(9_000_000), 5_000_000);

        assert!(tl.resume(10_000_000));
        assert!(!tl.is_paused());
        assert!(!tl.resume(11_000_000));
        assert_eq!(tl.segment_count(), 2);
        assert_eq!(tl.active_duration_us(13_000_000), 8_000_000);

        assert!(tl.pause(14_000_000));
        assert!(tl.resume(20_000_000));
        let segs = tl.finish(25_000_000);
        assert_eq!(
            segs,
            vec![
                RecordingSegment {
                    start_us: 0,
                    end_us: 5_000_000
                },
                RecordingSegment {
                    start_us: 10_000_000,
                    end_us: 14_000_000
                },
                RecordingSegment {
                    start_us: 20_000_000,
                    end_us: 25_000_000
                },
            ]
        );
        assert_eq!(tl.active_duration_us(30_000_000), 14_000_000);
    }

    #[test]
    fn segment_timeline_stop_while_paused_does_not_add_empty_tail_segment() {
        let mut tl = SegmentTimeline::start(1_000);
        assert!(tl.pause(4_000));
        let segs = tl.finish(9_000);
        assert_eq!(
            segs,
            vec![RecordingSegment {
                start_us: 1_000,
                end_us: 4_000
            }]
        );
    }

    #[test]
    fn recording_folder_name_formats_known_utc_epoch_accurately() {
        let name = format_recording_folder_name(UNIX_EPOCH + Duration::from_secs(1_796_391_909));
        assert_eq!(name, "rec_2026-12-04_134509");
    }

    #[test]
    fn diagnostics_accumulator_computes_delivered_fps_latency_percentiles_and_drops() {
        use encode::{ChromaFormat, CodecKind, EncoderBackend};

        let mut acc = DiagnosticsAccumulator::new("hevc_nvenc", true, 144.0);

        for i in 0..120u64 {
            let ts_us = i * 16_667;
            let latency_ms = if i % 20 == 19 { 5.0 } else { 1.5 };
            let enc_stats = EncodeStats {
                frames_encoded: i + 1,
                keyframes_written: (i / 30) + 1,
                fragments_flushed: i / 30,
                bytes_written: (i + 1) * 12_000,
                backend: EncoderBackend::HevcNvenc,
                codec: CodecKind::Hevc,
                chroma: ChromaFormat::Yuv420,
                zero_copy_d3d11: true,
            };
            acc.record_encoded_frame(ts_us, latency_ms, 2, enc_stats);
        }
        acc.record_encoder_drop(2_000_000, 2);

        let snap = acc.snapshot(2_000_000);
        assert_eq!(snap.backend, "hevc_nvenc");
        assert!(snap.zero_copy_d3d11);
        assert!((58.0..=61.0).contains(&snap.delivered_fps));
        assert_eq!(snap.frames_encoded, 120);
        assert_eq!(snap.frames_received, 121);
        assert_eq!(snap.capture_dropped_frames, 2);
        assert_eq!(snap.encoder_dropped_frames, 1);
        assert_eq!(snap.total_dropped_frames, 3);
        assert_eq!(snap.max_encode_latency_ms, 5.0);
        assert!(snap.p95_encode_latency_ms >= 1.5 && snap.p95_encode_latency_ms <= 5.0);
        assert!(snap.avg_encode_latency_ms > 1.5 && snap.avg_encode_latency_ms < 2.0);
        assert_eq!(snap.fragments_flushed, 3);

        let idle_snap = acc.snapshot(4_000_000);
        assert_eq!(idle_snap.delivered_fps, 0.0);

        let telem = acc.to_manifest_telemetry(2_000_000, true);
        assert!(telem.clean_shutdown);
        assert_eq!(telem.avg_delivered_fps, 60.0);
        assert_eq!(telem.capture_dropped_frames, 2);
        assert_eq!(telem.encoder_dropped_frames, 1);
        assert_eq!(telem.fragments_flushed, 3);
    }
}
