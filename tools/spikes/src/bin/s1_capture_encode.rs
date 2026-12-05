use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{FILETIME, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
    ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_QUERY_DESC,
    D3D11_QUERY_EVENT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

const WIDTH: u32 = 2560;
const HEIGHT: u32 = 1440;

fn filetime_to_secs(ft: FILETIME) -> f64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    (ticks as f64) * 1e-7
}

fn process_cpu_secs() -> f64 {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        let _ = GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        );
    }
    filetime_to_secs(kernel) + filetime_to_secs(user)
}

fn working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        let _ = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
    }
    (pmc.WorkingSetSize as f64) / (1024.0 * 1024.0)
}

fn wait_gpu(ctx: &ID3D11DeviceContext, query: &ID3D11Query) {
    unsafe {
        ctx.End(query);
        ctx.Flush();
        let mut done: u32 = 0;
        while ctx
            .GetData(
                query,
                Some((&mut done as *mut u32).cast()),
                std::mem::size_of::<u32>() as u32,
                0,
            )
            .is_err()
        {
            std::hint::spin_loop();
        }
    }
}

fn bench_adapter(idx: u32, adapter: &IDXGIAdapter1, name: &str) -> Result<(), String> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
        .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        let device = device.ok_or("no device")?;
        let ctx = ctx.ok_or("no context")?;

        let video_dev: ID3D11VideoDevice = device
            .cast()
            .map_err(|e| format!("cast ID3D11VideoDevice: {e}"))?;
        let video_ctx: ID3D11VideoContext1 = ctx
            .cast()
            .map_err(|e| format!("cast ID3D11VideoContext1: {e}"))?;

        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 144,
                Denominator: 1,
            },
            InputWidth: WIDTH,
            InputHeight: HEIGHT,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 144,
                Denominator: 1,
            },
            OutputWidth: WIDTH,
            OutputHeight: HEIGHT,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let enumerator = video_dev
            .CreateVideoProcessorEnumerator(&content)
            .map_err(|e| format!("CreateVideoProcessorEnumerator: {e}"))?;
        let vp = video_dev
            .CreateVideoProcessor(&enumerator, 0)
            .map_err(|e| format!("CreateVideoProcessor: {e}"))?;

        video_ctx.VideoProcessorSetStreamColorSpace1(
            &vp,
            0,
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        );
        video_ctx
            .VideoProcessorSetOutputColorSpace1(&vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);

        let bgra_desc = D3D11_TEXTURE2D_DESC {
            Width: WIDTH,
            Height: HEIGHT,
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
        let mut bgra_tex: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&bgra_desc, None, Some(&mut bgra_tex))
            .map_err(|e| format!("CreateTexture2D BGRA: {e}"))?;
        let bgra_tex = bgra_tex.ok_or("no bgra tex")?;

        let nv12_desc = D3D11_TEXTURE2D_DESC {
            Width: WIDTH,
            Height: HEIGHT,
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
        let mut nv12_tex: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&nv12_desc, None, Some(&mut nv12_tex))
            .map_err(|e| format!("CreateTexture2D NV12: {e}"))?;
        let nv12_tex = nv12_tex.ok_or("no nv12 tex")?;

        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
        video_dev
            .CreateVideoProcessorInputView(&bgra_tex, &enumerator, &in_desc, Some(&mut in_view))
            .map_err(|e| format!("CreateVideoProcessorInputView: {e}"))?;
        let in_view = in_view.ok_or("no in_view")?;

        let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
        video_dev
            .CreateVideoProcessorOutputView(&nv12_tex, &enumerator, &out_desc, Some(&mut out_view))
            .map_err(|e| format!("CreateVideoProcessorOutputView: {e}"))?;
        let out_view = out_view.ok_or("no out_view")?;

        let mut query: Option<ID3D11Query> = None;
        device
            .CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )
            .map_err(|e| format!("CreateQuery: {e}"))?;
        let query = query.ok_or("no query")?;

        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(in_view.clone())),
            ..Default::default()
        };
        let streams = [stream];

        for _ in 0..10 {
            video_ctx
                .VideoProcessorBlt(&vp, &out_view, 0, &streams)
                .map_err(|e| format!("VideoProcessorBlt warmup: {e}"))?;
        }
        wait_gpu(&ctx, &query);

        const BURST: u32 = 300;
        let t0 = Instant::now();
        for f in 0..BURST {
            video_ctx
                .VideoProcessorBlt(&vp, &out_view, f, &streams)
                .map_err(|e| format!("VideoProcessorBlt burst: {e}"))?;
        }
        wait_gpu(&ctx, &query);
        let burst_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let ms_per_frame = burst_ms / f64::from(BURST);
        let max_fps = 1000.0 / ms_per_frame;

        const PACED_FRAMES: u32 = 432;
        let frame_period = Duration::from_secs_f64(1.0 / 144.0);
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as f64;
        let cpu_start = process_cpu_secs();
        let wall_start = Instant::now();
        for f in 0..PACED_FRAMES {
            video_ctx
                .VideoProcessorBlt(&vp, &out_view, f, &streams)
                .map_err(|e| format!("VideoProcessorBlt paced: {e}"))?;
            ctx.Flush();
            let next_deadline = wall_start + frame_period * (f + 1);
            if let Some(rem) = next_deadline.checked_duration_since(Instant::now()) {
                if rem > Duration::from_millis(1) {
                    std::thread::sleep(rem - Duration::from_micros(500));
                }
            }
        }
        wait_gpu(&ctx, &query);
        let wall_secs = wall_start.elapsed().as_secs_f64();
        let cpu_secs = process_cpu_secs() - cpu_start;
        let cpu_pct = (cpu_secs / (wall_secs * cores)) * 100.0;

        let mut s_drop = streams;
        std::mem::ManuallyDrop::drop(&mut s_drop[0].pInputSurface);

        println!(
            "  adapter[{idx}] \"{name}\": VideoProcessor 2560x1440 BGRA->NV12(BT.709): \
             {ms_per_frame:.3} ms/frame ({max_fps:.1} max FPS) | paced@144Hz wall={wall_secs:.2}s \
             cpu={cpu_pct:.2}% rss={:.1} MB",
            working_set_mb()
        );
        Ok(())
    }
}

fn main() {
    println!("=== Spike S1: D3D11 VideoProcessor (BGRA8 -> NV12 BT.709 limited) @ 1440p@144 ===");
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().expect("CreateDXGIFactory1 should succeed");
        let mut idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(idx) {
            let desc = adapter.GetDesc1().expect("adapter desc");
            let name = String::from_utf16_lossy(
                &desc.Description[..desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len())],
            );
            let is_sw = (desc.Flags & 2) != 0;
            let mut outputs = Vec::new();
            let mut oidx = 0u32;
            while let Ok(output) = adapter.EnumOutputs(oidx) {
                let od = output.GetDesc().expect("output desc");
                let r = od.DesktopCoordinates;
                outputs.push(format!(
                    "out{oidx}({}x{}@{},{})",
                    r.right - r.left,
                    r.bottom - r.top,
                    r.left,
                    r.top
                ));
                oidx += 1;
            }
            println!(
                "DXGI adapter[{idx}]: \"{name}\" vendor=0x{:04x} sw={is_sw} outputs=[{}]",
                desc.VendorId,
                outputs.join(", ")
            );
            if !is_sw {
                if let Err(err) = bench_adapter(idx, &adapter, &name) {
                    println!("  adapter[{idx}] VideoProcessor error: {err}");
                }
            }
            idx += 1;
        }
    }
}
