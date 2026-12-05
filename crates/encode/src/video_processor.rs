use crate::encoder::{EncodeError, GpuVendor};
use std::mem::ManuallyDrop;
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory4,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareAdapterInfo {
    pub index: u32,
    pub name: String,
    pub vendor: GpuVendor,
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid: (i32, u32),
    pub driver_version: String,
}

fn utf16_slice_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn enumerate_hardware_adapters() -> Vec<HardwareAdapterInfo> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        let cur_idx = idx;
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        if (desc.Flags & 2) != 0 {
            continue;
        }
        let Some(vendor) = GpuVendor::from_pci_vendor_id(desc.VendorId) else {
            continue;
        };
        let driver_ver = unsafe { adapter.CheckInterfaceSupport(&ID3D11Device::IID) }
            .map(|v| {
                let raw = v as u64;
                format!(
                    "{}.{}.{}.{}",
                    (raw >> 48) & 0xFFFF,
                    (raw >> 32) & 0xFFFF,
                    (raw >> 16) & 0xFFFF,
                    raw & 0xFFFF
                )
            })
            .unwrap_or_else(|_| "unknown".to_string());

        out.push(HardwareAdapterInfo {
            index: cur_idx,
            name: utf16_slice_to_string(&desc.Description),
            vendor,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            luid: (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart),
            driver_version: driver_ver,
        });
    }
    out
}

pub fn find_dxgi_adapter(
    preferred_luid: Option<(i32, u32)>,
    required_vendor: Option<GpuVendor>,
) -> Option<IDXGIAdapter1> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;

    if let Some(luid) = preferred_luid {
        if luid != (0, 0) {
            if let Ok(factory4) = factory.cast::<IDXGIFactory4>() {
                if let Ok(adapter) = unsafe {
                    factory4.EnumAdapterByLuid::<IDXGIAdapter1>(LUID {
                        HighPart: luid.0,
                        LowPart: luid.1,
                    })
                } {
                    let vendor_ok = required_vendor.is_none_or(|req| {
                        unsafe { adapter.GetDesc1() }
                            .ok()
                            .and_then(|d| GpuVendor::from_pci_vendor_id(d.VendorId))
                            == Some(req)
                    });
                    if vendor_ok {
                        return Some(adapter);
                    }
                }
            }
        }
    }

    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & 2) != 0 {
            continue;
        }
        if let Some(req) = required_vendor {
            if GpuVendor::from_pci_vendor_id(desc.VendorId) != Some(req) {
                continue;
            }
        }
        return Some(adapter);
    }

    None
}

pub fn create_video_d3d11_device(
    adapter: Option<&IDXGIAdapter1>,
) -> Result<(ID3D11Device, ID3D11DeviceContext), EncodeError> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;

    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;

    unsafe {
        match adapter {
            Some(adp) => {
                let base: IDXGIAdapter = adp
                    .cast()
                    .map_err(|e| EncodeError::D3d11(format!("IDXGIAdapter cast failed: {e}")))?;
                D3D11CreateDevice(
                    &base,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            None => D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            ),
        }
    }
    .map_err(|e| EncodeError::D3d11(format!("D3D11CreateDevice(VIDEO_SUPPORT) failed: {e}")))?;

    let device = device.ok_or_else(|| EncodeError::D3d11("null ID3D11Device".into()))?;
    let context = context.ok_or_else(|| EncodeError::D3d11("null ID3D11DeviceContext".into()))?;

    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
    }

    Ok((device, context))
}

pub struct D3d11VideoProcessor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    width: u32,
    height: u32,

    nv12_target: Option<ID3D11Texture2D>,
    nv12_staging: Option<ID3D11Texture2D>,

    bgra_upload: Option<ID3D11Texture2D>,
    bgra_staging: Option<ID3D11Texture2D>,
    src_bridge_device_raw: usize,
    src_bridge_staging: Option<ID3D11Texture2D>,
}

impl D3d11VideoProcessor {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, EncodeError> {
        let video_device: ID3D11VideoDevice = device
            .cast()
            .map_err(|e| EncodeError::D3d11(format!("ID3D11VideoDevice cast failed: {e}")))?;
        let video_context: ID3D11VideoContext1 = context
            .cast()
            .map_err(|e| EncodeError::D3d11(format!("ID3D11VideoContext1 cast failed: {e}")))?;

        let rate = DXGI_RATIONAL {
            Numerator: fps.max(1),
            Denominator: 1,
        };
        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: rate,
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };

        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }
            .map_err(|e| {
                EncodeError::D3d11(format!("CreateVideoProcessorEnumerator failed: {e}"))
            })?;
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
            .map_err(|e| EncodeError::D3d11(format!("CreateVideoProcessor failed: {e}")))?;

        unsafe {
            video_context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            video_context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
        }

        Ok(Self {
            device,
            context,
            video_device,
            video_context,
            enumerator,
            processor,
            width,
            height,
            nv12_target: None,
            nv12_staging: None,
            bgra_upload: None,
            bgra_staging: None,
            src_bridge_device_raw: 0,
            src_bridge_staging: None,
        })
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    pub fn is_same_device(&self, src_tex: &ID3D11Texture2D) -> bool {
        let src_dev = unsafe { src_tex.GetDevice() };
        match src_dev {
            Ok(dev) => dev.as_raw() == self.device.as_raw(),
            Err(_) => false,
        }
    }

    fn resolve_local_bgra(
        &mut self,
        src_tex: &ID3D11Texture2D,
    ) -> Result<ID3D11Texture2D, EncodeError> {
        if self.is_same_device(src_tex) {
            return Ok(src_tex.clone());
        }

        let src_dev = unsafe { src_tex.GetDevice() }
            .map_err(|e| EncodeError::D3d11(format!("src_tex.GetDevice failed: {e}")))?;
        let src_ctx = unsafe { src_dev.GetImmediateContext() }
            .map_err(|e| EncodeError::D3d11(format!("src_dev.GetImmediateContext failed: {e}")))?;

        let src_dev_raw = src_dev.as_raw() as usize;
        if self.src_bridge_device_raw != src_dev_raw || self.src_bridge_staging.is_none() {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { src_dev.CreateTexture2D(&staging_desc, None, Some(&mut tex)) }
                .map_err(|e| EncodeError::D3d11(format!("bridge staging CreateTexture2D: {e}")))?;
            self.src_bridge_staging = tex;
            self.src_bridge_device_raw = src_dev_raw;
        }

        if self.bgra_upload.is_none() {
            let upload_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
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
            let mut tex = None;
            unsafe {
                self.device
                    .CreateTexture2D(&upload_desc, None, Some(&mut tex))
            }
            .map_err(|e| EncodeError::D3d11(format!("bgra_upload CreateTexture2D: {e}")))?;
            self.bgra_upload = tex;
        }

        let staging = self.src_bridge_staging.as_ref().unwrap();
        let upload = self.bgra_upload.as_ref().unwrap();

        unsafe {
            src_ctx.CopyResource(staging, src_tex);
        }

        let mut src_map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { src_ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut src_map)) }
            .map_err(|e| EncodeError::D3d11(format!("bridge Map(READ) failed: {e}")))?;

        if !src_map.pData.is_null() {
            unsafe {
                self.context
                    .UpdateSubresource(upload, 0, None, src_map.pData, src_map.RowPitch, 0);
            }
        }

        unsafe {
            src_ctx.Unmap(staging, 0);
        }

        Ok(upload.clone())
    }

    pub fn convert_bgra_to_nv12_slice(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        dst_nv12: &ID3D11Texture2D,
        dst_array_slice: u32,
        frame_idx: u32,
    ) -> Result<bool, EncodeError> {
        let zero_copy = self.is_same_device(src_bgra);
        let local_bgra = self.resolve_local_bgra(src_bgra)?;

        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
        unsafe {
            self.video_device.CreateVideoProcessorInputView(
                &local_bgra,
                &self.enumerator,
                &in_desc,
                Some(&mut in_view),
            )
        }
        .map_err(|e| EncodeError::D3d11(format!("CreateVideoProcessorInputView failed: {e}")))?;
        let in_view = in_view.ok_or_else(|| EncodeError::D3d11("null input view".into()))?;

        let mut out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        if dst_array_slice > 0 {
            out_desc.ViewDimension =
                windows::Win32::Graphics::Direct3D11::D3D11_VPOV_DIMENSION_TEXTURE2DARRAY;
            out_desc.Anonymous.Texture2DArray.MipSlice = 0;
            out_desc.Anonymous.Texture2DArray.FirstArraySlice = dst_array_slice;
            out_desc.Anonymous.Texture2DArray.ArraySize = 1;
        }
        let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
        unsafe {
            self.video_device.CreateVideoProcessorOutputView(
                dst_nv12,
                &self.enumerator,
                &out_desc,
                Some(&mut out_view),
            )
        }
        .map_err(|e| EncodeError::D3d11(format!("CreateVideoProcessorOutputView failed: {e}")))?;
        let out_view = out_view.ok_or_else(|| EncodeError::D3d11("null output view".into()))?;

        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(in_view)),
            ..Default::default()
        }];

        let blt_res = unsafe {
            self.video_context
                .VideoProcessorBlt(&self.processor, &out_view, frame_idx, &streams)
        };

        unsafe {
            ManuallyDrop::drop(&mut streams[0].pInputSurface);
        }

        blt_res.map_err(|e| EncodeError::D3d11(format!("VideoProcessorBlt failed: {e}")))?;
        Ok(zero_copy)
    }

    pub unsafe fn convert_bgra_to_nv12_cpu(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        dst_y: *mut u8,
        y_stride: usize,
        dst_uv: *mut u8,
        uv_stride: usize,
        frame_idx: u32,
    ) -> Result<(), EncodeError> {
        if self.nv12_target.is_none() {
            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe {
                self.device
                    .CreateTexture2D(&nv12_desc, None, Some(&mut tex))
            }
            .map_err(|e| EncodeError::D3d11(format!("nv12_target CreateTexture2D: {e}")))?;
            self.nv12_target = tex;
        }
        if self.nv12_staging.is_none() {
            let stg_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&stg_desc, None, Some(&mut tex)) }
                .map_err(|e| EncodeError::D3d11(format!("nv12_staging CreateTexture2D: {e}")))?;
            self.nv12_staging = tex;
        }

        let target = self.nv12_target.as_ref().unwrap().clone();
        self.convert_bgra_to_nv12_slice(src_bgra, &target, 0, frame_idx)?;

        let staging = self.nv12_staging.as_ref().unwrap();
        unsafe {
            self.context.CopyResource(staging, &target);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|e| EncodeError::D3d11(format!("nv12_staging Map failed: {e}")))?;

        let w = self.width as usize;
        let h = self.height as usize;
        let pitch = mapped.RowPitch as usize;
        if !mapped.pData.is_null() && pitch >= w {
            let base = mapped.pData.cast::<u8>();
            for y in 0..h {
                unsafe {
                    std::ptr::copy_nonoverlapping(base.add(y * pitch), dst_y.add(y * y_stride), w);
                }
            }
            let uv_base = unsafe { base.add(h * pitch) };
            for y in 0..(h / 2) {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        uv_base.add(y * pitch),
                        dst_uv.add(y * uv_stride),
                        w,
                    );
                }
            }
        }

        unsafe {
            self.context.Unmap(staging, 0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn convert_bgra_to_yuv420p_cpu(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        dst_y: *mut u8,
        y_stride: usize,
        dst_u: *mut u8,
        u_stride: usize,
        dst_v: *mut u8,
        v_stride: usize,
        frame_idx: u32,
    ) -> Result<(), EncodeError> {
        if self.nv12_target.is_none() {
            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe {
                self.device
                    .CreateTexture2D(&nv12_desc, None, Some(&mut tex))
            }
            .map_err(|e| EncodeError::D3d11(format!("nv12_target CreateTexture2D: {e}")))?;
            self.nv12_target = tex;
        }
        if self.nv12_staging.is_none() {
            let stg_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&stg_desc, None, Some(&mut tex)) }
                .map_err(|e| EncodeError::D3d11(format!("nv12_staging CreateTexture2D: {e}")))?;
            self.nv12_staging = tex;
        }

        let target = self.nv12_target.as_ref().unwrap().clone();
        self.convert_bgra_to_nv12_slice(src_bgra, &target, 0, frame_idx)?;

        let staging = self.nv12_staging.as_ref().unwrap();
        unsafe {
            self.context.CopyResource(staging, &target);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|e| EncodeError::D3d11(format!("nv12_staging Map failed: {e}")))?;

        let w = self.width as usize;
        let h = self.height as usize;
        let uv_w = w / 2;
        let uv_h = h / 2;
        let pitch = mapped.RowPitch as usize;
        if !mapped.pData.is_null() && pitch >= w {
            let base = mapped.pData.cast::<u8>();
            for y in 0..h {
                unsafe {
                    std::ptr::copy_nonoverlapping(base.add(y * pitch), dst_y.add(y * y_stride), w);
                }
            }
            let uv_base = unsafe { base.add(h * pitch) };
            for y in 0..uv_h {
                unsafe {
                    let src_uv = std::slice::from_raw_parts(uv_base.add(y * pitch), uv_w * 2);
                    let u_row = std::slice::from_raw_parts_mut(dst_u.add(y * u_stride), uv_w);
                    let v_row = std::slice::from_raw_parts_mut(dst_v.add(y * v_stride), uv_w);
                    for x in 0..uv_w {
                        u_row[x] = src_uv[x * 2];
                        v_row[x] = src_uv[x * 2 + 1];
                    }
                }
            }
        }

        unsafe {
            self.context.Unmap(staging, 0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn convert_bgra_to_yuv444p_cpu(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        dst_y: *mut u8,
        y_stride: usize,
        dst_u: *mut u8,
        u_stride: usize,
        dst_v: *mut u8,
        v_stride: usize,
    ) -> Result<(), EncodeError> {
        let (dev, ctx) = if self.is_same_device(src_bgra) {
            (self.device.clone(), self.context.clone())
        } else {
            let d = unsafe { src_bgra.GetDevice() }
                .map_err(|e| EncodeError::D3d11(format!("src_bgra.GetDevice failed: {e}")))?;
            let c = unsafe { d.GetImmediateContext() }
                .map_err(|e| EncodeError::D3d11(format!("GetImmediateContext failed: {e}")))?;
            (d, c)
        };

        let staging = if dev.as_raw() == self.device.as_raw() {
            if self.bgra_staging.is_none() {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: self.width,
                    Height: self.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut tex = None;
                unsafe { dev.CreateTexture2D(&desc, None, Some(&mut tex)) }.map_err(|e| {
                    EncodeError::D3d11(format!("bgra_staging CreateTexture2D: {e}"))
                })?;
                self.bgra_staging = tex;
            }
            self.bgra_staging.as_ref().unwrap().clone()
        } else {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { dev.CreateTexture2D(&desc, None, Some(&mut tex)) }
                .map_err(|e| EncodeError::D3d11(format!("temp bgra staging: {e}")))?;
            tex.ok_or_else(|| EncodeError::D3d11("null temp staging".into()))?
        };

        unsafe {
            ctx.CopyResource(&staging, src_bgra);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|e| EncodeError::D3d11(format!("bgra_staging Map failed: {e}")))?;

        let w = self.width as usize;
        let h = self.height as usize;
        let pitch = mapped.RowPitch as usize;
        if !mapped.pData.is_null() && pitch >= w * 4 {
            let src_ptr = mapped.pData.cast::<u8>();
            for y in 0..h {
                unsafe {
                    let src_row = std::slice::from_raw_parts(src_ptr.add(y * pitch), w * 4);
                    let y_row = std::slice::from_raw_parts_mut(dst_y.add(y * y_stride), w);
                    let u_row = std::slice::from_raw_parts_mut(dst_u.add(y * u_stride), w);
                    let v_row = std::slice::from_raw_parts_mut(dst_v.add(y * v_stride), w);
                    bgra_row_to_yuv444_bt709_limited(src_row, y_row, u_row, v_row);
                }
            }
        }

        unsafe {
            ctx.Unmap(&staging, 0);
        }
        Ok(())
    }
}

pub fn bgra_row_to_yuv444_bt709_limited(
    bgra: &[u8],
    y_out: &mut [u8],
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    let pixels = y_out
        .len()
        .min(u_out.len())
        .min(v_out.len())
        .min(bgra.len() / 4);
    for (((px, y_dst), u_dst), v_dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .take(pixels)
        .zip(&mut y_out[..pixels])
        .zip(&mut u_out[..pixels])
        .zip(&mut v_out[..pixels])
    {
        let b = i32::from(px[0]);
        let g = i32::from(px[1]);
        let r = i32::from(px[2]);

        let y = ((11_966 * r + 40_254 * g + 4_064 * b + 32_768) >> 16) + 16;
        let u = ((-6_596 * r - 22_189 * g + 28_785 * b + 32_768) >> 16) + 128;
        let v = ((28_785 * r - 26_145 * g - 2_640 * b + 32_768) >> 16) + 128;

        *y_dst = y.clamp(16, 235) as u8;
        *u_dst = u.clamp(16, 240) as u8;
        *v_dst = v.clamp(16, 240) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bt709_limited_yuv444_matches_studio_reference_points() {
        let bgra: [u8; 20] = [
            0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255,
        ];
        let mut y = [0u8; 5];
        let mut u = [0u8; 5];
        let mut v = [0u8; 5];
        bgra_row_to_yuv444_bt709_limited(&bgra, &mut y, &mut u, &mut v);

        assert_eq!((y[0], u[0], v[0]), (16, 128, 128));

        assert_eq!((y[1], u[1], v[1]), (235, 128, 128));

        assert_eq!((y[2], u[2], v[2]), (63, 102, 240));

        assert_eq!((y[3], u[3], v[3]), (173, 42, 26));

        assert_eq!((y[4], u[4], v[4]), (32, 240, 118));
    }
}
