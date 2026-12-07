use capture_win::{
    CaptureTarget, DisplayInfo, RectPx, WindowAvailability, WindowInfo, WindowSecurityStatus,
};
use encode::{DualAudioConfig, QualityMode};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use telemetry_format::{
    CaptureTargetKind, CaptureTargetManifest, MonitorManifest, RationalHz, RectPxManifest,
    SizePxManifest, WindowManifest,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_device_id: Option<String>,
    #[serde(default)]
    pub quality_mode: QualityMode,
    #[serde(default)]
    pub include_cursor_for_debug: bool,
}

pub fn build_dual_audio_config(
    req: &StartRecordingRequest,
    output_dir: &Path,
    t0_qpc: u64,
    qpc_freq: u64,
) -> Option<DualAudioConfig> {
    if !req.record_system && !req.record_mic {
        return None;
    }
    Some(DualAudioConfig {
        output_dir: output_dir.to_path_buf(),
        t0_qpc,
        qpc_freq,
        record_system: req.record_system,
        system_device_id: crate::hotkey::normalize_device_id(req.system_device_id.clone()),
        record_mic: req.record_mic,
        mic_device_id: crate::hotkey::normalize_device_id(req.mic_device_id.clone()),
    })
}

pub fn validate_window_target_state(
    availability: WindowAvailability,
    security: WindowSecurityStatus,
) -> Result<(), String> {
    match availability {
        WindowAvailability::Closed => {
            return Err("Selected window was closed. Choose another open window.".to_string());
        }
        WindowAvailability::Minimized => {
            return Err(
                "Selected window is minimized. Restore it from the taskbar before recording."
                    .to_string(),
            );
        }
        WindowAvailability::HiddenOrCloaked => {
            return Err(
                "Selected window is hidden or on another desktop. Bring it into view before recording."
                    .to_string(),
            );
        }
        WindowAvailability::Capturable => {}
    }
    if security.is_elevated {
        return Err(
            "Selected window is running as Administrator. Run Acuta as Administrator to capture it."
                .to_string(),
        );
    }
    Ok(())
}

pub(super) fn even_floor(v: u32) -> u32 {
    let clamped = v.max(16);
    clamped - (clamped % 2)
}

pub(super) fn clamp_even_rect(r: RectPx) -> RectPx {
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

pub(super) struct ResolvedTarget {
    pub capture_target: CaptureTarget,
    pub target_manifest: CaptureTargetManifest,
    pub adapter_luid: Option<(i32, u32)>,
    pub default_fps: f64,
}

pub(super) fn resolve_target_metadata(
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

pub(super) fn adapter_name_for_luid(luid: Option<(i32, u32)>) -> String {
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

pub(super) fn create_unique_recording_folder(root: &Path) -> Result<PathBuf, String> {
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
    use std::time::Duration;

    #[test]
    fn recording_folder_name_formats_known_utc_epoch_accurately() {
        let name = format_recording_folder_name(UNIX_EPOCH + Duration::from_secs(1_796_391_909));
        assert_eq!(name, "rec_2026-12-04_134509");
    }

    #[test]
    fn build_dual_audio_config_wires_selected_devices_and_normalizes_blank_ids() {
        let req = StartRecordingRequest {
            target: StartTargetRequest::Display {
                display_id: "\\\\.\\DISPLAY1".to_string(),
            },
            fps_cap: Some(60.0),
            record_mic: true,
            record_system: true,
            mic_device_id: Some("  {mic-endpoint-1}  ".to_string()),
            system_device_id: Some("   ".to_string()),
            quality_mode: QualityMode::Standard,
            include_cursor_for_debug: false,
        };
        let cfg = build_dual_audio_config(&req, Path::new("C:\\Recordings\\r1"), 42, 10_000_000)
            .expect("audio config expected when mic or system enabled");
        assert!(cfg.record_mic);
        assert!(cfg.record_system);
        assert_eq!(cfg.mic_device_id.as_deref(), Some("{mic-endpoint-1}"));
        assert_eq!(cfg.system_device_id, None);
        assert_eq!(cfg.t0_qpc, 42);
        assert_eq!(cfg.qpc_freq, 10_000_000);

        let disabled = StartRecordingRequest {
            record_mic: false,
            record_system: false,
            ..req
        };
        assert!(
            build_dual_audio_config(&disabled, Path::new("C:\\Recordings\\r2"), 0, 1).is_none()
        );
    }

    #[test]
    fn validate_window_target_state_rejects_closed_minimized_hidden_and_elevated() {
        let normal_sec = WindowSecurityStatus::default();
        assert!(validate_window_target_state(WindowAvailability::Capturable, normal_sec).is_ok());

        for bad in [
            WindowAvailability::Closed,
            WindowAvailability::Minimized,
            WindowAvailability::HiddenOrCloaked,
        ] {
            assert!(validate_window_target_state(bad, normal_sec).is_err());
        }

        let elevated_sec = WindowSecurityStatus {
            is_elevated: true,
            ..Default::default()
        };
        assert!(
            validate_window_target_state(WindowAvailability::Capturable, elevated_sec).is_err()
        );
    }
}
