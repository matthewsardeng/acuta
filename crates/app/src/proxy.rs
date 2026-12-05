use crate::validate_reveal_folder_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use telemetry_format::RecordingManifest;

const PROXY_SUFFIX: &str = ".h264.mp4";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProxyStatus {
    Idle,
    Generating,
    Ready { proxy_path: String },
    Failed { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyStatusEvent {
    pub recording_folder: String,
    pub status: ProxyStatus,
}

pub fn proxies_root(recordings_root: &Path) -> PathBuf {
    recordings_root.join("proxies")
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('.');
    if trimmed.is_empty() {
        "recording".to_string()
    } else {
        trimmed.to_string()
    }
}

fn short_path_hash(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

pub fn proxy_path_for_recording(
    recording_dir: &Path,
    recordings_root: &Path,
) -> Result<PathBuf, String> {
    let valid_dir = validate_reveal_folder_path(recording_dir, recordings_root)?;
    let raw_name = valid_dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".to_string());
    let slug = sanitize_slug(&raw_name);
    let hash = short_path_hash(&valid_dir);
    Ok(proxies_root(recordings_root).join(format!("{slug}_{hash}{PROXY_SUFFIX}")))
}

pub fn resolve_ffmpeg_exe() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(dir) = encode::discover_ffmpeg_bin_dir() {
            let candidate = dir.join("ffmpeg.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from("ffmpeg.exe")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("ffmpeg")
    }
}

pub fn generate_proxy_sync(src_video: &Path, dst_proxy: &Path) -> Result<(), String> {
    if !src_video.is_file() {
        return Err("source video file does not exist".to_string());
    }
    if let Some(parent) = dst_proxy.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create proxies dir failed: {e}"))?;
    }

    let tmp_path = dst_proxy.with_extension("tmp.mp4");
    let _ = std::fs::remove_file(&tmp_path);

    let ffmpeg = resolve_ffmpeg_exe();
    let output = Command::new(&ffmpeg)
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(src_video)
        .arg("-map")
        .arg("0:v:0")
        .arg("-c:v")
        .arg("libx264")
        .arg("-profile:v")
        .arg("high")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-preset")
        .arg("ultrafast")
        .arg("-crf")
        .arg("20")
        .arg("-g")
        .arg("30")
        .arg("-keyint_min")
        .arg("30")
        .arg("-sc_threshold")
        .arg("0")
        .arg("-color_primaries")
        .arg("bt709")
        .arg("-color_trc")
        .arg("bt709")
        .arg("-colorspace")
        .arg("bt709")
        .arg("-color_range")
        .arg("tv")
        .arg("-movflags")
        .arg("frag_keyframe+empty_moov+default_base_moof")
        .arg("-an")
        .arg(&tmp_path)
        .output()
        .map_err(|e| format!("failed to launch ffmpeg ({}): {e}", ffmpeg.display()))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg proxy encode failed: {}", stderr.trim()));
    }

    std::fs::rename(&tmp_path, dst_proxy).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("commit proxy file failed: {e}")
    })?;
    Ok(())
}

#[derive(Default)]
pub struct ProxyManager {
    states: Mutex<HashMap<PathBuf, ProxyStatus>>,
}

impl ProxyManager {
    pub fn status(&self, recording_dir: &Path, recordings_root: &Path) -> ProxyStatus {
        let Ok(valid_dir) = validate_reveal_folder_path(recording_dir, recordings_root) else {
            return ProxyStatus::Idle;
        };
        if let Ok(guard) = self.states.lock() {
            if let Some(state) = guard.get(&valid_dir) {
                return state.clone();
            }
        }
        if let Ok(proxy_path) = proxy_path_for_recording(&valid_dir, recordings_root) {
            if proxy_path
                .metadata()
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false)
            {
                return ProxyStatus::Ready {
                    proxy_path: proxy_path.to_string_lossy().into_owned(),
                };
            }
        }
        ProxyStatus::Idle
    }

    pub fn ensure_background<F>(
        self: &Arc<Self>,
        recording_dir: &Path,
        recordings_root: &Path,
        on_update: F,
    ) -> Result<ProxyStatus, String>
    where
        F: Fn(ProxyStatusEvent) + Send + 'static,
    {
        let valid_dir = validate_reveal_folder_path(recording_dir, recordings_root)?;
        let proxy_path = proxy_path_for_recording(&valid_dir, recordings_root)?;

        if proxy_path
            .metadata()
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
        {
            let ready = ProxyStatus::Ready {
                proxy_path: proxy_path.to_string_lossy().into_owned(),
            };
            if let Ok(mut guard) = self.states.lock() {
                guard.insert(valid_dir, ready.clone());
            }
            return Ok(ready);
        }

        {
            let mut guard = self.states.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ProxyStatus::Generating) = guard.get(&valid_dir) {
                return Ok(ProxyStatus::Generating);
            }
            guard.insert(valid_dir.clone(), ProxyStatus::Generating);
        }

        let manifest = RecordingManifest::read_from_file(&valid_dir.join("recording.json"))
            .map_err(|e| format!("failed to read recording.json: {e}"))?;
        let video_name = manifest
            .video
            .as_ref()
            .map(|v| v.file.as_str())
            .unwrap_or("screen.mp4");
        let src_video = valid_dir
            .join(video_name)
            .canonicalize()
            .map_err(|e| format!("source video missing: {e}"))?;
        if !src_video.starts_with(&valid_dir) {
            return Err("refusing to proxy video outside recording folder".to_string());
        }

        let mgr = Arc::clone(self);
        let dir_str = valid_dir.to_string_lossy().into_owned();
        on_update(ProxyStatusEvent {
            recording_folder: dir_str.clone(),
            status: ProxyStatus::Generating,
        });

        std::thread::Builder::new()
            .name("recorder-preview-proxy".to_string())
            .spawn(move || {
                let next_status = match generate_proxy_sync(&src_video, &proxy_path) {
                    Ok(()) => ProxyStatus::Ready {
                        proxy_path: proxy_path.to_string_lossy().into_owned(),
                    },
                    Err(error) => ProxyStatus::Failed { error },
                };
                if let Ok(mut guard) = mgr.states.lock() {
                    guard.insert(valid_dir, next_status.clone());
                }
                on_update(ProxyStatusEvent {
                    recording_folder: dir_str,
                    status: next_status,
                });
            })
            .map_err(|e| format!("failed to spawn proxy thread: {e}"))?;

        Ok(ProxyStatus::Generating)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_path_lives_outside_immutable_recording_folder() {
        let root = std::env::temp_dir().join(format!("recorder_proxy_path_{}", std::process::id()));
        let rec = root.join("rec_2026-12-05_100000");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&rec).unwrap();
        std::fs::write(rec.join("recording.json"), "{}").unwrap();

        let p = proxy_path_for_recording(&rec, &root).expect("proxy path");
        assert!(p.starts_with(proxies_root(&root)));
        assert!(!p.starts_with(&rec));
        assert!(p.to_string_lossy().ends_with(PROXY_SUFFIX));

        let _ = std::fs::remove_dir_all(&root);
    }
}
