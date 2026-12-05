use crate::{
    ButtonAction, CaptureTargetKind, CaptureTargetManifest, CaretRect, CursorShapeDef, FileHeader,
    FocusRect, Marker, MouseButton, ReadStopReason, RecoveredTelemetryLog, RectPxManifest,
    TelemetryPayload, TelemetryRecord, WindowBounds, WindowState,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CLICK_MAX_DISTANCE_PX: f64 = 6.0;

pub const CLICK_MAX_DURATION_US: u64 = 500_000;

pub const WINDOW_INTERP_MAX_GAP_US: u64 = 250_000;

pub const DEFAULT_CLICK_MARKER_WINDOW_US: u64 = 450_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointerGestureKind {
    Click,
    Drag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedGesture {
    pub kind: PointerGestureKind,
    pub button: MouseButton,
    pub down_t_us: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_t_us: Option<u64>,
    pub down_x: i32,
    pub down_y: i32,
    pub up_x: i32,
    pub up_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedButton {
    pub t_us: u64,
    pub x: i32,
    pub y: i32,
    pub button: MouseButton,
    pub action: ButtonAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedCursorShape {
    pub t_us: u64,
    pub shape_id: u32,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedWindowBounds {
    pub t_us: u64,
    pub bounds: WindowBounds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedFocusRect {
    pub t_us: u64,
    pub focus: FocusRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedCaretRect {
    pub t_us: u64,
    pub caret: CaretRect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedMarker {
    pub t_us: u64,
    pub marker: Marker,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CaptureSpacePoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CaptureSpaceRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl CaptureSpaceRect {
    pub fn from_desktop(rect: RectPxManifest, origin: CaptureSpacePoint) -> Self {
        Self {
            x: f64::from(rect.x) - origin.x,
            y: f64::from(rect.y) - origin.y,
            width: f64::from(rect.width),
            height: f64::from(rect.height),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActiveClickMarker {
    pub kind: PointerGestureKind,
    pub button: MouseButton,
    pub down_t_us: u64,
    pub desktop_x: i32,
    pub desktop_y: i32,
    pub capture_pos: CaptureSpacePoint,

    pub age_ratio: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBoundsSnapshot {
    pub t_us: u64,
    pub window_id: u64,
    pub is_foreground: bool,
    pub state: WindowState,
    pub interpolated: bool,
    pub desktop_rect: CaptureSpaceRect,
    pub capture_rect: CaptureSpaceRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FocusRectSnapshot {
    pub t_us: u64,
    pub focus: FocusRect,
    pub capture_rect: CaptureSpaceRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CaretRectSnapshot {
    pub t_us: u64,
    pub caret: CaretRect,
    pub capture_rect: CaptureSpaceRect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryFrameSnapshot {
    pub t_us: u64,
    pub capture_origin: CaptureSpacePoint,
    pub cursor_desktop: Option<(i32, i32)>,
    pub cursor_capture: Option<CaptureSpacePoint>,
    pub cursor_sample_t_us: Option<u64>,
    pub cursor_visible: bool,
    pub cursor_shape_id: Option<u32>,
    pub cursor_shape: Option<CursorShapeDef>,
    pub active_clicks: Vec<ActiveClickMarker>,
    pub window_bounds: Option<WindowBoundsSnapshot>,
    pub focus_rect: Option<FocusRectSnapshot>,
    pub caret_rect: Option<CaretRectSnapshot>,
}

pub fn parse_hwnd_token(token: &str) -> Option<u64> {
    let trimmed = token.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u64>().ok()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryTimeline {
    pub qpc_freq: u64,
    pub t0_qpc: u64,
    pub duration_us: u64,
    pub move_t_us: Vec<u64>,
    pub move_x: Vec<i32>,
    pub move_y: Vec<i32>,
    pub buttons: Vec<TimedButton>,
    pub derived_gestures: Vec<DerivedGesture>,
    pub cursor_shapes: Vec<TimedCursorShape>,
    pub cursor_shape_defs: BTreeMap<u32, CursorShapeDef>,
    pub window_bounds: Vec<TimedWindowBounds>,
    pub focus_rects: Vec<TimedFocusRect>,
    pub caret_rects: Vec<TimedCaretRect>,
    pub markers: Vec<TimedMarker>,
    pub heartbeats_count: u64,
    pub unknown_records_skipped: u64,
    pub recovered_cleanly: bool,
}

impl TelemetryTimeline {
    pub fn from_recovered(log: &RecoveredTelemetryLog) -> Self {
        Self::from_records(
            log.header,
            &log.records,
            log.unknown_records_skipped,
            matches!(log.stop_reason, ReadStopReason::Eof),
        )
    }

    pub fn from_records(
        header: FileHeader,
        records: &[TelemetryRecord],
        unknown_records_skipped: u64,
        recovered_cleanly: bool,
    ) -> Self {
        let mut move_t_us = Vec::new();
        let mut move_x = Vec::new();
        let mut move_y = Vec::new();
        let mut buttons = Vec::new();
        let mut cursor_shapes = Vec::new();
        let mut cursor_shape_defs = BTreeMap::new();
        let mut window_bounds = Vec::new();
        let mut focus_rects = Vec::new();
        let mut caret_rects = Vec::new();
        let mut markers = Vec::new();
        let mut heartbeats_count = 0u64;
        let mut duration_us = 0u64;

        for rec in records {
            duration_us = duration_us.max(rec.t_us);
            match &rec.payload {
                TelemetryPayload::Move { x, y } => {
                    move_t_us.push(rec.t_us);
                    move_x.push(*x);
                    move_y.push(*y);
                }
                TelemetryPayload::Button {
                    x,
                    y,
                    button,
                    action,
                } => {
                    buttons.push(TimedButton {
                        t_us: rec.t_us,
                        x: *x,
                        y: *y,
                        button: *button,
                        action: *action,
                    });
                }
                TelemetryPayload::CursorShape { shape_id, visible } => {
                    cursor_shapes.push(TimedCursorShape {
                        t_us: rec.t_us,
                        shape_id: *shape_id,
                        visible: *visible,
                    });
                }
                TelemetryPayload::CursorShapeDef(def) => {
                    cursor_shape_defs.insert(def.id, def.clone());
                }
                TelemetryPayload::WindowBounds(bounds) => {
                    window_bounds.push(TimedWindowBounds {
                        t_us: rec.t_us,
                        bounds: *bounds,
                    });
                }
                TelemetryPayload::FocusRect(focus) => {
                    focus_rects.push(TimedFocusRect {
                        t_us: rec.t_us,
                        focus: *focus,
                    });
                }
                TelemetryPayload::CaretRect(caret) => {
                    caret_rects.push(TimedCaretRect {
                        t_us: rec.t_us,
                        caret: *caret,
                    });
                }
                TelemetryPayload::Marker(marker) => {
                    markers.push(TimedMarker {
                        t_us: rec.t_us,
                        marker: marker.clone(),
                    });
                }
                TelemetryPayload::Heartbeat { .. } => {
                    heartbeats_count += 1;
                }
            }
        }

        sort_move_columns(&mut move_t_us, &mut move_x, &mut move_y);
        buttons.sort_by_key(|b| b.t_us);
        cursor_shapes.sort_by_key(|c| c.t_us);
        window_bounds.sort_by_key(|w| w.t_us);
        focus_rects.sort_by_key(|f| f.t_us);
        caret_rects.sort_by_key(|c| c.t_us);
        markers.sort_by_key(|m| m.t_us);

        let derived_gestures = derive_pointer_gestures(&buttons);

        Self {
            qpc_freq: header.qpc_freq,
            t0_qpc: header.t0_qpc,
            duration_us,
            move_t_us,
            move_x,
            move_y,
            buttons,
            derived_gestures,
            cursor_shapes,
            cursor_shape_defs,
            window_bounds,
            focus_rects,
            caret_rects,
            markers,
            heartbeats_count,
            unknown_records_skipped,
            recovered_cleanly,
        }
    }

    pub fn capture_origin_at(
        &self,
        t_us: u64,
        target: Option<&CaptureTargetManifest>,
    ) -> CaptureSpacePoint {
        let Some(target) = target else {
            return CaptureSpacePoint::default();
        };

        match target.kind {
            CaptureTargetKind::Region => {
                if let Some(crop) = target.crop_rect_px {
                    CaptureSpacePoint {
                        x: f64::from(crop.x),
                        y: f64::from(crop.y),
                    }
                } else if let Some(ref mon) = target.monitor {
                    CaptureSpacePoint {
                        x: f64::from(mon.bounds_px.x),
                        y: f64::from(mon.bounds_px.y),
                    }
                } else {
                    CaptureSpacePoint::default()
                }
            }
            CaptureTargetKind::Display => {
                if let Some(ref mon) = target.monitor {
                    CaptureSpacePoint {
                        x: f64::from(mon.bounds_px.x),
                        y: f64::from(mon.bounds_px.y),
                    }
                } else {
                    CaptureSpacePoint::default()
                }
            }
            CaptureTargetKind::Window => {
                let target_id = target
                    .window
                    .as_ref()
                    .and_then(|w| parse_hwnd_token(&w.hwnd_token));
                if let Some((rect, _)) = self.interpolated_window_rect(t_us, target_id) {
                    CaptureSpacePoint {
                        x: rect.x,
                        y: rect.y,
                    }
                } else if let Some(ref mon) = target.monitor {
                    CaptureSpacePoint {
                        x: f64::from(mon.bounds_px.x),
                        y: f64::from(mon.bounds_px.y),
                    }
                } else {
                    CaptureSpacePoint::default()
                }
            }
        }
    }

    pub fn sample_at(
        &self,
        t_us: u64,
        target: Option<&CaptureTargetManifest>,
        click_window_us: u64,
    ) -> TelemetryFrameSnapshot {
        let origin = self.capture_origin_at(t_us, target);

        let (cursor_desktop, cursor_sample_t_us) = self.raw_cursor_at(t_us);
        let cursor_capture = cursor_desktop.map(|(x, y)| CaptureSpacePoint {
            x: f64::from(x) - origin.x,
            y: f64::from(y) - origin.y,
        });

        let shape_idx = latest_index_at_or_before(&self.cursor_shapes, t_us, |s| s.t_us);
        let (cursor_shape_id, cursor_visible, cursor_shape) = match shape_idx {
            Some(i) => {
                let s = self.cursor_shapes[i];
                (
                    Some(s.shape_id),
                    s.visible,
                    self.cursor_shape_defs.get(&s.shape_id).cloned(),
                )
            }
            None => (None, true, None),
        };

        let window_us = click_window_us.max(1);
        let mut active_clicks = Vec::new();
        let min_t = t_us.saturating_sub(window_us);
        let start_idx = self
            .derived_gestures
            .partition_point(|g| g.down_t_us < min_t);
        for g in &self.derived_gestures[start_idx..] {
            if g.down_t_us > t_us {
                break;
            }
            let age_us = t_us - g.down_t_us;
            let age_ratio = (age_us as f64 / window_us as f64).clamp(0.0, 1.0);
            active_clicks.push(ActiveClickMarker {
                kind: g.kind,
                button: g.button,
                down_t_us: g.down_t_us,
                desktop_x: g.down_x,
                desktop_y: g.down_y,
                capture_pos: CaptureSpacePoint {
                    x: f64::from(g.down_x) - origin.x,
                    y: f64::from(g.down_y) - origin.y,
                },
                age_ratio,
            });
        }

        let target_win_id = target
            .filter(|t| t.kind == CaptureTargetKind::Window)
            .and_then(|t| t.window.as_ref())
            .and_then(|w| parse_hwnd_token(&w.hwnd_token));
        let window_bounds = self.window_bounds_snapshot_at(t_us, target_win_id, origin);

        let focus_rect = latest_index_at_or_before(&self.focus_rects, t_us, |f| f.t_us).map(|i| {
            let sample = self.focus_rects[i];
            FocusRectSnapshot {
                t_us: sample.t_us,
                focus: sample.focus,
                capture_rect: CaptureSpaceRect::from_desktop(sample.focus.rect_px, origin),
            }
        });

        let caret_rect = latest_index_at_or_before(&self.caret_rects, t_us, |c| c.t_us).map(|i| {
            let sample = self.caret_rects[i];
            CaretRectSnapshot {
                t_us: sample.t_us,
                caret: sample.caret,
                capture_rect: CaptureSpaceRect::from_desktop(sample.caret.rect_px, origin),
            }
        });

        TelemetryFrameSnapshot {
            t_us,
            capture_origin: origin,
            cursor_desktop,
            cursor_capture,
            cursor_sample_t_us,
            cursor_visible,
            cursor_shape_id,
            cursor_shape,
            active_clicks,
            window_bounds,
            focus_rect,
            caret_rect,
        }
    }

    pub fn raw_cursor_at(&self, t_us: u64) -> (Option<(i32, i32)>, Option<u64>) {
        let count = self.move_t_us.partition_point(|&t| t <= t_us);
        if count == 0 {
            return (None, None);
        }
        let idx = count - 1;
        (
            Some((self.move_x[idx], self.move_y[idx])),
            Some(self.move_t_us[idx]),
        )
    }

    fn interpolated_window_rect(
        &self,
        t_us: u64,
        preferred_window_id: Option<u64>,
    ) -> Option<(CaptureSpaceRect, WindowBoundsSnapshotMeta)> {
        let matches_target = |w: &TimedWindowBounds| -> bool {
            let valid_area = w.bounds.state != WindowState::Minimized
                && w.bounds.rect_px.width > 0
                && w.bounds.rect_px.height > 0;
            if !valid_area {
                return false;
            }
            match preferred_window_id {
                Some(id) => w.bounds.window_id == id,
                None => w.bounds.is_foreground,
            }
        };

        let mut prev: Option<&TimedWindowBounds> = None;
        let mut next: Option<&TimedWindowBounds> = None;
        let mut first: Option<&TimedWindowBounds> = None;

        for item in &self.window_bounds {
            if !matches_target(item) {
                continue;
            }
            if first.is_none() {
                first = Some(item);
            }
            if item.t_us <= t_us {
                prev = Some(item);
            } else {
                next = Some(item);
                break;
            }
        }

        if prev.is_none() && first.is_none() && preferred_window_id.is_some() {
            return self.interpolated_window_rect(t_us, None);
        }

        let p = prev.or(first)?;

        if let Some(n) = next {
            if prev.is_some()
                && n.bounds.window_id == p.bounds.window_id
                && n.t_us > p.t_us
                && n.t_us - p.t_us <= WINDOW_INTERP_MAX_GAP_US
            {
                let alpha = (t_us - p.t_us) as f64 / (n.t_us - p.t_us) as f64;
                let lerp = |a: f64, b: f64| a + (b - a) * alpha;
                let rect = CaptureSpaceRect {
                    x: lerp(f64::from(p.bounds.rect_px.x), f64::from(n.bounds.rect_px.x)),
                    y: lerp(f64::from(p.bounds.rect_px.y), f64::from(n.bounds.rect_px.y)),
                    width: lerp(
                        f64::from(p.bounds.rect_px.width),
                        f64::from(n.bounds.rect_px.width),
                    ),
                    height: lerp(
                        f64::from(p.bounds.rect_px.height),
                        f64::from(n.bounds.rect_px.height),
                    ),
                };
                return Some((
                    rect,
                    WindowBoundsSnapshotMeta {
                        t_us: p.t_us,
                        window_id: p.bounds.window_id,
                        is_foreground: p.bounds.is_foreground,
                        state: p.bounds.state,
                        interpolated: true,
                    },
                ));
            }
        }

        let rect = CaptureSpaceRect {
            x: f64::from(p.bounds.rect_px.x),
            y: f64::from(p.bounds.rect_px.y),
            width: f64::from(p.bounds.rect_px.width),
            height: f64::from(p.bounds.rect_px.height),
        };
        Some((
            rect,
            WindowBoundsSnapshotMeta {
                t_us: p.t_us,
                window_id: p.bounds.window_id,
                is_foreground: p.bounds.is_foreground,
                state: p.bounds.state,
                interpolated: false,
            },
        ))
    }

    fn window_bounds_snapshot_at(
        &self,
        t_us: u64,
        preferred_window_id: Option<u64>,
        origin: CaptureSpacePoint,
    ) -> Option<WindowBoundsSnapshot> {
        let (desktop_rect, meta) = self.interpolated_window_rect(t_us, preferred_window_id)?;
        let capture_rect = CaptureSpaceRect {
            x: desktop_rect.x - origin.x,
            y: desktop_rect.y - origin.y,
            width: desktop_rect.width,
            height: desktop_rect.height,
        };
        Some(WindowBoundsSnapshot {
            t_us: meta.t_us,
            window_id: meta.window_id,
            is_foreground: meta.is_foreground,
            state: meta.state,
            interpolated: meta.interpolated,
            desktop_rect,
            capture_rect,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct WindowBoundsSnapshotMeta {
    t_us: u64,
    window_id: u64,
    is_foreground: bool,
    state: WindowState,
    interpolated: bool,
}

fn latest_index_at_or_before<T>(slice: &[T], t_us: u64, key: impl Fn(&T) -> u64) -> Option<usize> {
    let count = slice.partition_point(|item| key(item) <= t_us);
    count.checked_sub(1)
}

fn sort_move_columns(t_us: &mut [u64], x: &mut [i32], y: &mut [i32]) {
    if t_us.windows(2).all(|w| w[0] <= w[1]) {
        return;
    }
    let mut order: Vec<usize> = (0..t_us.len()).collect();
    order.sort_by_key(|&i| t_us[i]);
    let old_t = t_us.to_vec();
    let old_x = x.to_vec();
    let old_y = y.to_vec();
    for (dst, &src) in order.iter().enumerate() {
        t_us[dst] = old_t[src];
        x[dst] = old_x[src];
        y[dst] = old_y[src];
    }
}

pub fn derive_pointer_gestures(buttons: &[TimedButton]) -> Vec<DerivedGesture> {
    let mut pending: [Option<TimedButton>; 5] = [None; 5];
    let mut out = Vec::new();

    for &ev in buttons {
        let slot = ev.button as usize;
        if slot >= pending.len() {
            continue;
        }
        match ev.action {
            ButtonAction::Down => {
                if let Some(prev) = pending[slot].replace(ev) {
                    out.push(DerivedGesture {
                        kind: PointerGestureKind::Click,
                        button: prev.button,
                        down_t_us: prev.t_us,
                        up_t_us: None,
                        down_x: prev.x,
                        down_y: prev.y,
                        up_x: prev.x,
                        up_y: prev.y,
                    });
                }
            }
            ButtonAction::Up => {
                if let Some(down) = pending[slot].take() {
                    let dx = f64::from(ev.x - down.x);
                    let dy = f64::from(ev.y - down.y);
                    let dist = (dx * dx + dy * dy).sqrt();
                    let dur = ev.t_us.saturating_sub(down.t_us);
                    let kind = if dist <= CLICK_MAX_DISTANCE_PX && dur <= CLICK_MAX_DURATION_US {
                        PointerGestureKind::Click
                    } else {
                        PointerGestureKind::Drag
                    };
                    out.push(DerivedGesture {
                        kind,
                        button: down.button,
                        down_t_us: down.t_us,
                        up_t_us: Some(ev.t_us),
                        down_x: down.x,
                        down_y: down.y,
                        up_x: ev.x,
                        up_y: ev.y,
                    });
                }
            }
        }
    }

    for down in pending.into_iter().flatten() {
        out.push(DerivedGesture {
            kind: PointerGestureKind::Click,
            button: down.button,
            down_t_us: down.t_us,
            up_t_us: None,
            down_x: down.x,
            down_y: down.y,
            up_x: down.x,
            up_y: down.y,
        });
    }

    out.sort_by_key(|g| g.down_t_us);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        read_recovering, MonitorManifest, RationalHz, SizePxManifest, SystemCursorKind,
        TelemetryWriter, UiaControlType, WindowManifest,
    };

    fn window_target(hwnd: u64) -> CaptureTargetManifest {
        CaptureTargetManifest {
            kind: CaptureTargetKind::Window,
            monitor: Some(MonitorManifest {
                id: "\\\\.\\DISPLAY1".to_string(),
                bounds_px: RectPxManifest {
                    x: 0,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                dpi_scale: 1.5,
                refresh_hz: RationalHz {
                    num: 144_000,
                    den: 1000,
                },
                supported_hz: vec![60.0, 144.0],
            }),
            window: Some(WindowManifest {
                hwnd_token: format!("0x{hwnd:X}"),
                title: "Target App".to_string(),
                process: "target.exe".to_string(),
            }),
            crop_rect_px: None,
            output_size_px: SizePxManifest {
                width: 1280,
                height: 720,
            },
        }
    }

    #[test]
    fn parses_hex_and_decimal_hwnd_tokens() {
        assert_eq!(parse_hwnd_token("0x1A2B"), Some(0x1A2B));
        assert_eq!(parse_hwnd_token("0X0000FF"), Some(0xFF));
        assert_eq!(parse_hwnd_token("4096"), Some(4096));
        assert_eq!(parse_hwnd_token("not_a_handle"), None);
    }

    #[test]
    fn derives_clicks_and_drags_from_paired_button_events() {
        let buttons = vec![
            TimedButton {
                t_us: 1_000_000,
                x: 500,
                y: 300,
                button: MouseButton::Left,
                action: ButtonAction::Down,
            },
            TimedButton {
                t_us: 1_080_000,
                x: 502,
                y: 300,
                button: MouseButton::Left,
                action: ButtonAction::Up,
            },
            TimedButton {
                t_us: 2_000_000,
                x: 100,
                y: 100,
                button: MouseButton::Left,
                action: ButtonAction::Down,
            },
            TimedButton {
                t_us: 2_120_000,
                x: 200,
                y: 100,
                button: MouseButton::Left,
                action: ButtonAction::Up,
            },
            TimedButton {
                t_us: 3_000_000,
                x: 400,
                y: 400,
                button: MouseButton::Right,
                action: ButtonAction::Down,
            },
            TimedButton {
                t_us: 3_700_000,
                x: 400,
                y: 400,
                button: MouseButton::Right,
                action: ButtonAction::Up,
            },
        ];

        let gestures = derive_pointer_gestures(&buttons);
        assert_eq!(gestures.len(), 3);
        assert_eq!(gestures[0].kind, PointerGestureKind::Click);
        assert_eq!(gestures[1].kind, PointerGestureKind::Drag);
        assert_eq!(gestures[2].kind, PointerGestureKind::Drag);
        assert_eq!(gestures[2].button, MouseButton::Right);
    }

    #[test]
    fn projects_static_multi_monitor_and_region_origins_into_capture_space() {
        let mut buf = Vec::new();
        let mut w = TelemetryWriter::create(&mut buf, 10_000_000, 100).unwrap();
        w.write_record(50_000, &TelemetryPayload::Move { x: -2000, y: 400 })
            .unwrap();
        w.write_record(
            50_000,
            &TelemetryPayload::FocusRect(FocusRect {
                rect_px: RectPxManifest {
                    x: -2100,
                    y: 350,
                    width: 240,
                    height: 44,
                },
                uia_control_type: UiaControlType::Button,
            }),
        )
        .unwrap();
        drop(w);

        let recovered = read_recovering(buf.as_slice()).unwrap();
        let timeline = TelemetryTimeline::from_recovered(&recovered);

        let left_monitor = CaptureTargetManifest {
            kind: CaptureTargetKind::Display,
            monitor: Some(MonitorManifest {
                id: "\\\\.\\DISPLAY2".to_string(),
                bounds_px: RectPxManifest {
                    x: -2560,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                dpi_scale: 1.0,
                refresh_hz: RationalHz {
                    num: 60_000,
                    den: 1000,
                },
                supported_hz: vec![60.0],
            }),
            window: None,
            crop_rect_px: None,
            output_size_px: SizePxManifest {
                width: 2560,
                height: 1440,
            },
        };

        let snap = timeline.sample_at(50_000, Some(&left_monitor), DEFAULT_CLICK_MARKER_WINDOW_US);
        assert_eq!(
            snap.cursor_capture,
            Some(CaptureSpacePoint { x: 560.0, y: 400.0 })
        );
        let focus = snap.focus_rect.expect("focus rect");
        assert_eq!(focus.capture_rect.x, 460.0);
        assert_eq!(focus.capture_rect.y, 350.0);

        let region = CaptureTargetManifest {
            kind: CaptureTargetKind::Region,
            monitor: left_monitor.monitor.clone(),
            window: None,
            crop_rect_px: Some(RectPxManifest {
                x: -2200,
                y: 200,
                width: 800,
                height: 600,
            }),
            output_size_px: SizePxManifest {
                width: 800,
                height: 600,
            },
        };
        let snap_reg = timeline.sample_at(50_000, Some(&region), DEFAULT_CLICK_MARKER_WINDOW_US);
        assert_eq!(
            snap_reg.cursor_capture,
            Some(CaptureSpacePoint { x: 200.0, y: 200.0 })
        );
    }

    #[test]
    fn moving_window_interpolates_during_drag_and_holds_across_stationary_gaps() {
        const TARGET_HWND: u64 = 0xBEEF;
        let target = window_target(TARGET_HWND);

        let mut buf = Vec::new();
        let mut w = TelemetryWriter::create(&mut buf, 10_000_000, 1).unwrap();

        w.write_record(
            0,
            &TelemetryPayload::WindowBounds(WindowBounds {
                window_id: TARGET_HWND,
                rect_px: RectPxManifest {
                    x: 100,
                    y: 100,
                    width: 1280,
                    height: 720,
                },
                is_foreground: true,
                state: WindowState::Normal,
            }),
        )
        .unwrap();

        w.write_record(
            2_500_000,
            &TelemetryPayload::WindowBounds(WindowBounds {
                window_id: 0xDEAD,
                rect_px: RectPxManifest {
                    x: 900,
                    y: 900,
                    width: 400,
                    height: 300,
                },
                is_foreground: true,
                state: WindowState::Normal,
            }),
        )
        .unwrap();

        for step in 0..=5u64 {
            let t = 5_000_000 + step * 20_000;
            let wx = 100 + (step as i32) * 20;
            let wy = 100 + (step as i32) * 10;
            w.write_record(
                t,
                &TelemetryPayload::WindowBounds(WindowBounds {
                    window_id: TARGET_HWND,
                    rect_px: RectPxManifest {
                        x: wx,
                        y: wy,
                        width: 1280,
                        height: 720,
                    },
                    is_foreground: true,
                    state: WindowState::Normal,
                }),
            )
            .unwrap();
        }

        w.write_record(
            5_050_000,
            &TelemetryPayload::Move {
                x: 150 + 300,
                y: 125 + 200,
            },
        )
        .unwrap();
        drop(w);

        let recovered = read_recovering(buf.as_slice()).unwrap();
        let timeline = TelemetryTimeline::from_recovered(&recovered);

        let origin_idle = timeline.capture_origin_at(2_500_000, Some(&target));
        assert_eq!(origin_idle, CaptureSpacePoint { x: 100.0, y: 100.0 });

        let snap = timeline.sample_at(5_050_000, Some(&target), DEFAULT_CLICK_MARKER_WINDOW_US);
        assert!((snap.capture_origin.x - 150.0).abs() < 1e-6);
        assert!((snap.capture_origin.y - 125.0).abs() < 1e-6);
        let cur = snap.cursor_capture.expect("cursor");
        assert!((cur.x - 300.0).abs() < 1e-6);
        assert!((cur.y - 200.0).abs() < 1e-6);
        assert!(snap.window_bounds.expect("window bounds").interpolated);
    }

    #[test]
    fn ten_minute_timeline_maintains_sub_frame_alignment_and_metadata() {
        const TARGET_HWND: u64 = 0x1234;
        let target = window_target(TARGET_HWND);
        let mut buf = Vec::new();
        let mut w = TelemetryWriter::create(&mut buf, 10_000_000, 50_000).unwrap();

        w.write_record(
            0,
            &TelemetryPayload::CursorShapeDef(CursorShapeDef {
                id: 1,
                hash: "abc".to_string(),
                hotspot_x: 6,
                hotspot_y: 4,
                w: 32,
                h: 32,
                system_kind: Some(SystemCursorKind::Arrow),
                png_file: None,
            }),
        )
        .unwrap();
        w.write_record(
            0,
            &TelemetryPayload::CursorShape {
                shape_id: 1,
                visible: true,
            },
        )
        .unwrap();

        for sec in 0..=600u64 {
            for sub in 0..10u64 {
                if sec == 600 && sub > 0 {
                    break;
                }
                let t_us = sec * 1_000_000 + sub * 100_000;
                let wx = 100 + ((t_us / 1_000_000) as i32) % 400;
                let wy = 80 + (((t_us / 1_000_000) as i32) / 2) % 200;
                w.write_record(
                    t_us,
                    &TelemetryPayload::WindowBounds(WindowBounds {
                        window_id: TARGET_HWND,
                        rect_px: RectPxManifest {
                            x: wx,
                            y: wy,
                            width: 1280,
                            height: 720,
                        },
                        is_foreground: true,
                        state: WindowState::Normal,
                    }),
                )
                .unwrap();

                let local_x = 200 + ((sec * 10 + sub) % 800) as i32;
                let local_y = 150 + ((sec * 5 + sub) % 400) as i32;
                w.write_record(
                    t_us,
                    &TelemetryPayload::Move {
                        x: wx + local_x,
                        y: wy + local_y,
                    },
                )
                .unwrap();
            }
            if sec % 60 == 0 {
                let t_us = sec * 1_000_000;
                w.write_record(
                    t_us,
                    &TelemetryPayload::CaretRect(CaretRect {
                        rect_px: RectPxManifest {
                            x: 300,
                            y: 250,
                            width: 2,
                            height: 18,
                        },
                    }),
                )
                .unwrap();
            }
            w.write_record(
                sec * 1_000_000,
                &TelemetryPayload::Heartbeat { seq: sec as u32 },
            )
            .unwrap();
        }
        drop(w);

        let recovered = read_recovering(buf.as_slice()).unwrap();
        let timeline = TelemetryTimeline::from_recovered(&recovered);
        assert_eq!(timeline.duration_us, 600_000_000);
        assert_eq!(timeline.heartbeats_count, 601);

        for &(sec, sub) in &[(0u64, 0u64), (300, 5), (599, 9), (600, 0)] {
            let t_us = sec * 1_000_000 + sub * 100_000;
            let expected_local_x = f64::from(200 + ((sec * 10 + sub) % 800) as i32);
            let expected_local_y = f64::from(150 + ((sec * 5 + sub) % 400) as i32);
            let snap = timeline.sample_at(t_us, Some(&target), DEFAULT_CLICK_MARKER_WINDOW_US);
            assert_eq!(snap.cursor_sample_t_us, Some(t_us));
            let cur = snap.cursor_capture.expect("cursor");
            assert!((cur.x - expected_local_x).abs() < 1e-6);
            assert!((cur.y - expected_local_y).abs() < 1e-6);
            assert!(snap.cursor_shape.is_some());
            assert!(snap.caret_rect.is_some());
        }
    }
}
