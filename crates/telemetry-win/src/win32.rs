use crate::cursor::{CursorShapeTracker, CursorSnapshotProvider, WinCursorProvider};
use crate::focus::{
    BoundedDropOldestQueue, FocusTelemetryEvent, FocusTelemetryWorker, TimedFocusEvent,
};
use crate::ring::{SpscRing, DEFAULT_RING_CAPACITY};
use crate::watchdog::{
    decode_ll_mouse_message, decode_raw_mouse_buttons, qpc_delta_to_ns, qpc_delta_to_us,
    ButtonBackupDeduplicator, CallbackHistogram, EventSource, PendingBackupButton, RawEventKind,
    RawMouseEvent, WatchdogState, RAW_MOUSE_BUTTON_MASK,
};
use crate::{InputRecorder, InputRecorderConfig, InputRecorderError, InputRecorderStats};
use std::ffi::c_void;
use std::fs::File;
use std::io::BufWriter;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use telemetry_format::{ButtonAction, Marker, MouseButton, TelemetryPayload, TelemetryWriter};
use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, PeekMessageW, PostThreadMessageW, RegisterClassExW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HHOOK, HWND_MESSAGE, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT, WM_QUIT, WM_USER, WNDCLASSEXW,
};

const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;

const WM_REINSTALL_HOOK: u32 = WM_APP + 1;
const WM_SYNTH_HOOK_MOVE: u32 = WM_APP + 2;
const WM_SYNTH_HOOK_BUTTON: u32 = WM_APP + 3;
const WM_SYNTH_RAW_BUTTON: u32 = WM_APP + 4;

const RAW_INPUT_CLASS_NAME: windows::core::PCWSTR = w!("RecorderRawInputMouseSink");

#[inline(always)]
pub fn qpc_now() -> i64 {
    let mut v = 0i64;

    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn qpc_freq() -> u64 {
    let mut f = 1i64;

    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
    }
    f.max(1) as u64
}

pub fn query_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();

    let ok = unsafe { GetCursorPos(&mut pt).is_ok() };
    ok.then_some((pt.x, pt.y))
}

pub type CursorPosProvider = Arc<dyn Fn() -> Option<(i32, i32)> + Send + Sync>;

struct SharedCounters {
    hook_events_captured: AtomicU64,
    move_records_written: AtomicU64,
    button_records_written: AtomicU64,
    raw_input_backup_buttons: AtomicU64,
    watchdog_fallback_moves: AtomicU64,
    cursor_shape_defs_written: AtomicU64,
    cursor_shapes_written: AtomicU64,
    cursor_pngs_written: AtomicU64,
    window_bounds_written: AtomicU64,
    focus_rects_written: AtomicU64,
    msaa_fallback_focus_rects: AtomicU64,
    caret_rects_written: AtomicU64,
    uia_circuit_breaker_trips: AtomicU64,
    markers_written: AtomicU64,
    heartbeats_written: AtomicU64,
    hook_gaps: AtomicU64,
    hook_reinstall_attempts: AtomicU64,
    hook_reinstall_successes: AtomicU64,
    hook_reinstall_failures: AtomicU64,
    raw_input_active: AtomicBool,
}

impl Default for SharedCounters {
    fn default() -> Self {
        Self {
            hook_events_captured: AtomicU64::new(0),
            move_records_written: AtomicU64::new(0),
            button_records_written: AtomicU64::new(0),
            raw_input_backup_buttons: AtomicU64::new(0),
            watchdog_fallback_moves: AtomicU64::new(0),
            cursor_shape_defs_written: AtomicU64::new(0),
            cursor_shapes_written: AtomicU64::new(0),
            cursor_pngs_written: AtomicU64::new(0),
            window_bounds_written: AtomicU64::new(0),
            focus_rects_written: AtomicU64::new(0),
            msaa_fallback_focus_rects: AtomicU64::new(0),
            caret_rects_written: AtomicU64::new(0),
            uia_circuit_breaker_trips: AtomicU64::new(0),
            markers_written: AtomicU64::new(0),
            heartbeats_written: AtomicU64::new(0),
            hook_gaps: AtomicU64::new(0),
            hook_reinstall_attempts: AtomicU64::new(0),
            hook_reinstall_successes: AtomicU64::new(0),
            hook_reinstall_failures: AtomicU64::new(0),
            raw_input_active: AtomicBool::new(false),
        }
    }
}

struct HookSharedContext {
    ring: SpscRing<RawMouseEvent, DEFAULT_RING_CAPACITY>,
    focus_queue: Arc<BoundedDropOldestQueue<TimedFocusEvent>>,
    cb_histogram: CallbackHistogram,
    counters: SharedCounters,
    last_hook_qpc: AtomicI64,
    qpc_freq: u64,
}

impl HookSharedContext {
    fn new(qpc_freq: u64, initial_qpc: i64, focus_queue_capacity: usize) -> Self {
        Self {
            ring: SpscRing::new(),
            focus_queue: Arc::new(BoundedDropOldestQueue::new(focus_queue_capacity)),
            cb_histogram: CallbackHistogram::new(),
            counters: SharedCounters::default(),
            last_hook_qpc: AtomicI64::new(initial_qpc),
            qpc_freq: qpc_freq.max(1),
        }
    }

    fn snapshot_stats(&self) -> InputRecorderStats {
        InputRecorderStats {
            hook_events_captured: self.counters.hook_events_captured.load(Ordering::Relaxed),
            move_records_written: self.counters.move_records_written.load(Ordering::Relaxed),
            button_records_written: self.counters.button_records_written.load(Ordering::Relaxed),
            raw_input_backup_buttons: self
                .counters
                .raw_input_backup_buttons
                .load(Ordering::Relaxed),
            watchdog_fallback_moves: self
                .counters
                .watchdog_fallback_moves
                .load(Ordering::Relaxed),
            cursor_shape_defs_written: self
                .counters
                .cursor_shape_defs_written
                .load(Ordering::Relaxed),
            cursor_shapes_written: self.counters.cursor_shapes_written.load(Ordering::Relaxed),
            cursor_pngs_written: self.counters.cursor_pngs_written.load(Ordering::Relaxed),
            window_bounds_written: self.counters.window_bounds_written.load(Ordering::Relaxed),
            focus_rects_written: self.counters.focus_rects_written.load(Ordering::Relaxed),
            msaa_fallback_focus_rects: self
                .counters
                .msaa_fallback_focus_rects
                .load(Ordering::Relaxed),
            caret_rects_written: self.counters.caret_rects_written.load(Ordering::Relaxed),
            focus_queue_drops: self.focus_queue.drops(),
            uia_circuit_breaker_trips: self
                .counters
                .uia_circuit_breaker_trips
                .load(Ordering::Relaxed),
            markers_written: self.counters.markers_written.load(Ordering::Relaxed),
            heartbeats_written: self.counters.heartbeats_written.load(Ordering::Relaxed),
            ring_drops: self.ring.drops(),
            hook_gaps: self.counters.hook_gaps.load(Ordering::Relaxed),
            hook_reinstall_attempts: self
                .counters
                .hook_reinstall_attempts
                .load(Ordering::Relaxed),
            hook_reinstall_successes: self
                .counters
                .hook_reinstall_successes
                .load(Ordering::Relaxed),
            hook_reinstall_failures: self
                .counters
                .hook_reinstall_failures
                .load(Ordering::Relaxed),
            raw_input_active: self.counters.raw_input_active.load(Ordering::Relaxed),
            callback_timing: self.cb_histogram.snapshot(),
        }
    }
}

static HOOK_SLOT_OCCUPIED: AtomicBool = AtomicBool::new(false);
static ACTIVE_HOOK_CTX: AtomicPtr<HookSharedContext> = AtomicPtr::new(null_mut());

#[inline(always)]
unsafe fn push_hook_sample(ctx: &HookSharedContext, t0: i64, x: i32, y: i32, kind: RawEventKind) {
    ctx.last_hook_qpc.store(t0, Ordering::Release);
    ctx.ring.push(RawMouseEvent {
        qpc_ticks: t0,
        x,
        y,
        source: EventSource::Hook,
        kind,
    });
    ctx.counters
        .hook_events_captured
        .fetch_add(1, Ordering::Relaxed);
    let t1 = qpc_now();
    let elapsed_ns = qpc_delta_to_ns(t1.saturating_sub(t0), ctx.qpc_freq);
    ctx.cb_histogram.record_ns(elapsed_ns);
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let t0 = qpc_now();
    if code >= 0 {
        let ptr = ACTIVE_HOOK_CTX.load(Ordering::Acquire);
        if !ptr.is_null() {
            let ctx = &*ptr;
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            ctx.last_hook_qpc.store(t0, Ordering::Release);
            if let Some(kind) = decode_ll_mouse_message(wparam.0 as u32, info.mouseData) {
                push_hook_sample(ctx, t0, info.pt.x, info.pt.y, kind);
            }
        }
    }
    CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam)
}

unsafe extern "system" fn raw_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        let t0 = qpc_now();
        let ptr = ACTIVE_HOOK_CTX.load(Ordering::Acquire);
        if !ptr.is_null() {
            let ctx = &*ptr;
            let mut raw = RAWINPUT::default();
            let mut size = size_of::<RAWINPUT>() as u32;
            let got = GetRawInputData(
                HRAWINPUT(lparam.0 as *mut c_void),
                RID_INPUT,
                Some((&mut raw as *mut RAWINPUT).cast::<c_void>()),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            );
            if got != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
                let button_flags = raw.data.mouse.Anonymous.Anonymous.usButtonFlags;
                if (button_flags & RAW_MOUSE_BUTTON_MASK) != 0 {
                    let (events, count) = decode_raw_mouse_buttons(button_flags);
                    for evt in events.iter().take(count).flatten() {
                        ctx.ring.push(RawMouseEvent {
                            qpc_ticks: t0,
                            x: 0,
                            y: 0,
                            source: EventSource::RawInput,
                            kind: RawEventKind::Button {
                                button: evt.0,
                                action: evt.1,
                            },
                        });
                    }
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_raw_input_sink_window() -> Result<HWND, String> {
    let hmodule = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let hinstance = HINSTANCE(hmodule.0);

    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(raw_input_wnd_proc),
        hInstance: hinstance,
        lpszClassName: RAW_INPUT_CLASS_NAME,
        ..Default::default()
    };
    if RegisterClassExW(&wc) == 0 {
        let err = GetLastError();
        if err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassExW failed: {err:?}"));
        }
    }

    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        RAW_INPUT_CLASS_NAME,
        w!(""),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        Some(hinstance),
        None,
    )
    .map_err(|e| format!("CreateWindowExW(HWND_MESSAGE): {e}"))?;

    let rid = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    if let Err(e) = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32) {
        let _ = DestroyWindow(hwnd);
        return Err(format!("RegisterRawInputDevices(RIDEV_INPUTSINK): {e}"));
    }

    Ok(hwnd)
}

unsafe fn destroy_raw_input_sink_window(hwnd: HWND) {
    let rid = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_REMOVE,
        hwndTarget: HWND(null_mut()),
    };
    let _ = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32);
    let _ = DestroyWindow(hwnd);
}

struct ActiveThreads {
    ctx: Arc<HookSharedContext>,
    hook_tid: Arc<AtomicU32>,
    writer_stop: Arc<AtomicBool>,
    marker_tx: mpsc::Sender<Marker>,
    focus_worker: Option<FocusTelemetryWorker>,
    hook_thread: Option<JoinHandle<()>>,
    writer_thread: Option<JoinHandle<Result<(), InputRecorderError>>>,
}

pub struct WinInputRecorder {
    config: InputRecorderConfig,
    cursor_pos_provider: CursorPosProvider,
    cursor_snapshot_provider: Option<Arc<dyn CursorSnapshotProvider>>,
    active: Option<ActiveThreads>,
    last_stats: InputRecorderStats,
    last_histogram_summary: String,
}

impl WinInputRecorder {
    pub fn new(config: InputRecorderConfig) -> Self {
        Self {
            config,
            cursor_pos_provider: Arc::new(query_cursor_pos),
            cursor_snapshot_provider: None,
            active: None,
            last_stats: InputRecorderStats::default(),
            last_histogram_summary: String::new(),
        }
    }

    pub fn with_cursor_pos_provider(mut self, provider: CursorPosProvider) -> Self {
        self.cursor_pos_provider = provider;
        self
    }

    pub fn with_cursor_snapshot_provider(
        mut self,
        provider: Arc<dyn CursorSnapshotProvider>,
    ) -> Self {
        self.cursor_snapshot_provider = Some(provider);
        self
    }

    pub fn format_callback_histogram(&self) -> String {
        if let Some(ref active) = self.active {
            active.ctx.cb_histogram.format_summary()
        } else {
            self.last_histogram_summary.clone()
        }
    }

    pub fn post_synthetic_hook_move(&self, x: i32, y: i32) -> Result<(), InputRecorderError> {
        let Some(ref active) = self.active else {
            return Err(InputRecorderError::NotRunning);
        };
        let tid = active.hook_tid.load(Ordering::Acquire);
        if tid == 0 {
            return Err(InputRecorderError::NotRunning);
        }

        unsafe {
            PostThreadMessageW(
                tid,
                WM_SYNTH_HOOK_MOVE,
                WPARAM(x as isize as usize),
                LPARAM(y as isize),
            )
            .map_err(|e| InputRecorderError::Platform(format!("PostThreadMessageW move: {e}")))
        }
    }

    pub fn post_synthetic_hook_button(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        action: ButtonAction,
    ) -> Result<(), InputRecorderError> {
        let Some(ref active) = self.active else {
            return Err(InputRecorderError::NotRunning);
        };
        let tid = active.hook_tid.load(Ordering::Acquire);
        if tid == 0 {
            return Err(InputRecorderError::NotRunning);
        }
        let packed_xy = pack_i16_pair(x, y);
        let packed_btn = (button as usize) | ((action as usize) << 8);

        unsafe {
            PostThreadMessageW(
                tid,
                WM_SYNTH_HOOK_BUTTON,
                WPARAM(packed_btn),
                LPARAM(packed_xy as isize),
            )
            .map_err(|e| InputRecorderError::Platform(format!("PostThreadMessageW button: {e}")))
        }
    }

    pub fn push_focus_event(&self, event: FocusTelemetryEvent) -> Result<(), InputRecorderError> {
        let Some(ref active) = self.active else {
            return Err(InputRecorderError::NotRunning);
        };
        active.ctx.focus_queue.push(TimedFocusEvent {
            qpc_ticks: qpc_now(),
            event,
        });
        Ok(())
    }

    pub fn post_synthetic_raw_input_button(
        &self,
        button: MouseButton,
        action: ButtonAction,
    ) -> Result<(), InputRecorderError> {
        let Some(ref active) = self.active else {
            return Err(InputRecorderError::NotRunning);
        };
        let tid = active.hook_tid.load(Ordering::Acquire);
        if tid == 0 {
            return Err(InputRecorderError::NotRunning);
        }
        let packed_btn = (button as usize) | ((action as usize) << 8);

        unsafe {
            PostThreadMessageW(tid, WM_SYNTH_RAW_BUTTON, WPARAM(packed_btn), LPARAM(0))
                .map_err(|e| InputRecorderError::Platform(format!("PostThreadMessageW raw: {e}")))
        }
    }
}

fn pack_i16_pair(x: i32, y: i32) -> u32 {
    let x16 = x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16;
    let y16 = y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16;
    u32::from(x16) | (u32::from(y16) << 16)
}

fn unpack_i16_pair(packed: isize) -> (i32, i32) {
    let v = packed as u32;
    let x = (v & 0xFFFF) as u16 as i16;
    let y = ((v >> 16) & 0xFFFF) as u16 as i16;
    (i32::from(x), i32::from(y))
}

fn unpack_button_action(packed: usize) -> Option<(MouseButton, ButtonAction)> {
    let button = MouseButton::from_u8((packed & 0xFF) as u8)?;
    let action = ButtonAction::from_u8(((packed >> 8) & 0xFF) as u8)?;
    Some((button, action))
}

impl InputRecorder for WinInputRecorder {
    fn start(&mut self) -> Result<(), InputRecorderError> {
        if self.active.is_some() {
            return Err(InputRecorderError::AlreadyRunning);
        }
        if HOOK_SLOT_OCCUPIED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(InputRecorderError::AlreadyRunning);
        }

        if let Some(parent) = self.config.output_path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                    return Err(InputRecorderError::Io(e));
                }
            }
        }
        let file = match File::create(&self.config.output_path) {
            Ok(f) => f,
            Err(e) => {
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(InputRecorderError::Io(e));
            }
        };
        let qpc_freq_val = if self.config.qpc_freq == 0 {
            qpc_freq()
        } else {
            self.config.qpc_freq
        };
        let t0_qpc_val = if self.config.t0_qpc == 0 {
            qpc_now().max(0) as u64
        } else {
            self.config.t0_qpc
        };

        let writer = match TelemetryWriter::create(
            BufWriter::with_capacity(16 * 1024, file),
            qpc_freq_val,
            t0_qpc_val,
        ) {
            Ok(w) => w,
            Err(e) => {
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(InputRecorderError::Telemetry(e));
            }
        };

        let ctx = Arc::new(HookSharedContext::new(
            qpc_freq_val,
            qpc_now(),
            self.config.focus.queue_capacity,
        ));
        ACTIVE_HOOK_CTX.store(Arc::as_ptr(&ctx).cast_mut(), Ordering::Release);

        let hook_tid = Arc::new(AtomicU32::new(0));
        let writer_stop = Arc::new(AtomicBool::new(false));
        let (init_tx, init_rx) = mpsc::channel::<Result<(u32, bool), InputRecorderError>>();
        let (marker_tx, marker_rx) = mpsc::channel::<Marker>();

        let enable_raw_input = self.config.enable_raw_input_backup;
        let ctx_hook = Arc::clone(&ctx);
        let hook_tid_tx = Arc::clone(&hook_tid);

        let hook_thread = match thread::Builder::new()
            .name("telemetry-mouse-hook".to_string())
            .spawn(move || unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                let tid = GetCurrentThreadId();
                hook_tid_tx.store(tid, Ordering::Release);

                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);

                let mut current_hook =
                    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0) {
                        Ok(h) => Some(h),
                        Err(e) => {
                            let _ = init_tx.send(Err(InputRecorderError::HookInstallFailed(
                                format!("SetWindowsHookExW(WH_MOUSE_LL): {e}"),
                            )));
                            return;
                        }
                    };

                let raw_hwnd = if enable_raw_input {
                    match create_raw_input_sink_window() {
                        Ok(hwnd) => {
                            ctx_hook
                                .counters
                                .raw_input_active
                                .store(true, Ordering::Release);
                            Some(hwnd)
                        }
                        Err(_) => {
                            ctx_hook
                                .counters
                                .raw_input_active
                                .store(false, Ordering::Release);
                            None
                        }
                    }
                } else {
                    None
                };

                let raw_ok = raw_hwnd.is_some();
                if init_tx.send(Ok((tid, raw_ok))).is_err() {
                    if let Some(h) = current_hook.take() {
                        let _ = UnhookWindowsHookEx(h);
                    }
                    if let Some(hwnd) = raw_hwnd {
                        destroy_raw_input_sink_window(hwnd);
                    }
                    return;
                }

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    match msg.message {
                        WM_REINSTALL_HOOK => {
                            if let Some(old) = current_hook.take() {
                                let _ = UnhookWindowsHookEx(old);
                            }
                            match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0) {
                                Ok(new_hook) => {
                                    current_hook = Some(new_hook);
                                    ctx_hook
                                        .counters
                                        .hook_reinstall_successes
                                        .fetch_add(1, Ordering::Relaxed);
                                }
                                Err(_) => {
                                    ctx_hook
                                        .counters
                                        .hook_reinstall_failures
                                        .fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                        WM_SYNTH_HOOK_MOVE => {
                            let t0 = qpc_now();
                            push_hook_sample(
                                &ctx_hook,
                                t0,
                                msg.wParam.0 as isize as i32,
                                msg.lParam.0 as i32,
                                RawEventKind::Move,
                            );
                        }
                        WM_SYNTH_HOOK_BUTTON => {
                            if let Some((button, action)) = unpack_button_action(msg.wParam.0) {
                                let (x, y) = unpack_i16_pair(msg.lParam.0);
                                let t0 = qpc_now();
                                push_hook_sample(
                                    &ctx_hook,
                                    t0,
                                    x,
                                    y,
                                    RawEventKind::Button { button, action },
                                );
                            }
                        }
                        WM_SYNTH_RAW_BUTTON => {
                            if let Some((button, action)) = unpack_button_action(msg.wParam.0) {
                                let t0 = qpc_now();
                                ctx_hook.ring.push(RawMouseEvent {
                                    qpc_ticks: t0,
                                    x: 0,
                                    y: 0,
                                    source: EventSource::RawInput,
                                    kind: RawEventKind::Button { button, action },
                                });
                            }
                        }
                        _ => {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }

                if let Some(h) = current_hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                if let Some(hwnd) = raw_hwnd {
                    destroy_raw_input_sink_window(hwnd);
                }
            }) {
            Ok(h) => h,
            Err(e) => {
                ACTIVE_HOOK_CTX.store(null_mut(), Ordering::Release);
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(InputRecorderError::Io(e));
            }
        };

        match init_rx.recv() {
            Ok(Ok((_tid, _raw_ok))) => {}
            Ok(Err(err)) => {
                let _ = hook_thread.join();
                ACTIVE_HOOK_CTX.store(null_mut(), Ordering::Release);
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(err);
            }
            Err(_) => {
                let _ = hook_thread.join();
                ACTIVE_HOOK_CTX.store(null_mut(), Ordering::Release);
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(InputRecorderError::HookInstallFailed(
                    "hook thread exited before initialization completed".to_string(),
                ));
            }
        }

        let ctx_writer = Arc::clone(&ctx);
        let stop_writer = Arc::clone(&writer_stop);
        let hook_tid_writer = Arc::clone(&hook_tid);
        let cursor_provider = Arc::clone(&self.cursor_pos_provider);
        let cursor_capture: Option<(
            Arc<dyn CursorSnapshotProvider>,
            std::path::PathBuf,
            Duration,
        )> = if self.config.enable_cursor_shape_capture {
            let snap_provider = self
                .cursor_snapshot_provider
                .clone()
                .unwrap_or_else(|| Arc::new(WinCursorProvider::new()));
            let poll_interval = self
                .config
                .cursor_poll_interval
                .max(Duration::from_millis(1));
            Some((
                snap_provider,
                self.config.resolved_cursors_dir(),
                poll_interval,
            ))
        } else {
            None
        };
        let heartbeat_interval = self
            .config
            .heartbeat_interval
            .max(Duration::from_millis(10));
        let watchdog_cfg = self.config.watchdog;

        let writer_thread = match thread::Builder::new()
            .name("telemetry-writer".to_string())
            .spawn(move || {
                run_writer_loop(
                    writer,
                    ctx_writer,
                    stop_writer,
                    hook_tid_writer,
                    marker_rx,
                    cursor_provider,
                    cursor_capture,
                    t0_qpc_val,
                    qpc_freq_val,
                    heartbeat_interval,
                    watchdog_cfg,
                )
            }) {
            Ok(h) => h,
            Err(e) => {
                let tid = hook_tid.load(Ordering::Acquire);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                }
                let _ = hook_thread.join();
                ACTIVE_HOOK_CTX.store(null_mut(), Ordering::Release);
                HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);
                return Err(InputRecorderError::Io(e));
            }
        };

        let focus_worker = if self.config.enable_focus_telemetry {
            FocusTelemetryWorker::start(self.config.focus, Arc::clone(&ctx.focus_queue)).ok()
        } else {
            None
        };

        self.active = Some(ActiveThreads {
            ctx,
            hook_tid,
            writer_stop,
            marker_tx,
            focus_worker,
            hook_thread: Some(hook_thread),
            writer_thread: Some(writer_thread),
        });
        Ok(())
    }

    fn stop(&mut self) -> Result<InputRecorderStats, InputRecorderError> {
        let Some(mut active) = self.active.take() else {
            return Err(InputRecorderError::NotRunning);
        };

        if let Some(mut fw) = active.focus_worker.take() {
            fw.stop();
            active
                .ctx
                .counters
                .uia_circuit_breaker_trips
                .store(fw.circuit_breaker_trips(), Ordering::Relaxed);
        }

        let tid = active.hook_tid.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = active.hook_thread.take() {
            let _ = h.join();
        }

        ACTIVE_HOOK_CTX.store(null_mut(), Ordering::Release);
        HOOK_SLOT_OCCUPIED.store(false, Ordering::Release);

        active.writer_stop.store(true, Ordering::Release);
        let writer_res = match active.writer_thread.take() {
            Some(h) => match h.join() {
                Ok(res) => res,
                Err(_) => Err(InputRecorderError::Platform(
                    "telemetry writer thread panicked".to_string(),
                )),
            },
            None => Ok(()),
        };

        let stats = active.ctx.snapshot_stats();
        self.last_stats = stats;
        self.last_histogram_summary = active.ctx.cb_histogram.format_summary();

        writer_res?;
        Ok(stats)
    }

    fn emit_marker(&self, marker: Marker) -> Result<(), InputRecorderError> {
        let Some(ref active) = self.active else {
            return Err(InputRecorderError::NotRunning);
        };
        active.marker_tx.send(marker).map_err(|_| {
            InputRecorderError::Platform("telemetry writer channel closed".to_string())
        })
    }

    fn is_running(&self) -> bool {
        self.active.is_some()
    }

    fn stats(&self) -> InputRecorderStats {
        if let Some(ref active) = self.active {
            let mut s = active.ctx.snapshot_stats();
            if let Some(ref fw) = active.focus_worker {
                s.uia_circuit_breaker_trips = fw.circuit_breaker_trips();
            }
            s
        } else {
            self.last_stats
        }
    }
}

impl Drop for WinInputRecorder {
    fn drop(&mut self) {
        if self.active.is_some() {
            let _ = self.stop();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_writer_loop(
    mut writer: TelemetryWriter<BufWriter<File>>,
    ctx: Arc<HookSharedContext>,
    stop: Arc<AtomicBool>,
    hook_tid: Arc<AtomicU32>,
    marker_rx: mpsc::Receiver<Marker>,
    cursor_provider: CursorPosProvider,
    cursor_capture: Option<(
        Arc<dyn CursorSnapshotProvider>,
        std::path::PathBuf,
        Duration,
    )>,
    t0_qpc: u64,
    qpc_freq_val: u64,
    heartbeat_interval: Duration,
    watchdog_cfg: crate::WatchdogConfig,
) -> Result<(), InputRecorderError> {
    let now_us_fn = || qpc_delta_to_us(qpc_now().saturating_sub(t0_qpc as i64), qpc_freq_val);

    let initial_pos = cursor_provider();
    let initial_us = now_us_fn();
    let mut watchdog = WatchdogState::new(watchdog_cfg, initial_pos, initial_us);
    let mut dedup = ButtonBackupDeduplicator::new();
    let mut last_cursor_pos = initial_pos.unwrap_or((0, 0));
    let mut last_written_t_us = 0u64;
    let mut heartbeat_seq = 0u32;
    let mut matured_buf: Vec<PendingBackupButton> = Vec::with_capacity(16);
    let mut focus_buf: Vec<TimedFocusEvent> = Vec::with_capacity(32);

    let drain_focus_queue = |writer: &mut TelemetryWriter<BufWriter<File>>,
                             focus_buf: &mut Vec<TimedFocusEvent>,
                             last_written_t_us: &mut u64|
     -> Result<bool, InputRecorderError> {
        focus_buf.clear();
        ctx.focus_queue.drain_into(focus_buf);
        if focus_buf.is_empty() {
            return Ok(false);
        }
        for item in focus_buf.drain(..) {
            let raw_t_us =
                qpc_delta_to_us(item.qpc_ticks.saturating_sub(t0_qpc as i64), qpc_freq_val);
            let ts = raw_t_us.max(*last_written_t_us);
            *last_written_t_us = ts;
            match item.event {
                FocusTelemetryEvent::WindowBounds(wb) => {
                    writer.write_record(ts, &TelemetryPayload::WindowBounds(wb))?;
                    ctx.counters
                        .window_bounds_written
                        .fetch_add(1, Ordering::Relaxed);
                }
                FocusTelemetryEvent::FocusRect {
                    rect,
                    from_msaa_fallback,
                } => {
                    writer.write_record(ts, &TelemetryPayload::FocusRect(rect))?;
                    ctx.counters
                        .focus_rects_written
                        .fetch_add(1, Ordering::Relaxed);
                    if from_msaa_fallback {
                        ctx.counters
                            .msaa_fallback_focus_rects
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
                FocusTelemetryEvent::CaretRect(cr) => {
                    writer.write_record(ts, &TelemetryPayload::CaretRect(cr))?;
                    ctx.counters
                        .caret_rects_written
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        Ok(true)
    };

    let mut cursor_tracker = cursor_capture
        .as_ref()
        .map(|(_, dir, _)| CursorShapeTracker::new(dir));
    let mut last_cursor_poll = Instant::now();
    let mut last_watchdog_poll = Instant::now();
    let mut last_heartbeat = Instant::now();

    let poll_cursor_shape = |writer: &mut TelemetryWriter<BufWriter<File>>,
                             cursor_tracker: &mut Option<CursorShapeTracker>,
                             last_written_t_us: &mut u64|
     -> Result<(), InputRecorderError> {
        let (Some(tracker), Some((provider, _, _))) =
            (cursor_tracker.as_mut(), cursor_capture.as_ref())
        else {
            return Ok(());
        };
        if let Some(change) = tracker.poll(provider.as_ref())? {
            let ts = now_us_fn().max(*last_written_t_us);
            *last_written_t_us = ts;
            if let Some(def) = change.shape_def {
                writer.write_record(ts, &TelemetryPayload::CursorShapeDef(def))?;
                ctx.counters
                    .cursor_shape_defs_written
                    .fetch_add(1, Ordering::Relaxed);
            }
            if change.png_written {
                ctx.counters
                    .cursor_pngs_written
                    .fetch_add(1, Ordering::Relaxed);
            }
            writer.write_record(
                ts,
                &TelemetryPayload::CursorShape {
                    shape_id: change.shape_id,
                    visible: change.visible,
                },
            )?;
            ctx.counters
                .cursor_shapes_written
                .fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    };

    poll_cursor_shape(&mut writer, &mut cursor_tracker, &mut last_written_t_us)?;

    let emit_backup_button = |writer: &mut TelemetryWriter<BufWriter<File>>,
                              btn: PendingBackupButton,
                              cursor_provider: &CursorPosProvider,
                              last_cursor_pos: &mut (i32, i32),
                              last_written_t_us: &mut u64,
                              ctx: &HookSharedContext|
     -> Result<(), InputRecorderError> {
        if let Some(pos) = cursor_provider() {
            *last_cursor_pos = pos;
        }
        let ts = btn.t_us.max(*last_written_t_us);
        *last_written_t_us = ts;
        writer.write_record(
            ts,
            &TelemetryPayload::Button {
                x: last_cursor_pos.0,
                y: last_cursor_pos.1,
                button: btn.button,
                action: btn.action,
            },
        )?;
        ctx.counters
            .button_records_written
            .fetch_add(1, Ordering::Relaxed);
        ctx.counters
            .raw_input_backup_buttons
            .fetch_add(1, Ordering::Relaxed);
        Ok(())
    };

    let drain_ring = |writer: &mut TelemetryWriter<BufWriter<File>>,
                      watchdog: &mut WatchdogState,
                      dedup: &mut ButtonBackupDeduplicator,
                      last_cursor_pos: &mut (i32, i32),
                      last_written_t_us: &mut u64|
     -> Result<(bool, bool), InputRecorderError> {
        let mut drained_any = false;
        let mut saw_button = false;
        while let Some(ev) = ctx.ring.pop() {
            drained_any = true;
            let raw_t_us =
                qpc_delta_to_us(ev.qpc_ticks.saturating_sub(t0_qpc as i64), qpc_freq_val);
            match ev.source {
                EventSource::Hook => {
                    let ts = raw_t_us.max(*last_written_t_us);
                    *last_written_t_us = ts;
                    *last_cursor_pos = (ev.x, ev.y);
                    watchdog.observe_hook_event(ts, Some((ev.x, ev.y)));

                    match ev.kind {
                        RawEventKind::Move => {
                            writer
                                .write_record(ts, &TelemetryPayload::Move { x: ev.x, y: ev.y })?;
                            ctx.counters
                                .move_records_written
                                .fetch_add(1, Ordering::Relaxed);
                        }
                        RawEventKind::Button { button, action } => {
                            saw_button = true;
                            dedup.observe_hook_button(ts, button, action);
                            writer.write_record(
                                ts,
                                &TelemetryPayload::Button {
                                    x: ev.x,
                                    y: ev.y,
                                    button,
                                    action,
                                },
                            )?;
                            ctx.counters
                                .button_records_written
                                .fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                EventSource::RawInput => {
                    if let RawEventKind::Button { button, action } = ev.kind {
                        saw_button = true;
                        if let Some(immediate) = dedup.observe_raw_input_button(
                            raw_t_us,
                            button,
                            action,
                            watchdog.in_gap(),
                        ) {
                            emit_backup_button(
                                writer,
                                immediate,
                                &cursor_provider,
                                last_cursor_pos,
                                last_written_t_us,
                                &ctx,
                            )?;
                        }
                    }
                }
            }
        }
        Ok((drained_any, saw_button))
    };

    while !stop.load(Ordering::Acquire) {
        let (drained, saw_button) = drain_ring(
            &mut writer,
            &mut watchdog,
            &mut dedup,
            &mut last_cursor_pos,
            &mut last_written_t_us,
        )?;

        if let Some((_, _, poll_interval)) = cursor_capture.as_ref() {
            if saw_button || last_cursor_poll.elapsed() >= *poll_interval {
                last_cursor_poll = Instant::now();
                poll_cursor_shape(&mut writer, &mut cursor_tracker, &mut last_written_t_us)?;
            }
        }

        let now_us = now_us_fn();
        matured_buf.clear();
        dedup.drain_matured(now_us, &mut matured_buf);
        for btn in matured_buf.drain(..) {
            emit_backup_button(
                &mut writer,
                btn,
                &cursor_provider,
                &mut last_cursor_pos,
                &mut last_written_t_us,
                &ctx,
            )?;
        }

        let drained_focus = drain_focus_queue(&mut writer, &mut focus_buf, &mut last_written_t_us)?;

        while let Ok(marker) = marker_rx.try_recv() {
            let ts = now_us_fn().max(last_written_t_us);
            last_written_t_us = ts;
            writer.write_record(ts, &TelemetryPayload::Marker(marker))?;
            ctx.counters.markers_written.fetch_add(1, Ordering::Relaxed);
        }

        if last_watchdog_poll.elapsed() >= watchdog_cfg.poll_interval {
            last_watchdog_poll = Instant::now();
            let poll_us = now_us_fn();
            let latest_hook_qpc = ctx.last_hook_qpc.load(Ordering::Acquire);
            let latest_hook_us =
                qpc_delta_to_us(latest_hook_qpc.saturating_sub(t0_qpc as i64), qpc_freq_val);
            let cur_pos = cursor_provider();
            let decision = watchdog.poll(poll_us, latest_hook_us, cur_pos);

            if let Some(marker) = decision.hook_gap_marker {
                let ts = poll_us.max(last_written_t_us);
                last_written_t_us = ts;
                writer.write_record(ts, &TelemetryPayload::Marker(marker))?;
                ctx.counters.markers_written.fetch_add(1, Ordering::Relaxed);
                ctx.counters.hook_gaps.fetch_add(1, Ordering::Relaxed);
            }

            if decision.reinstall_hook {
                ctx.counters
                    .hook_reinstall_attempts
                    .fetch_add(1, Ordering::Relaxed);
                let tid = hook_tid.load(Ordering::Acquire);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_REINSTALL_HOOK, WPARAM(0), LPARAM(0));
                    }
                }
            }

            if let Some((fx, fy)) = decision.fallback_move {
                last_cursor_pos = (fx, fy);
                let ts = poll_us.max(last_written_t_us);
                last_written_t_us = ts;
                writer.write_record(ts, &TelemetryPayload::Move { x: fx, y: fy })?;
                ctx.counters
                    .move_records_written
                    .fetch_add(1, Ordering::Relaxed);
                ctx.counters
                    .watchdog_fallback_moves
                    .fetch_add(1, Ordering::Relaxed);
            }
        }

        if last_heartbeat.elapsed() >= heartbeat_interval {
            last_heartbeat = Instant::now();
            let ts = now_us_fn().max(last_written_t_us);
            last_written_t_us = ts;
            writer.write_heartbeat(ts, heartbeat_seq)?;
            heartbeat_seq = heartbeat_seq.wrapping_add(1);
            ctx.counters
                .heartbeats_written
                .fetch_add(1, Ordering::Relaxed);
        }

        if !drained && !drained_focus {
            thread::sleep(Duration::from_millis(1));
        }
    }

    let _ = drain_ring(
        &mut writer,
        &mut watchdog,
        &mut dedup,
        &mut last_cursor_pos,
        &mut last_written_t_us,
    )?;
    let _ = drain_focus_queue(&mut writer, &mut focus_buf, &mut last_written_t_us)?;

    matured_buf.clear();
    dedup.drain_all(&mut matured_buf);
    for btn in matured_buf.drain(..) {
        emit_backup_button(
            &mut writer,
            btn,
            &cursor_provider,
            &mut last_cursor_pos,
            &mut last_written_t_us,
            &ctx,
        )?;
    }

    while let Ok(marker) = marker_rx.try_recv() {
        let ts = now_us_fn().max(last_written_t_us);
        last_written_t_us = ts;
        writer.write_record(ts, &TelemetryPayload::Marker(marker))?;
        ctx.counters.markers_written.fetch_add(1, Ordering::Relaxed);
    }

    writer.flush()?;
    Ok(())
}
