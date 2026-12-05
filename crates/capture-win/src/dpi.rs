use serde::{Deserialize, Serialize};

pub const STANDARD_DPI: u32 = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PointPx {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PointDip {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl RectPx {
    pub fn from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        let width = right.saturating_sub(left).max(0) as u32;
        let height = bottom.saturating_sub(top).max(0) as u32;
        Self {
            x: left,
            y: top,
            width,
            height,
        }
    }

    pub fn origin(self) -> PointPx {
        PointPx {
            x: self.x,
            y: self.y,
        }
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add_unsigned(self.width)
    }

    pub fn bottom(self) -> i32 {
        self.y.saturating_add_unsigned(self.height)
    }

    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn contains_point(self, p: PointPx) -> bool {
        !self.is_empty()
            && p.x >= self.x
            && p.x < self.right()
            && p.y >= self.y
            && p.y < self.bottom()
    }

    pub fn contains_rect(self, other: RectPx) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersect(self, other: RectPx) -> Option<RectPx> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        let rect = RectPx::from_ltrb(left, top, right, bottom);
        (!rect.is_empty()).then_some(rect)
    }

    pub fn to_relative(self, origin: PointPx) -> RectPx {
        RectPx {
            x: self.x.saturating_sub(origin.x),
            y: self.y.saturating_sub(origin.y),
            width: self.width,
            height: self.height,
        }
    }
}

pub fn dpi_scale_from_dpi(dpi: u32) -> f64 {
    if dpi == 0 {
        1.0
    } else {
        f64::from(dpi) / f64::from(STANDARD_DPI)
    }
}

fn sanitize_scale(dpi_scale: f64) -> f64 {
    if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    }
}

pub fn physical_to_logical(point: PointPx, monitor_origin: PointPx, dpi_scale: f64) -> PointDip {
    let scale = sanitize_scale(dpi_scale);
    PointDip {
        x: f64::from(point.x.saturating_sub(monitor_origin.x)) / scale,
        y: f64::from(point.y.saturating_sub(monitor_origin.y)) / scale,
    }
}

pub fn logical_to_physical(point: PointDip, monitor_origin: PointPx, dpi_scale: f64) -> PointPx {
    let scale = sanitize_scale(dpi_scale);
    PointPx {
        x: monitor_origin
            .x
            .saturating_add((point.x * scale).round() as i32),
        y: monitor_origin
            .y
            .saturating_add((point.y * scale).round() as i32),
    }
}

pub fn virtual_desktop_to_capture_space(point: PointPx, capture_origin: PointPx) -> PointPx {
    PointPx {
        x: point.x.saturating_sub(capture_origin.x),
        y: point.y.saturating_sub(capture_origin.y),
    }
}

pub fn rect_to_monitor_relative(rect: RectPx, monitor_bounds: RectPx) -> Option<RectPx> {
    rect.intersect(monitor_bounds)
        .map(|clipped| clipped.to_relative(monitor_bounds.origin()))
}

#[cfg(target_os = "windows")]
pub fn ensure_per_monitor_dpi_aware_v2() -> bool {
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() {
            return true;
        }
        let current = GetThreadDpiAwarenessContext();
        AreDpiAwarenessContextsEqual(current, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool()
    }
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_per_monitor_dpi_aware_v2() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_scale_handles_standard_mixed_and_zero_values() {
        assert!((dpi_scale_from_dpi(96) - 1.0).abs() < 1e-9);
        assert!((dpi_scale_from_dpi(120) - 1.25).abs() < 1e-9);
        assert!((dpi_scale_from_dpi(144) - 1.5).abs() < 1e-9);
        assert!((dpi_scale_from_dpi(192) - 2.0).abs() < 1e-9);
        assert!((dpi_scale_from_dpi(0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn mixed_dpi_multi_monitor_coordinate_round_trip() {
        let m1_origin = PointPx { x: 0, y: 0 };
        let m1_pt = PointPx { x: 1500, y: 900 };
        let m1_dip = physical_to_logical(m1_pt, m1_origin, 1.5);
        assert!((m1_dip.x - 1000.0).abs() < 1e-9);
        assert!((m1_dip.y - 600.0).abs() < 1e-9);
        assert_eq!(logical_to_physical(m1_dip, m1_origin, 1.5), m1_pt);

        let m2_origin = PointPx { x: -2560, y: 0 };
        let m2_pt = PointPx { x: -1280, y: 720 };
        let m2_dip = physical_to_logical(m2_pt, m2_origin, 1.0);
        assert!((m2_dip.x - 1280.0).abs() < 1e-9);
        assert!((m2_dip.y - 720.0).abs() < 1e-9);
        assert_eq!(logical_to_physical(m2_dip, m2_origin, 1.0), m2_pt);

        let m3_origin = PointPx { x: 3840, y: 200 };
        let m3_pt = PointPx { x: 4340, y: 700 };
        let m3_dip = physical_to_logical(m3_pt, m3_origin, 1.25);
        assert!((m3_dip.x - 400.0).abs() < 1e-9);
        assert!((m3_dip.y - 400.0).abs() < 1e-9);
        assert_eq!(logical_to_physical(m3_dip, m3_origin, 1.25), m3_pt);
    }

    #[test]
    fn invalid_dpi_scale_falls_back_to_identity() {
        let origin = PointPx { x: 100, y: 50 };
        let pt = PointPx { x: 300, y: 250 };
        let dip = physical_to_logical(pt, origin, 0.0);
        assert_eq!(dip, PointDip { x: 200.0, y: 200.0 });
        assert_eq!(logical_to_physical(dip, origin, -2.0), pt);
        assert_eq!(logical_to_physical(dip, origin, f64::NAN), pt);
    }

    #[test]
    fn virtual_desktop_to_capture_space_translates_negative_origins() {
        let origin = PointPx { x: -2560, y: -100 };
        let pt = PointPx { x: -2000, y: 300 };
        assert_eq!(
            virtual_desktop_to_capture_space(pt, origin),
            PointPx { x: 560, y: 400 }
        );
    }

    #[test]
    fn rect_operations_handle_clipping_containment_and_inverted_ltrb() {
        assert!(RectPx::from_ltrb(500, 300, 100, 50).is_empty());

        let mon = RectPx {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let inside = RectPx {
            x: -2000,
            y: 100,
            width: 800,
            height: 600,
        };
        assert!(mon.contains_rect(inside));
        assert_eq!(
            rect_to_monitor_relative(inside, mon),
            Some(RectPx {
                x: 560,
                y: 100,
                width: 800,
                height: 600,
            })
        );

        let partial = RectPx {
            x: -200,
            y: 1200,
            width: 600,
            height: 500,
        };
        assert!(!mon.contains_rect(partial));
        assert_eq!(
            rect_to_monitor_relative(partial, mon),
            Some(RectPx {
                x: 2360,
                y: 1200,
                width: 200,
                height: 240,
            })
        );

        let disjoint = RectPx {
            x: 100,
            y: 100,
            width: 200,
            height: 200,
        };
        assert_eq!(rect_to_monitor_relative(disjoint, mon), None);
    }
}
