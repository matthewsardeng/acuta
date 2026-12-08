use crate::demux::{
    demux_mp4_file, encode_base64, read_sample_batch_binary, DemuxSample, PreviewSampleMeta,
};
use crate::proxy::{proxy_path_for_recording, ProxyManager, ProxyStatus};
use crate::validate_reveal_folder_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use telemetry_format::{
    read_recovering, AudioTrackKind, CaptureTargetKind, FileHeader, RecordingManifest,
    TelemetryTimeline,
};

const MAX_MEDIA_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingFolderSummary {
    pub folder: String,
    pub name: String,
    pub active_duration_ms: u64,
    pub has_video: bool,
    pub has_telemetry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<CaptureTargetKind>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryDebugSession {
    pub folder: String,
    pub media_url: Option<String>,
    pub has_telemetry: bool,
    pub frame_rate_hint: f64,
    pub manifest: RecordingManifest,
    pub timeline: TelemetryTimeline,
    #[serde(default)]
    pub cursor_bitmap_urls: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewAudioTrack {
    pub kind: AudioTrackKind,
    pub url: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub start_us: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewIndexPayload {
    pub recording_folder: String,
    pub is_proxy: bool,
    pub proxy_status: ProxyStatus,
    pub codec: String,
    pub description_b64: String,
    pub width: u32,
    pub height: u32,
    pub duration_us: u64,
    pub frame_rate_hint: f64,
    pub samples_base_url: String,
    pub sample_count: usize,
    pub samples: Vec<PreviewSampleMeta>,
    pub audio_tracks: Vec<PreviewAudioTrack>,
}

pub struct RegisteredDemuxTrack {
    pub file_path: PathBuf,
    pub samples: Vec<DemuxSample>,
}

#[derive(Default)]
pub struct MediaRegistry {
    next_id: AtomicU64,
    files: Mutex<HashMap<String, PathBuf>>,
    audio_files: Mutex<HashMap<String, PathBuf>>,
    image_files: Mutex<HashMap<String, PathBuf>>,
    demux_tracks: Mutex<HashMap<String, Arc<RegisteredDemuxTrack>>>,
}

impl MediaRegistry {
    pub fn register_video(&self, canonical_video_path: PathBuf) -> String {
        let mut guard = self.files.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((existing_token, _)) = guard
            .iter()
            .find(|(_, path)| *path == &canonical_video_path)
        {
            return existing_token.clone();
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let token = format!("rec-{id:016x}");
        guard.insert(token.clone(), canonical_video_path);
        token
    }

    pub fn resolve(&self, token: &str) -> Option<PathBuf> {
        let guard = self.files.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(token).cloned()
    }

    pub fn register_audio(&self, canonical_audio_path: PathBuf) -> String {
        let mut guard = self.audio_files.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((existing_token, _)) = guard
            .iter()
            .find(|(_, path)| *path == &canonical_audio_path)
        {
            return existing_token.clone();
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let token = format!("aud-{id:016x}");
        guard.insert(token.clone(), canonical_audio_path);
        token
    }

    pub fn resolve_audio(&self, token: &str) -> Option<PathBuf> {
        let guard = self.audio_files.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(token).cloned()
    }

    pub fn register_image(&self, canonical_image_path: PathBuf) -> String {
        let mut guard = self.image_files.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((existing_token, _)) = guard
            .iter()
            .find(|(_, path)| *path == &canonical_image_path)
        {
            return existing_token.clone();
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let token = format!("img-{id:016x}");
        guard.insert(token.clone(), canonical_image_path);
        token
    }

    pub fn resolve_image(&self, token: &str) -> Option<PathBuf> {
        let guard = self.image_files.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(token).cloned()
    }

    pub fn register_demux_track(
        &self,
        canonical_video_path: PathBuf,
        samples: Vec<DemuxSample>,
    ) -> String {
        let mut guard = self.demux_tracks.lock().unwrap_or_else(|e| e.into_inner());
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let token = format!("dmx-{id:016x}");
        guard.insert(
            token.clone(),
            Arc::new(RegisteredDemuxTrack {
                file_path: canonical_video_path,
                samples,
            }),
        );
        token
    }

    pub fn resolve_demux_track(&self, token: &str) -> Option<Arc<RegisteredDemuxTrack>> {
        let guard = self.demux_tracks.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(token).cloned()
    }
}

pub fn media_url_for_token(token: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://recorder-media.localhost/video/{token}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("recorder-media://localhost/video/{token}")
    }
}

pub fn samples_url_for_token(token: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://recorder-media.localhost/samples/{token}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("recorder-media://localhost/samples/{token}")
    }
}

pub fn audio_url_for_token(token: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://recorder-media.localhost/audio/{token}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("recorder-media://localhost/audio/{token}")
    }
}

pub fn image_url_for_token(token: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://recorder-media.localhost/image/{token}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("recorder-media://localhost/image/{token}")
    }
}

pub fn register_background_image_file(
    path: &Path,
    registry: &MediaRegistry,
) -> Result<String, String> {
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("invalid background image path: {e}"))?;
    if !canonical.is_file() {
        return Err("background image path is not a file".to_string());
    }
    let ext = canonical
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err(format!("unsupported background image extension '.{ext}'"));
    }
    let tok = registry.register_image(canonical);
    Ok(image_url_for_token(&tok))
}

pub fn parse_http_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;

    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;

    if start_s.is_empty() {
        let suffix: u64 = end_s.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }

    let start: u64 = start_s.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }

    let end = if end_s.trim().is_empty() {
        (start.saturating_add(MAX_MEDIA_CHUNK_BYTES - 1)).min(total_len - 1)
    } else {
        let parsed: u64 = end_s.trim().parse().ok()?;
        if parsed < start {
            return None;
        }
        parsed.min(total_len - 1)
    };

    Some((start, end))
}

pub fn read_file_range(path: &Path, start: u64, end: u64) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("open media file failed: {e}"))?;
    let len = end.saturating_sub(start).saturating_add(1) as usize;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| format!("seek media file failed: {e}"))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)
        .map_err(|e| format!("read media range failed: {e}"))?;
    Ok(buf)
}

fn parse_query_usize(query: &str, key: &str) -> Option<usize> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return v.parse::<usize>().ok();
            }
        }
    }
    None
}

fn serve_file_with_range(
    file_path: &Path,
    content_type: &str,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let Ok(meta) = std::fs::metadata(file_path) else {
        return tauri::http::Response::builder()
            .status(404)
            .header("Content-Type", "text/plain")
            .body(b"media file missing".to_vec())
            .unwrap_or_default();
    };
    let total_len = meta.len();

    let range_header = request.headers().get("range").and_then(|v| v.to_str().ok());

    if let Some(range_str) = range_header {
        let Some((start, end)) = parse_http_range(range_str, total_len) else {
            return tauri::http::Response::builder()
                .status(416)
                .header("Content-Range", format!("bytes */{total_len}"))
                .body(Vec::new())
                .unwrap_or_default();
        };
        let Ok(chunk) = read_file_range(file_path, start, end) else {
            return tauri::http::Response::builder()
                .status(500)
                .body(Vec::new())
                .unwrap_or_default();
        };
        return tauri::http::Response::builder()
            .status(206)
            .header("Content-Type", content_type)
            .header("Accept-Ranges", "bytes")
            .header("Content-Range", format!("bytes {start}-{end}/{total_len}"))
            .header("Content-Length", chunk.len().to_string())
            .header("Access-Control-Allow-Origin", "*")
            .body(chunk)
            .unwrap_or_default();
    }

    if total_len == 0 {
        return tauri::http::Response::builder()
            .status(200)
            .header("Content-Type", content_type)
            .header("Accept-Ranges", "bytes")
            .header("Content-Length", "0")
            .header("Access-Control-Allow-Origin", "*")
            .body(Vec::new())
            .unwrap_or_default();
    }

    let end = total_len - 1;
    let Ok(body) = read_file_range(file_path, 0, end) else {
        return tauri::http::Response::builder()
            .status(500)
            .body(Vec::new())
            .unwrap_or_default();
    };
    tauri::http::Response::builder()
        .status(200)
        .header("Content-Type", content_type)
        .header("Accept-Ranges", "bytes")
        .header("Content-Length", body.len().to_string())
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_default()
}

pub fn handle_media_request(
    registry: &MediaRegistry,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let path = request.uri().path();

    if let Some(token) = path.strip_prefix("/samples/") {
        let Some(track) = registry.resolve_demux_track(token.trim()) else {
            return tauri::http::Response::builder()
                .status(404)
                .header("Content-Type", "text/plain")
                .body(b"demux token not found".to_vec())
                .unwrap_or_default();
        };
        let query = request.uri().query().unwrap_or("");
        let start = parse_query_usize(query, "start").unwrap_or(0);
        let count = parse_query_usize(query, "count").unwrap_or(16);
        return match read_sample_batch_binary(&track.file_path, &track.samples, start, count) {
            Ok(body) => tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", "application/octet-stream")
                .header("Content-Length", body.len().to_string())
                .header("Access-Control-Allow-Origin", "*")
                .body(body)
                .unwrap_or_default(),
            Err(err) => tauri::http::Response::builder()
                .status(500)
                .header("Content-Type", "text/plain")
                .body(err.into_bytes())
                .unwrap_or_default(),
        };
    }

    if let Some(token) = path.strip_prefix("/audio/") {
        let Some(file_path) = registry.resolve_audio(token.trim()) else {
            return tauri::http::Response::builder()
                .status(404)
                .header("Content-Type", "text/plain")
                .body(b"audio token not found".to_vec())
                .unwrap_or_default();
        };
        let mime = match file_path.extension().and_then(|e| e.to_str()) {
            Some("wav") => "audio/wav",
            Some("flac") => "audio/flac",
            _ => "audio/ogg",
        };
        return serve_file_with_range(&file_path, mime, request);
    }

    if let Some(token) = path.strip_prefix("/image/") {
        let Some(file_path) = registry.resolve_image(token.trim()) else {
            return tauri::http::Response::builder()
                .status(404)
                .header("Content-Type", "text/plain")
                .body(b"image token not found".to_vec())
                .unwrap_or_default();
        };
        let mime = match file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("webp") => "image/webp",
            _ => "image/png",
        };
        return serve_file_with_range(&file_path, mime, request);
    }

    let token = path.strip_prefix("/video/").unwrap_or("").trim();
    let Some(file_path) = registry.resolve(token) else {
        return tauri::http::Response::builder()
            .status(404)
            .header("Content-Type", "text/plain")
            .body(b"media token not found".to_vec())
            .unwrap_or_default();
    };
    serve_file_with_range(&file_path, "video/mp4", request)
}

pub fn list_recent_recordings(recordings_root: &Path, limit: usize) -> Vec<RecordingFolderSummary> {
    let Ok(entries) = std::fs::read_dir(recordings_root) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("recording.json");
        if !manifest_path.is_file() {
            continue;
        }
        let Ok(manifest) = RecordingManifest::read_from_file(&manifest_path) else {
            continue;
        };
        let active_duration_ms = manifest
            .segments
            .iter()
            .map(|s| s.end_us.saturating_sub(s.start_us))
            .sum::<u64>()
            / 1_000;
        let video_file = manifest
            .video
            .as_ref()
            .map(|v| v.file.as_str())
            .unwrap_or("screen.mp4");
        let has_video = dir.join(video_file).is_file();
        let has_telemetry = dir.join("telemetry.bin").is_file();
        let (width, height) = manifest
            .video
            .as_ref()
            .map(|v| (v.width, v.height))
            .or_else(|| {
                manifest
                    .target
                    .as_ref()
                    .map(|t| (t.output_size_px.width, t.output_size_px.height))
            })
            .unwrap_or((0, 0));

        let canonical_dir = dir.canonicalize().unwrap_or(dir);
        items.push(RecordingFolderSummary {
            folder: crate::export_manager::format_path_for_explorer(&canonical_dir),
            name: entry.file_name().to_string_lossy().into_owned(),
            active_duration_ms,
            has_video,
            has_telemetry,
            target_kind: manifest.target.as_ref().map(|t| t.kind),
            width,
            height,
        });
    }

    items.sort_by(|a, b| b.name.cmp(&a.name));
    items.truncate(limit);
    items
}

pub fn register_recording_video(
    valid_dir: &Path,
    manifest: &RecordingManifest,
    registry: &MediaRegistry,
) -> Result<Option<String>, String> {
    let video_name = manifest
        .video
        .as_ref()
        .map(|v| v.file.as_str())
        .unwrap_or("screen.mp4");
    let video_candidate = valid_dir.join(video_name);
    if !video_candidate.is_file() {
        return Ok(None);
    }
    let canonical = video_candidate
        .canonicalize()
        .map_err(|e| format!("invalid video file path: {e}"))?;
    if !canonical.starts_with(valid_dir) {
        return Err("refusing to open video file outside recording folder".to_string());
    }
    let token = registry.register_video(canonical);
    Ok(Some(media_url_for_token(&token)))
}

pub fn infer_frame_rate_hint(manifest: &RecordingManifest) -> f64 {
    manifest
        .video
        .as_ref()
        .and_then(|v| v.fps_cap)
        .filter(|&fps| fps.is_finite() && fps >= 1.0)
        .or_else(|| {
            manifest
                .target
                .as_ref()
                .and_then(|t| t.monitor.as_ref())
                .map(|m| {
                    if m.refresh_hz.den == 0 {
                        60.0
                    } else {
                        f64::from(m.refresh_hz.num) / f64::from(m.refresh_hz.den)
                    }
                })
        })
        .unwrap_or(60.0)
}

pub fn load_debug_session(
    folder: &Path,
    recordings_root: &Path,
    registry: &MediaRegistry,
) -> Result<TelemetryDebugSession, String> {
    let valid_dir = validate_reveal_folder_path(folder, recordings_root)?;
    let manifest_path = valid_dir.join("recording.json");
    let manifest = RecordingManifest::read_from_file(&manifest_path)
        .map_err(|e| format!("failed to read recording.json: {e}"))?;

    let media_url = register_recording_video(&valid_dir, &manifest, registry)?;

    let telemetry_path = valid_dir.join("telemetry.bin");
    let (has_telemetry, timeline) = if telemetry_path.is_file() {
        let file = File::open(&telemetry_path)
            .map_err(|e| format!("failed to open telemetry.bin: {e}"))?;
        let recovered = read_recovering(BufReader::new(file))
            .map_err(|e| format!("failed to decode telemetry.bin: {e}"))?;
        (true, TelemetryTimeline::from_recovered(&recovered))
    } else {
        (
            false,
            TelemetryTimeline::from_records(
                FileHeader::new(manifest.qpc_freq, manifest.t0_qpc),
                &[],
                0,
                true,
            ),
        )
    };

    let frame_rate_hint = infer_frame_rate_hint(&manifest);

    let mut cursor_bitmap_urls = HashMap::new();
    for def in timeline.cursor_shape_defs.values() {
        if let Some(ref rel_png) = def.png_file {
            let candidate = valid_dir.join(rel_png);
            if let Ok(canonical) = candidate.canonicalize() {
                if canonical.starts_with(&valid_dir)
                    && canonical.is_file()
                    && canonical
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                {
                    let tok = registry.register_image(canonical);
                    cursor_bitmap_urls.insert(rel_png.clone(), image_url_for_token(&tok));
                }
            }
        }
    }

    Ok(TelemetryDebugSession {
        folder: crate::export_manager::format_path_for_explorer(&valid_dir),
        media_url,
        has_telemetry,
        frame_rate_hint,
        manifest,
        timeline,
        cursor_bitmap_urls,
    })
}

pub fn load_preview_index(
    folder: &Path,
    recordings_root: &Path,
    use_proxy: bool,
    registry: &MediaRegistry,
    proxy_manager: &ProxyManager,
) -> Result<PreviewIndexPayload, String> {
    let valid_dir = validate_reveal_folder_path(folder, recordings_root)?;
    let manifest = RecordingManifest::read_from_file(&valid_dir.join("recording.json"))
        .map_err(|e| format!("failed to read recording.json: {e}"))?;

    let proxy_status = proxy_manager.status(&valid_dir, recordings_root);
    let (canonical_video, is_proxy) = if use_proxy {
        let proxy_path = proxy_path_for_recording(&valid_dir, recordings_root)?;
        if !proxy_path.is_file() {
            return Err("preview proxy has not been generated yet".to_string());
        }
        let canonical = proxy_path
            .canonicalize()
            .map_err(|e| format!("invalid proxy path: {e}"))?;
        (canonical, true)
    } else {
        let video_name = manifest
            .video
            .as_ref()
            .map(|v| v.file.as_str())
            .unwrap_or("screen.mp4");
        let candidate = valid_dir.join(video_name);
        let canonical = candidate
            .canonicalize()
            .map_err(|e| format!("source video missing: {e}"))?;
        if !canonical.starts_with(&valid_dir) {
            return Err("refusing to demux video outside recording folder".to_string());
        }
        (canonical, false)
    };

    let demuxed = demux_mp4_file(&canonical_video)?;
    let sample_metas: Vec<PreviewSampleMeta> = demuxed
        .samples
        .iter()
        .map(PreviewSampleMeta::from)
        .collect();
    let sample_count = sample_metas.len();
    let token = registry.register_demux_track(canonical_video, demuxed.samples);

    let mut audio_tracks = Vec::new();
    for track in &manifest.audio_tracks {
        let candidate = valid_dir.join(&track.file);
        if let Ok(canonical) = candidate.canonicalize() {
            if canonical.starts_with(&valid_dir) && canonical.is_file() {
                let aud_tok = registry.register_audio(canonical);
                audio_tracks.push(PreviewAudioTrack {
                    kind: track.kind,
                    url: audio_url_for_token(&aud_tok),
                    sample_rate: track.sample_rate,
                    channels: track.channels,
                    start_us: track.start_us,
                });
            }
        }
    }

    Ok(PreviewIndexPayload {
        recording_folder: crate::export_manager::format_path_for_explorer(&valid_dir),
        is_proxy,
        proxy_status,
        codec: demuxed.codec,
        description_b64: encode_base64(&demuxed.description),
        width: demuxed.width,
        height: demuxed.height,
        duration_us: demuxed.duration_us,
        frame_rate_hint: infer_frame_rate_hint(&manifest),
        samples_base_url: samples_url_for_token(&token),
        sample_count,
        samples: sample_metas,
        audio_tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use telemetry_format::{
        ButtonAction, MouseButton, TelemetryPayload, TelemetryWriter, VideoTrackMetadata,
    };

    #[test]
    fn http_range_parser_handles_open_closed_suffix_and_invalid_ranges() {
        assert_eq!(parse_http_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_http_range("bytes=100-", 500), Some((100, 499)));
        assert_eq!(parse_http_range("bytes=-50", 500), Some((450, 499)));
        assert_eq!(parse_http_range("bytes=0-9999", 500), Some((0, 499)));
        assert_eq!(parse_http_range("bytes=500-600", 500), None);
        assert_eq!(parse_http_range("bytes=200-100", 500), None);
        assert_eq!(parse_http_range("items=0-10", 500), None);
    }

    #[test]
    fn load_debug_session_loads_manifest_telemetry_and_blocks_video_path_traversal() {
        let root = std::env::temp_dir().join(format!("recorder_dbg_test_{}", std::process::id()));
        let rec = root.join("rec_2026-12-05_080000");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&rec).unwrap();

        let mut manifest = RecordingManifest::new(10_000_000, 1000);
        manifest.video = Some(VideoTrackMetadata {
            file: "screen.mp4".to_string(),
            codec: "hevc".to_string(),
            chroma: "4:2:0".to_string(),
            width: 1920,
            height: 1080,
            fps_cap: Some(60.0),
            vfr: true,
            color_space: "bt709_limited".to_string(),
            dropped_frames: 0,
            encoder_telemetry: None,
        });
        manifest.write_to_file(&rec.join("recording.json")).unwrap();
        std::fs::write(rec.join("screen.mp4"), b"0123456789abcdef").unwrap();

        let file = File::create(rec.join("telemetry.bin")).unwrap();
        let mut w = TelemetryWriter::create(file, 10_000_000, 1000).unwrap();
        w.write_record(10_000, &TelemetryPayload::Move { x: 400, y: 250 })
            .unwrap();
        w.write_record(
            20_000,
            &TelemetryPayload::Button {
                x: 400,
                y: 250,
                button: MouseButton::Left,
                action: ButtonAction::Down,
            },
        )
        .unwrap();
        w.flush().unwrap();

        let registry = MediaRegistry::default();
        let session = load_debug_session(&rec, &root, &registry).unwrap();
        let listed = list_recent_recordings(&root, 10);
        assert_eq!(listed.len(), 1);
        assert_eq!(session.folder, listed[0].folder);
        assert!(session.has_telemetry);
        assert_eq!(session.frame_rate_hint, 60.0);
        assert_eq!(session.timeline.move_t_us, vec![10_000]);
        assert_eq!(session.timeline.derived_gestures.len(), 1);
        assert!(session.media_url.is_some());

        let token = session
            .media_url
            .as_deref()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        let req = tauri::http::Request::builder()
            .uri(format!("http://recorder-media.localhost/video/{token}"))
            .header("range", "bytes=4-9")
            .body(Vec::new())
            .unwrap();
        let resp = handle_media_request(&registry, &req);
        assert_eq!(resp.status(), 206);
        assert_eq!(resp.body(), b"456789");

        std::fs::write(root.join("secret.mp4"), b"secret").unwrap();
        manifest.video.as_mut().unwrap().file = "../secret.mp4".to_string();
        manifest.write_to_file(&rec.join("recording.json")).unwrap();
        assert!(load_debug_session(&rec, &root, &registry).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
