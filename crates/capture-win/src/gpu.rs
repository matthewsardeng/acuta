use crate::dpi::RectPx;
use crate::source::{compute_crop_box, CaptureError, CapturedFrameView, FrameMetadata};
use windows::core::Interface;
use windows::Graphics::Capture::Direct3D11CaptureFrame;
use windows::Win32::Foundation::{HMODULE, LUID, RPC_E_CHANGED_MODE, S_FALSE};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory4,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

pub fn qpc_now() -> i64 {
    let mut ticks = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut ticks);
    }
    ticks
}

pub fn qpc_freq() -> u64 {
    let mut freq = 1i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut freq);
    }
    freq.max(1) as u64
}

#[repr(C)]
struct RtlOsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(lp_version_information: *mut RtlOsVersionInfoW) -> i32;
}

pub fn windows_build_number() -> u32 {
    let mut info = RtlOsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0u16; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 {
        info.dw_build_number
    } else {
        0
    }
}

pub fn ensure_winrt_mta() -> Result<(), CaptureError> {
    match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        Ok(()) => Ok(()),
        Err(e) if e.code() == S_FALSE || e.code() == RPC_E_CHANGED_MODE => Ok(()),
        Err(e) => Err(CaptureError::Platform(format!("RoInitialize failed: {e}"))),
    }
}

pub fn find_adapter_by_luid(luid: (i32, u32)) -> Option<IDXGIAdapter1> {
    if luid == (0, 0) {
        return None;
    }
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    if let Ok(factory4) = factory.cast::<IDXGIFactory4>() {
        if let Ok(adapter) = unsafe {
            factory4.EnumAdapterByLuid::<IDXGIAdapter1>(LUID {
                HighPart: luid.0,
                LowPart: luid.1,
            })
        } {
            return Some(adapter);
        }
    }

    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            if (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart) == luid {
                return Some(adapter);
            }
        }
    }
    None
}

pub fn create_d3d11_device_for_adapter(
    adapter: Option<&IDXGIAdapter1>,
) -> Result<(ID3D11Device, ID3D11DeviceContext), CaptureError> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let flag_attempts = [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    ];

    let mut last_err = None;
    for flags in flag_attempts {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let res = unsafe {
            match adapter {
                Some(adp) => {
                    let base: IDXGIAdapter = adp.cast().map_err(|e| {
                        CaptureError::Platform(format!("IDXGIAdapter cast failed: {e}"))
                    })?;
                    D3D11CreateDevice(
                        &base,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        flags,
                        Some(&feature_levels),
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
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                ),
            }
        };

        match res {
            Ok(()) => {
                let device = device.ok_or_else(|| {
                    CaptureError::Platform("D3D11CreateDevice returned null device".to_string())
                })?;
                let context = context.ok_or_else(|| {
                    CaptureError::Platform("D3D11CreateDevice returned null context".to_string())
                })?;
                if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                    unsafe {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                }
                return Ok((device, context));
            }
            Err(e) => last_err = Some(e),
        }
    }

    Err(CaptureError::Platform(format!(
        "D3D11CreateDevice failed: {}",
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown error".to_string())
    )))
}

pub struct GpuCropper;

impl GpuCropper {
    pub fn crop_subresource(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        crop_rel: RectPx,
    ) -> Result<ID3D11Texture2D, CaptureError> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            src.GetDesc(&mut src_desc);
        }

        let crop_box = compute_crop_box(src_desc.Width, src_desc.Height, crop_rel)?;
        let dst_desc = D3D11_TEXTURE2D_DESC {
            Width: crop_box.width(),
            Height: crop_box.height(),
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let mut dst: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&dst_desc, None, Some(&mut dst))
                .map_err(|e| {
                    CaptureError::Platform(format!("CreateTexture2D for GPU crop failed: {e}"))
                })?;
        }
        let dst = dst.ok_or_else(|| {
            CaptureError::Platform("CreateTexture2D returned null cropped texture".to_string())
        })?;

        let d3d_box = D3D11_BOX {
            left: crop_box.left,
            top: crop_box.top,
            front: 0,
            right: crop_box.right,
            bottom: crop_box.bottom,
            back: 1,
        };

        unsafe {
            context.CopySubresourceRegion(&dst, 0, 0, 0, 0, src, 0, Some(&d3d_box));
        }

        Ok(dst)
    }

    pub fn copy_full_texture(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
    ) -> Result<ID3D11Texture2D, CaptureError> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            src.GetDesc(&mut src_desc);
        }

        let dst_desc = D3D11_TEXTURE2D_DESC {
            Width: src_desc.Width,
            Height: src_desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let mut dst: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&dst_desc, None, Some(&mut dst))
                .map_err(|e| {
                    CaptureError::Platform(format!("CreateTexture2D for GPU copy failed: {e}"))
                })?;
        }
        let dst = dst.ok_or_else(|| {
            CaptureError::Platform("CreateTexture2D returned null copy texture".to_string())
        })?;

        unsafe {
            context.CopyResource(&dst, src);
        }

        Ok(dst)
    }

    pub fn read_texture_bgra(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        tex: &ID3D11Texture2D,
    ) -> Result<(u32, u32, Vec<u8>), CaptureError> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            tex.GetDesc(&mut src_desc);
        }

        if !matches!(
            src_desc.Format,
            DXGI_FORMAT_B8G8R8A8_UNORM
                | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
                | DXGI_FORMAT_R8G8B8A8_UNORM
                | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        ) {
            return Err(CaptureError::Platform(format!(
                "read_texture_bgra requires a 4-byte RGBA/BGRA format, got DXGI_FORMAT({})",
                src_desc.Format.0
            )));
        }

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: src_desc.Width,
            Height: src_desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };

        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .map_err(|e| {
                    CaptureError::Platform(format!("CreateTexture2D staging failed: {e}"))
                })?;
        }
        let staging = staging.ok_or_else(|| {
            CaptureError::Platform("CreateTexture2D returned null staging texture".to_string())
        })?;

        unsafe {
            context.CopyResource(&staging, tex);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| CaptureError::Platform(format!("staging texture Map failed: {e}")))?;
        }

        let width = src_desc.Width as usize;
        let height = src_desc.Height as usize;
        let row_bytes = width * 4;
        let pitch = mapped.RowPitch as usize;
        let mut out = vec![0u8; row_bytes * height];

        if !mapped.pData.is_null() && pitch >= row_bytes {
            let src_ptr = mapped.pData.cast::<u8>();
            for y in 0..height {
                unsafe {
                    let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), row_bytes);
                    out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(row);
                }
            }
        }

        unsafe {
            context.Unmap(&staging, 0);
        }

        Ok((src_desc.Width, src_desc.Height, out))
    }
}

pub(crate) struct WgcFrameGuard(pub(crate) Direct3D11CaptureFrame);

impl Drop for WgcFrameGuard {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

pub struct CapturedFrame {
    metadata: FrameMetadata,
    device: ID3D11Device,
    texture: ID3D11Texture2D,
    _wgc_guard: Option<WgcFrameGuard>,
}

impl CapturedFrame {
    pub(crate) fn new(
        metadata: FrameMetadata,
        device: ID3D11Device,
        texture: ID3D11Texture2D,
        wgc_guard: Option<WgcFrameGuard>,
    ) -> Self {
        Self {
            metadata,
            device,
            texture,
            _wgc_guard: wgc_guard,
        }
    }

    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn texture_dimensions(&self) -> (u32, u32) {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            self.texture.GetDesc(&mut desc);
        }
        (desc.Width, desc.Height)
    }

    pub fn texture_format(&self) -> DXGI_FORMAT {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            self.texture.GetDesc(&mut desc);
        }
        desc.Format
    }

    pub fn read_bgra_pixels(&self) -> Result<Vec<u8>, CaptureError> {
        let context = unsafe { self.device.GetImmediateContext() }.map_err(|e| {
            CaptureError::Platform(format!("ID3D11Device::GetImmediateContext failed: {e}"))
        })?;
        let (_, _, pixels) = GpuCropper::read_texture_bgra(&self.device, &context, &self.texture)?;
        Ok(pixels)
    }
}

impl CapturedFrameView for CapturedFrame {
    fn metadata(&self) -> FrameMetadata {
        self.metadata
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::WIN10_MIN_BUILD;

    #[test]
    fn windows_build_and_qpc_clock_are_valid() {
        let build = windows_build_number();
        assert!(
            build >= WIN10_MIN_BUILD,
            "expected Windows build >= {WIN10_MIN_BUILD}, got {build}"
        );
        let freq = qpc_freq();
        assert!(freq > 0);
        let t1 = qpc_now();
        let t2 = qpc_now();
        assert!(t2 >= t1);
    }
}
