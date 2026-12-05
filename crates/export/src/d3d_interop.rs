use crate::renderer::RING_DEPTH;
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence,
    ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_FENCE_FLAG_SHARED, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Fence, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIResource1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;

pub(crate) struct SendCom<T>(pub(crate) T);

unsafe impl<T> Send for SendCom<T> {}

fn create_shared_fence_pair(
    d3d11_dev5: &ID3D11Device5,
    d3d12_dev: &ID3D12Device,
) -> Result<(ID3D11Fence, ID3D12Fence), String> {
    unsafe {
        let mut d3d11_fence: Option<ID3D11Fence> = None;
        d3d11_dev5
            .CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut d3d11_fence)
            .map_err(|e| format!("D3D11 CreateFence(SHARED): {e}"))?;
        let d3d11_fence = d3d11_fence.ok_or_else(|| "null ID3D11Fence".to_string())?;

        let handle: HANDLE = d3d11_fence
            .CreateSharedHandle(None::<*const SECURITY_ATTRIBUTES>, GENERIC_ALL.0, None)
            .map_err(|e| format!("ID3D11Fence::CreateSharedHandle: {e}"))?;

        let mut d3d12_fence: Option<ID3D12Fence> = None;
        let open_res = d3d12_dev.OpenSharedHandle(handle, &mut d3d12_fence);
        let _ = CloseHandle(handle);
        open_res.map_err(|e| format!("ID3D12Device::OpenSharedHandle(fence): {e}"))?;

        let d3d12_fence = d3d12_fence.ok_or_else(|| "null ID3D12Fence".to_string())?;
        Ok((d3d11_fence, d3d12_fence))
    }
}

pub(crate) struct D3d12OutputProducer {
    pub(crate) textures: [wgpu::Texture; RING_DEPTH],
    pub(crate) views: [wgpu::TextureView; RING_DEPTH],
    pub(crate) d3d12_render_done: ID3D12Fence,
    pub(crate) d3d12_encode_done: ID3D12Fence,
    pub(crate) next_render_val: u64,
}

pub(crate) struct D3d11OutputConsumer {
    ctx: SendCom<ID3D11DeviceContext>,
    ctx4: SendCom<ID3D11DeviceContext4>,
    textures: [SendCom<ID3D11Texture2D>; RING_DEPTH],
    render_done: SendCom<ID3D11Fence>,
    encode_done: SendCom<ID3D11Fence>,
    next_encode_val: u64,
}

impl D3d11OutputConsumer {
    pub(crate) fn wait_rendered(&self, render_fence_val: u64) -> Result<(), String> {
        unsafe {
            self.ctx4
                .0
                .Wait(&self.render_done.0, render_fence_val)
                .map_err(|e| format!("D3D11 Wait(render_done): {e}"))
        }
    }

    pub(crate) fn texture(&self, slot: usize) -> &ID3D11Texture2D {
        &self.textures[slot].0
    }

    pub(crate) fn signal_encoded(&mut self) -> Result<u64, String> {
        self.next_encode_val += 1;
        let val = self.next_encode_val;
        unsafe {
            self.ctx4
                .0
                .Signal(&self.encode_done.0, val)
                .map_err(|e| format!("D3D11 Signal(encode_done): {e}"))?;
            self.ctx.0.Flush();
        }
        Ok(val)
    }
}

pub(crate) struct D3d12ToD3d11OutputBridge;

impl D3d12ToD3d11OutputBridge {
    pub(crate) fn try_new(
        wgpu_device: &wgpu::Device,
        d3d11_dev: &ID3D11Device,
        d3d11_ctx: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<(D3d12OutputProducer, D3d11OutputConsumer), String> {
        let d3d11_dev5: ID3D11Device5 = d3d11_dev
            .cast()
            .map_err(|e| format!("cast ID3D11Device5: {e}"))?;
        let d3d11_ctx4: ID3D11DeviceContext4 = d3d11_ctx
            .cast()
            .map_err(|e| format!("cast ID3D11DeviceContext4: {e}"))?;

        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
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
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };

        let mut d3d11_textures: Vec<SendCom<ID3D11Texture2D>> = Vec::with_capacity(RING_DEPTH);
        let mut hal_textures: Vec<wgpu::hal::dx12::Texture> = Vec::with_capacity(RING_DEPTH);

        let (d3d11_render_done, d3d12_render_done, d3d11_encode_done, d3d12_encode_done) = unsafe {
            let hal_dev = wgpu_device
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(|| "wgpu device is not DX12".to_string())?;
            let raw_d3d12 = hal_dev.raw_device();

            for i in 0..RING_DEPTH {
                let mut d3d11_tex: Option<ID3D11Texture2D> = None;
                d3d11_dev
                    .CreateTexture2D(&tex_desc, None, Some(&mut d3d11_tex))
                    .map_err(|e| format!("CreateTexture2D(shared BGRA[{i}]): {e}"))?;
                let d3d11_tex = d3d11_tex.ok_or_else(|| "null shared BGRA texture".to_string())?;

                let dxgi_res: IDXGIResource1 = d3d11_tex
                    .cast()
                    .map_err(|e| format!("cast IDXGIResource1(BGRA[{i}]): {e}"))?;
                let handle: HANDLE = dxgi_res
                    .CreateSharedHandle(
                        None,
                        (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                        None,
                    )
                    .map_err(|e| format!("CreateSharedHandle(BGRA[{i}]): {e}"))?;

                let mut opened: Option<ID3D12Resource> = None;
                let open_res = raw_d3d12.OpenSharedHandle(handle, &mut opened);
                let _ = CloseHandle(handle);
                open_res.map_err(|e| format!("OpenSharedHandle(BGRA[{i}]): {e}"))?;
                let d3d12_res = opened.ok_or_else(|| format!("null ID3D12Resource(BGRA[{i}])"))?;

                let hal_tex = wgpu::hal::dx12::Device::texture_from_raw(
                    d3d12_res,
                    wgpu::TextureFormat::Bgra8Unorm,
                    wgpu::TextureDimension::D2,
                    extent,
                    1,
                    1,
                );
                d3d11_textures.push(SendCom(d3d11_tex));
                hal_textures.push(hal_tex);
            }

            let (r11, r12) = create_shared_fence_pair(&d3d11_dev5, raw_d3d12)?;
            let (e11, e12) = create_shared_fence_pair(&d3d11_dev5, raw_d3d12)?;
            (r11, r12, e11, e12)
        };

        let mut wgpu_textures: Vec<wgpu::Texture> = Vec::with_capacity(RING_DEPTH);
        let mut wgpu_views: Vec<wgpu::TextureView> = Vec::with_capacity(RING_DEPTH);
        for (i, hal_tex) in hal_textures.into_iter().enumerate() {
            let label = format!("shared_export_out_bgra_{i}");
            let tex = unsafe {
                wgpu_device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
                    hal_tex,
                    &wgpu::TextureDescriptor {
                        label: Some(&label),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Bgra8Unorm,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::COPY_SRC
                            | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    },
                    wgpu::wgt::TextureUses::PRESENT,
                )
            };
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            wgpu_textures.push(tex);
            wgpu_views.push(view);
        }

        let textures: [wgpu::Texture; RING_DEPTH] = wgpu_textures
            .try_into()
            .map_err(|_| "unexpected wgpu output ring length".to_string())?;
        let views: [wgpu::TextureView; RING_DEPTH] = wgpu_views
            .try_into()
            .map_err(|_| "unexpected wgpu view ring length".to_string())?;
        let d3d11_textures: [SendCom<ID3D11Texture2D>; RING_DEPTH] = d3d11_textures
            .try_into()
            .map_err(|_| "unexpected D3D11 output ring length".to_string())?;

        Ok((
            D3d12OutputProducer {
                textures,
                views,
                d3d12_render_done,
                d3d12_encode_done,
                next_render_val: 0,
            },
            D3d11OutputConsumer {
                ctx: SendCom(d3d11_ctx.clone()),
                ctx4: SendCom(d3d11_ctx4),
                textures: d3d11_textures,
                render_done: SendCom(d3d11_render_done),
                encode_done: SendCom(d3d11_encode_done),
                next_encode_val: 0,
            },
        ))
    }
}

pub(crate) struct D3d11Nv12Producer {
    ctx: SendCom<ID3D11DeviceContext>,
    ctx4: SendCom<ID3D11DeviceContext4>,
    textures: [SendCom<ID3D11Texture2D>; RING_DEPTH],
    decode_done: SendCom<ID3D11Fence>,
    pass0_done: SendCom<ID3D11Fence>,
    width: u32,
    height: u32,
    next_decode_val: u64,
}

impl D3d11Nv12Producer {
    pub(crate) fn copy_from_d3d11_slice(
        &mut self,
        slot: usize,
        prev_pass0_val: u64,
        src_tex: &ID3D11Texture2D,
        slice_idx: u32,
    ) -> Result<u64, String> {
        self.next_decode_val += 1;
        let val = self.next_decode_val;
        let src_box = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: self.width,
            bottom: self.height,
            back: 1,
        };
        unsafe {
            if prev_pass0_val > 0 {
                self.ctx4
                    .0
                    .Wait(&self.pass0_done.0, prev_pass0_val)
                    .map_err(|e| format!("D3D11 Wait(pass0_done): {e}"))?;
            }
            self.ctx.0.CopySubresourceRegion(
                &self.textures[slot].0,
                0,
                0,
                0,
                0,
                src_tex,
                slice_idx,
                Some(&src_box),
            );
            self.ctx4
                .0
                .Signal(&self.decode_done.0, val)
                .map_err(|e| format!("D3D11 Signal(decode_done): {e}"))?;
            self.ctx.0.Flush();
        }
        Ok(val)
    }
}

pub(crate) struct D3d12Nv12Consumer {
    pub(crate) _textures: [wgpu::Texture; RING_DEPTH],
    pub(crate) pass0_bgs: [wgpu::BindGroup; RING_DEPTH],
    pub(crate) d3d12_decode_done: ID3D12Fence,
    pub(crate) d3d12_pass0_done: ID3D12Fence,
    pub(crate) next_pass0_val: u64,
}

pub(crate) struct D3d11ToD3d12Nv12InputBridge;

impl D3d11ToD3d12Nv12InputBridge {
    pub(crate) fn try_new(
        wgpu_device: &wgpu::Device,
        pass0_pipe: &wgpu::RenderPipeline,
        linear_sampler: &wgpu::Sampler,
        d3d11_dev: &ID3D11Device,
        d3d11_ctx: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<(D3d11Nv12Producer, D3d12Nv12Consumer), String> {
        if width < 16 || height < 16 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(format!(
                "shared NV12 interop requires even dimensions >= 16x16, got {width}x{height}"
            ));
        }
        let d3d11_dev5: ID3D11Device5 = d3d11_dev
            .cast()
            .map_err(|e| format!("cast ID3D11Device5(decode): {e}"))?;
        let d3d11_ctx4: ID3D11DeviceContext4 = d3d11_ctx
            .cast()
            .map_err(|e| format!("cast ID3D11DeviceContext4(decode): {e}"))?;

        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };

        let mut d3d11_textures: Vec<SendCom<ID3D11Texture2D>> = Vec::with_capacity(RING_DEPTH);
        let mut hal_textures: Vec<wgpu::hal::dx12::Texture> = Vec::with_capacity(RING_DEPTH);

        let (d3d11_decode_done, d3d12_decode_done, d3d11_pass0_done, d3d12_pass0_done) = unsafe {
            let hal_dev = wgpu_device
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(|| "wgpu device is not DX12".to_string())?;
            let raw_d3d12 = hal_dev.raw_device();

            for i in 0..RING_DEPTH {
                let mut d3d11_tex: Option<ID3D11Texture2D> = None;
                d3d11_dev
                    .CreateTexture2D(&tex_desc, None, Some(&mut d3d11_tex))
                    .map_err(|e| format!("CreateTexture2D(shared NV12[{i}]): {e}"))?;
                let d3d11_tex = d3d11_tex.ok_or_else(|| "null shared NV12 texture".to_string())?;

                let dxgi_res: IDXGIResource1 = d3d11_tex
                    .cast()
                    .map_err(|e| format!("cast IDXGIResource1(NV12[{i}]): {e}"))?;
                let handle: HANDLE = dxgi_res
                    .CreateSharedHandle(
                        None,
                        (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                        None,
                    )
                    .map_err(|e| format!("CreateSharedHandle(NV12[{i}]): {e}"))?;

                let mut opened: Option<ID3D12Resource> = None;
                let open_res = raw_d3d12.OpenSharedHandle(handle, &mut opened);
                let _ = CloseHandle(handle);
                open_res.map_err(|e| format!("OpenSharedHandle(NV12[{i}]): {e}"))?;
                let d3d12_res = opened.ok_or_else(|| format!("null ID3D12Resource(NV12[{i}])"))?;

                let hal_tex = wgpu::hal::dx12::Device::texture_from_raw(
                    d3d12_res,
                    wgpu::TextureFormat::NV12,
                    wgpu::TextureDimension::D2,
                    extent,
                    1,
                    1,
                );
                d3d11_textures.push(SendCom(d3d11_tex));
                hal_textures.push(hal_tex);
            }

            let (d11, d12) = create_shared_fence_pair(&d3d11_dev5, raw_d3d12)?;
            let (p11, p12) = create_shared_fence_pair(&d3d11_dev5, raw_d3d12)?;
            (d11, d12, p11, p12)
        };

        let pass0_layout = pass0_pipe.get_bind_group_layout(0);
        let mut wgpu_textures: Vec<wgpu::Texture> = Vec::with_capacity(RING_DEPTH);
        let mut pass0_bgs: Vec<wgpu::BindGroup> = Vec::with_capacity(RING_DEPTH);

        for (i, hal_tex) in hal_textures.into_iter().enumerate() {
            let label = format!("shared_decode_in_nv12_{i}");
            let tex = unsafe {
                wgpu_device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
                    hal_tex,
                    &wgpu::TextureDescriptor {
                        label: Some(&label),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::NV12,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::wgt::TextureUses::PRESENT,
                )
            };
            let y_view = tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shared_nv12_y_view"),
                format: Some(wgpu::TextureFormat::R8Unorm),
                aspect: wgpu::TextureAspect::Plane0,
                ..Default::default()
            });
            let uv_view = tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shared_nv12_uv_view"),
                format: Some(wgpu::TextureFormat::Rg8Unorm),
                aspect: wgpu::TextureAspect::Plane1,
                ..Default::default()
            });
            let bg = wgpu_device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shared_nv12_pass0_bg"),
                layout: &pass0_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&y_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&uv_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                ],
            });
            wgpu_textures.push(tex);
            pass0_bgs.push(bg);
        }

        let textures: [wgpu::Texture; RING_DEPTH] = wgpu_textures
            .try_into()
            .map_err(|_| "unexpected wgpu NV12 ring length".to_string())?;
        let pass0_bgs: [wgpu::BindGroup; RING_DEPTH] = pass0_bgs
            .try_into()
            .map_err(|_| "unexpected pass0_bgs ring length".to_string())?;
        let d3d11_textures: [SendCom<ID3D11Texture2D>; RING_DEPTH] = d3d11_textures
            .try_into()
            .map_err(|_| "unexpected D3D11 NV12 ring length".to_string())?;

        Ok((
            D3d11Nv12Producer {
                ctx: SendCom(d3d11_ctx.clone()),
                ctx4: SendCom(d3d11_ctx4),
                textures: d3d11_textures,
                decode_done: SendCom(d3d11_decode_done),
                pass0_done: SendCom(d3d11_pass0_done),
                width,
                height,
                next_decode_val: 0,
            },
            D3d12Nv12Consumer {
                _textures: textures,
                pass0_bgs,
                d3d12_decode_done,
                d3d12_pass0_done,
                next_pass0_val: 0,
            },
        ))
    }
}
