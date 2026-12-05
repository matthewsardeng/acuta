use encode::{ContainerFormat, EncoderBackend, QualityMode};
use render::compute_lossless_zoom_limit;
use serde::{Deserialize, Serialize};

pub const DEFAULT_GIF_MAX_WIDTH: u32 = 1280;

pub const DEFAULT_GIF_QUALITY: u8 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportPresetId {
    #[default]
    Mp4Web,

    Mp4High,

    Mp4Pristine,

    WebmVp9,

    WebmAv1,

    WebLoop,

    WebLoopWebm,

    Gif,
}

impl ExportPresetId {
    pub const ALL: [Self; 8] = [
        Self::Mp4Web,
        Self::Mp4High,
        Self::Mp4Pristine,
        Self::WebmVp9,
        Self::WebmAv1,
        Self::WebLoop,
        Self::WebLoopWebm,
        Self::Gif,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mp4Web => "web",
            Self::Mp4High => "high",
            Self::Mp4Pristine => "pristine",
            Self::WebmVp9 => "webm_vp9",
            Self::WebmAv1 => "webm_av1",
            Self::WebLoop => "web_loop",
            Self::WebLoopWebm => "web_loop_webm",
            Self::Gif => "gif",
        }
    }

    pub fn from_str_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "web" | "mp4_web" => Self::Mp4Web,
            "high" | "mp4_high" => Self::Mp4High,
            "pristine" | "archive" | "mp4_pristine" => Self::Mp4Pristine,
            "webm" | "webm_vp9" | "vp9" => Self::WebmVp9,
            "webm_av1" | "av1" => Self::WebmAv1,
            "web_loop" | "loop" => Self::WebLoop,
            "web_loop_webm" => Self::WebLoopWebm,
            "gif" => Self::Gif,
            _ => Self::Mp4Web,
        }
    }

    pub fn spec(self) -> ExportPresetSpec {
        match self {
            Self::Mp4Web => ExportPresetSpec {
                id: self,
                label: "Web (MP4 H.264)",
                container_ext: "mp4",
                container: Some(ContainerFormat::Mp4),
                quality_mode: QualityMode::Standard,
                default_cq: 18,
                muted: false,
                looping: false,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::H264Nvenc,
                    EncoderBackend::H264Amf,
                    EncoderBackend::H264Qsv,
                    EncoderBackend::LibX264,
                ],
            },
            Self::Mp4High => ExportPresetSpec {
                id: self,
                label: "High (MP4 HEVC / AV1)",
                container_ext: "mp4",
                container: Some(ContainerFormat::Mp4),
                quality_mode: QualityMode::Standard,
                default_cq: 18,
                muted: false,
                looping: false,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::HevcNvenc,
                    EncoderBackend::HevcAmf,
                    EncoderBackend::HevcQsv,
                    EncoderBackend::Av1Nvenc,
                    EncoderBackend::Av1Amf,
                    EncoderBackend::Av1Qsv,
                    EncoderBackend::LibX265,
                    EncoderBackend::LibSvtAv1,
                ],
            },
            Self::Mp4Pristine => ExportPresetSpec {
                id: self,
                label: "Archive / Pristine (MP4 4:4:4)",
                container_ext: "mp4",
                container: Some(ContainerFormat::Mp4),
                quality_mode: QualityMode::Pristine,
                default_cq: 12,
                muted: false,
                looping: false,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::LibX264,
                    EncoderBackend::LibX265,
                    EncoderBackend::HevcNvenc,
                ],
            },
            Self::WebmVp9 => ExportPresetSpec {
                id: self,
                label: "WebM (VP9)",
                container_ext: "webm",
                container: Some(ContainerFormat::Webm),
                quality_mode: QualityMode::Standard,
                default_cq: 24,
                muted: false,
                looping: false,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![EncoderBackend::LibVpxVp9],
            },
            Self::WebmAv1 => ExportPresetSpec {
                id: self,
                label: "WebM (AV1)",
                container_ext: "webm",
                container: Some(ContainerFormat::Webm),
                quality_mode: QualityMode::Standard,
                default_cq: 24,
                muted: false,
                looping: false,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::Av1Nvenc,
                    EncoderBackend::Av1Amf,
                    EncoderBackend::Av1Qsv,
                    EncoderBackend::LibSvtAv1,
                ],
            },
            Self::WebLoop => ExportPresetSpec {
                id: self,
                label: "Web Loop (Muted MP4)",
                container_ext: "mp4",
                container: Some(ContainerFormat::Mp4),
                quality_mode: QualityMode::Standard,
                default_cq: 20,
                muted: true,
                looping: true,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::H264Nvenc,
                    EncoderBackend::H264Amf,
                    EncoderBackend::H264Qsv,
                    EncoderBackend::LibX264,
                ],
            },
            Self::WebLoopWebm => ExportPresetSpec {
                id: self,
                label: "Web Loop (Muted WebM)",
                container_ext: "webm",
                container: Some(ContainerFormat::Webm),
                quality_mode: QualityMode::Standard,
                default_cq: 24,
                muted: true,
                looping: true,
                offline_quality: true,
                default_max_width: None,
                backend_chain: vec![
                    EncoderBackend::Av1Nvenc,
                    EncoderBackend::Av1Amf,
                    EncoderBackend::Av1Qsv,
                    EncoderBackend::LibVpxVp9,
                    EncoderBackend::LibSvtAv1,
                ],
            },
            Self::Gif => ExportPresetSpec {
                id: self,
                label: "Animated GIF (gifski)",
                container_ext: "gif",
                container: None,
                quality_mode: QualityMode::Standard,
                default_cq: u32::from(DEFAULT_GIF_QUALITY),
                muted: true,
                looping: true,
                offline_quality: true,
                default_max_width: Some(DEFAULT_GIF_MAX_WIDTH),
                backend_chain: Vec::new(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPresetSpec {
    pub id: ExportPresetId,
    pub label: &'static str,
    pub container_ext: &'static str,
    pub container: Option<ContainerFormat>,
    pub quality_mode: QualityMode,
    pub default_cq: u32,
    pub muted: bool,
    pub looping: bool,
    pub offline_quality: bool,
    pub default_max_width: Option<u32>,
    pub backend_chain: Vec<EncoderBackend>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GifFps {
    Fps50,

    #[default]
    Fps33,

    Fps25,
}

impl GifFps {
    pub const ALL: [Self; 3] = [Self::Fps50, Self::Fps33, Self::Fps25];

    pub const fn nominal_fps(self) -> u32 {
        match self {
            Self::Fps50 => 50,
            Self::Fps33 => 33,
            Self::Fps25 => 25,
        }
    }

    pub const fn centiseconds(self) -> u16 {
        match self {
            Self::Fps50 => 2,
            Self::Fps33 => 3,
            Self::Fps25 => 4,
        }
    }

    pub const fn frame_duration_us(self) -> u64 {
        (self.centiseconds() as u64) * 10_000
    }

    pub const fn from_requested_fps(fps: u32) -> Self {
        if fps >= 42 {
            Self::Fps50
        } else if fps >= 29 {
            Self::Fps33
        } else {
            Self::Fps25
        }
    }
}

pub fn clamp_gif_dimensions(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let w = width.max(16);
    let h = height.max(16);
    let limit = max_width.max(16);
    if w <= limit {
        return ((w & !1).max(16), (h & !1).max(16));
    }
    let scale = f64::from(limit) / f64::from(w);
    let clamped_w = (limit & !1).max(16);
    let clamped_h = (((f64::from(h) * scale).round() as u32) & !1).max(16);
    (clamped_w, clamped_h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolutionPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
}

pub const STANDARD_RESOLUTION_PRESETS: [ResolutionPreset; 4] = [
    ResolutionPreset {
        id: "720p",
        label: "720p",
        width: 1280,
        height: 720,
    },
    ResolutionPreset {
        id: "1080p",
        label: "1080p",
        width: 1920,
        height: 1080,
    },
    ResolutionPreset {
        id: "1440p",
        label: "1440p",
        width: 2560,
        height: 1440,
    },
    ResolutionPreset {
        id: "4k",
        label: "4K",
        width: 3840,
        height: 2160,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResolutionZoomAssessment {
    pub id: &'static str,
    pub label: &'static str,
    pub width: u32,
    pub height: u32,

    pub z_max: f32,

    pub keeps_zoom_lossless: bool,

    pub recommended: bool,
}

pub fn assess_resolution_presets(
    capture_w: u32,
    capture_h: u32,
    max_project_zoom: f32,
) -> Vec<ResolutionZoomAssessment> {
    let target_zoom = if max_project_zoom.is_finite() {
        max_project_zoom.max(1.0)
    } else {
        1.0
    };

    let mut items: Vec<ResolutionZoomAssessment> = STANDARD_RESOLUTION_PRESETS
        .iter()
        .filter(|p| p.width <= capture_w && p.height <= capture_h)
        .map(|p| {
            let z_max = compute_lossless_zoom_limit(capture_w, capture_h, p.width, p.height);
            ResolutionZoomAssessment {
                id: p.id,
                label: p.label,
                width: p.width,
                height: p.height,
                z_max,
                keeps_zoom_lossless: target_zoom <= z_max + 0.005,
                recommended: false,
            }
        })
        .collect();

    if items.is_empty() && capture_w >= 16 && capture_h >= 16 {
        items.push(ResolutionZoomAssessment {
            id: "source",
            label: "Source",
            width: capture_w,
            height: capture_h,
            z_max: 1.0,
            keeps_zoom_lossless: target_zoom <= 1.005,
            recommended: false,
        });
    }

    if let Some(best_idx) = items.iter().rposition(|item| item.keeps_zoom_lossless) {
        items[best_idx].recommended = true;
    } else if let Some(first) = items.first_mut() {
        first.recommended = true;
    }

    items
}

pub fn estimate_export_size_bytes(
    preset: ExportPresetId,
    width: u32,
    height: u32,
    fps: u32,
    duration_us: u64,
    quality: Option<u32>,
    has_audio: bool,
) -> u64 {
    if duration_us == 0 {
        return 0;
    }
    let spec = preset.spec();
    let (eff_w, eff_h, eff_fps) = if preset == ExportPresetId::Gif {
        let (cw, ch) = clamp_gif_dimensions(
            width,
            height,
            spec.default_max_width.unwrap_or(DEFAULT_GIF_MAX_WIDTH),
        );
        let gfps = GifFps::from_requested_fps(fps.max(1));
        (cw, ch, gfps.nominal_fps())
    } else {
        (width.max(16), height.max(16), fps.max(1))
    };

    let duration_sec = (duration_us as f64) / 1_000_000.0;
    let pixels_per_sec = f64::from(eff_w) * f64::from(eff_h) * f64::from(eff_fps);

    let fps_efficiency = (30.0 / f64::from(eff_fps).max(1.0)).powf(0.35);
    let cq = quality.unwrap_or(spec.default_cq);
    let video_bps = match preset {
        ExportPresetId::Gif => {
            let q_scale = 0.45 + 0.75 * (f64::from(cq.clamp(1, 100)) / 100.0);
            pixels_per_sec * 0.24 * fps_efficiency * q_scale
        }
        _ => {
            let base_bpp = match preset {
                ExportPresetId::Mp4Web => 0.055,
                ExportPresetId::Mp4High => 0.042,
                ExportPresetId::Mp4Pristine => 0.115,
                ExportPresetId::WebmVp9 => 0.040,
                ExportPresetId::WebmAv1 => 0.032,
                ExportPresetId::WebLoop => 0.045,
                ExportPresetId::WebLoopWebm => 0.030,
                ExportPresetId::Gif => unreachable!(),
            };

            let delta_cq = f64::from(spec.default_cq) - f64::from(cq.clamp(8, 45));
            let quality_mult = (2.0_f64).powf((delta_cq / 6.0).clamp(-2.0, 2.0));
            pixels_per_sec * base_bpp * fps_efficiency * quality_mult
        }
    };

    let audio_bps = if has_audio && !spec.muted {
        match spec.container {
            Some(ContainerFormat::Webm) => 128_000.0,
            Some(ContainerFormat::Mp4) => 192_000.0,
            None => 0.0,
        }
    } else {
        0.0
    };

    let total_bytes = ((video_bps + audio_bps) * duration_sec / 8.0).round();
    (total_bytes.max(1024.0)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_ids_parse_and_configure_container_flags_correctly() {
        assert_eq!(ExportPresetId::from_str_id("web"), ExportPresetId::Mp4Web);
        assert_eq!(ExportPresetId::from_str_id("high"), ExportPresetId::Mp4High);
        assert_eq!(
            ExportPresetId::from_str_id("pristine"),
            ExportPresetId::Mp4Pristine
        );
        assert_eq!(
            ExportPresetId::from_str_id("webm_vp9"),
            ExportPresetId::WebmVp9
        );
        assert_eq!(
            ExportPresetId::from_str_id("webm_av1"),
            ExportPresetId::WebmAv1
        );
        assert_eq!(
            ExportPresetId::from_str_id("web_loop"),
            ExportPresetId::WebLoop
        );
        assert_eq!(ExportPresetId::from_str_id("gif"), ExportPresetId::Gif);

        let web_loop = ExportPresetId::WebLoop.spec();
        assert!(web_loop.muted);
        assert!(web_loop.looping);
        assert_eq!(web_loop.container, Some(ContainerFormat::Mp4));

        let pristine = ExportPresetId::Mp4Pristine.spec();
        assert_eq!(pristine.quality_mode, QualityMode::Pristine);
        assert!(pristine.offline_quality);

        let gif = ExportPresetId::Gif.spec();
        assert_eq!(gif.default_max_width, Some(1280));
        assert!(gif.muted && gif.looping);
    }

    #[test]
    fn gif_fps_snaps_to_50_33_25_and_clamps_width_to_1280() {
        assert_eq!(GifFps::from_requested_fps(60), GifFps::Fps50);
        assert_eq!(GifFps::from_requested_fps(50), GifFps::Fps50);
        assert_eq!(GifFps::Fps50.centiseconds(), 2);
        assert_eq!(GifFps::from_requested_fps(33), GifFps::Fps33);
        assert_eq!(GifFps::from_requested_fps(30), GifFps::Fps33);
        assert_eq!(GifFps::Fps33.centiseconds(), 3);
        assert_eq!(GifFps::from_requested_fps(25), GifFps::Fps25);
        assert_eq!(GifFps::from_requested_fps(15), GifFps::Fps25);
        assert_eq!(GifFps::Fps25.centiseconds(), 4);

        assert_eq!(clamp_gif_dimensions(1920, 1080, 1280), (1280, 720));
        assert_eq!(clamp_gif_dimensions(2560, 1440, 1280), (1280, 720));
        assert_eq!(clamp_gif_dimensions(800, 600, 1280), (800, 600));
    }

    #[test]
    fn resolution_presets_compute_z_max_and_recommend_highest_lossless_size() {
        let assessed_4k = assess_resolution_presets(3840, 2160, 1.8);
        let rec = assessed_4k.iter().find(|r| r.recommended).unwrap();
        assert_eq!(rec.id, "1080p");
        assert!((rec.z_max - 2.0).abs() < 1e-4);
        assert!(rec.keeps_zoom_lossless);

        let assessed_no_zoom = assess_resolution_presets(3840, 2160, 1.0);
        assert_eq!(
            assessed_no_zoom.iter().find(|r| r.recommended).unwrap().id,
            "4k"
        );

        let assessed_1440 = assess_resolution_presets(2560, 1440, 1.3);
        let rec_1440 = assessed_1440.iter().find(|r| r.recommended).unwrap();
        assert_eq!(rec_1440.id, "1080p");
        assert!((rec_1440.z_max - (2560.0 / 1920.0)).abs() < 1e-3);

        let assessed_1440_zoom = assess_resolution_presets(2560, 1440, 1.8);
        assert_eq!(
            assessed_1440_zoom
                .iter()
                .find(|r| r.recommended)
                .unwrap()
                .id,
            "720p"
        );
    }

    #[test]
    fn export_size_estimator_scales_with_preset_resolution_and_duration() {
        let dur_10s = 10_000_000;
        let web_1080 =
            estimate_export_size_bytes(ExportPresetId::Mp4Web, 1920, 1080, 60, dur_10s, None, true);
        let high_1080 = estimate_export_size_bytes(
            ExportPresetId::Mp4High,
            1920,
            1080,
            60,
            dur_10s,
            None,
            true,
        );
        let pristine_1080 = estimate_export_size_bytes(
            ExportPresetId::Mp4Pristine,
            1920,
            1080,
            60,
            dur_10s,
            None,
            true,
        );
        let web_720 =
            estimate_export_size_bytes(ExportPresetId::Mp4Web, 1280, 720, 60, dur_10s, None, true);
        let web_20s = estimate_export_size_bytes(
            ExportPresetId::Mp4Web,
            1920,
            1080,
            60,
            dur_10s * 2,
            None,
            true,
        );
        let gif_4k =
            estimate_export_size_bytes(ExportPresetId::Gif, 3840, 2160, 60, dur_10s, None, true);
        let gif_720 =
            estimate_export_size_bytes(ExportPresetId::Gif, 1280, 720, 50, dur_10s, None, false);

        assert!(pristine_1080 > web_1080);
        assert!(web_1080 > high_1080);
        assert!(web_1080 > web_720);
        assert!((web_20s as i64 - (web_1080 * 2) as i64).abs() <= 2);

        assert_eq!(gif_4k, gif_720);
        assert_eq!(
            estimate_export_size_bytes(ExportPresetId::Mp4Web, 1920, 1080, 60, 0, None, true),
            0
        );
    }
}
