use encode::EncodeStats;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use telemetry_format::VideoEncoderTelemetry;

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

#[cfg(test)]
mod tests {
    use super::*;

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
