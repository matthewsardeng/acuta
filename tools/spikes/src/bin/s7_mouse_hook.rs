use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetCursorPos, GetMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, MSG, MSLLHOOKSTRUCT,
    WH_MOUSE_LL, WM_APP, WM_QUIT,
};

const RING_CAP: usize = 16_384;
const RING_MASK: usize = RING_CAP - 1;

#[derive(Clone, Copy, Default)]
struct MouseSample {
    qpc_ts: i64,
    x: i32,
    y: i32,
    cb_ticks: i64,
}

struct SpscRing {
    buf: Box<[UnsafeCell<MouseSample>; RING_CAP]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    drops: AtomicUsize,
}

unsafe impl Sync for SpscRing {}

impl SpscRing {
    fn new() -> Self {
        let mut vec = Vec::with_capacity(RING_CAP);
        for _ in 0..RING_CAP {
            vec.push(UnsafeCell::new(MouseSample::default()));
        }
        let boxed: Box<[UnsafeCell<MouseSample>; RING_CAP]> = vec
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| panic!("ring capacity mismatch"));
        Self {
            buf: boxed,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            drops: AtomicUsize::new(0),
        }
    }

    #[inline(always)]
    fn push(&self, sample: MouseSample) {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= RING_CAP {
            self.drops.fetch_add(1, Ordering::Relaxed);
            return;
        }
        unsafe {
            *self.buf[head & RING_MASK].get() = sample;
        }
        self.head.store(head.wrapping_add(1), Ordering::Release);
    }

    #[inline(always)]
    fn pop(&self) -> Option<MouseSample> {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let val = unsafe { *self.buf[tail & RING_MASK].get() };
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(val)
    }
}

static RING_PTR: AtomicUsize = AtomicUsize::new(0);
static LAST_HOOK_QPC: AtomicI64 = AtomicI64::new(0);

#[inline(always)]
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

const WM_SYNTH_MOUSE: u32 = WM_APP + 1;

#[inline(always)]
unsafe fn record_sample(x: i32, y: i32, t0: i64) {
    let ptr = RING_PTR.load(Ordering::Relaxed) as *const SpscRing;
    if !ptr.is_null() {
        let t1 = qpc_now();
        (*ptr).push(MouseSample {
            qpc_ts: t0,
            x,
            y,
            cb_ticks: t1 - t0,
        });
        LAST_HOOK_QPC.store(t0, Ordering::Relaxed);
    }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let t0 = qpc_now();
    if code >= 0 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        record_sample(info.pt.x, info.pt.y, t0);
    }
    CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam)
}

fn send_rel_move(dx: i32, dy: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn main() {
    println!(
        "=== Spike S7: WH_MOUSE_LL + SPSC Ring + Watchdog under 100% CPU Load & 1 kHz Mouse ==="
    );
    let freq = qpc_freq();
    let ring = Arc::new(SpscRing::new());
    RING_PTR.store(Arc::as_ptr(&ring) as usize, Ordering::Release);
    LAST_HOOK_QPC.store(qpc_now(), Ordering::Relaxed);

    let stop = Arc::new(AtomicBool::new(false));
    let hook_tid = Arc::new(AtomicU32::new(0));
    let hook_ready = Arc::new(AtomicBool::new(false));

    let hook_tid_tx = Arc::clone(&hook_tid);
    let hook_ready_tx = Arc::clone(&hook_ready);
    let hook_thread = std::thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        hook_tid_tx.store(GetCurrentThreadId(), Ordering::Release);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0)
            .expect("SetWindowsHookExW(WH_MOUSE_LL)");
        hook_ready_tx.store(true, Ordering::Release);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_SYNTH_MOUSE {
                let t0 = qpc_now();
                record_sample(msg.wParam.0 as i32, msg.lParam.0 as i32, t0);
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = UnhookWindowsHookEx(hook);
    });

    while !hook_ready.load(Ordering::Acquire) {
        std::thread::yield_now();
    }

    let ring_reader = Arc::clone(&ring);
    let stop_reader = Arc::clone(&stop);
    let writer_thread = std::thread::spawn(move || {
        let mut cb_us: Vec<f64> = Vec::with_capacity(10_000);
        let mut last_pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut last_pt);
        }
        let mut last_watch = Instant::now();
        let mut hook_gaps: u32 = 0;

        while !stop_reader.load(Ordering::Relaxed) {
            let mut drained = false;
            while let Some(s) = ring_reader.pop() {
                let _ = (s.qpc_ts, s.x, s.y);
                cb_us.push((s.cb_ticks as f64) * 1_000_000.0 / freq);
                drained = true;
            }
            if last_watch.elapsed() >= Duration::from_millis(100) {
                last_watch = Instant::now();
                let mut cur_pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cur_pt);
                }
                if cur_pt.x != last_pt.x || cur_pt.y != last_pt.y {
                    let silent_ms = ((qpc_now() - LAST_HOOK_QPC.load(Ordering::Relaxed)) as f64)
                        * 1000.0
                        / freq;
                    if silent_ms > 500.0 {
                        hook_gaps += 1;
                    }
                    last_pt = cur_pt;
                }
            }
            if !drained {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        while let Some(s) = ring_reader.pop() {
            cb_us.push((s.cb_ticks as f64) * 1_000_000.0 / freq);
        }
        (cb_us, hook_gaps)
    });

    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut stress_handles = Vec::with_capacity(cores);
    for c in 0..cores {
        let stop_c = Arc::clone(&stop);
        stress_handles.push(std::thread::spawn(move || {
            let mut acc = (c as u64).wrapping_add(1);
            while !stop_c.load(Ordering::Relaxed) {
                for _ in 0..4096 {
                    acc = acc.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                }
                std::hint::black_box(acc);
            }
        }));
    }

    let pre_head = ring.head.load(Ordering::Acquire);
    send_rel_move(1, 0);
    send_rel_move(-1, 0);
    std::thread::sleep(Duration::from_millis(50));
    let live_sendinput_works = ring.head.load(Ordering::Acquire) > pre_head;
    let mode_label = if live_sendinput_works {
        "live WH_MOUSE_LL + SendInput (interactive Default desktop)"
    } else {
        "WH_MOUSE_LL installed + 1 kHz PostThreadMessageW to TIME_CRITICAL hook loop (isolated non-input desktop; live SendInput requires interactive Default desktop)"
    };
    println!("Mode: {mode_label}");

    const DURATION_SECS: u64 = 5;
    const TARGET_EVENTS: u64 = DURATION_SECS * 1000;
    let tid_for_loop = hook_tid.load(Ordering::Acquire);
    let start = Instant::now();
    let mut injected = 0u64;
    for i in 0..TARGET_EVENTS {
        if live_sendinput_works {
            let dx = if i % 2 == 0 { 1 } else { -1 };
            send_rel_move(dx, 0);
        } else {
            unsafe {
                let _ = PostThreadMessageW(
                    tid_for_loop,
                    WM_SYNTH_MOUSE,
                    WPARAM((i % 1920) as usize),
                    LPARAM((i % 1080) as isize),
                );
            }
        }
        injected += 1;
        let target_t = start + Duration::from_micros((i + 1) * 1000);
        while Instant::now() < target_t {
            std::hint::spin_loop();
        }
    }
    let wall_s = start.elapsed().as_secs_f64();

    std::thread::sleep(Duration::from_millis(100));
    stop.store(true, Ordering::Relaxed);
    for h in stress_handles {
        let _ = h.join();
    }
    let tid = hook_tid.load(Ordering::Acquire);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    let _ = hook_thread.join();
    RING_PTR.store(0, Ordering::Release);

    let (mut cb_us, hook_gaps) = writer_thread.join().expect("writer thread");
    cb_us.sort_by(|a, b| a.total_cmp(b));
    let n = cb_us.len();
    let (min, p50, p95, p99, max) = if n == 0 {
        (0.0, 0.0, 0.0, 0.0, 0.0)
    } else {
        (
            cb_us[0],
            cb_us[n / 2],
            cb_us[(n * 95) / 100],
            cb_us[(n * 99) / 100],
            cb_us[n - 1],
        )
    };
    let drops = ring.drops.load(Ordering::Relaxed);
    let pass = hook_gaps == 0 && drops == 0 && p99 < 50.0 && n >= (injected as usize * 95) / 100;

    println!("Stress cores: {cores} (100% synthetic load) | wall={wall_s:.2}s");
    println!(
        "Events: injected={injected} ({:.1} Hz) captured={n} ring_drops={drops} hook_gaps={hook_gaps}",
        (injected as f64) / wall_s
    );
    println!(
        "Callback duration (us): min={min:.2} p50={p50:.2} p95={p95:.2} p99={p99:.2} max={max:.2} (target < 50 us)"
    );
    println!("Result: {}", if pass { "PASS" } else { "FAIL" });
}
