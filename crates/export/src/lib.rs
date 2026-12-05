pub mod audio;
#[cfg(target_os = "windows")]
pub(crate) mod d3d_interop;
#[cfg(target_os = "windows")]
pub mod decoder;
#[cfg(target_os = "windows")]
pub mod gif;
pub mod metrics;
#[cfg(target_os = "windows")]
pub mod pipeline;
pub mod presets;
#[cfg(target_os = "windows")]
pub mod renderer;
pub mod schedule;

#[cfg(target_os = "windows")]
pub use audio::{decode_audio_file_48k, prepare_export_audio};
pub use audio::{
    denoise_mic_rnnoise_48k, mix_audio_tracks, resample_pcm_drift_compensated,
    resolve_export_drift_ppm, us_to_samples_48k, AudioMixTrackInput, DecodedAudioTrack, MixedAudio,
    CUT_FADE_SAMPLES, EXPORT_AUDIO_CHANNELS, EXPORT_AUDIO_SAMPLE_RATE,
};

#[cfg(target_os = "windows")]
pub use decoder::{DecodedSourceFrame, FfmpegVideoDecoder, SourceChroma};
#[cfg(target_os = "windows")]
pub use gif::{
    parse_gif_frame_delays_cs, run_gif_encoder, GifEncodeConfig, GifEncodeResult, GifFrameSchedule,
};
#[cfg(target_os = "windows")]
pub use metrics::decoded_source_frame_to_rgba;
pub use metrics::{
    bgra_to_rgba_tight, compute_rgba_psnr, compute_temporal_shimmer,
    compute_tracked_region_shimmer, crop_bgra_to_rgba, delta_e_2000_lab, delta_e_2000_srgb,
    generate_4k_zoom_fidelity_bgra, generate_golden_parity_bgra, mean_patch_rgb,
    measure_video_ssim_and_vmaf_against_rgba_ref, parse_ffmpeg_ssim_and_vmaf,
    resolve_ffmpeg_executable, srgb_u8_to_lab_d65, FfmpegQualityScores, ImagePsnrStats,
    ParityPatch, ShimmerStats, TrackedRegionShimmerStats,
};
#[cfg(target_os = "windows")]
pub use pipeline::{export_project, ExportError, ExportProgress, ExportRequest, ExportStats};
pub use presets::{
    assess_resolution_presets, clamp_gif_dimensions, estimate_export_size_bytes, ExportPresetId,
    ExportPresetSpec, GifFps, ResolutionPreset, ResolutionZoomAssessment, DEFAULT_GIF_MAX_WIDTH,
    DEFAULT_GIF_QUALITY, STANDARD_RESOLUTION_PRESETS,
};
pub use render::UpscaleMode;
#[cfg(target_os = "windows")]
pub use renderer::{NativeExportRenderer, RenderedFrame, RING_DEPTH};
pub use schedule::{normalize_edits, CfrExportSchedule, HasPtsUs, SourceFrameSelector};
