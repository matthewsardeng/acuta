#![cfg(target_os = "windows")]

use capture_win::gpu::create_d3d11_device_for_adapter;
use capture_win::{
    create_capture_source, enumerate_displays, windows_build_number, CaptureConfig, CaptureError,
    CaptureSource, CapturedFrameView, DxgiDuplicationCaptureSource, GpuCropper, PointPx, RectPx,
    ResolvedBackend, WgcCaptureSource, WIN11_MIN_BUILD,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GetDC, ReleaseDC, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassExW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
    WINDOW_EX_STYLE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

static CAPTURE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn GetThreadDesktop(dw_thread_id: u32) -> *mut std::ffi::c_void;
    fn GetUserObjectInformationW(
        h_obj: *mut std::ffi::c_void,
        n_index: i32,
        pv_info: *mut std::ffi::c_void,
        n_length: u32,
        lpn_length_needed: *mut u32,
    ) -> i32;
}

fn current_desktop_name() -> String {
    const UOI_NAME: i32 = 2;
    unsafe {
        let hdesk = GetThreadDesktop(GetCurrentThreadId());
        if hdesk.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let mut needed = 0u32;
        let ok = GetUserObjectInformationW(
            hdesk,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            (buf.len() * std::mem::size_of::<u16>()) as u32,
            &mut needed,
        );
        if ok == 0 {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }
}

unsafe extern "system" fn test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

struct AnimatedTestWindow {
    hwnd: isize,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AnimatedTestWindow {
    fn spawn(x: i32, y: i32, width: i32, height: i32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel::<isize>();

        let handle = std::thread::spawn(move || unsafe {
            let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
            let class_name = w!("RecorderM12TestAnimWnd");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("Recorder M1.2 Test Window"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("CreateWindowExW");

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
            let _ = tx.send(hwnd.0 as isize);

            let mut msg = MSG::default();
            let mut tick: u32 = 0;
            let rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };

            while !stop_bg.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let hdc = GetDC(Some(hwnd));
                if !hdc.is_invalid() {
                    let r = ((tick * 13) % 255) as u8;
                    let g = ((tick * 29 + 64) % 255) as u8;
                    let b = ((tick * 47 + 128) % 255) as u8;
                    let color = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16);
                    let brush = CreateSolidBrush(COLORREF(color));
                    if !brush.is_invalid() {
                        let _ = FillRect(hdc, &rect, brush);
                        let _ = DeleteObject(brush.into());
                    }
                    let _ = ReleaseDC(Some(hwnd), hdc);
                }
                tick = tick.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(16));
            }

            let _ = DestroyWindow(hwnd);
        });

        let hwnd = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("test window failed to initialize");
        std::thread::sleep(Duration::from_millis(150));
        Self {
            hwnd,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for AnimatedTestWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn gpu_copy_subresource_region_crops_exact_pixels_and_dimensions() {
    let (device, context) = create_d3d11_device_for_adapter(None).expect("D3D11 device");

    let src_w = 640u32;
    let src_h = 360u32;
    let mut src_pixels = vec![0u8; (src_w * src_h * 4) as usize];
    for y in 0..src_h {
        for x in 0..src_w {
            let idx = ((y * src_w + x) * 4) as usize;
            src_pixels[idx] = (x & 0xFF) as u8;
            src_pixels[idx + 1] = (y & 0xFF) as u8;
            src_pixels[idx + 2] = ((x + y) & 0xFF) as u8;
            src_pixels[idx + 3] = 255;
        }
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: src_w,
        Height: src_h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: src_pixels.as_ptr().cast(),
        SysMemPitch: src_w * 4,
        SysMemSlicePitch: 0,
    };

    let mut src_tex: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut src_tex))
            .expect("CreateTexture2D synthetic source");
    }
    let src_tex = src_tex.unwrap();

    let crop = RectPx {
        x: 120,
        y: 80,
        width: 256,
        height: 144,
    };
    let cropped_tex = GpuCropper::crop_subresource(&device, &context, &src_tex, crop)
        .expect("GPU CopySubresourceRegion crop");

    let mut out_desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        cropped_tex.GetDesc(&mut out_desc);
    }
    assert_eq!(out_desc.Width, 256);
    assert_eq!(out_desc.Height, 144);
    assert_eq!(out_desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);

    let (rb_w, rb_h, rb_pixels) =
        GpuCropper::read_texture_bgra(&device, &context, &cropped_tex).expect("readback");
    assert_eq!((rb_w, rb_h), (256, 144));
    assert_eq!(rb_pixels.len(), (256 * 144 * 4) as usize);

    for y in 0..crop.height {
        for x in 0..crop.width {
            let sx = (crop.x as u32) + x;
            let sy = (crop.y as u32) + y;
            let idx = ((y * crop.width + x) * 4) as usize;
            assert_eq!(rb_pixels[idx], (sx & 0xFF) as u8, "B mismatch at ({x},{y})");
            assert_eq!(
                rb_pixels[idx + 1],
                (sy & 0xFF) as u8,
                "G mismatch at ({x},{y})"
            );
            assert_eq!(
                rb_pixels[idx + 2],
                ((sx + sy) & 0xFF) as u8,
                "R mismatch at ({x},{y})"
            );
            assert_eq!(rb_pixels[idx + 3], 255, "A mismatch at ({x},{y})");
        }
    }

    let oob = RectPx {
        x: 500,
        y: 300,
        width: 200,
        height: 100,
    };
    assert!(matches!(
        GpuCropper::crop_subresource(&device, &context, &src_tex, oob),
        Err(CaptureError::InvalidRegion(_))
    ));
}

#[test]
fn wgc_display_capture_matches_native_physical_pixels_and_monotonic_qpc() {
    let _guard = CAPTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let displays = enumerate_displays().expect("enumerate_displays");
    let primary = displays
        .iter()
        .find(|d| d.is_primary)
        .or_else(|| displays.first())
        .expect("at least one display");

    let _anim =
        AnimatedTestWindow::spawn(primary.bounds_px.x + 24, primary.bounds_px.y + 24, 240, 140);

    let mut source =
        WgcCaptureSource::new(CaptureConfig::for_display(&primary.id)).expect("WgcCaptureSource");
    source.start().expect("WGC start");

    let meta = source.metadata().clone();
    assert_eq!(meta.backend, ResolvedBackend::Wgc);
    assert_eq!(meta.output_width, primary.bounds_px.width);
    assert_eq!(meta.output_height, primary.bounds_px.height);
    assert!(meta.cursor_excluded, "WGC must disable cursor capture");
    if windows_build_number() >= WIN11_MIN_BUILD {
        assert!(meta.borderless, "WGC must be borderless on Win11");
    }
    assert!(meta.qpc_freq > 0);
    assert!(meta.t0_qpc > 0);

    let desktop = current_desktop_name();
    let is_default_desktop = desktop.eq_ignore_ascii_case("Default");

    let f1 = source
        .next_frame(Duration::from_secs(3))
        .expect("WGC frame 1")
        .expect("expected first display frame");
    let f2 = source
        .next_frame(Duration::from_secs(3))
        .expect("WGC frame 2");
    if is_default_desktop {
        assert!(f2.is_some(), "expected second display frame");
    }

    for frame in std::iter::once(&f1).chain(f2.iter()) {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            frame.texture().GetDesc(&mut desc);
        }
        assert_eq!(desc.Width, primary.bounds_px.width);
        assert_eq!(desc.Height, primary.bounds_px.height);
        assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(frame.width(), desc.Width);
        assert_eq!(frame.height(), desc.Height);
    }

    assert_eq!(f1.metadata().sequence, 0);
    if let Some(ref f2) = f2 {
        assert!(f2.metadata().qpc_ticks >= f1.metadata().qpc_ticks);
        assert!(f2.timestamp_us() >= f1.timestamp_us());
        assert_eq!(f2.metadata().sequence, 1);
        println!(
            "WGC display verified: {}x{} cursor_excluded={} borderless={} dt_us={}",
            meta.output_width,
            meta.output_height,
            meta.cursor_excluded,
            meta.borderless,
            f2.timestamp_us().saturating_sub(f1.timestamp_us())
        );
    } else {
        println!(
            "WGC display verified (1 VFR frame on static Default desktop while test runs on {desktop}): {}x{} cursor_excluded={} borderless={}",
            meta.output_width, meta.output_height, meta.cursor_excluded, meta.borderless
        );
    }

    source.stop().expect("WGC stop");

    let mut factory_src = create_capture_source(CaptureConfig::for_display(&primary.id))
        .expect("create_capture_source");
    factory_src.start().expect("factory start");
    let ff = factory_src
        .next_frame(Duration::from_secs(3))
        .expect("factory frame")
        .expect("expected factory display frame");
    assert_eq!(
        ff.texture_dimensions(),
        (primary.bounds_px.width, primary.bounds_px.height)
    );
    factory_src.stop().expect("factory stop");
}

#[test]
fn wgc_region_crop_captures_exact_subregion_and_rejects_invalid_regions() {
    let _guard = CAPTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let displays = enumerate_displays().expect("enumerate_displays");
    let primary = displays
        .iter()
        .find(|d| d.is_primary)
        .or_else(|| displays.first())
        .expect("at least one display");

    let region = RectPx {
        x: primary.bounds_px.x + 64,
        y: primary.bounds_px.y + 64,
        width: 320.min(primary.bounds_px.width.saturating_sub(64)),
        height: 180.min(primary.bounds_px.height.saturating_sub(64)),
    };

    let _anim = AnimatedTestWindow::spawn(region.x + 8, region.y + 8, 160, 100);

    let mut source =
        WgcCaptureSource::new(CaptureConfig::for_region(region)).expect("WGC region source");
    source.start().expect("WGC region start");

    let meta = source.metadata().clone();
    assert_eq!(meta.output_width, region.width);
    assert_eq!(meta.output_height, region.height);
    assert_eq!(
        meta.origin_px,
        PointPx {
            x: region.x,
            y: region.y
        }
    );
    assert!(meta.cursor_excluded);

    let frame = source
        .next_frame(Duration::from_secs(3))
        .expect("WGC region frame")
        .expect("expected cropped region frame");

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        frame.texture().GetDesc(&mut desc);
    }
    assert_eq!(desc.Width, region.width);
    assert_eq!(desc.Height, region.height);
    assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
    assert_eq!(frame.texture_dimensions(), (region.width, region.height));

    source.stop().expect("WGC region stop");

    let oob_region = RectPx {
        x: primary.bounds_px.right() - 50,
        y: primary.bounds_px.y + 10,
        width: 200,
        height: 100,
    };
    assert!(matches!(
        WgcCaptureSource::new(CaptureConfig::for_region(oob_region)),
        Err(CaptureError::InvalidRegion(_) | CaptureError::RegionSpansMultipleMonitors { .. })
    ));
}

#[test]
fn wgc_window_capture_matches_window_dimensions() {
    let _guard = CAPTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    assert!(matches!(
        WgcCaptureSource::new(CaptureConfig::for_window(0)),
        Err(CaptureError::InvalidWindow(0))
    ));

    let displays = enumerate_displays().expect("enumerate_displays");
    let primary = displays
        .iter()
        .find(|d| d.is_primary)
        .or_else(|| displays.first())
        .expect("at least one display");

    let anim =
        AnimatedTestWindow::spawn(primary.bounds_px.x + 80, primary.bounds_px.y + 80, 320, 180);

    let desktop = current_desktop_name();
    let is_default_desktop = desktop.eq_ignore_ascii_case("Default");

    let mut source = match WgcCaptureSource::new(CaptureConfig::for_window(anim.hwnd)) {
        Ok(s) => s,
        Err(CaptureError::InvalidWindow(_)) if !is_default_desktop => {
            println!(
                "WGC window capture skipped on non-interactive desktop ({desktop}): DWM does not compose window redirection surfaces off Default desktop"
            );
            return;
        }
        Err(err) => panic!("WGC window source failed on desktop '{desktop}': {err}"),
    };
    source.start().expect("WGC window start");

    let meta = source.metadata().clone();
    assert!(meta.cursor_excluded);
    if windows_build_number() >= WIN11_MIN_BUILD {
        assert!(meta.borderless);
    }

    let frame = source
        .next_frame(Duration::from_secs(3))
        .expect("WGC window frame")
        .expect("expected captured window frame");

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        frame.texture().GetDesc(&mut desc);
    }
    assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
    assert_eq!(frame.width(), desc.Width);
    assert_eq!(frame.height(), desc.Height);
    assert!(desc.Width > 0 && desc.Height > 0);
    assert!(frame.metadata().qpc_ticks > 0);

    println!(
        "WGC window verified: {}x{} cursor_excluded={} borderless={}",
        desc.Width, desc.Height, meta.cursor_excluded, meta.borderless
    );

    source.stop().expect("WGC window stop");
}

#[test]
fn dxgi_duplication_capture_display_and_region_or_reports_os_restriction() {
    let _guard = CAPTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    assert!(matches!(
        DxgiDuplicationCaptureSource::new(CaptureConfig::for_window(0x1234)),
        Err(CaptureError::UnsupportedTarget(_))
    ));

    let displays = enumerate_displays().expect("enumerate_displays");
    let primary = displays
        .iter()
        .find(|d| d.is_primary)
        .or_else(|| displays.first())
        .expect("at least one display");

    let _anim =
        AnimatedTestWindow::spawn(primary.bounds_px.x + 40, primary.bounds_px.y + 40, 240, 140);

    let mut source = DxgiDuplicationCaptureSource::new(CaptureConfig::for_display(&primary.id))
        .expect("DxgiDuplicationCaptureSource::new");

    match source.start() {
        Ok(()) => {
            let meta = source.metadata().clone();
            assert_eq!(meta.backend, ResolvedBackend::DxgiDesktopDuplication);
            assert!(meta.cursor_excluded);
            assert!(meta.borderless);

            let f1 = source
                .next_frame(Duration::from_secs(3))
                .expect("DXGI DD frame 1")
                .expect("expected first DXGI DD frame");
            let f2 = source
                .next_frame(Duration::from_secs(3))
                .expect("DXGI DD frame 2")
                .expect("expected second DXGI DD frame");

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                f1.texture().GetDesc(&mut desc);
            }
            assert_eq!(desc.Width, primary.bounds_px.width);
            assert_eq!(desc.Height, primary.bounds_px.height);
            assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
            assert!(f2.metadata().qpc_ticks >= f1.metadata().qpc_ticks);
            assert!(f2.timestamp_us() >= f1.timestamp_us());
            source.stop().expect("DXGI DD stop");

            let region = RectPx {
                x: primary.bounds_px.x + 32,
                y: primary.bounds_px.y + 32,
                width: 320.min(primary.bounds_px.width.saturating_sub(32)),
                height: 180.min(primary.bounds_px.height.saturating_sub(32)),
            };
            let mut reg_src = DxgiDuplicationCaptureSource::new(CaptureConfig::for_region(region))
                .expect("DXGI DD region new");
            reg_src.start().expect("DXGI DD region start");
            let rf = reg_src
                .next_frame(Duration::from_secs(3))
                .expect("DXGI DD region frame")
                .expect("expected DXGI DD cropped frame");
            assert_eq!(rf.texture_dimensions(), (region.width, region.height));
            reg_src.stop().expect("DXGI DD region stop");

            println!(
                "DXGI DD verified: display {}x{} + region {}x{} cursor_excluded=true borderless=true",
                primary.bounds_px.width, primary.bounds_px.height, region.width, region.height
            );
        }
        Err(CaptureError::BackendUnavailable { reason, .. })
            if reason.contains("0x887A0004") || reason.contains("0x80070005") =>
        {
            println!(
                "DXGI DD blocked by OS hybrid/session restriction (expected on isolated/Optimus desktop): {reason}"
            );
        }
        Err(other) => panic!("unexpected DXGI DD error: {other}"),
    }
}
