use crate::display::{enumerate_displays, DisplayInfo};
use crate::dpi::{ensure_per_monitor_dpi_aware_v2, RectPx};
use crate::gpu::{
    create_d3d11_device_for_adapter, find_adapter_by_luid, qpc_freq, qpc_now, CapturedFrame,
    GpuCropper,
};
use crate::source::{
    qpc_delta_to_us, resolve_single_monitor_region, should_accept_vfr_frame, CaptureConfig,
    CaptureError, CaptureMetadata, CaptureSource, CaptureStats, CaptureTarget, FrameMetadata,
    ResolvedBackend,
};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};

struct ActiveDxgiSession {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
}

struct DxgiFrameReleaseGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for DxgiFrameReleaseGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

pub struct DxgiDuplicationCaptureSource {
    config: CaptureConfig,
    display: DisplayInfo,
    crop_rect: Option<RectPx>,
    metadata: CaptureMetadata,
    active: Option<ActiveDxgiSession>,
    frames_captured: u64,
    frames_dropped: u64,
    last_accepted_qpc: Option<i64>,
}

impl DxgiDuplicationCaptureSource {
    pub fn d3d11_device_and_context(&self) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        self.active
            .as_ref()
            .map(|a| (a.device.clone(), a.context.clone()))
    }

    pub fn new(config: CaptureConfig) -> Result<Self, CaptureError> {
        let _ = ensure_per_monitor_dpi_aware_v2();

        let displays = enumerate_displays().map_err(CaptureError::Platform)?;
        let (display, crop_rect, origin_px) = match &config.target {
            CaptureTarget::Window { .. } => {
                return Err(CaptureError::UnsupportedTarget(
                    "DXGI Desktop Duplication supports full-display and single-monitor region capture only; use WGC for window capture".to_string(),
                ));
            }
            CaptureTarget::Display { display_id } => {
                let disp = displays
                    .iter()
                    .find(|d| d.id.eq_ignore_ascii_case(display_id))
                    .ok_or_else(|| CaptureError::DisplayNotFound(display_id.clone()))?
                    .clone();
                let origin = disp.bounds_px.origin();
                (disp, None, origin)
            }
            CaptureTarget::Region { rect_px } => {
                let (disp, rel_crop) = resolve_single_monitor_region(&displays, *rect_px)?;
                (disp.clone(), Some(rel_crop), rect_px.origin())
            }
        };

        let (output_width, output_height) = match crop_rect {
            Some(rel) => (rel.width, rel.height),
            None => (display.bounds_px.width, display.bounds_px.height),
        };

        let metadata = CaptureMetadata {
            backend: ResolvedBackend::DxgiDesktopDuplication,
            output_width,
            output_height,
            origin_px,
            refresh_hz: Some(display.refresh_hz),
            qpc_freq: qpc_freq(),
            t0_qpc: 0,
            cursor_excluded: true,
            borderless: true,
        };

        Ok(Self {
            config,
            display,
            crop_rect,
            metadata,
            active: None,
            frames_captured: 0,
            frames_dropped: 0,
            last_accepted_qpc: None,
        })
    }

    fn acquire_duplication(&self) -> Result<ActiveDxgiSession, CaptureError> {
        let candidates = find_candidate_outputs(&self.display)?;
        if candidates.is_empty() {
            return Err(CaptureError::BackendUnavailable {
                backend: ResolvedBackend::DxgiDesktopDuplication,
                reason: format!("no DXGI output matched display {}", self.display.id),
            });
        }

        let mut errors = Vec::new();
        for (adapter, output1, adapter_desc) in candidates {
            let (device, context) = match create_d3d11_device_for_adapter(Some(&adapter)) {
                Ok(pair) => pair,
                Err(e) => {
                    errors.push(format!("{adapter_desc}: {e}"));
                    continue;
                }
            };

            let dup_res = output1
                .cast::<IDXGIOutput5>()
                .and_then(|out5| unsafe {
                    out5.DuplicateOutput1(&device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
                })
                .or_else(|_| unsafe { output1.DuplicateOutput(&device) });

            match dup_res {
                Ok(duplication) => {
                    return Ok(ActiveDxgiSession {
                        device,
                        context,
                        duplication,
                    });
                }
                Err(e) => {
                    errors.push(format!("{adapter_desc}: {e}"));
                }
            }
        }

        Err(CaptureError::BackendUnavailable {
            backend: ResolvedBackend::DxgiDesktopDuplication,
            reason: errors.join("; "),
        })
    }
}

impl Drop for DxgiDuplicationCaptureSource {
    fn drop(&mut self) {
        self.active = None;
    }
}

impl CaptureSource for DxgiDuplicationCaptureSource {
    type Frame = CapturedFrame;

    fn start(&mut self) -> Result<(), CaptureError> {
        if self.active.is_some() {
            return Ok(());
        }
        let session = self.acquire_duplication()?;
        self.metadata.t0_qpc = qpc_now().max(0) as u64;
        self.frames_captured = 0;
        self.frames_dropped = 0;
        self.last_accepted_qpc = None;
        self.active = Some(session);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), CaptureError> {
        self.active = None;
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Self::Frame>, CaptureError> {
        if self.active.is_none() {
            return Err(CaptureError::NotStarted);
        }

        let deadline = Instant::now() + timeout;
        let mut reacquired_once = false;

        loop {
            let now = Instant::now();
            let remaining_ms = deadline
                .saturating_duration_since(now)
                .as_millis()
                .min(u128::from(u32::MAX)) as u32;

            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;

            let acquire_res = {
                let active = self.active.as_ref().ok_or(CaptureError::NotStarted)?;
                unsafe {
                    active.duplication.AcquireNextFrame(
                        remaining_ms,
                        &mut frame_info,
                        &mut resource,
                    )
                }
            };

            match acquire_res {
                Ok(()) => {
                    let arrival_qpc = qpc_now();
                    let active = self.active.as_ref().ok_or(CaptureError::NotStarted)?;
                    let _release_guard = DxgiFrameReleaseGuard(&active.duplication);

                    if frame_info.LastPresentTime == 0 {
                        if Instant::now() >= deadline {
                            return Ok(None);
                        }
                        continue;
                    }

                    if frame_info.AccumulatedFrames > 1 {
                        self.frames_dropped = self
                            .frames_dropped
                            .saturating_add(u64::from(frame_info.AccumulatedFrames - 1));
                    }

                    if !should_accept_vfr_frame(
                        self.last_accepted_qpc,
                        arrival_qpc,
                        self.config.fps_cap,
                        self.metadata.qpc_freq,
                    ) {
                        if Instant::now() >= deadline {
                            return Ok(None);
                        }
                        continue;
                    }

                    let resource = resource.ok_or_else(|| {
                        CaptureError::Platform(
                            "AcquireNextFrame succeeded with null desktop resource".to_string(),
                        )
                    })?;
                    let desktop_tex: ID3D11Texture2D = resource.cast().map_err(|e| {
                        CaptureError::Platform(format!(
                            "DXGI desktop resource cast to ID3D11Texture2D failed: {e}"
                        ))
                    })?;

                    let (out_tex, out_w, out_h) = if let Some(crop_rel) = self.crop_rect {
                        let cropped = GpuCropper::crop_subresource(
                            &active.device,
                            &active.context,
                            &desktop_tex,
                            crop_rel,
                        )?;
                        (cropped, crop_rel.width, crop_rel.height)
                    } else {
                        let copied = GpuCropper::copy_full_texture(
                            &active.device,
                            &active.context,
                            &desktop_tex,
                        )?;
                        let mut desc = Default::default();
                        unsafe {
                            copied.GetDesc(&mut desc);
                        }
                        (copied, desc.Width, desc.Height)
                    };

                    let device_clone = active.device.clone();

                    drop(_release_guard);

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
                        device_clone,
                        out_tex,
                        None,
                    )));
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    self.active = None;
                    if !reacquired_once {
                        reacquired_once = true;
                        match self.acquire_duplication() {
                            Ok(new_session) => {
                                self.active = Some(new_session);
                                if Instant::now() >= deadline {
                                    return Ok(None);
                                }
                                continue;
                            }
                            Err(re_err) => {
                                return Err(CaptureError::DeviceLost(format!(
                                    "DXGI_ERROR_ACCESS_LOST and re-acquire failed: {re_err}"
                                )));
                            }
                        }
                    }
                    return Err(CaptureError::DeviceLost(format!(
                        "DXGI_ERROR_ACCESS_LOST: {e}"
                    )));
                }
                Err(e) => {
                    return Err(CaptureError::Platform(format!(
                        "AcquireNextFrame failed: {e}"
                    )));
                }
            }
        }
    }

    fn metadata(&self) -> &CaptureMetadata {
        &self.metadata
    }

    fn stats(&self) -> CaptureStats {
        CaptureStats {
            frames_captured: self.frames_captured,
            frames_dropped: self.frames_dropped,
        }
    }
}

fn utf16_slice_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn matching_output_on_adapter(
    adapter: &IDXGIAdapter1,
    display: &DisplayInfo,
) -> Option<(IDXGIOutput1, String)> {
    let adapter_name = unsafe { adapter.GetDesc1() }
        .map(|d| utf16_slice_to_string(&d.Description))
        .unwrap_or_else(|_| "unknown-adapter".to_string());

    let mut out_idx = 0u32;
    while let Ok(output) = unsafe { adapter.EnumOutputs(out_idx) } {
        out_idx += 1;
        let Ok(desc) = (unsafe { output.GetDesc() }) else {
            continue;
        };
        let dev_name = utf16_slice_to_string(&desc.DeviceName);
        if desc.Monitor.0 as isize == display.hmonitor || dev_name.eq_ignore_ascii_case(&display.id)
        {
            if let Ok(out1) = output.cast::<IDXGIOutput1>() {
                return Some((out1, adapter_name));
            }
        }
    }
    None
}

fn find_candidate_outputs(
    display: &DisplayInfo,
) -> Result<Vec<(IDXGIAdapter1, IDXGIOutput1, String)>, CaptureError> {
    let mut candidates = Vec::new();
    let mut seen_luids = Vec::new();

    if let Some(owning) = find_adapter_by_luid(display.adapter_luid) {
        if let Some((out1, name)) = matching_output_on_adapter(&owning, display) {
            seen_luids.push(display.adapter_luid);
            candidates.push((owning, out1, name));
        }
    }

    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|e| CaptureError::Platform(format!("CreateDXGIFactory1 failed: {e}")))?;

    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let luid = unsafe { adapter.GetDesc1() }
            .map(|d| (d.AdapterLuid.HighPart, d.AdapterLuid.LowPart))
            .unwrap_or((0, 0));
        if luid != (0, 0) && seen_luids.contains(&luid) {
            continue;
        }
        if let Some((out1, name)) = matching_output_on_adapter(&adapter, display) {
            if luid != (0, 0) {
                seen_luids.push(luid);
            }
            candidates.push((adapter, out1, name));
        }
    }

    Ok(candidates)
}
