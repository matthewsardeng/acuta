use crate::display::enumerate_displays;
use crate::dpi::{ensure_per_monitor_dpi_aware_v2, PointPx};
use crate::gpu::{
    create_d3d11_device_for_adapter, find_adapter_by_luid, qpc_freq, qpc_now, CapturedFrame,
};
use crate::source::{
    qpc_delta_to_us, CaptureConfig, CaptureError, CaptureMetadata, CaptureSource, CaptureStats,
    CaptureTarget, FrameMetadata, ResolvedBackend,
};
use crate::window::{inspect_window_availability, inspect_window_security, WindowAvailability};
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, MonitorFromWindow,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};

const PW_RENDERFULLCONTENT: u32 = 2;

struct OwnedDc(HDC);
impl Drop for OwnedDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct OwnedBitmap(HBITMAP);
impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
}

struct SelectedObject {
    dc: HDC,
    prev: HGDIOBJ,
}
impl Drop for SelectedObject {
    fn drop(&mut self) {
        if !self.dc.is_invalid() && !self.prev.is_invalid() {
            unsafe {
                let _ = SelectObject(self.dc, self.prev);
            }
        }
    }
}

fn even_floor_dim(v: u32) -> u32 {
    let clamped = v.max(16);
    clamped - (clamped % 2)
}

pub struct GdiWindowCaptureSource {
    hwnd: isize,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    mem_dc: OwnedDc,
    _bitmap: OwnedBitmap,
    _selected: SelectedObject,
    dib_bits: *const u8,
    row_pitch: u32,
    frame_interval: Duration,
    metadata: CaptureMetadata,
    started: bool,
    frames_captured: u64,
    last_frame_at: Option<Instant>,
}

// `GdiWindowCaptureSource` is owned by the single `recorder-video` thread; all Win32 GDI
// and D3D11 handles are used exclusively on that thread after `new`.
unsafe impl Send for GdiWindowCaptureSource {}

impl GdiWindowCaptureSource {
    pub fn new(config: CaptureConfig) -> Result<Self, CaptureError> {
        let _ = ensure_per_monitor_dpi_aware_v2();

        let hwnd_raw = match config.target {
            CaptureTarget::Window { hwnd } => hwnd,
            _ => {
                return Err(CaptureError::UnsupportedTarget(
                    "GdiWindowCaptureSource supports Window targets only".to_string(),
                ));
            }
        };

        if hwnd_raw == 0 {
            return Err(CaptureError::InvalidWindow(hwnd_raw));
        }

        match inspect_window_availability(hwnd_raw) {
            WindowAvailability::Closed => return Err(CaptureError::WindowClosed(hwnd_raw)),
            WindowAvailability::Minimized => return Err(CaptureError::WindowMinimized(hwnd_raw)),
            WindowAvailability::HiddenOrCloaked => {
                return Err(CaptureError::InvalidWindow(hwnd_raw))
            }
            WindowAvailability::Capturable => {}
        }
        if inspect_window_security(hwnd_raw).is_elevated {
            return Err(CaptureError::ElevatedWindow);
        }

        let win_hwnd = HWND(hwnd_raw as *mut c_void);
        let mut rect = RECT::default();
        unsafe { GetWindowRect(win_hwnd, &mut rect) }
            .map_err(|e| CaptureError::Platform(format!("GetWindowRect failed: {e}")))?;

        let raw_w = rect.right.saturating_sub(rect.left).max(0) as u32;
        let raw_h = rect.bottom.saturating_sub(rect.top).max(0) as u32;
        if raw_w < 16 || raw_h < 16 {
            return Err(CaptureError::InvalidWindow(hwnd_raw));
        }
        let output_width = even_floor_dim(raw_w);
        let output_height = even_floor_dim(raw_h);

        let displays = enumerate_displays().map_err(CaptureError::Platform)?;
        let hmon = unsafe { MonitorFromWindow(win_hwnd, MONITOR_DEFAULTTONEAREST) };
        let mon = displays.iter().find(|d| d.hmonitor == hmon.0 as isize);
        let adapter_luid = mon.map(|d| d.adapter_luid).unwrap_or((0, 0));
        let refresh_hz = mon.map(|d| d.refresh_hz);

        let adapter = find_adapter_by_luid(adapter_luid);
        let (device, context) = create_d3d11_device_for_adapter(adapter.as_ref())
            .or_else(|_| create_d3d11_device_for_adapter(None))?;

        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: output_width,
            Height: output_height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&tex_desc, None, Some(&mut texture)) }.map_err(|e| {
            CaptureError::Platform(format!("CreateTexture2D for PrintWindow failed: {e}"))
        })?;
        let texture = texture.ok_or_else(|| {
            CaptureError::Platform("CreateTexture2D returned null texture".to_string())
        })?;

        let mem_dc = OwnedDc(unsafe { CreateCompatibleDC(None) });
        if mem_dc.0.is_invalid() {
            return Err(CaptureError::Platform("CreateCompatibleDC failed".into()));
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: output_width as i32,
                biHeight: -(output_height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp =
            unsafe { CreateDIBSection(Some(mem_dc.0), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|e| CaptureError::Platform(format!("CreateDIBSection failed: {e}")))?;
        if bits.is_null() {
            let _ = OwnedBitmap(bmp);
            return Err(CaptureError::Platform(
                "CreateDIBSection returned null bits".into(),
            ));
        }
        let bitmap = OwnedBitmap(bmp);
        let selected = SelectedObject {
            dc: mem_dc.0,
            prev: unsafe { SelectObject(mem_dc.0, bitmap.0.into()) },
        };

        let target_fps = config.fps_cap.unwrap_or(60.0).clamp(1.0, 60.0);
        let frame_interval = Duration::from_secs_f64(1.0 / target_fps);

        let metadata = CaptureMetadata {
            backend: ResolvedBackend::GdiPrintWindow,
            output_width,
            output_height,
            origin_px: PointPx {
                x: rect.left,
                y: rect.top,
            },
            refresh_hz,
            qpc_freq: qpc_freq(),
            t0_qpc: 0,
            cursor_excluded: true,
            borderless: true,
        };

        Ok(Self {
            hwnd: hwnd_raw,
            device,
            context,
            texture,
            mem_dc,
            _bitmap: bitmap,
            _selected: selected,
            dib_bits: bits.cast::<u8>(),
            row_pitch: output_width * 4,
            frame_interval,
            metadata,
            started: false,
            frames_captured: 0,
            last_frame_at: None,
        })
    }

    pub fn d3d11_device_and_context(&self) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        Some((self.device.clone(), self.context.clone()))
    }
}

impl CaptureSource for GdiWindowCaptureSource {
    type Frame = CapturedFrame;

    fn start(&mut self) -> Result<(), CaptureError> {
        self.metadata.t0_qpc = qpc_now().max(0) as u64;
        self.frames_captured = 0;
        self.last_frame_at = None;
        self.started = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.started = false;
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Self::Frame>, CaptureError> {
        if !self.started {
            return Err(CaptureError::NotStarted);
        }

        if let Some(prev) = self.last_frame_at {
            let elapsed = prev.elapsed();
            if elapsed < self.frame_interval {
                let remaining = self.frame_interval - elapsed;
                if remaining > timeout {
                    std::thread::sleep(timeout);
                    return Ok(None);
                }
                std::thread::sleep(remaining);
            }
        }

        let win_hwnd = HWND(self.hwnd as *mut c_void);
        if !unsafe { IsWindow(Some(win_hwnd)).as_bool() } {
            return Err(CaptureError::TargetClosed);
        }
        if unsafe { IsIconic(win_hwnd).as_bool() } {
            std::thread::sleep(timeout.min(Duration::from_millis(20)));
            return Ok(None);
        }

        let printed = unsafe {
            PrintWindow(
                win_hwnd,
                self.mem_dc.0,
                PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT),
            )
            .as_bool()
                || PrintWindow(win_hwnd, self.mem_dc.0, PRINT_WINDOW_FLAGS(0)).as_bool()
        };
        if !printed {
            if !unsafe { IsWindow(Some(win_hwnd)).as_bool() } {
                return Err(CaptureError::TargetClosed);
            }
            return Ok(None);
        }

        unsafe {
            let _ = GdiFlush();
            self.context.UpdateSubresource(
                &self.texture,
                0,
                None,
                self.dib_bits.cast::<c_void>(),
                self.row_pitch,
                0,
            );
        }

        let now_qpc = qpc_now();
        let timestamp_us = qpc_delta_to_us(
            now_qpc.saturating_sub(self.metadata.t0_qpc as i64),
            self.metadata.qpc_freq,
        );
        let sequence = self.frames_captured;
        self.frames_captured += 1;
        self.last_frame_at = Some(Instant::now());

        let frame_meta = FrameMetadata {
            width: self.metadata.output_width,
            height: self.metadata.output_height,
            qpc_ticks: now_qpc,
            timestamp_us,
            sequence,
        };

        Ok(Some(CapturedFrame::new(
            frame_meta,
            self.device.clone(),
            self.texture.clone(),
            None,
        )))
    }

    fn metadata(&self) -> &CaptureMetadata {
        &self.metadata
    }

    fn stats(&self) -> CaptureStats {
        CaptureStats {
            frames_captured: self.frames_captured,
            frames_dropped: 0,
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use crate::source::CapturedFrameView;
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::UpdateWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, ShowWindow,
        TranslateMessage, MSG, PM_REMOVE, SW_SHOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    #[test]
    fn gdi_window_capture_produces_non_black_even_frames_and_detects_close() {
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("AcutaGdiFallbackTest"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                321,
                241,
                None,
                None,
                None,
                None,
            )
        }
        .expect("CreateWindowExW");

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let mut src = GdiWindowCaptureSource::new(CaptureConfig::for_window(hwnd.0 as isize))
            .expect("GdiWindowCaptureSource::new");
        let meta = src.metadata().clone();
        assert_eq!(meta.backend, ResolvedBackend::GdiPrintWindow);
        assert_eq!(meta.output_width % 2, 0);
        assert_eq!(meta.output_height % 2, 0);

        src.start().expect("start");
        let frame = src
            .next_frame(Duration::from_millis(200))
            .expect("next_frame")
            .expect("expected captured frame");
        assert_eq!(frame.width(), meta.output_width);
        assert_eq!(frame.height(), meta.output_height);

        let bgra = frame.read_bgra_pixels().expect("read_bgra_pixels");
        let has_non_black = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > 0 || px[1] > 0 || px[2] > 0);
        assert!(has_non_black, "expected non-black pixels from PrintWindow");

        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        assert!(matches!(
            src.next_frame(Duration::from_millis(50)),
            Err(CaptureError::TargetClosed)
        ));
    }
}
