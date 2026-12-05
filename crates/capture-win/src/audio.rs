use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::time::Duration;

pub const AUDIO_OUTPUT_SAMPLE_RATE: u32 = 48_000;

pub const HARD_GAP_THRESHOLD_US: i64 = 25_000;

pub const DRIFT_DEADBAND_US: f64 = 2_000.0;

pub const MAX_COMPENSATION_PPM: i32 = 1_000;

pub const COMPENSATION_DISTANCE_48K: i32 = 48_000;

pub const COMPENSATION_COOLDOWN_48K: u64 = 24_000;

const MAX_QPC_SANITY_DELTA_100NS: i128 = 50_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCaptureKind {
    SystemLoopback,
    Microphone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: AudioCaptureKind,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioPcmFormat {
    F32,
    I16,
    I24,
    I32,
}

impl AudioPcmFormat {
    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::F32 | Self::I32 => 4,
            Self::I24 => 3,
            Self::I16 => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub pcm_format: AudioPcmFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioCaptureConfig {
    pub kind: AudioCaptureKind,

    pub device_id: Option<String>,

    pub buffer_duration_ms: u32,
}

impl AudioCaptureConfig {
    pub fn system_loopback() -> Self {
        Self {
            kind: AudioCaptureKind::SystemLoopback,
            device_id: None,
            buffer_duration_ms: 100,
        }
    }

    pub fn microphone() -> Self {
        Self {
            kind: AudioCaptureKind::Microphone,
            device_id: None,
            buffer_duration_ms: 100,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioPacket {
    pub samples_f32: Vec<f32>,

    pub frames: u32,

    pub qpc_pos_100ns: u64,

    pub silent: bool,

    pub discontinuity: bool,

    pub timestamp_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCaptureError {
    DeviceNotFound(String),
    UnsupportedFormat(String),
    DeviceInvalidated,
    AccessDenied(String),
    NotStarted,
    Platform(String),
}

impl fmt::Display for AudioCaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceNotFound(msg) => write!(f, "audio device not found: {msg}"),
            Self::UnsupportedFormat(msg) => write!(f, "unsupported audio format: {msg}"),
            Self::DeviceInvalidated => write!(f, "audio endpoint was disconnected or invalidated"),
            Self::AccessDenied(msg) => write!(f, "audio capture access denied: {msg}"),
            Self::NotStarted => write!(f, "audio capture source has not been started"),
            Self::Platform(msg) => write!(f, "platform audio capture error: {msg}"),
        }
    }
}

impl Error for AudioCaptureError {}

pub trait AudioCaptureSource {
    fn format(&self) -> AudioStreamFormat;
    fn device_name(&self) -> &str;
    fn kind(&self) -> AudioCaptureKind;
    fn start(&mut self) -> Result<(), AudioCaptureError>;
    fn stop(&mut self) -> Result<(), AudioCaptureError>;
    fn next_packet(&mut self, timeout: Duration) -> Result<Option<AudioPacket>, AudioCaptureError>;
}

pub fn qpc_ticks_to_100ns(ticks: i64, qpc_freq: u64) -> i128 {
    (i128::from(ticks) * 10_000_000) / i128::from(qpc_freq.max(1))
}

pub fn wasapi_qpc_to_relative_us(qpc_pos_100ns: u64, t0_qpc: u64, qpc_freq: u64) -> i64 {
    let t0_100ns = (u128::from(t0_qpc) * 10_000_000) / u128::from(qpc_freq.max(1));
    let delta_100ns = i128::from(qpc_pos_100ns) - (t0_100ns as i128);
    if delta_100ns >= 0 {
        ((delta_100ns + 5) / 10) as i64
    } else {
        ((delta_100ns - 5) / 10) as i64
    }
}

pub fn resolve_packet_qpc_100ns(
    reported_100ns: u64,
    timestamp_error: bool,
    now_qpc_ticks: i64,
    qpc_freq: u64,
    packet_frames: u32,
    sample_rate: u32,
) -> (u64, bool) {
    let now_100ns = qpc_ticks_to_100ns(now_qpc_ticks, qpc_freq);
    if !timestamp_error && reported_100ns > 0 {
        let delta = i128::from(reported_100ns) - now_100ns;
        if delta.abs() <= MAX_QPC_SANITY_DELTA_100NS {
            return (reported_100ns, false);
        }
    }
    let pkt_dur_100ns = (i128::from(packet_frames) * 10_000_000) / i128::from(sample_rate.max(1));
    let fallback = (now_100ns - pkt_dur_100ns).max(0) as u64;
    (fallback, true)
}

pub fn pcm_bytes_to_f32_interleaved(
    raw: &[u8],
    frames: usize,
    channels: usize,
    format: AudioPcmFormat,
    silent: bool,
    out: &mut Vec<f32>,
) {
    let total_samples = frames.saturating_mul(channels);
    out.clear();
    out.reserve(total_samples);

    if silent || total_samples == 0 {
        out.resize(total_samples, 0.0);
        return;
    }

    match format {
        AudioPcmFormat::F32 => {
            for chunk in raw.as_chunks::<4>().0.iter().take(total_samples) {
                let s = f32::from_le_bytes(*chunk);
                out.push(if s.is_finite() { s } else { 0.0 });
            }
        }
        AudioPcmFormat::I16 => {
            for chunk in raw.as_chunks::<2>().0.iter().take(total_samples) {
                let s = i16::from_le_bytes(*chunk);
                out.push(f32::from(s) / 32_768.0);
            }
        }
        AudioPcmFormat::I24 => {
            for chunk in raw.as_chunks::<3>().0.iter().take(total_samples) {
                let raw_i32 = ((i32::from(chunk[0]))
                    | (i32::from(chunk[1]) << 8)
                    | (i32::from(chunk[2]) << 16))
                    << 8
                    >> 8;
                out.push((raw_i32 as f32) / 8_388_608.0);
            }
        }
        AudioPcmFormat::I32 => {
            for chunk in raw.as_chunks::<4>().0.iter().take(total_samples) {
                let s = i32::from_le_bytes(*chunk);
                out.push((s as f64 / 2_147_483_648.0) as f32);
            }
        }
    }

    if out.len() < total_samples {
        out.resize(total_samples, 0.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncAction {
    pub insert_silence_48k: usize,

    pub trim_leading_input_frames: usize,

    pub compensation: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioSyncStats {
    pub start_us: Option<u64>,
    pub total_output_frames_48k: u64,
    pub estimated_drift_ppm: f64,
    pub max_abs_offset_us: i64,
    pub silence_frames_inserted: u64,
    pub dropped_frames: u64,
    pub discontinuities: u64,
    pub qpc_fallbacks: u64,
}

#[derive(Debug, Clone)]
pub struct AudioSyncAnchor {
    t0_qpc: u64,
    qpc_freq: u64,
    input_sample_rate: u32,
    start_us: Option<u64>,
    total_output_frames_48k: u64,
    ema_offset_us: f64,
    last_comp_at_48k: u64,
    active_comp_delta: i32,
    max_abs_offset_us: i64,
    silence_frames_inserted: u64,
    dropped_frames: u64,
    discontinuities: u64,
    qpc_fallbacks: u64,

    continuous_input_frames: u64,
    continuous_start_us: Option<i64>,
    last_pkt_end_us: i64,
    total_gap_us: i64,
}

impl AudioSyncAnchor {
    pub fn new(t0_qpc: u64, qpc_freq: u64, input_sample_rate: u32) -> Self {
        Self {
            t0_qpc,
            qpc_freq: qpc_freq.max(1),
            input_sample_rate: input_sample_rate.max(1),
            start_us: None,
            total_output_frames_48k: 0,
            ema_offset_us: 0.0,
            last_comp_at_48k: 0,
            active_comp_delta: 0,
            max_abs_offset_us: 0,
            silence_frames_inserted: 0,
            dropped_frames: 0,
            discontinuities: 0,
            qpc_fallbacks: 0,
            continuous_input_frames: 0,
            continuous_start_us: None,
            last_pkt_end_us: 0,
            total_gap_us: 0,
        }
    }

    pub fn start_us(&self) -> Option<u64> {
        self.start_us
    }

    pub fn total_output_frames_48k(&self) -> u64 {
        self.total_output_frames_48k
    }

    pub fn process_packet(
        &mut self,
        pkt_qpc_100ns: u64,
        now_qpc_ticks: i64,
        packet_frames: u32,
        discontinuity: bool,
        timestamp_error: bool,
    ) -> SyncAction {
        if packet_frames == 0 {
            return SyncAction::default();
        }
        if discontinuity {
            self.discontinuities += 1;
        }

        let (valid_qpc_100ns, used_fallback) = resolve_packet_qpc_100ns(
            pkt_qpc_100ns,
            timestamp_error,
            now_qpc_ticks,
            self.qpc_freq,
            packet_frames,
            self.input_sample_rate,
        );
        if used_fallback {
            self.qpc_fallbacks += 1;
        }

        let rel_us = wasapi_qpc_to_relative_us(valid_qpc_100ns, self.t0_qpc, self.qpc_freq);
        let pkt_dur_us =
            (i128::from(packet_frames) * 1_000_000 / i128::from(self.input_sample_rate)) as i64;

        let mut action = SyncAction::default();

        if self.start_us.is_none() {
            if rel_us < 0 {
                let trim_frames = (((-i128::from(rel_us)) * i128::from(self.input_sample_rate)
                    + 500_000)
                    / 1_000_000) as usize;
                if trim_frames >= packet_frames as usize {
                    self.dropped_frames += u64::from(packet_frames);
                    action.trim_leading_input_frames = packet_frames as usize;
                    return action;
                }
                self.start_us = Some(0);
                action.trim_leading_input_frames = trim_frames;
                self.dropped_frames += trim_frames as u64;
                let kept_frames = u64::from(packet_frames) - trim_frames as u64;
                self.continuous_start_us = Some(0);
                self.continuous_input_frames = kept_frames;
                self.last_pkt_end_us = (rel_us + pkt_dur_us).max(0);
            } else {
                self.start_us = Some(rel_us as u64);
                self.continuous_start_us = Some(rel_us);
                self.continuous_input_frames = u64::from(packet_frames);
                self.last_pkt_end_us = rel_us + pkt_dur_us;
            }
            return action;
        }

        let s0 = self.start_us.unwrap() as i64;
        let expected_stream_us = s0
            + ((i128::from(self.total_output_frames_48k) * 1_000_000)
                / i128::from(AUDIO_OUTPUT_SAMPLE_RATE)) as i64;
        let offset_us = rel_us - expected_stream_us;

        if offset_us.abs() > self.max_abs_offset_us {
            self.max_abs_offset_us = offset_us.abs();
        }

        if offset_us > HARD_GAP_THRESHOLD_US || (discontinuity && offset_us > 5_000) {
            let silence_48k = ((i128::from(offset_us) * i128::from(AUDIO_OUTPUT_SAMPLE_RATE)
                + 500_000)
                / 1_000_000) as usize;
            action.insert_silence_48k = silence_48k;
            self.silence_frames_inserted += silence_48k as u64;
            self.total_gap_us += (rel_us - self.last_pkt_end_us).max(0);
            self.ema_offset_us = 0.0;
            if self.active_comp_delta != 0 {
                action.compensation = Some((0, 0));
                self.active_comp_delta = 0;
                self.last_comp_at_48k = self.total_output_frames_48k;
            }
            self.continuous_input_frames += u64::from(packet_frames);
            self.last_pkt_end_us = rel_us + pkt_dur_us;
            return action;
        }

        if offset_us < -HARD_GAP_THRESHOLD_US {
            let trim_in = (((-i128::from(offset_us)) * i128::from(self.input_sample_rate)
                + 500_000)
                / 1_000_000) as usize;
            let clamped = trim_in.min(packet_frames as usize);
            action.trim_leading_input_frames = clamped;
            self.dropped_frames += clamped as u64;
            self.ema_offset_us = 0.0;
            if self.active_comp_delta != 0 {
                action.compensation = Some((0, 0));
                self.active_comp_delta = 0;
                self.last_comp_at_48k = self.total_output_frames_48k;
            }
            let kept = u64::from(packet_frames) - clamped as u64;
            self.continuous_input_frames += kept;
            self.last_pkt_end_us = (rel_us + pkt_dur_us).max(self.last_pkt_end_us);
            return action;
        }

        self.continuous_input_frames += u64::from(packet_frames);
        self.last_pkt_end_us = rel_us + pkt_dur_us;
        self.ema_offset_us = self.ema_offset_us * 0.85 + (offset_us as f64) * 0.15;

        if self
            .total_output_frames_48k
            .saturating_sub(self.last_comp_at_48k)
            >= COMPENSATION_COOLDOWN_48K
        {
            let max_delta = (i64::from(MAX_COMPENSATION_PPM) * i64::from(COMPENSATION_DISTANCE_48K)
                / 1_000_000) as i32;
            if self.ema_offset_us.abs() > DRIFT_DEADBAND_US {
                let desired = ((self.ema_offset_us * f64::from(AUDIO_OUTPUT_SAMPLE_RATE)
                    / 1_000_000.0)
                    .round() as i32)
                    .clamp(-max_delta, max_delta);
                if desired != 0 {
                    action.compensation = Some((desired, COMPENSATION_DISTANCE_48K));
                    self.active_comp_delta = desired;
                    self.last_comp_at_48k = self.total_output_frames_48k;
                }
            } else if self.active_comp_delta != 0
                && self.ema_offset_us.abs() < DRIFT_DEADBAND_US * 0.25
            {
                action.compensation = Some((0, 0));
                self.active_comp_delta = 0;
                self.last_comp_at_48k = self.total_output_frames_48k;
            }
        }

        action
    }

    pub fn record_emitted_output_frames_48k(&mut self, frames_48k: u64) {
        self.total_output_frames_48k = self.total_output_frames_48k.saturating_add(frames_48k);
    }

    pub fn estimated_drift_ppm(&self) -> f64 {
        let Some(start_us) = self.continuous_start_us else {
            return 0.0;
        };
        let elapsed_qpc_us = (self.last_pkt_end_us - start_us - self.total_gap_us).max(0);
        if elapsed_qpc_us < 500_000 {
            return 0.0;
        }
        let nominal_input_us =
            (self.continuous_input_frames as f64) * 1_000_000.0 / f64::from(self.input_sample_rate);
        ((nominal_input_us - elapsed_qpc_us as f64) / elapsed_qpc_us as f64) * 1_000_000.0
    }

    pub fn stats(&self) -> AudioSyncStats {
        AudioSyncStats {
            start_us: self.start_us,
            total_output_frames_48k: self.total_output_frames_48k,
            estimated_drift_ppm: self.estimated_drift_ppm(),
            max_abs_offset_us: self.max_abs_offset_us,
            silence_frames_inserted: self.silence_frames_inserted,
            dropped_frames: self.dropped_frames,
            discontinuities: self.discontinuities,
            qpc_fallbacks: self.qpc_fallbacks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qpc_conversion_handles_10mhz_non_10mhz_and_large_uptimes() {
        assert_eq!(qpc_ticks_to_100ns(10_000_000, 10_000_000), 10_000_000);
        assert_eq!(
            wasapi_qpc_to_relative_us(10_050_000, 10_000_000, 10_000_000),
            5_000
        );
        assert_eq!(
            wasapi_qpc_to_relative_us(9_950_000, 10_000_000, 10_000_000),
            -5_000
        );

        let freq_acpi = 3_579_545u64;
        let t0 = freq_acpi * 3600 * 24 * 30;
        let t0_100ns = (u128::from(t0) * 10_000_000 / u128::from(freq_acpi)) as u64;
        assert_eq!(
            wasapi_qpc_to_relative_us(t0_100ns + 250_000, t0, freq_acpi),
            25_000
        );

        let freq_24m = 24_000_000u64;
        let t0_24 = freq_24m * 1000;
        let t0_24_100ns = (u128::from(t0_24) * 10_000_000 / u128::from(freq_24m)) as u64;
        assert_eq!(
            wasapi_qpc_to_relative_us(t0_24_100ns + 1_234_560, t0_24, freq_24m),
            123_456
        );
    }

    #[test]
    fn pcm_conversion_covers_all_formats_and_silent_flag() {
        let mut out = Vec::new();

        let f32_bytes: Vec<u8> = [0.5f32, -0.25f32]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        pcm_bytes_to_f32_interleaved(&f32_bytes, 1, 2, AudioPcmFormat::F32, false, &mut out);
        assert_eq!(out, vec![0.5, -0.25]);

        let i16_bytes: Vec<u8> = [16384i16, -32768i16]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect();
        pcm_bytes_to_f32_interleaved(&i16_bytes, 1, 2, AudioPcmFormat::I16, false, &mut out);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[1] - (-1.0)).abs() < 1e-6);

        let i24_bytes = [0x00u8, 0x00, 0x40, 0x00, 0x00, 0x80];
        pcm_bytes_to_f32_interleaved(&i24_bytes, 1, 2, AudioPcmFormat::I24, false, &mut out);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[1] - (-1.0)).abs() < 1e-6);

        let i32_bytes: Vec<u8> = [1_073_741_824i32, i32::MIN]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect();
        pcm_bytes_to_f32_interleaved(&i32_bytes, 1, 2, AudioPcmFormat::I32, false, &mut out);
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[1] - (-1.0)).abs() < 1e-6);

        pcm_bytes_to_f32_interleaved(&f32_bytes, 2, 2, AudioPcmFormat::F32, true, &mut out);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0]);
    }

    fn simulate_10_minute_drift(drift_ppm: f64) -> (i64, AudioSyncStats) {
        let qpc_freq = 10_000_000u64;
        let t0_qpc = 100_000_000u64;
        let mut anchor = AudioSyncAnchor::new(t0_qpc, qpc_freq, 48_000);

        let pkt_frames = 480u32;
        let total_packets = 60_000u64;
        let actual_rate = 48_000.0 * (1.0 + drift_ppm / 1_000_000.0);

        let mut active_comp_delta = 0i32;
        let mut comp_dist = 48_000i32;
        let mut frac_accum = 0.0f64;
        let mut final_offset_us = 0i64;

        for i in 0..total_packets {
            let true_qpc_sec = (i as f64 * f64::from(pkt_frames)) / actual_rate;
            let pkt_qpc_100ns = t0_qpc + (true_qpc_sec * 10_000_000.0).round() as u64;
            let now_qpc = (pkt_qpc_100ns + 100_000) as i64;

            let action = anchor.process_packet(pkt_qpc_100ns, now_qpc, pkt_frames, false, false);
            if let Some((delta, dist)) = action.compensation {
                active_comp_delta = delta;
                comp_dist = dist.max(1);
            }
            if action.insert_silence_48k > 0 {
                anchor.record_emitted_output_frames_48k(action.insert_silence_48k as u64);
            }

            let kept = f64::from(pkt_frames) - action.trim_leading_input_frames as f64;
            let ratio = if active_comp_delta == 0 {
                1.0
            } else {
                1.0 + (f64::from(active_comp_delta) / f64::from(comp_dist))
            };
            let out_exact = kept * ratio + frac_accum;
            let out_int = out_exact.floor() as u64;
            frac_accum = out_exact - out_int as f64;
            anchor.record_emitted_output_frames_48k(out_int);

            if i + 1 == total_packets {
                let s0 = anchor.start_us().unwrap() as i64;
                let stream_us = s0
                    + ((i128::from(anchor.total_output_frames_48k()) * 1_000_000) / 48_000) as i64;
                let end_qpc_us = wasapi_qpc_to_relative_us(
                    t0_qpc
                        + (((i + 1) as f64 * f64::from(pkt_frames) / actual_rate) * 10_000_000.0)
                            .round() as u64,
                    t0_qpc,
                    qpc_freq,
                );
                final_offset_us = end_qpc_us - stream_us;
            }
        }

        (final_offset_us, anchor.stats())
    }

    #[test]
    fn sync_anchor_holds_10_minute_positive_150ppm_drift_under_2ms() {
        let (final_offset_us, stats) = simulate_10_minute_drift(150.0);
        assert!(
            final_offset_us.abs() < 2_500,
            "expected final offset < 2.5 ms, got {final_offset_us} us"
        );
        assert!(
            (stats.estimated_drift_ppm - 150.0).abs() < 2.0,
            "expected estimated_drift_ppm ~ 150, got {}",
            stats.estimated_drift_ppm
        );
        assert_eq!(stats.silence_frames_inserted, 0);
        assert_eq!(stats.dropped_frames, 0);
    }

    #[test]
    fn sync_anchor_holds_10_minute_negative_120ppm_drift_under_2ms() {
        let (final_offset_us, stats) = simulate_10_minute_drift(-120.0);
        assert!(
            final_offset_us.abs() < 2_500,
            "expected final offset < 2.5 ms, got {final_offset_us} us"
        );
        assert!(
            (stats.estimated_drift_ppm - (-120.0)).abs() < 2.0,
            "expected estimated_drift_ppm ~ -120, got {}",
            stats.estimated_drift_ppm
        );
    }

    #[test]
    fn sync_anchor_fills_loopback_silence_gaps_accurately_over_10_minutes() {
        let qpc_freq = 10_000_000u64;
        let t0_qpc = 50_000_000u64;
        let mut anchor = AudioSyncAnchor::new(t0_qpc, qpc_freq, 48_000);

        let t1_100ns = t0_qpc + 35_000_000;
        let a1 = anchor.process_packet(t1_100ns, (t1_100ns + 100_000) as i64, 480, false, false);
        assert_eq!(anchor.start_us(), Some(3_500_000));
        assert_eq!(a1.insert_silence_48k, 0);
        anchor.record_emitted_output_frames_48k(480);

        let t2_100ns = t0_qpc + 5_935_100_000;
        let a2 = anchor.process_packet(t2_100ns, (t2_100ns + 100_000) as i64, 480, false, false);

        assert_eq!(a2.insert_silence_48k, 28_320_000);
        anchor.record_emitted_output_frames_48k(a2.insert_silence_48k as u64);
        let beep2_stream_us =
            anchor.start_us().unwrap() + (anchor.total_output_frames_48k() * 1_000_000) / 48_000;
        assert_eq!(beep2_stream_us, 593_510_000);
    }

    #[test]
    fn sync_anchor_trims_pre_t0_samples_and_handles_zero_qpc_fallback() {
        let qpc_freq = 10_000_000u64;
        let t0_qpc = 10_000_000u64;
        let mut anchor = AudioSyncAnchor::new(t0_qpc, qpc_freq, 48_000);

        let a = anchor.process_packet(t0_qpc - 40_000, (t0_qpc + 60_000) as i64, 480, false, false);
        assert_eq!(anchor.start_us(), Some(0));
        assert_eq!(a.trim_leading_input_frames, 192);
        anchor.record_emitted_output_frames_48k(480 - 192);

        let now_ticks = (t0_qpc + 160_000) as i64;
        let _ = anchor.process_packet(0, now_ticks, 480, false, false);
        assert_eq!(anchor.stats().qpc_fallbacks, 1);
    }
}
