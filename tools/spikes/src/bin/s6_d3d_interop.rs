use std::sync::mpsc;
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4,
    ID3D11Fence, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FENCE_FLAG_SHARED,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIResource1, DXGI_SHARED_RESOURCE_READ,
    DXGI_SHARED_RESOURCE_WRITE,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;

const PRELUDE_NATIVE_WGSL: &str = include_str!("../../../../shaders/prelude_native.wgsl");
const COMPOSITOR_WGSL: &str = include_str!("../../../../shaders/common/compositor.wgsl");

const PASSTHROUGH_BGRA_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var o: VsOut;
    o.pos = vec4<f32>(p[idx], 0.0, 1.0);
    o.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5);
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(src_tex, samp, in.uv, 0.0);
}
"#;

fn block_on_ready<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut cx = Context::from_waker(Waker::noop());
    let mut fut = std::pin::pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn find_matching_dxgi_adapter(vendor_id: u32, device_id: u32) -> Option<IDXGIAdapter1> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut i = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            if let Ok(desc) = adapter.GetDesc1() {
                if desc.VendorId == vendor_id && desc.DeviceId == device_id {
                    return Some(adapter);
                }
            }
            i += 1;
        }
    }
    None
}

fn bench_shared_nt_handle(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    adapter: &IDXGIAdapter1,
    width: u32,
    height: u32,
    frames: u32,
) -> Result<(f64, f64), String> {
    unsafe {
        let mut d3d11_dev: Option<ID3D11Device> = None;
        let mut d3d11_ctx: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut d3d11_dev),
            None,
            Some(&mut d3d11_ctx),
        )
        .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        let d3d11_dev = d3d11_dev.ok_or("no d3d11 device")?;
        let d3d11_ctx = d3d11_ctx.ok_or("no d3d11 ctx")?;
        let d3d11_dev5: ID3D11Device5 = d3d11_dev
            .cast()
            .map_err(|e| format!("cast ID3D11Device5: {e}"))?;
        let d3d11_ctx4: ID3D11DeviceContext4 = d3d11_ctx
            .cast()
            .map_err(|e| format!("cast ID3D11DeviceContext4: {e}"))?;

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
        let mut d3d11_tex: Option<ID3D11Texture2D> = None;
        d3d11_dev
            .CreateTexture2D(&tex_desc, None, Some(&mut d3d11_tex))
            .map_err(|e| format!("CreateTexture2D shared: {e}"))?;
        let d3d11_tex = d3d11_tex.ok_or("no shared d3d11 tex")?;

        let dxgi_res: IDXGIResource1 = d3d11_tex
            .cast()
            .map_err(|e| format!("cast IDXGIResource1: {e}"))?;
        let tex_handle: HANDLE = dxgi_res
            .CreateSharedHandle(
                None,
                (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                None,
            )
            .map_err(|e| format!("CreateSharedHandle texture: {e}"))?;

        let mut d3d11_fence: Option<ID3D11Fence> = None;
        d3d11_dev5
            .CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut d3d11_fence)
            .map_err(|e| format!("CreateFence shared: {e}"))?;
        let d3d11_fence = d3d11_fence.ok_or("no d3d11 fence")?;
        let fence_handle: HANDLE = d3d11_fence
            .CreateSharedHandle(None::<*const SECURITY_ATTRIBUTES>, GENERIC_ALL.0, None)
            .map_err(|e| format!("CreateSharedHandle fence: {e}"))?;

        let mut opened_res: Option<ID3D12Resource> = None;
        let mut opened_fence: Option<ID3D12Fence> = None;
        let hal_tex = device
            .as_hal::<wgpu::hal::api::Dx12>()
            .ok_or_else(|| "wgpu backend is not DX12".to_string())
            .and_then(|hal_dev| {
                let raw_d3d12 = hal_dev.raw_device();
                raw_d3d12
                    .OpenSharedHandle(tex_handle, &mut opened_res)
                    .map_err(|e| format!("ID3D12Device::OpenSharedHandle(tex): {e}"))?;
                raw_d3d12
                    .OpenSharedHandle(fence_handle, &mut opened_fence)
                    .map_err(|e| format!("ID3D12Device::OpenSharedHandle(fence): {e}"))?;
                let res = opened_res
                    .take()
                    .ok_or_else(|| "opened_res null".to_string())?;
                Ok(wgpu::hal::dx12::Device::texture_from_raw(
                    res,
                    wgpu::TextureFormat::Bgra8Unorm,
                    wgpu::TextureDimension::D2,
                    wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    1,
                    1,
                ))
            });

        let _ = CloseHandle(tex_handle);
        let _ = CloseHandle(fence_handle);
        let hal_tex = hal_tex?;
        let d3d12_fence = opened_fence.ok_or("opened_fence null")?;

        let shared_wgpu_tex = device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
            hal_tex,
            &wgpu::TextureDescriptor {
                label: Some("s6_shared_d3d11_tex"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            },
            wgpu::wgt::TextureUses::RESOURCE,
        );

        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("s6_shared_out"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("s6_passthrough"),
            source: wgpu::ShaderSource::Wgsl(PASSTHROUGH_BGRA_WGSL.into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("s6_shared_pipe"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("s6_shared_bg"),
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &shared_wgpu_tex.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let out_view = out_tex.create_view(&Default::default());

        let mut d3d11_rtv = None;
        d3d11_dev
            .CreateRenderTargetView(&d3d11_tex, None, Some(&mut d3d11_rtv))
            .map_err(|e| format!("CreateRenderTargetView: {e}"))?;
        let d3d11_rtv = d3d11_rtv.ok_or("no d3d11 rtv")?;

        let mut fence_val = 0u64;
        for _ in 0..5 {
            fence_val += 1;
            d3d11_ctx.ClearRenderTargetView(&d3d11_rtv, &[0.2, 0.4, 0.8, 1.0]);
            d3d11_ctx4
                .Signal(&d3d11_fence, fence_val)
                .map_err(|e| format!("D3D11 Signal: {e}"))?;
            d3d11_ctx.Flush();
            if let Some(hal_q) = queue.as_hal::<wgpu::hal::api::Dx12>() {
                hal_q
                    .as_raw()
                    .Wait(&d3d12_fence, fence_val)
                    .map_err(|e| format!("D3D12 Queue::Wait: {e}"))?;
            }
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            queue.submit(Some(enc.finish()));
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        let t0 = Instant::now();
        for f in 0..frames {
            fence_val += 1;
            let c = ((f % 60) as f32) / 60.0;
            d3d11_ctx.ClearRenderTargetView(&d3d11_rtv, &[c, 0.3, 0.7, 1.0]);
            d3d11_ctx4
                .Signal(&d3d11_fence, fence_val)
                .map_err(|e| format!("D3D11 Signal: {e}"))?;
            d3d11_ctx.Flush();
            if let Some(hal_q) = queue.as_hal::<wgpu::hal::api::Dx12>() {
                hal_q
                    .as_raw()
                    .Wait(&d3d12_fence, fence_val)
                    .map_err(|e| format!("D3D12 Queue::Wait: {e}"))?;
            }
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            queue.submit(Some(enc.finish()));
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let ms_per_frame = elapsed_ms / f64::from(frames);
        Ok((ms_per_frame, 1000.0 / ms_per_frame))
    }
}

fn bench_pipelined_cpu_hop(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    adapter: &IDXGIAdapter1,
    src_size: (u32, u32),
    out_size: (u32, u32),
    frames: u32,
) -> Result<(f64, f64), String> {
    let (src_w, src_h) = src_size;
    let (out_w, out_h) = out_size;

    unsafe {
        let mut d3d11_dev: Option<ID3D11Device> = None;
        let mut d3d11_ctx: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut d3d11_dev),
            None,
            Some(&mut d3d11_ctx),
        )
        .map_err(|e| format!("D3D11CreateDevice cpu-hop: {e}"))?;
        let d3d11_dev = d3d11_dev.unwrap();
        let d3d11_ctx = d3d11_ctx.unwrap();

        let gpu_nv12_desc = D3D11_TEXTURE2D_DESC {
            Width: src_w,
            Height: src_h,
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
            MiscFlags: 0,
        };
        let mut gpu_nv12 = None;
        d3d11_dev
            .CreateTexture2D(&gpu_nv12_desc, None, Some(&mut gpu_nv12))
            .map_err(|e| format!("CreateTexture2D gpu_nv12: {e}"))?;
        let gpu_nv12 = gpu_nv12.unwrap();

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..gpu_nv12_desc
        };
        let mut staging_nv12 = None;
        d3d11_dev
            .CreateTexture2D(&staging_desc, None, Some(&mut staging_nv12))
            .map_err(|e| format!("CreateTexture2D staging_nv12: {e}"))?;
        let staging_nv12 = staging_nv12.unwrap();

        let y_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nv12_y"),
            size: wgpu::Extent3d {
                width: src_w,
                height: src_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let uv_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nv12_uv"),
            size: wgpu::Extent3d {
                width: src_w / 2,
                height: src_h / 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let working_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("working_rgba16f"),
            size: wgpu::Extent3d {
                width: src_w,
                height: src_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("export_out"),
            size: wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let p0_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("prelude_native"),
            source: wgpu::ShaderSource::Wgsl(PRELUDE_NATIVE_WGSL.into()),
        });
        let comp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compositor"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITOR_WGSL.into()),
        });

        let p0_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pass0_native_pipe"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &p0_mod,
                entry_point: Some("vs_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &p0_mod,
                entry_point: Some("fs_pass0_native"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let comp_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compositor_pipe"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &comp_mod,
                entry_point: Some("vs_compositor"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &comp_mod,
                entry_point: Some("fs_compositor"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let uniforms: [f32; 12] = [
            src_w as f32,
            src_h as f32,
            out_w as f32,
            out_h as f32,
            0.0,
            0.0,
            (src_w as f32) / (out_w as f32),
            (src_h as f32) / (out_h as f32),
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("comp_uniforms"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ubytes: &[u8] = std::slice::from_raw_parts(uniforms.as_ptr().cast(), 48);
        queue.write_buffer(&ubuf, 0, ubytes);

        let p0_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("p0_bg"),
            layout: &p0_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &y_tex.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &uv_tex.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let comp_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("comp_bg"),
            layout: &comp_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &working_tex.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });

        let work_view = working_tex.create_view(&Default::default());
        let out_view = out_tex.create_view(&Default::default());

        let bytes_per_row = (out_w * 4).div_ceil(256) * 256;
        let readback_size = u64::from(bytes_per_row) * u64::from(out_h);
        const RING: usize = 3;
        let readbacks: Vec<wgpu::Buffer> = (0..RING)
            .map(|i| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&format!("readback_{i}")),
                    size: readback_size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let mut inflight: [Option<mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>>; RING] =
            [None, None, None];

        let t0 = Instant::now();
        for f in 0..(frames as usize + RING) {
            let slot = f % RING;
            if let Some(rx) = inflight[slot].take() {
                while rx.try_recv().is_err() {
                    let _ = device.poll(wgpu::PollType::Poll);
                }
                let slice = readbacks[slot].slice(..);
                let _view = slice.get_mapped_range();
                drop(_view);
                readbacks[slot].unmap();
            }
            if f >= frames as usize {
                continue;
            }

            d3d11_ctx.CopyResource(&staging_nv12, &gpu_nv12);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            d3d11_ctx
                .Map(&staging_nv12, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("D3D11 Map staging_nv12: {e}"))?;
            let pitch = mapped.RowPitch;
            let y_len = (pitch * src_h) as usize;
            let uv_len = (pitch * (src_h / 2)) as usize;
            let base = mapped.pData.cast::<u8>();
            let y_slice = std::slice::from_raw_parts(base, y_len);
            let uv_slice = std::slice::from_raw_parts(base.add(y_len), uv_len);

            queue.write_texture(
                y_tex.as_image_copy(),
                y_slice,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(src_h),
                },
                wgpu::Extent3d {
                    width: src_w,
                    height: src_h,
                    depth_or_array_layers: 1,
                },
            );
            queue.write_texture(
                uv_tex.as_image_copy(),
                uv_slice,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(src_h / 2),
                },
                wgpu::Extent3d {
                    width: src_w / 2,
                    height: src_h / 2,
                    depth_or_array_layers: 1,
                },
            );
            d3d11_ctx.Unmap(&staging_nv12, 0);

            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp0 = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &work_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp0.set_pipeline(&p0_pipe);
                rp0.set_bind_group(0, &p0_bg, &[]);
                rp0.draw(0..3, 0..1);
            }
            {
                let mut rpc = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rpc.set_pipeline(&comp_pipe);
                rpc.set_bind_group(0, &comp_bg, &[]);
                rpc.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                out_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readbacks[slot],
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(out_h),
                    },
                },
                wgpu::Extent3d {
                    width: out_w,
                    height: out_h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(Some(enc.finish()));

            let (tx, rx) = mpsc::channel();
            readbacks[slot]
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
            inflight[slot] = Some(rx);
            let _ = device.poll(wgpu::PollType::Poll);
        }

        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let ms_per_frame = elapsed_ms / f64::from(frames);
        Ok((ms_per_frame, 1000.0 / ms_per_frame))
    }
}

fn main() {
    println!("=== Spike S6: D3D11 <-> D3D12 Shared NT-Handle vs. Pipelined 3-Deep CPU-Hop ===");
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on_ready(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .expect("DX12 wgpu adapter");

    let info = adapter.get_info();
    println!(
        "wgpu DX12 adapter: \"{}\" (vendor=0x{:04x} device=0x{:04x} backend={:?})",
        info.name, info.vendor, info.device, info.backend
    );

    let (device, queue) = block_on_ready(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("s6_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .expect("wgpu request_device");

    let dxgi_adapter = find_matching_dxgi_adapter(info.vendor, info.device)
        .expect("matching DXGI adapter for wgpu DX12 device");

    println!("\n[Path A] Zero-Copy D3D11 NT-Handle + Shared Fence -> wgpu DX12:");
    for (w, h, label) in [(1920, 1080, "1080p"), (2560, 1440, "1440p")] {
        match bench_shared_nt_handle(&device, &queue, &dxgi_adapter, w, h, 180) {
            Ok((ms, fps)) => println!("  {label} ({w}x{h}): {ms:.3} ms/frame ({fps:.1} fps) [OK]"),
            Err(e) => println!("  {label} ({w}x{h}): FAILED -> {e}"),
        }
    }

    println!("\n[Path B] Pipelined 3-Deep CPU-Hop (D3D11 NV12 -> Pass0 Native -> Catmull-Rom -> Readback):");
    for (sw, sh, ow, oh, label) in [
        (1920, 1080, 1920, 1080, "1080p -> 1080p"),
        (2560, 1440, 1920, 1080, "1440p -> 1080p"),
    ] {
        match bench_pipelined_cpu_hop(&device, &queue, &dxgi_adapter, (sw, sh), (ow, oh), 180) {
            Ok((ms, fps)) => {
                let realtime_60 = fps / 60.0;
                println!(
                    "  {label}: {ms:.3} ms/frame ({fps:.1} fps = {realtime_60:.2}x realtime @ 60fps)"
                );
            }
            Err(e) => println!("  {label}: FAILED -> {e}"),
        }
    }
}
