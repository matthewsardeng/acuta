use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, Interface, BOOL, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory2, IDXGIOutput1,
    IDXGISwapChain1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsExW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassExW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WNDCLASSEXW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

#[derive(Clone, Debug)]
struct MonitorInfo {
    hmon: isize,
    device_name: String,
    rect: RECT,
    hz: u32,
}

unsafe extern "system" fn enum_mon_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device_name = String::from_utf16_lossy(&info.szDevice[..len]);
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let hz = if EnumDisplaySettingsExW(
            windows::core::PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
            windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
        .as_bool()
        {
            dm.dmDisplayFrequency
        } else {
            60
        };
        list.push(MonitorInfo {
            hmon: hmon.0 as isize,
            device_name,
            rect: info.monitorInfo.rcMonitor,
            hz,
        });
    }
    BOOL(1)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn qpc_now() -> i64 {
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

fn qpc_freq() -> f64 {
    let mut f = 1i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
    }
    f as f64
}

fn summarize(label: &str, timestamps: &[i64], freq: f64, duration_s: f64, target_hz: u32) {
    let count = timestamps.len();
    let fps = (count as f64) / duration_s;
    let pct = (fps / f64::from(target_hz)) * 100.0;
    let mut deltas_ms: Vec<f64> = timestamps
        .windows(2)
        .map(|w| ((w[1] - w[0]) as f64) * 1000.0 / freq)
        .collect();
    deltas_ms.sort_by(|a, b| a.total_cmp(b));
    let (min, med, p95, max) = if deltas_ms.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        let n = deltas_ms.len();
        (
            deltas_ms[0],
            deltas_ms[n / 2],
            deltas_ms[(n * 95) / 100],
            deltas_ms[n - 1],
        )
    };
    println!(
        "  {label}: frames={count} wall={duration_s:.2}s delivered={fps:.2} fps ({pct:.1}% of {target_hz} Hz) | \
         dt_ms min={min:.2} p50={med:.2} p95={p95:.2} max={max:.2}"
    );
}

fn find_adapter_for_monitor(target: &MonitorInfo) -> Option<(IDXGIAdapter1, IDXGIOutput1, String)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut aidx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(aidx) {
            let ad = adapter.GetDesc1().ok()?;
            let aname = String::from_utf16_lossy(
                &ad.Description[..ad
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(ad.Description.len())],
            );
            let mut oidx = 0u32;
            while let Ok(output) = adapter.EnumOutputs(oidx) {
                let od = output.GetDesc().ok()?;
                if od.Monitor.0 as isize == target.hmon {
                    if let Ok(out1) = output.cast::<IDXGIOutput1>() {
                        return Some((adapter, out1, aname));
                    }
                }
                oidx += 1;
            }
            aidx += 1;
        }
    }
    None
}

fn spawn_vsync_animator(
    adapter: IDXGIAdapter1,
    rect: RECT,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<u32> {
    std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
        let cls_name = w!("RecorderS2AnimWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: cls_name,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            cls_name,
            w!("Recorder S2 VSync Animator"),
            WS_POPUP | WS_VISIBLE,
            rect.left + 20,
            rect.top + 20,
            320,
            180,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("CreateWindowExW");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let mut device: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
        .expect("animator D3D11CreateDevice");
        let device = device.unwrap();
        let ctx = ctx.unwrap();
        let dxgi_dev: IDXGIDevice = device.cast().unwrap();
        let adp = dxgi_dev.GetAdapter().unwrap();
        let factory: IDXGIFactory2 = adp.GetParent().unwrap();

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 320,
            Height: 180,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
            ..Default::default()
        };
        let swapchain: IDXGISwapChain1 = factory
            .CreateSwapChainForHwnd(&device, hwnd, &sc_desc, None, None)
            .expect("CreateSwapChainForHwnd");

        let mut presents = 0u32;
        let mut msg = MSG::default();
        while !stop.load(Ordering::Relaxed) {
            while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Ok(back) = swapchain.GetBuffer::<ID3D11Texture2D>(0) {
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                if device
                    .CreateRenderTargetView(&back, None, Some(&mut rtv))
                    .is_ok()
                {
                    if let Some(rtv) = rtv {
                        let phase = ((presents % 60) as f32) / 60.0;
                        let color = [phase, 1.0 - phase, 0.25, 1.0];
                        ctx.ClearRenderTargetView(&rtv, &color);
                    }
                }
            }
            let _ = swapchain.Present(1, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
            presents += 1;
        }
        let _ = DestroyWindow(hwnd);
        presents
    })
}

fn run_wgc(adapter: &IDXGIAdapter1, mon: &MonitorInfo, freq: f64, test_secs: u64) {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .expect("WGC D3D11CreateDevice");
        let device = device.unwrap();
        let dxgi_dev: IDXGIDevice = device.cast().unwrap();
        let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev)
            .expect("CreateDirect3D11DeviceFromDXGIDevice");
        let winrt_dev: IDirect3DDevice = inspectable.cast().expect("IDirect3DDevice");

        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .expect("IGraphicsCaptureItemInterop");
        let item: GraphicsCaptureItem = interop
            .CreateForMonitor(HMONITOR(mon.hmon as *mut _))
            .expect("CreateForMonitor");
        let size = item.Size().expect("item.Size");

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_dev,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .expect("CreateFreeThreaded");
        let session = pool
            .CreateCaptureSession(&item)
            .expect("CreateCaptureSession");
        let cursor_off = session.SetIsCursorCaptureEnabled(false).is_ok();
        let border_off = session.SetIsBorderRequired(false).is_ok();
        println!(
            "  WGC setup: {}x{} cursor_excluded={cursor_off} borderless={border_off}",
            size.Width, size.Height
        );

        let stamps: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::with_capacity(2048)));
        let stamps_cb = Arc::clone(&stamps);
        let token = pool
            .FrameArrived(&TypedEventHandler::new(
                move |p: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                    if let Some(p) = p.as_ref() {
                        if let Ok(frame) = p.TryGetNextFrame() {
                            let ts = qpc_now();
                            let _ = frame.Close();
                            if let Ok(mut v) = stamps_cb.lock() {
                                v.push(ts);
                            }
                        }
                    }
                    Ok(())
                },
            ))
            .expect("FrameArrived");

        let t0 = Instant::now();
        session.StartCapture().expect("StartCapture");
        std::thread::sleep(Duration::from_secs(test_secs));
        let wall = t0.elapsed().as_secs_f64();
        let _ = pool.RemoveFrameArrived(token);
        let _ = session.Close();
        let _ = pool.Close();

        let recorded = stamps.lock().unwrap().clone();
        summarize("WGC (FreeThreaded)", &recorded, freq, wall, mon.hz);
    }
}

fn run_dxgi_dd(
    adapter: &IDXGIAdapter1,
    output1: &IDXGIOutput1,
    mon: &MonitorInfo,
    freq: f64,
    test_secs: u64,
) {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1];
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .expect("DXGI DD D3D11CreateDevice");
        let device = device.unwrap();

        let dup = match output1.DuplicateOutput(&device) {
            Ok(d) => d,
            Err(e) => {
                println!("  DXGI Desktop Duplication error: {e}");
                return;
            }
        };

        let mut stamps = Vec::with_capacity(2048);
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_secs(test_secs);
        while Instant::now() < deadline {
            let mut info = Default::default();
            let mut res = None;
            match dup.AcquireNextFrame(50, &mut info, &mut res) {
                Ok(()) => {
                    if info.LastPresentTime != 0 {
                        stamps.push(qpc_now());
                    }
                    let _ = dup.ReleaseFrame();
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => {
                    println!("  DXGI DD AcquireNextFrame error: {e}");
                    break;
                }
            }
        }
        let wall = t0.elapsed().as_secs_f64();
        summarize("DXGI Desktop Duplication", &stamps, freq, wall, mon.hz);
    }
}

fn main() {
    println!("=== Spike S2: High-Hz WGC vs. DXGI Desktop Duplication ===");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let freq = qpc_freq();

    let mut monitors: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_mon_cb),
            LPARAM((&mut monitors as *mut Vec<MonitorInfo>) as isize),
        );
    }
    if monitors.is_empty() {
        eprintln!("No active monitors enumerated.");
        std::process::exit(1);
    }

    monitors.sort_by_key(|a| std::cmp::Reverse(a.hz));
    for m in &monitors {
        println!(
            "Monitor {}: {}x{} @ {} Hz (origin {},{})",
            m.device_name,
            m.rect.right - m.rect.left,
            m.rect.bottom - m.rect.top,
            m.hz,
            m.rect.left,
            m.rect.top
        );
    }

    for mon in &monitors {
        let Some((adapter, output1, aname)) = find_adapter_for_monitor(mon) else {
            println!("Skipping {} (no matching DXGI output)", mon.device_name);
            continue;
        };
        println!(
            "\nTesting {} ({}x{} @ {} Hz) on adapter \"{aname}\" (HSTRING check={}):",
            mon.device_name,
            mon.rect.right - mon.rect.left,
            mon.rect.bottom - mon.rect.top,
            mon.hz,
            HSTRING::from(&mon.device_name)
        );
        let stop = Arc::new(AtomicBool::new(false));
        let anim_t0 = Instant::now();
        let handle = spawn_vsync_animator(adapter.clone(), mon.rect, Arc::clone(&stop));
        std::thread::sleep(Duration::from_millis(250));

        run_wgc(&adapter, mon, freq, 3);
        run_dxgi_dd(&adapter, &output1, mon, freq, 3);

        stop.store(true, Ordering::Relaxed);
        let presents = handle.join().unwrap_or(0);
        let anim_secs = anim_t0.elapsed().as_secs_f64();
        println!(
            "  VSync animator presented {presents} frames in {anim_secs:.2}s ({:.2} fps)",
            f64::from(presents) / anim_secs
        );
    }
}
