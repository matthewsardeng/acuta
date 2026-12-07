use crate::display::{enumerate_displays, DisplayInfo};
use crate::dpi::{ensure_per_monitor_dpi_aware_v2, PointPx, RectPx};
use crate::gpu::{
    create_d3d11_device_for_adapter, ensure_winrt_mta, find_adapter_by_luid, qpc_freq, qpc_now,
    CapturedFrame, GpuCropper, WgcFrameGuard,
};
use crate::source::{
    qpc_delta_to_us, resolve_single_monitor_region, should_accept_vfr_frame, CaptureConfig,
    CaptureError, CaptureMetadata, CaptureSource, CaptureStats, CaptureTarget, FrameMetadata,
    ResolvedBackend,
};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_ACCESSDENIED, HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow};

const WGC_POOL_BUFFER_COUNT: i32 = 3;

const WGC_MAX_QUEUED_FRAMES: usize = 2;

struct QueueState {
    frames: VecDeque<(Direct3D11CaptureFrame, i64)>,
    dropped: u64,
    closed: bool,
    stopped: bool,
}

impl QueueState {
    fn new() -> Self {
        Self {
            frames: VecDeque::with_capacity(WGC_MAX_QUEUED_FRAMES),
            dropped: 0,
            closed: false,
            stopped: false,
        }
    }

    fn drain_and_close(&mut self) {
        while let Some((frame, _)) = self.frames.pop_front() {
            let _ = frame.Close();
        }
    }
}

struct ActiveWgcSession {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    frame_arrived_token: i64,
    item_closed_token: i64,
    queue: Arc<(Mutex<QueueState>, Condvar)>,
}

pub struct WgcCaptureSource {
    config: CaptureConfig,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    crop_rect: Option<RectPx>,
    metadata: CaptureMetadata,
    active: Option<ActiveWgcSession>,
    frames_captured: u64,
    frames_dropped_total: u64,
    last_accepted_qpc: Option<i64>,
}

impl WgcCaptureSource {
    pub fn new(config: CaptureConfig) -> Result<Self, CaptureError> {
        let _ = ensure_per_monitor_dpi_aware_v2();
        ensure_winrt_mta()?;

        let displays = enumerate_displays().map_err(CaptureError::Platform)?;
        let ResolvedWgcTarget {
            item,
            origin_px,
            adapter_luid,
            refresh_hz,
            crop_rect,
        } = resolve_wgc_target(&config.target, &displays)?;

        let adapter = find_adapter_by_luid(adapter_luid);
        let (device, context) = create_d3d11_device_for_adapter(adapter.as_ref())
            .or_else(|_| create_d3d11_device_for_adapter(None))?;

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| CaptureError::Platform(format!("IDXGIDevice cast failed: {e}")))?;
        let inspectable =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }.map_err(|e| {
                CaptureError::Platform(format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"))
            })?;
        let winrt_device: IDirect3DDevice = inspectable
            .cast()
            .map_err(|e| CaptureError::Platform(format!("IDirect3DDevice cast failed: {e}")))?;

        let item_size = item.Size().map_err(|e| {
            CaptureError::Platform(format!("GraphicsCaptureItem::Size failed: {e}"))
        })?;
        if item_size.Width <= 0 || item_size.Height <= 0 {
            if let CaptureTarget::Window { hwnd } = config.target {
                return Err(CaptureError::BackendUnavailable {
                    backend: ResolvedBackend::Wgc,
                    reason: format!("window {hwnd:#x} has no active DWM WGC surface (0x0)"),
                });
            }
            return Err(CaptureError::Platform(format!(
                "GraphicsCaptureItem reported non-positive size {}x{}",
                item_size.Width, item_size.Height
            )));
        }

        let (output_width, output_height) = match crop_rect {
            Some(rel) => (rel.width, rel.height),
            None => {
                let raw_w = item_size.Width as u32;
                let raw_h = item_size.Height as u32;
                if matches!(config.target, CaptureTarget::Window { .. }) {
                    (
                        if raw_w >= 16 {
                            raw_w - (raw_w % 2)
                        } else {
                            raw_w
                        },
                        if raw_h >= 16 {
                            raw_h - (raw_h % 2)
                        } else {
                            raw_h
                        },
                    )
                } else {
                    (raw_w, raw_h)
                }
            }
        };

        let metadata = CaptureMetadata {
            backend: ResolvedBackend::Wgc,
            output_width,
            output_height,
            origin_px,
            refresh_hz,
            qpc_freq: qpc_freq(),
            t0_qpc: 0,
            cursor_excluded: false,
            borderless: false,
        };

        Ok(Self {
            config,
            device,
            context,
            winrt_device,
            item,
            crop_rect,
            metadata,
            active: None,
            frames_captured: 0,
            frames_dropped_total: 0,
            last_accepted_qpc: None,
        })
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    fn stop_active(&mut self) {
        if let Some(active) = self.active.take() {
            let _ = active.pool.RemoveFrameArrived(active.frame_arrived_token);
            let _ = self.item.RemoveClosed(active.item_closed_token);
            let _ = active.session.Close();
            let _ = active.pool.Close();

            let (lock, cvar) = &*active.queue;
            if let Ok(mut guard) = lock.lock() {
                self.frames_dropped_total = self.frames_dropped_total.saturating_add(guard.dropped);
                guard.dropped = 0;
                guard.stopped = true;
                guard.drain_and_close();
                cvar.notify_all();
            }
        }
    }
}

impl Drop for WgcCaptureSource {
    fn drop(&mut self) {
        self.stop_active();
    }
}

impl CaptureSource for WgcCaptureSource {
    type Frame = CapturedFrame;

    fn start(&mut self) -> Result<(), CaptureError> {
        if self.active.is_some() {
            return Ok(());
        }

        let item_size = self.item.Size().map_err(|e| {
            CaptureError::Platform(format!("GraphicsCaptureItem::Size failed: {e}"))
        })?;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            WGC_POOL_BUFFER_COUNT,
            item_size,
        )
        .map_err(|e| CaptureError::BackendUnavailable {
            backend: ResolvedBackend::Wgc,
            reason: format!("CreateFreeThreaded failed: {e}"),
        })?;

        let session = pool.CreateCaptureSession(&self.item).map_err(|e| {
            let _ = pool.Close();
            CaptureError::BackendUnavailable {
                backend: ResolvedBackend::Wgc,
                reason: format!("CreateCaptureSession failed: {e}"),
            }
        })?;

        self.metadata.cursor_excluded = if self.config.exclude_cursor {
            session.SetIsCursorCaptureEnabled(false).is_ok()
        } else {
            let _ = session.SetIsCursorCaptureEnabled(true);
            false
        };

        self.metadata.borderless = if self.config.borderless {
            session.SetIsBorderRequired(false).is_ok()
        } else {
            let _ = session.SetIsBorderRequired(true);
            false
        };

        let queue = Arc::new((Mutex::new(QueueState::new()), Condvar::new()));

        let closed_queue = Arc::clone(&queue);
        let item_closed_token = self
            .item
            .Closed(&TypedEventHandler::new(move |_, _| {
                let (lock, cvar) = &*closed_queue;
                if let Ok(mut state) = lock.lock() {
                    state.closed = true;
                    cvar.notify_all();
                }
                Ok(())
            }))
            .map_err(|e| {
                let _ = session.Close();
                let _ = pool.Close();
                CaptureError::Platform(format!("GraphicsCaptureItem::Closed subscribe failed: {e}"))
            })?;

        let arrived_queue = Arc::clone(&queue);
        let frame_arrived_token = pool
            .FrameArrived(&TypedEventHandler::new(
                move |pool_ref: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                    if let Some(p) = pool_ref.as_ref() {
                        if let Ok(frame) = p.TryGetNextFrame() {
                            let arrival_qpc = qpc_now();
                            let (lock, cvar) = &*arrived_queue;
                            if let Ok(mut state) = lock.lock() {
                                if state.stopped {
                                    let _ = frame.Close();
                                } else {
                                    if state.frames.len() >= WGC_MAX_QUEUED_FRAMES {
                                        if let Some((old, _)) = state.frames.pop_front() {
                                            let _ = old.Close();
                                            state.dropped += 1;
                                        }
                                    }
                                    state.frames.push_back((frame, arrival_qpc));
                                    cvar.notify_one();
                                }
                            } else {
                                let _ = frame.Close();
                            }
                        }
                    }
                    Ok(())
                },
            ))
            .map_err(|e| {
                let _ = self.item.RemoveClosed(item_closed_token);
                let _ = session.Close();
                let _ = pool.Close();
                CaptureError::Platform(format!("FrameArrived subscribe failed: {e}"))
            })?;

        self.metadata.t0_qpc = qpc_now().max(0) as u64;
        self.frames_captured = 0;
        self.last_accepted_qpc = None;

        session.StartCapture().map_err(|e| {
            let _ = pool.RemoveFrameArrived(frame_arrived_token);
            let _ = self.item.RemoveClosed(item_closed_token);
            let _ = session.Close();
            let _ = pool.Close();
            CaptureError::Platform(format!("StartCapture failed: {e}"))
        })?;

        self.active = Some(ActiveWgcSession {
            pool,
            session,
            pool_size: item_size,
            frame_arrived_token,
            item_closed_token,
            queue,
        });

        Ok(())
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.stop_active();
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Self::Frame>, CaptureError> {
        let deadline = Instant::now() + timeout;

        loop {
            let popped = {
                let active = self.active.as_ref().ok_or(CaptureError::NotStarted)?;
                let (lock, cvar) = &*active.queue;
                let mut state = lock
                    .lock()
                    .map_err(|_| CaptureError::Platform("WGC frame queue mutex poisoned".into()))?;

                loop {
                    if let Some(pair) = state.frames.pop_front() {
                        break Some(pair);
                    }
                    if state.closed {
                        return Err(CaptureError::TargetClosed);
                    }
                    if state.stopped {
                        return Err(CaptureError::NotStarted);
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        break None;
                    }
                    let wait_for = deadline.saturating_duration_since(now);
                    let (next_state, wait_res) = cvar
                        .wait_timeout(state, wait_for)
                        .map_err(|_| CaptureError::Platform("WGC condvar poisoned".into()))?;
                    state = next_state;
                    if wait_res.timed_out() && state.frames.is_empty() {
                        if state.closed {
                            return Err(CaptureError::TargetClosed);
                        }
                        break None;
                    }
                }
            };

            let Some((frame, arrival_qpc)) = popped else {
                return Ok(None);
            };

            if !should_accept_vfr_frame(
                self.last_accepted_qpc,
                arrival_qpc,
                self.config.fps_cap,
                self.metadata.qpc_freq,
            ) {
                let _ = frame.Close();
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                continue;
            }

            let content_size = frame.ContentSize().map_err(|e| {
                let _ = frame.Close();
                CaptureError::Platform(format!("ContentSize failed: {e}"))
            })?;

            if content_size.Width > 0 && content_size.Height > 0 {
                if let Some(active) = self.active.as_mut() {
                    if content_size != active.pool_size {
                        let _ = active.pool.Recreate(
                            &self.winrt_device,
                            DirectXPixelFormat::B8G8R8A8UIntNormalized,
                            WGC_POOL_BUFFER_COUNT,
                            content_size,
                        );
                        active.pool_size = content_size;
                        if self.crop_rect.is_none() {
                            self.metadata.output_width = content_size.Width as u32;
                            self.metadata.output_height = content_size.Height as u32;
                        }
                    }
                }
            }

            let surface = frame.Surface().map_err(|e| {
                let _ = frame.Close();
                CaptureError::Platform(format!("Direct3D11CaptureFrame::Surface failed: {e}"))
            })?;
            let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(|e| {
                let _ = frame.Close();
                CaptureError::Platform(format!("IDirect3DDxgiInterfaceAccess cast failed: {e}"))
            })?;
            let src_tex: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(|e| {
                let _ = frame.Close();
                CaptureError::Platform(format!("GetInterface::<ID3D11Texture2D> failed: {e}"))
            })?;

            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                src_tex.GetDesc(&mut src_desc);
            }

            let (out_tex, out_w, out_h, guard) = if let Some(crop_rel) = self.crop_rect {
                let cropped =
                    GpuCropper::crop_subresource(&self.device, &self.context, &src_tex, crop_rel);
                let _ = frame.Close();
                let cropped = cropped?;
                (cropped, crop_rel.width, crop_rel.height, None)
            } else {
                let mut content_w = (content_size.Width.max(1) as u32).min(src_desc.Width);
                let mut content_h = (content_size.Height.max(1) as u32).min(src_desc.Height);
                if matches!(self.config.target, CaptureTarget::Window { .. }) {
                    if content_w >= 2 {
                        content_w -= content_w % 2;
                    }
                    if content_h >= 2 {
                        content_h -= content_h % 2;
                    }
                }
                if src_desc.Width != content_w || src_desc.Height != content_h {
                    let content_rect = RectPx {
                        x: 0,
                        y: 0,
                        width: content_w,
                        height: content_h,
                    };
                    let cropped = GpuCropper::crop_subresource(
                        &self.device,
                        &self.context,
                        &src_tex,
                        content_rect,
                    );
                    let _ = frame.Close();
                    let cropped = cropped?;
                    (cropped, content_w, content_h, None)
                } else {
                    (
                        src_tex,
                        src_desc.Width,
                        src_desc.Height,
                        Some(WgcFrameGuard(frame)),
                    )
                }
            };

            let delta_ticks = arrival_qpc.saturating_sub(self.metadata.t0_qpc as i64);
            let timestamp_us = qpc_delta_to_us(delta_ticks, self.metadata.qpc_freq);
            let sequence = self.frames_captured;
            self.frames_captured += 1;
            self.last_accepted_qpc = Some(arrival_qpc);

            let frame_meta = FrameMetadata {
                width: out_w,
                height: out_h,
                qpc_ticks: arrival_qpc,
                timestamp_us,
                sequence,
            };

            return Ok(Some(CapturedFrame::new(
                frame_meta,
                self.device.clone(),
                out_tex,
                guard,
            )));
        }
    }

    fn metadata(&self) -> &CaptureMetadata {
        &self.metadata
    }

    fn stats(&self) -> CaptureStats {
        let active_dropped = self
            .active
            .as_ref()
            .and_then(|a| a.queue.0.lock().ok().map(|s| s.dropped))
            .unwrap_or(0);
        CaptureStats {
            frames_captured: self.frames_captured,
            frames_dropped: self.frames_dropped_total.saturating_add(active_dropped),
        }
    }
}

struct ResolvedWgcTarget {
    item: GraphicsCaptureItem,
    origin_px: PointPx,
    adapter_luid: (i32, u32),
    refresh_hz: Option<crate::display::DisplayRefreshRate>,
    crop_rect: Option<RectPx>,
}

fn resolve_wgc_target(
    target: &CaptureTarget,
    displays: &[DisplayInfo],
) -> Result<ResolvedWgcTarget, CaptureError> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| CaptureError::BackendUnavailable {
            backend: ResolvedBackend::Wgc,
            reason: format!("IGraphicsCaptureItemInterop factory failed: {e}"),
        })?;

    match target {
        CaptureTarget::Display { display_id } => {
            let disp = displays
                .iter()
                .find(|d| d.id.eq_ignore_ascii_case(display_id))
                .ok_or_else(|| CaptureError::DisplayNotFound(display_id.clone()))?;
            let item: GraphicsCaptureItem =
                unsafe { interop.CreateForMonitor(HMONITOR(disp.hmonitor as *mut c_void)) }
                    .map_err(|e| {
                        CaptureError::Platform(format!("CreateForMonitor({}) failed: {e}", disp.id))
                    })?;
            Ok(ResolvedWgcTarget {
                item,
                origin_px: disp.bounds_px.origin(),
                adapter_luid: disp.adapter_luid,
                refresh_hz: Some(disp.refresh_hz),
                crop_rect: None,
            })
        }
        CaptureTarget::Region { rect_px } => {
            let (disp, rel_crop) = resolve_single_monitor_region(displays, *rect_px)?;
            let item: GraphicsCaptureItem =
                unsafe { interop.CreateForMonitor(HMONITOR(disp.hmonitor as *mut c_void)) }
                    .map_err(|e| {
                        CaptureError::Platform(format!(
                            "CreateForMonitor({}) for region failed: {e}",
                            disp.id
                        ))
                    })?;
            Ok(ResolvedWgcTarget {
                item,
                origin_px: rect_px.origin(),
                adapter_luid: disp.adapter_luid,
                refresh_hz: Some(disp.refresh_hz),
                crop_rect: Some(rel_crop),
            })
        }
        CaptureTarget::Window { hwnd } => {
            if *hwnd == 0 {
                return Err(CaptureError::InvalidWindow(*hwnd));
            }
            match crate::window::inspect_window_availability(*hwnd) {
                crate::window::WindowAvailability::Closed => {
                    return Err(CaptureError::WindowClosed(*hwnd));
                }
                crate::window::WindowAvailability::Minimized => {
                    return Err(CaptureError::WindowMinimized(*hwnd));
                }
                crate::window::WindowAvailability::HiddenOrCloaked => {
                    return Err(CaptureError::Platform(format!(
                        "selected window ({hwnd:#x}) is hidden or cloaked"
                    )));
                }
                crate::window::WindowAvailability::Capturable => {}
            }
            if crate::window::inspect_window_security(*hwnd).is_elevated {
                return Err(CaptureError::ElevatedWindow);
            }
            let win_hwnd = HWND(*hwnd as *mut c_void);
            if !unsafe { IsWindow(Some(win_hwnd)).as_bool() } {
                return Err(CaptureError::WindowClosed(*hwnd));
            }
            let item: GraphicsCaptureItem =
                unsafe { interop.CreateForWindow(win_hwnd) }.map_err(|e| {
                    if e.code() == E_ACCESSDENIED {
                        CaptureError::ElevatedWindow
                    } else {
                        CaptureError::Platform(format!("CreateForWindow({hwnd:#x}) failed: {e}"))
                    }
                })?;

            let mut rect = RECT::default();
            let dwm_ok = unsafe {
                DwmGetWindowAttribute(
                    win_hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&mut rect as *mut RECT).cast::<c_void>(),
                    size_of::<RECT>() as u32,
                )
            }
            .is_ok();
            if !dwm_ok {
                let _ = unsafe { GetWindowRect(win_hwnd, &mut rect) };
            }
            let origin = PointPx {
                x: rect.left,
                y: rect.top,
            };

            let hmon = unsafe { MonitorFromWindow(win_hwnd, MONITOR_DEFAULTTONEAREST) };
            let mon = displays.iter().find(|d| d.hmonitor == hmon.0 as isize);
            let adapter_luid = mon.map(|d| d.adapter_luid).unwrap_or((0, 0));
            let refresh_hz = mon.map(|d| d.refresh_hz);

            Ok(ResolvedWgcTarget {
                item,
                origin_px: origin,
                adapter_luid,
                refresh_hz,
                crop_rect: None,
            })
        }
    }
}
