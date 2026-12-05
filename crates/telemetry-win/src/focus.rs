use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use telemetry_format::{CaretRect, FocusRect, RectPxManifest, UiaControlType, WindowBounds};

const MAX_BREAKER_PIDS: usize = 256;

#[derive(Debug, Clone, Copy)]
pub struct FocusTelemetryConfig {
    pub uia_connection_timeout_ms: u32,

    pub uia_transaction_timeout_ms: u32,

    pub focus_min_interval: Duration,

    pub window_bounds_min_interval: Duration,

    pub caret_poll_interval: Duration,

    pub queue_capacity: usize,

    pub circuit_breaker_failure_threshold: u32,

    pub circuit_breaker_cooldown: Duration,

    pub circuit_breaker_slow_threshold: Duration,

    pub skip_own_process: bool,

    pub target_window_hwnd: Option<u64>,

    pub enable_uia: bool,
}

impl Default for FocusTelemetryConfig {
    fn default() -> Self {
        Self {
            uia_connection_timeout_ms: 150,
            uia_transaction_timeout_ms: 150,
            focus_min_interval: Duration::from_millis(100),
            window_bounds_min_interval: Duration::from_millis(16),
            caret_poll_interval: Duration::from_millis(100),
            queue_capacity: 64,
            circuit_breaker_failure_threshold: 3,
            circuit_breaker_cooldown: Duration::from_secs(30),
            circuit_breaker_slow_threshold: Duration::from_millis(150),
            skip_own_process: true,
            target_window_hwnd: None,
            enable_uia: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTelemetryEvent {
    WindowBounds(WindowBounds),
    FocusRect {
        rect: FocusRect,
        from_msaa_fallback: bool,
    },
    CaretRect(CaretRect),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedFocusEvent {
    pub qpc_ticks: i64,
    pub event: FocusTelemetryEvent,
}

pub struct BoundedDropOldestQueue<T> {
    capacity: usize,
    inner: Mutex<VecDeque<T>>,
    dropped: AtomicU64,
}

impl<T> BoundedDropOldestQueue<T> {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            inner: Mutex::new(VecDeque::with_capacity(cap)),
            dropped: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn push(&self, item: T) -> bool {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let evicted = if q.len() >= self.capacity {
            let _ = q.pop_front();
            self.dropped.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        };
        q.push_back(item);
        evicted
    }

    pub fn drain_into(&self, out: &mut Vec<T>) {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        out.extend(q.drain(..));
    }

    pub fn drops(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone)]
pub struct FocusThrottle {
    min_interval: Duration,
    last_emit: Option<Instant>,
}

impl FocusThrottle {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last_emit: None,
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_emit {
            if now.saturating_duration_since(prev) < self.min_interval {
                return false;
            }
        }
        self.last_emit = Some(now);
        true
    }
}

#[derive(Debug, Clone, Copy)]
struct BreakerEntry {
    consecutive_failures: u32,
    open_until: Option<Instant>,
    last_seen: Instant,
}

#[derive(Debug)]
pub struct ProcessCircuitBreaker {
    failure_threshold: u32,
    cooldown: Duration,
    slow_threshold: Duration,
    entries: HashMap<u32, BreakerEntry>,
    trips: u64,
}

impl ProcessCircuitBreaker {
    pub fn new(failure_threshold: u32, cooldown: Duration, slow_threshold: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            cooldown,
            slow_threshold,
            entries: HashMap::new(),
            trips: 0,
        }
    }

    pub fn is_open(&mut self, pid: u32, now: Instant) -> bool {
        let Some(entry) = self.entries.get_mut(&pid) else {
            return false;
        };
        entry.last_seen = now;
        match entry.open_until {
            Some(until) if now < until => true,
            Some(_) => {
                entry.open_until = None;
                false
            }
            None => false,
        }
    }

    pub fn record_success(&mut self, pid: u32, elapsed: Duration, now: Instant) -> bool {
        if elapsed >= self.slow_threshold {
            return self.record_failure(pid, now);
        }
        if let Some(entry) = self.entries.get_mut(&pid) {
            entry.consecutive_failures = 0;
            entry.open_until = None;
            entry.last_seen = now;
        }
        false
    }

    pub fn record_failure(&mut self, pid: u32, now: Instant) -> bool {
        self.evict_if_full(now);
        let entry = self.entries.entry(pid).or_insert(BreakerEntry {
            consecutive_failures: 0,
            open_until: None,
            last_seen: now,
        });
        entry.last_seen = now;
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        if entry.consecutive_failures >= self.failure_threshold {
            let was_open = entry.open_until.is_some_and(|until| now < until);
            entry.open_until = Some(now + self.cooldown);
            entry.consecutive_failures = 0;
            if !was_open {
                self.trips = self.trips.saturating_add(1);
                return true;
            }
        }
        false
    }

    pub fn trips(&self) -> u64 {
        self.trips
    }

    pub fn tracked_pids(&self) -> usize {
        self.entries.len()
    }

    fn evict_if_full(&mut self, now: Instant) {
        if self.entries.len() < MAX_BREAKER_PIDS {
            return;
        }
        self.entries
            .retain(|_, e| e.open_until.is_some_and(|until| now < until));
        if self.entries.len() >= MAX_BREAKER_PIDS {
            if let Some(oldest_pid) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_seen)
                .map(|(&pid, _)| pid)
            {
                self.entries.remove(&oldest_pid);
            }
        }
    }
}

#[derive(Debug)]
pub struct WindowBoundsDeduplicator {
    min_location_interval: Duration,
    last_by_window: HashMap<u64, WindowBounds>,
    last_location_emit: Option<Instant>,
}

impl WindowBoundsDeduplicator {
    pub fn new(min_location_interval: Duration) -> Self {
        Self {
            min_location_interval,
            last_by_window: HashMap::new(),
            last_location_emit: None,
        }
    }

    pub fn should_emit(
        &mut self,
        bounds: WindowBounds,
        is_location_only: bool,
        now: Instant,
    ) -> bool {
        if let Some(&prev) = self.last_by_window.get(&bounds.window_id) {
            if prev == bounds {
                return false;
            }
            if is_location_only
                && prev.is_foreground == bounds.is_foreground
                && prev.state == bounds.state
            {
                if let Some(last) = self.last_location_emit {
                    if now.saturating_duration_since(last) < self.min_location_interval {
                        return false;
                    }
                }
            }
        }

        if self.last_by_window.len() >= 128 && !self.last_by_window.contains_key(&bounds.window_id)
        {
            self.last_by_window.clear();
        }
        self.last_by_window.insert(bounds.window_id, bounds);
        self.last_location_emit = Some(now);
        true
    }
}

pub fn rect_from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Option<RectPxManifest> {
    let w = right.checked_sub(left)?;
    let h = bottom.checked_sub(top)?;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(RectPxManifest {
        x: left,
        y: top,
        width: w as u32,
        height: h as u32,
    })
}

pub const fn map_uia_control_type(control_type_id: i32) -> UiaControlType {
    match control_type_id {
        50000 => UiaControlType::Button,
        50002 => UiaControlType::CheckBox,
        50003 => UiaControlType::ComboBox,
        50004 => UiaControlType::Edit,
        50005 => UiaControlType::Hyperlink,
        50006 => UiaControlType::Image,
        50007 => UiaControlType::ListItem,
        50008 => UiaControlType::List,
        50009 => UiaControlType::Menu,
        50010 => UiaControlType::MenuBar,
        50011 => UiaControlType::MenuItem,
        50012 => UiaControlType::ProgressBar,
        50013 => UiaControlType::RadioButton,
        50014 => UiaControlType::ScrollBar,
        50015 => UiaControlType::Slider,
        50016 => UiaControlType::Spinner,
        50017 => UiaControlType::StatusBar,
        50018 => UiaControlType::Tab,
        50019 => UiaControlType::TabItem,
        50020 => UiaControlType::Text,
        50021 => UiaControlType::ToolBar,
        50022 => UiaControlType::ToolTip,
        50023 => UiaControlType::Tree,
        50024 => UiaControlType::TreeItem,
        50025 => UiaControlType::Custom,
        50026 => UiaControlType::Group,
        50027 => UiaControlType::Thumb,
        50028 => UiaControlType::DataGrid,
        50029 => UiaControlType::DataItem,
        50030 => UiaControlType::Document,
        50031 => UiaControlType::SplitButton,
        50032 => UiaControlType::Window,
        50033 => UiaControlType::Pane,
        50034 => UiaControlType::Header,
        50035 => UiaControlType::HeaderItem,
        50036 => UiaControlType::Table,
        50037 => UiaControlType::TitleBar,
        50038 => UiaControlType::Separator,
        _ => UiaControlType::Unknown,
    }
}

pub const fn map_msaa_role(role: i32) -> UiaControlType {
    match role {
        0x01 => UiaControlType::TitleBar,
        0x02 => UiaControlType::MenuBar,
        0x03 => UiaControlType::ScrollBar,
        0x09 => UiaControlType::Window,
        0x0A => UiaControlType::Pane,
        0x0B => UiaControlType::Menu,
        0x0C => UiaControlType::MenuItem,
        0x0D => UiaControlType::ToolTip,
        0x0F => UiaControlType::Document,
        0x10 => UiaControlType::Pane,
        0x14 => UiaControlType::Group,
        0x15 => UiaControlType::Separator,
        0x16 => UiaControlType::ToolBar,
        0x17 => UiaControlType::StatusBar,
        0x18 => UiaControlType::Table,
        0x19 | 0x1A => UiaControlType::HeaderItem,
        0x1D => UiaControlType::DataItem,
        0x1E => UiaControlType::Hyperlink,
        0x21 => UiaControlType::List,
        0x22 => UiaControlType::ListItem,
        0x23 => UiaControlType::Tree,
        0x24 => UiaControlType::TreeItem,
        0x25 => UiaControlType::TabItem,
        0x28 => UiaControlType::Image,
        0x29 => UiaControlType::Text,
        0x2A => UiaControlType::Edit,
        0x2B => UiaControlType::Button,
        0x2C => UiaControlType::CheckBox,
        0x2D => UiaControlType::RadioButton,
        0x2E => UiaControlType::ComboBox,
        0x30 => UiaControlType::ProgressBar,
        0x33 => UiaControlType::Slider,
        0x34 => UiaControlType::Spinner,
        0x3C => UiaControlType::Tab,
        0x3E => UiaControlType::SplitButton,
        _ => UiaControlType::Unknown,
    }
}

#[cfg(target_os = "windows")]
mod win32_focus {
    use super::{
        map_msaa_role, map_uia_control_type, rect_from_ltrb, BoundedDropOldestQueue,
        FocusTelemetryConfig, FocusTelemetryEvent, FocusThrottle, ProcessCircuitBreaker,
        TimedFocusEvent, WindowBoundsDeduplicator,
    };
    use crate::win32::qpc_now;
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use telemetry_format::{CaretRect, FocusRect, UiaControlType, WindowBounds, WindowState};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
        THREAD_PRIORITY_BELOW_NORMAL,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::Win32::UI::Accessibility::{
        AccessibleObjectFromEvent, CUIAutomation8, IAccessible, IUIAutomation, IUIAutomation2,
        IUIAutomationElement, IUIAutomationFocusChangedEventHandler,
        IUIAutomationFocusChangedEventHandler_Impl, SetWinEventHook,
        UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_ProcessIdPropertyId,
        UnhookWinEvent, HWINEVENTHOOK,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsZoomed, PeekMessageW, PostThreadMessageW,
        TranslateMessage, EVENT_OBJECT_FOCUS, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GA_ROOT,
        GUITHREADINFO, MSG, OBJID_WINDOW, PM_NOREMOVE, PM_REMOVE, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS, WM_QUIT, WM_USER,
    };
    use windows_core::{implement, Interface, Ref, Result as WinResult};

    const UIA_MSAA_DEDUP_WINDOW: Duration = Duration::from_millis(50);

    struct ComApartmentGuard {
        initialized: bool,
    }

    impl ComApartmentGuard {
        fn init_mta() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            Self {
                initialized: hr.is_ok(),
            }
        }
    }

    impl Drop for ComApartmentGuard {
        fn drop(&mut self) {
            if self.initialized {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    pub fn query_window_bounds(hwnd: HWND, is_foreground: bool) -> Option<WindowBounds> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut rect = RECT::default();

        let got_dwm = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut rect as *mut RECT).cast::<c_void>(),
                size_of::<RECT>() as u32,
            )
            .is_ok()
        };
        if !got_dwm {
            unsafe {
                GetWindowRect(hwnd, &mut rect).ok()?;
            }
        }
        let state = unsafe {
            if IsIconic(hwnd).as_bool() {
                WindowState::Minimized
            } else if IsZoomed(hwnd).as_bool() {
                WindowState::Maximized
            } else {
                WindowState::Normal
            }
        };
        let rect_px = rect_from_ltrb(rect.left, rect.top, rect.right, rect.bottom).unwrap_or(
            telemetry_format::RectPxManifest {
                x: rect.left,
                y: rect.top,
                width: 0,
                height: 0,
            },
        );

        if state != WindowState::Minimized && (rect_px.width == 0 || rect_px.height == 0) {
            return None;
        }
        Some(WindowBounds {
            window_id: hwnd.0 as usize as u64,
            rect_px,
            is_foreground,
            state,
        })
    }

    pub fn query_caret_rect(thread_id: u32) -> Option<CaretRect> {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };

        unsafe {
            GetGUIThreadInfo(thread_id, &mut gui).ok()?;
        }
        if gui.hwndCaret.0.is_null() {
            return None;
        }
        let mut tl = POINT {
            x: gui.rcCaret.left,
            y: gui.rcCaret.top,
        };
        let mut br = POINT {
            x: gui.rcCaret.right,
            y: gui.rcCaret.bottom,
        };

        unsafe {
            if !ClientToScreen(gui.hwndCaret, &mut tl).as_bool()
                || !ClientToScreen(gui.hwndCaret, &mut br).as_bool()
            {
                return None;
            }
        }
        let rect_px = rect_from_ltrb(tl.x, tl.y, br.x, br.y)?;
        Some(CaretRect { rect_px })
    }

    pub fn query_msaa_focus_rect(hwnd: HWND, id_object: i32, id_child: i32) -> Option<FocusRect> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut acc: Option<IAccessible> = None;
        let mut var_child = VARIANT::default();

        unsafe {
            AccessibleObjectFromEvent(
                hwnd,
                id_object as u32,
                id_child as u32,
                &mut acc,
                &mut var_child,
            )
            .ok()?;
        }
        let acc = acc?;
        let (mut left, mut top, mut width, mut height) = (0i32, 0i32, 0i32, 0i32);

        unsafe {
            acc.accLocation(&mut left, &mut top, &mut width, &mut height, &var_child)
                .ok()?;
        }
        if width <= 0 || height <= 0 {
            return None;
        }
        let control_type = unsafe {
            acc.get_accRole(&var_child)
                .ok()
                .and_then(|v| {
                    if v.Anonymous.Anonymous.vt == VT_I4 {
                        Some(map_uia_or_msaa_role(v.Anonymous.Anonymous.Anonymous.lVal))
                    } else {
                        None
                    }
                })
                .unwrap_or(UiaControlType::Unknown)
        };
        Some(FocusRect {
            rect_px: telemetry_format::RectPxManifest {
                x: left,
                y: top,
                width: width as u32,
                height: height as u32,
            },
            uia_control_type: control_type,
        })
    }

    #[inline]
    const fn map_uia_or_msaa_role(role: i32) -> UiaControlType {
        map_msaa_role(role)
    }

    struct SharedFocusState {
        config: FocusTelemetryConfig,
        own_pid: u32,
        queue: Arc<BoundedDropOldestQueue<TimedFocusEvent>>,
        throttle: Mutex<FocusThrottle>,
        breaker: Mutex<ProcessCircuitBreaker>,
        window_dedup: Mutex<WindowBoundsDeduplicator>,
        last_uia_emit: Mutex<Option<Instant>>,
        uia_active: AtomicBool,
        breaker_trips: Arc<AtomicU64>,
    }

    impl SharedFocusState {
        fn new(
            config: FocusTelemetryConfig,
            queue: Arc<BoundedDropOldestQueue<TimedFocusEvent>>,
            breaker_trips: Arc<AtomicU64>,
        ) -> Self {
            Self {
                config,
                own_pid: unsafe { GetCurrentProcessId() },
                queue,
                throttle: Mutex::new(FocusThrottle::new(config.focus_min_interval)),
                breaker: Mutex::new(ProcessCircuitBreaker::new(
                    config.circuit_breaker_failure_threshold,
                    config.circuit_breaker_cooldown,
                    config.circuit_breaker_slow_threshold,
                )),
                window_dedup: Mutex::new(WindowBoundsDeduplicator::new(
                    config.window_bounds_min_interval,
                )),
                last_uia_emit: Mutex::new(None),
                uia_active: AtomicBool::new(false),
                breaker_trips,
            }
        }

        fn should_skip_pid(&self, pid: u32) -> bool {
            self.config.skip_own_process && pid != 0 && pid == self.own_pid
        }

        fn record_uia_focus_result(
            &self,
            t0: i64,
            started: Instant,
            pid: u32,
            control_type: UiaControlType,
            rect: Option<telemetry_format::RectPxManifest>,
            succeeded: bool,
        ) {
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(started);
            let tripped = {
                let mut breaker = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
                if succeeded {
                    breaker.record_success(pid, elapsed, now)
                } else {
                    breaker.record_failure(pid, now)
                }
            };
            if tripped {
                self.breaker_trips.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if !succeeded {
                return;
            }
            let Some(rect_px) = rect else {
                return;
            };
            let allowed = self
                .throttle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .allow(now);
            if !allowed {
                return;
            }
            *self.last_uia_emit.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
            self.queue.push(TimedFocusEvent {
                qpc_ticks: t0,
                event: FocusTelemetryEvent::FocusRect {
                    rect: FocusRect {
                        rect_px,
                        uia_control_type: control_type,
                    },
                    from_msaa_fallback: false,
                },
            });
        }

        fn handle_msaa_focus(&self, t0: i64, hwnd: HWND, id_object: i32, id_child: i32) {
            let mut pid = 0u32;

            unsafe {
                let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if self.should_skip_pid(pid) {
                return;
            }
            let now = Instant::now();
            let uia_open_for_pid = self
                .breaker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_open(pid, now);
            let uia_recent = self
                .last_uia_emit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|t| now.saturating_duration_since(t) < UIA_MSAA_DEDUP_WINDOW);

            if self.uia_active.load(Ordering::Acquire) && !uia_open_for_pid && uia_recent {
                return;
            }
            let Some(rect) = query_msaa_focus_rect(hwnd, id_object, id_child) else {
                return;
            };
            let allowed = self
                .throttle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .allow(now);
            if !allowed {
                return;
            }
            self.queue.push(TimedFocusEvent {
                qpc_ticks: t0,
                event: FocusTelemetryEvent::FocusRect {
                    rect,
                    from_msaa_fallback: true,
                },
            });
        }

        fn handle_window_bounds(&self, t0: i64, hwnd: HWND, is_location_only: bool) {
            if hwnd.0.is_null() {
                return;
            }

            let root = unsafe {
                let r = GetAncestor(hwnd, GA_ROOT);
                if r.0.is_null() {
                    hwnd
                } else {
                    r
                }
            };
            let mut pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(root, Some(&mut pid));
            }
            if self.should_skip_pid(pid) {
                return;
            }
            let fg = unsafe { GetForegroundWindow() };
            let is_fg = root == fg;
            let is_target = self.config.target_window_hwnd == Some(root.0 as usize as u64);
            if is_location_only && !is_fg && !is_target {
                return;
            }
            let Some(bounds) = query_window_bounds(root, is_fg) else {
                return;
            };
            let should_emit = self
                .window_dedup
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .should_emit(bounds, is_location_only, Instant::now());
            if should_emit {
                self.queue.push(TimedFocusEvent {
                    qpc_ticks: t0,
                    event: FocusTelemetryEvent::WindowBounds(bounds),
                });
            }
        }
    }

    #[implement(IUIAutomationFocusChangedEventHandler)]
    struct UiaFocusHandler {
        state: Arc<SharedFocusState>,
    }

    impl IUIAutomationFocusChangedEventHandler_Impl for UiaFocusHandler_Impl {
        fn HandleFocusChangedEvent(&self, sender: Ref<'_, IUIAutomationElement>) -> WinResult<()> {
            let t0 = qpc_now();
            let started = Instant::now();
            let Some(elem) = sender.as_ref() else {
                return Ok(());
            };

            let pid = unsafe { elem.CachedProcessId() }.unwrap_or(0).max(0) as u32;
            if self.state.should_skip_pid(pid) {
                return Ok(());
            }
            if self
                .state
                .breaker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_open(pid, started)
            {
                return Ok(());
            }

            let rect_res = unsafe { elem.CachedBoundingRectangle() };
            let ct_res = unsafe { elem.CachedControlType() };
            match (rect_res, ct_res) {
                (Ok(r), Ok(ct)) => {
                    let rect = rect_from_ltrb(r.left, r.top, r.right, r.bottom);
                    self.state.record_uia_focus_result(
                        t0,
                        started,
                        pid,
                        map_uia_control_type(ct.0),
                        rect,
                        true,
                    );
                }
                _ => {
                    self.state.record_uia_focus_result(
                        t0,
                        started,
                        pid,
                        UiaControlType::Unknown,
                        None,
                        false,
                    );
                }
            }
            Ok(())
        }
    }

    thread_local! {

        static TLS_FOCUS_STATE: Cell<*const SharedFocusState> = const { Cell::new(std::ptr::null()) };
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _id_event_thread: u32,
        _dwms_event_time: u32,
    ) {
        let t0 = qpc_now();
        let ptr = TLS_FOCUS_STATE.with(Cell::get);
        if ptr.is_null() {
            return;
        }
        let state = &*ptr;
        match event {
            EVENT_SYSTEM_FOREGROUND
            | EVENT_SYSTEM_MOVESIZEEND
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND => {
                state.handle_window_bounds(t0, hwnd, false);
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                if id_object == OBJID_WINDOW.0 && id_child == 0 {
                    state.handle_window_bounds(t0, hwnd, true);
                }
            }
            EVENT_OBJECT_FOCUS => {
                state.handle_msaa_focus(t0, hwnd, id_object, id_child);
            }
            _ => {}
        }
    }

    pub struct FocusTelemetryWorker {
        stop: Arc<AtomicBool>,
        worker_tid: Arc<AtomicU32>,
        uia_initialized: bool,
        breaker_trips: Arc<AtomicU64>,
        thread: Option<JoinHandle<()>>,
    }

    impl FocusTelemetryWorker {
        pub fn start(
            config: FocusTelemetryConfig,
            queue: Arc<BoundedDropOldestQueue<TimedFocusEvent>>,
        ) -> std::io::Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let worker_tid = Arc::new(AtomicU32::new(0));
            let breaker_trips = Arc::new(AtomicU64::new(0));
            let (init_tx, init_rx) = mpsc::channel::<bool>();

            let stop_bg = Arc::clone(&stop);
            let tid_bg = Arc::clone(&worker_tid);
            let trips_bg = Arc::clone(&breaker_trips);

            let thread = thread::Builder::new()
                .name("telemetry-focus-uia".to_string())
                .spawn(move || {
                    run_focus_worker_thread(config, queue, stop_bg, tid_bg, trips_bg, init_tx);
                })?;

            let uia_initialized = init_rx.recv().unwrap_or(false);
            Ok(Self {
                stop,
                worker_tid,
                uia_initialized,
                breaker_trips,
                thread: Some(thread),
            })
        }

        pub fn uia_initialized(&self) -> bool {
            self.uia_initialized
        }

        pub fn circuit_breaker_trips(&self) -> u64 {
            self.breaker_trips.load(Ordering::Relaxed)
        }

        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let tid = self.worker_tid.load(Ordering::Acquire);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
    }

    impl Drop for FocusTelemetryWorker {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_focus_worker_thread(
        config: FocusTelemetryConfig,
        queue: Arc<BoundedDropOldestQueue<TimedFocusEvent>>,
        stop: Arc<AtomicBool>,
        worker_tid: Arc<AtomicU32>,
        breaker_trips: Arc<AtomicU64>,
        init_tx: mpsc::Sender<bool>,
    ) {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            worker_tid.store(GetCurrentThreadId(), Ordering::Release);
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        }

        let _com_guard = ComApartmentGuard::init_mta();
        {
            let state = Arc::new(SharedFocusState::new(config, queue, breaker_trips));
            TLS_FOCUS_STATE.with(|slot| slot.set(Arc::as_ptr(&state)));

            let uia_session = if config.enable_uia {
                init_uia_focus_listener(&state, config)
            } else {
                None
            };
            let uia_ok = uia_session.is_some();
            state.uia_active.store(uia_ok, Ordering::Release);

            let hook_flags = WINEVENT_OUTOFCONTEXT
                | if config.skip_own_process {
                    WINEVENT_SKIPOWNPROCESS
                } else {
                    0
                };
            let event_ranges = [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            ];
            let mut hooks = Vec::with_capacity(event_ranges.len());
            for (min_ev, max_ev) in event_ranges {
                let h = unsafe {
                    SetWinEventHook(min_ev, max_ev, None, Some(win_event_proc), 0, 0, hook_flags)
                };
                if !h.is_invalid() {
                    hooks.push(h);
                }
            }

            let _ = init_tx.send(uia_ok);

            let t_init = qpc_now();
            let fg = unsafe { GetForegroundWindow() };
            if !fg.0.is_null() {
                state.handle_window_bounds(t_init, fg, false);
            }
            if let Some(target_raw) = config.target_window_hwnd {
                let target = HWND(target_raw as usize as *mut c_void);
                if target != fg && !target.0.is_null() {
                    state.handle_window_bounds(t_init, target, false);
                }
            }

            let mut last_caret: Option<CaretRect> = None;
            let caret_interval = config.caret_poll_interval.max(Duration::from_millis(10));
            let mut last_caret_poll = Instant::now() - caret_interval;

            let mut msg = MSG::default();
            while !stop.load(Ordering::Acquire) {
                let mut pumped = false;

                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        pumped = true;
                        if msg.message == WM_QUIT {
                            stop.store(true, Ordering::Release);
                            break;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }

                if last_caret_poll.elapsed() >= caret_interval {
                    last_caret_poll = Instant::now();
                    let t_caret = qpc_now();
                    let fg_hwnd = unsafe { GetForegroundWindow() };
                    let mut fg_pid = 0u32;
                    let fg_tid = if !fg_hwnd.0.is_null() {
                        unsafe { GetWindowThreadProcessId(fg_hwnd, Some(&mut fg_pid)) }
                    } else {
                        0
                    };
                    if fg_tid != 0 && !state.should_skip_pid(fg_pid) {
                        if let Some(caret) = query_caret_rect(fg_tid) {
                            if last_caret != Some(caret) {
                                last_caret = Some(caret);
                                state.queue.push(TimedFocusEvent {
                                    qpc_ticks: t_caret,
                                    event: FocusTelemetryEvent::CaretRect(caret),
                                });
                            }
                        }
                    }
                }

                if !pumped {
                    thread::sleep(Duration::from_millis(10));
                }
            }

            for h in hooks {
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
            if let Some((uia, handler)) = uia_session {
                unsafe {
                    let _ = uia.RemoveFocusChangedEventHandler(&handler);
                }
            }
            TLS_FOCUS_STATE.with(|slot| slot.set(std::ptr::null()));
        }
    }

    fn init_uia_focus_listener(
        state: &Arc<SharedFocusState>,
        config: FocusTelemetryConfig,
    ) -> Option<(IUIAutomation, IUIAutomationFocusChangedEventHandler)> {
        unsafe {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
                let _ = uia2.SetConnectionTimeout(config.uia_connection_timeout_ms);
                let _ = uia2.SetTransactionTimeout(config.uia_transaction_timeout_ms);
            }
            let cache_req = uia.CreateCacheRequest().ok()?;
            cache_req
                .AddProperty(UIA_BoundingRectanglePropertyId)
                .ok()?;
            cache_req.AddProperty(UIA_ControlTypePropertyId).ok()?;
            cache_req.AddProperty(UIA_ProcessIdPropertyId).ok()?;

            let handler: IUIAutomationFocusChangedEventHandler = UiaFocusHandler {
                state: Arc::clone(state),
            }
            .into();
            uia.AddFocusChangedEventHandler(Some(&cache_req), &handler)
                .ok()?;
            Some((uia, handler))
        }
    }
}

#[cfg(target_os = "windows")]
pub use win32_focus::{
    query_caret_rect, query_msaa_focus_rect, query_window_bounds, FocusTelemetryWorker,
};

#[cfg(test)]
mod tests {
    use super::*;
    use telemetry_format::WindowState;

    #[test]
    fn bounded_drop_oldest_queue_evicts_oldest_and_counts_drops() {
        let q = BoundedDropOldestQueue::new(3);
        assert!(!q.push(1));
        assert!(!q.push(2));
        assert!(!q.push(3));
        assert_eq!(q.drops(), 0);
        assert!(q.push(4));
        assert!(q.push(5));
        assert_eq!(q.drops(), 2);

        let mut out = Vec::new();
        q.drain_into(&mut out);
        assert_eq!(out, vec![3, 4, 5]);
        assert!(q.is_empty());
    }

    #[test]
    fn focus_throttle_enforces_10hz_budget() {
        let mut throttle = FocusThrottle::new(Duration::from_millis(100));
        let t0 = Instant::now();
        assert!(throttle.allow(t0));
        assert!(!throttle.allow(t0 + Duration::from_millis(20)));
        assert!(!throttle.allow(t0 + Duration::from_millis(99)));
        assert!(throttle.allow(t0 + Duration::from_millis(100)));
        assert!(!throttle.allow(t0 + Duration::from_millis(150)));
        assert!(throttle.allow(t0 + Duration::from_millis(205)));
    }

    #[test]
    fn process_circuit_breaker_isolates_stalling_pid_and_recovers_after_cooldown() {
        let mut cb =
            ProcessCircuitBreaker::new(3, Duration::from_secs(10), Duration::from_millis(150));
        let t0 = Instant::now();
        let bad_pid = 4242;
        let good_pid = 1001;

        assert!(!cb.record_success(bad_pid, Duration::from_millis(180), t0));
        assert!(!cb.record_failure(bad_pid, t0 + Duration::from_millis(200)));
        assert!(!cb.is_open(bad_pid, t0 + Duration::from_millis(250)));

        assert!(cb.record_failure(bad_pid, t0 + Duration::from_millis(300)));
        assert_eq!(cb.trips(), 1);
        assert!(cb.is_open(bad_pid, t0 + Duration::from_secs(5)));
        assert!(!cb.is_open(good_pid, t0 + Duration::from_secs(5)));

        let after = t0 + Duration::from_secs(11);
        assert!(!cb.is_open(bad_pid, after));
        assert!(!cb.record_success(bad_pid, Duration::from_millis(2), after));
        assert!(!cb.is_open(bad_pid, after + Duration::from_millis(5)));

        for pid in 10_000..(10_000 + MAX_BREAKER_PIDS as u32 + 50) {
            cb.record_failure(pid, after);
        }
        assert!(cb.tracked_pids() <= MAX_BREAKER_PIDS);
    }

    #[test]
    fn window_bounds_deduplicator_suppresses_duplicates_and_throttles_drag_only() {
        let mut dedup = WindowBoundsDeduplicator::new(Duration::from_millis(16));
        let t0 = Instant::now();
        let b1 = WindowBounds {
            window_id: 0x1234,
            rect_px: RectPxManifest {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            },
            is_foreground: true,
            state: WindowState::Normal,
        };
        assert!(dedup.should_emit(b1, false, t0));
        assert!(!dedup.should_emit(b1, false, t0 + Duration::from_millis(5)));

        let mut b2 = b1;
        b2.rect_px.x = 104;
        assert!(!dedup.should_emit(b2, true, t0 + Duration::from_millis(5)));
        assert!(dedup.should_emit(b2, true, t0 + Duration::from_millis(20)));

        let mut b3 = b2;
        b3.state = WindowState::Minimized;
        assert!(dedup.should_emit(b3, false, t0 + Duration::from_millis(21)));
    }

    #[test]
    fn uia_control_type_and_msaa_role_mappings_cover_core_controls() {
        assert_eq!(map_uia_control_type(50000), UiaControlType::Button);
        assert_eq!(map_uia_control_type(50004), UiaControlType::Edit);
        assert_eq!(map_uia_control_type(50005), UiaControlType::Hyperlink);
        assert_eq!(map_uia_control_type(50030), UiaControlType::Document);
        assert_eq!(map_uia_control_type(50032), UiaControlType::Window);
        assert_eq!(map_uia_control_type(50038), UiaControlType::Separator);
        assert_eq!(map_uia_control_type(99999), UiaControlType::Unknown);

        assert_eq!(map_msaa_role(0x2B), UiaControlType::Button);
        assert_eq!(map_msaa_role(0x2A), UiaControlType::Edit);
        assert_eq!(map_msaa_role(0x1E), UiaControlType::Hyperlink);
        assert_eq!(map_msaa_role(0x0F), UiaControlType::Document);
        assert_eq!(map_msaa_role(0x2C), UiaControlType::CheckBox);
        assert_eq!(map_msaa_role(0x999), UiaControlType::Unknown);
    }
}
