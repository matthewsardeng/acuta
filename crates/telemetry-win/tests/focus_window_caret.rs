#![cfg(target_os = "windows")]

use std::collections::BTreeSet;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use telemetry_format::{
    read_recovering, ReadStopReason, RecordHeader, RecordType, TelemetryPayload, UiaControlType,
    WindowState, FILE_HEADER_SIZE, RECORD_HEADER_SIZE,
};
use telemetry_win::{
    qpc_freq, qpc_now, query_caret_rect, query_msaa_focus_rect, query_window_bounds,
    BoundedDropOldestQueue, FocusTelemetryConfig, FocusTelemetryEvent, FocusTelemetryWorker,
    InputRecorder, InputRecorderConfig, ProcessCircuitBreaker, WinInputRecorder,
};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCaret, CreateWindowExW, DefWindowProcW, DestroyCaret, DestroyWindow, MoveWindow,
    RegisterClassExW, SetCaretPos, ShowCaret, ShowWindow, OBJID_CLIENT, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSEXW, WS_CHILD, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn temp_recording_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "recorder_m2_4_{tag}_{}_{}",
        std::process::id(),
        nanos
    ))
}

struct TestWindowFixture {
    host: HWND,
    edit: HWND,
    button: HWND,
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

impl TestWindowFixture {
    fn create() -> Self {
        unsafe {
            let hmodule = GetModuleHandleW(None).expect("GetModuleHandleW");
            let hinstance = HINSTANCE(hmodule.0);
            let class_name = w!("RecorderM24FocusTestHost");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(host_wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let host = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("TOP_SECRET_TITLE_DO_NOT_LOG"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                120,
                100,
                480,
                320,
                None,
                None,
                Some(hinstance),
                None,
            )
            .expect("create host window");

            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!("SUPER_SECRET_PASSWORD_12345"),
                WS_CHILD | WS_VISIBLE,
                20,
                20,
                260,
                32,
                Some(host),
                None,
                Some(hinstance),
                None,
            )
            .expect("create EDIT control");

            let button = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("Secret Submit Label"),
                WS_CHILD | WS_VISIBLE,
                20,
                70,
                140,
                32,
                Some(host),
                None,
                Some(hinstance),
                None,
            )
            .expect("create BUTTON control");

            let _ = ShowWindow(host, SW_SHOWNOACTIVATE);
            Self { host, edit, button }
        }
    }
}

impl Drop for TestWindowFixture {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyCaret();
            let _ = DestroyWindow(self.button);
            let _ = DestroyWindow(self.edit);
            let _ = DestroyWindow(self.host);
        }
    }
}

#[test]
fn win32_window_bounds_msaa_caret_and_uia_init() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = TestWindowFixture::create();

    let wb_normal = query_window_bounds(fixture.host, true).expect("normal window bounds");
    assert_eq!(wb_normal.window_id, fixture.host.0 as usize as u64);
    assert!(wb_normal.is_foreground);
    assert_eq!(wb_normal.state, WindowState::Normal);
    assert!(wb_normal.rect_px.width > 0 && wb_normal.rect_px.height > 0);

    unsafe {
        MoveWindow(fixture.host, 220, 180, 520, 360, true).expect("MoveWindow");
    }
    let wb_moved = query_window_bounds(fixture.host, true).expect("moved window bounds");
    assert_ne!(
        (wb_moved.rect_px.x, wb_moved.rect_px.y),
        (wb_normal.rect_px.x, wb_normal.rect_px.y)
    );

    unsafe {
        let _ = ShowWindow(fixture.host, SW_MAXIMIZE);
    }
    let wb_max = query_window_bounds(fixture.host, true).expect("maximized bounds");
    assert_eq!(wb_max.state, WindowState::Maximized);

    unsafe {
        let _ = ShowWindow(fixture.host, SW_MINIMIZE);
    }
    let wb_min = query_window_bounds(fixture.host, false).expect("minimized bounds");
    assert_eq!(wb_min.state, WindowState::Minimized);

    unsafe {
        let _ = ShowWindow(fixture.host, SW_RESTORE);
    }

    let edit_focus =
        query_msaa_focus_rect(fixture.edit, OBJID_CLIENT.0, 0).expect("MSAA focus for EDIT");
    assert_eq!(edit_focus.uia_control_type, UiaControlType::Edit);
    assert!(edit_focus.rect_px.width > 0 && edit_focus.rect_px.height > 0);

    let btn_focus =
        query_msaa_focus_rect(fixture.button, OBJID_CLIENT.0, 0).expect("MSAA focus for BUTTON");
    assert_eq!(btn_focus.uia_control_type, UiaControlType::Button);
    assert!(btn_focus.rect_px.width > 0 && btn_focus.rect_px.height > 0);

    unsafe {
        CreateCaret(fixture.edit, None, 2, 18).expect("CreateCaret");
        SetCaretPos(14, 6).expect("SetCaretPos");
        ShowCaret(Some(fixture.edit)).expect("ShowCaret");
    }
    let tid = unsafe { GetCurrentThreadId() };
    let caret = query_caret_rect(tid).expect("query_caret_rect");
    assert_eq!(caret.rect_px.width, 2);
    assert_eq!(caret.rect_px.height, 18);

    let queue = Arc::new(BoundedDropOldestQueue::new(32));
    let cfg = FocusTelemetryConfig {
        target_window_hwnd: Some(fixture.host.0 as usize as u64),
        skip_own_process: false,
        ..Default::default()
    };
    let mut worker = FocusTelemetryWorker::start(cfg, queue).expect("start FocusTelemetryWorker");
    assert!(
        worker.uia_initialized(),
        "IUIAutomation2 (CUIAutomation8) should initialize cleanly on Windows"
    );
    std::thread::sleep(Duration::from_millis(40));
    worker.stop();
}

#[test]
fn telemetry_dump_privacy_audit_zero_text_or_names() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let rec_dir = temp_recording_dir("privacy_audit");
    let bin_path = rec_dir.join("telemetry.bin");
    let fixture = TestWindowFixture::create();

    let wb = query_window_bounds(fixture.host, true).expect("window bounds");
    let edit_focus = query_msaa_focus_rect(fixture.edit, OBJID_CLIENT.0, 0).expect("edit focus");
    let btn_focus = query_msaa_focus_rect(fixture.button, OBJID_CLIENT.0, 0).expect("button focus");
    unsafe {
        CreateCaret(fixture.edit, None, 2, 16).expect("CreateCaret");
        SetCaretPos(10, 4).expect("SetCaretPos");
        ShowCaret(Some(fixture.edit)).expect("ShowCaret");
    }
    let caret = query_caret_rect(unsafe { GetCurrentThreadId() }).expect("caret rect");

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut cfg = InputRecorderConfig::new(&bin_path, freq, t0);
    cfg.enable_cursor_shape_capture = false;
    cfg.focus.skip_own_process = false;
    cfg.focus.target_window_hwnd = Some(fixture.host.0 as usize as u64);

    let mut recorder = WinInputRecorder::new(cfg);
    recorder.start().expect("start WinInputRecorder");

    recorder
        .push_focus_event(FocusTelemetryEvent::WindowBounds(wb))
        .unwrap();
    recorder
        .push_focus_event(FocusTelemetryEvent::FocusRect {
            rect: edit_focus,
            from_msaa_fallback: false,
        })
        .unwrap();
    recorder
        .push_focus_event(FocusTelemetryEvent::FocusRect {
            rect: btn_focus,
            from_msaa_fallback: true,
        })
        .unwrap();
    recorder
        .push_focus_event(FocusTelemetryEvent::CaretRect(caret))
        .unwrap();

    std::thread::sleep(Duration::from_millis(40));
    let stats = recorder.stop().expect("stop WinInputRecorder");
    assert!(stats.window_bounds_written >= 1);
    assert!(stats.focus_rects_written >= 2);
    assert!(stats.msaa_fallback_focus_rects >= 1);
    assert!(stats.caret_rects_written >= 1);

    let log = read_recovering(BufReader::new(File::open(&bin_path).unwrap())).unwrap();
    assert_eq!(log.stop_reason, ReadStopReason::Eof);
    assert!(log
        .records
        .iter()
        .any(|r| matches!(r.payload, TelemetryPayload::WindowBounds(_))));
    assert!(log
        .records
        .iter()
        .any(|r| matches!(r.payload, TelemetryPayload::FocusRect(_))));
    assert!(log
        .records
        .iter()
        .any(|r| matches!(r.payload, TelemetryPayload::CaretRect(_))));

    let raw_bytes = std::fs::read(&bin_path).unwrap();
    let raw_lower = String::from_utf8_lossy(&raw_bytes).to_ascii_lowercase();
    for forbidden in [
        "top_secret",
        "do_not_log",
        "super_secret",
        "password",
        "12345",
        "secret submit",
    ] {
        assert!(
            !raw_lower.contains(forbidden),
            "PRIVACY VIOLATION: canary string {forbidden:?} leaked into telemetry.bin"
        );
    }

    let mut pos = FILE_HEADER_SIZE;
    while pos + RECORD_HEADER_SIZE <= raw_bytes.len() {
        let mut hdr_arr = [0u8; RECORD_HEADER_SIZE];
        hdr_arr.copy_from_slice(&raw_bytes[pos..pos + RECORD_HEADER_SIZE]);
        let hdr = RecordHeader::from_le_bytes(hdr_arr);
        pos += RECORD_HEADER_SIZE;
        let payload = &raw_bytes[pos..pos + usize::from(hdr.len)];
        pos += usize::from(hdr.len);

        let expected_keys: Option<BTreeSet<&str>> = match RecordType::from_u8(hdr.record_type) {
            Some(RecordType::FocusRect) => Some(BTreeSet::from(["rect_px", "uia_control_type"])),
            Some(RecordType::WindowBounds) => Some(BTreeSet::from([
                "window_id",
                "rect_px",
                "is_foreground",
                "state",
            ])),
            Some(RecordType::CaretRect) => Some(BTreeSet::from(["rect_px"])),
            _ => None,
        };

        if let Some(allowed) = expected_keys {
            let val: ciborium::Value = ciborium::from_reader(payload).expect("valid CBOR payload");
            let map = val.as_map().expect("CBOR map");
            let actual: BTreeSet<&str> = map
                .iter()
                .map(|(k, _)| k.as_text().expect("text key"))
                .collect();
            assert_eq!(
                actual, allowed,
                "unexpected CBOR keys in record type {}",
                hdr.record_type
            );
        }
    }

    let _ = std::fs::remove_dir_all(&rec_dir);
}

fn measure_simulated_capture_frame_deltas_ms(frames: usize, target_frame_ms: u64) -> Vec<f64> {
    let mut deltas = Vec::with_capacity(frames);
    let interval = Duration::from_millis(target_frame_ms);
    let mut prev = Instant::now();
    for _ in 0..frames {
        let target = prev + interval;
        while Instant::now() < target {
            std::thread::yield_now();
        }
        let now = Instant::now();
        deltas.push((now - prev).as_secs_f64() * 1000.0);
        prev = now;
    }
    deltas
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[test]
fn capture_frame_pacing_unaffected_under_stalling_uia_workload() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let rec_dir = temp_recording_dir("frame_pacing");
    let bin_base = rec_dir.join("base.bin");
    let bin_uia = rec_dir.join("uia.bin");

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;

    let mut cfg_base = InputRecorderConfig::new(&bin_base, freq, t0);
    cfg_base.enable_cursor_shape_capture = false;
    cfg_base.enable_focus_telemetry = false;
    let mut rec_base = WinInputRecorder::new(cfg_base);
    rec_base.start().unwrap();
    let mut base_deltas = measure_simulated_capture_frame_deltas_ms(60, 8);
    let stats_base = rec_base.stop().unwrap();
    assert_eq!(stats_base.ring_drops, 0);

    let mut cfg_uia = InputRecorderConfig::new(&bin_uia, freq, t0);
    cfg_uia.enable_cursor_shape_capture = false;
    cfg_uia.enable_focus_telemetry = true;
    let mut rec_uia = WinInputRecorder::new(cfg_uia);
    rec_uia.start().unwrap();

    let stop_storm = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_storm_bg = Arc::clone(&stop_storm);
    let storm_thread = std::thread::spawn(move || {
        let mut breaker =
            ProcessCircuitBreaker::new(3, Duration::from_secs(30), Duration::from_millis(150));
        let stalling_pid = 88_888;
        let mut tripped = false;
        while !stop_storm_bg.load(std::sync::atomic::Ordering::Acquire) {
            let now = Instant::now();
            if !breaker.is_open(stalling_pid, now)
                && breaker.record_success(stalling_pid, Duration::from_millis(180), now)
            {
                tripped = true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        (tripped, breaker.trips())
    });

    let mut uia_deltas = Vec::with_capacity(60);
    let interval = Duration::from_millis(8);
    let mut prev = Instant::now();
    for i in 0..60 {
        let _ = rec_uia.post_synthetic_hook_move(100 + i * 2, 200 + i);
        let target = prev + interval;
        while Instant::now() < target {
            std::thread::yield_now();
        }
        let now = Instant::now();
        uia_deltas.push((now - prev).as_secs_f64() * 1000.0);
        prev = now;
    }

    stop_storm.store(true, std::sync::atomic::Ordering::Release);
    let (tripped, trip_count) = storm_thread.join().unwrap();
    let stats_uia = rec_uia.stop().unwrap();

    assert!(
        tripped && trip_count == 1,
        "circuit breaker must trip once for stalling PID"
    );
    assert_eq!(stats_uia.ring_drops, 0);

    base_deltas.sort_by(f64::total_cmp);
    uia_deltas.sort_by(f64::total_cmp);
    let base_p95 = percentile(&base_deltas, 0.95);
    let uia_p95 = percentile(&uia_deltas, 0.95);
    let p95_diff = (uia_p95 - base_p95).abs();
    eprintln!(
        "[M2.4 frame-pacing] baseline p95={base_p95:.2}ms | UIA-enabled p95={uia_p95:.2}ms | diff={p95_diff:.2}ms | breaker_trips={trip_count}"
    );
    assert!(
        p95_diff < 4.0,
        "capture frame pacing p95 regressed by {p95_diff:.2}ms with UIA enabled (baseline={base_p95:.2}ms, uia={uia_p95:.2}ms)"
    );

    let _ = std::fs::remove_dir_all(&rec_dir);
}
