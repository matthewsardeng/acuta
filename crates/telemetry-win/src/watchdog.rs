use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use telemetry_format::{ButtonAction, Marker, MarkerKind, MarkerValue, MouseButton};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventSource {
    #[default]
    Hook = 0,
    RawInput = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RawEventKind {
    #[default]
    Move,
    Button {
        button: MouseButton,
        action: ButtonAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawMouseEvent {
    pub qpc_ticks: i64,
    pub x: i32,
    pub y: i32,
    pub source: EventSource,
    pub kind: RawEventKind,
}

pub const WM_MOUSEMOVE_ID: u32 = 0x0200;
pub const WM_LBUTTONDOWN_ID: u32 = 0x0201;
pub const WM_LBUTTONUP_ID: u32 = 0x0202;
pub const WM_RBUTTONDOWN_ID: u32 = 0x0204;
pub const WM_RBUTTONUP_ID: u32 = 0x0205;
pub const WM_MBUTTONDOWN_ID: u32 = 0x0207;
pub const WM_MBUTTONUP_ID: u32 = 0x0208;
pub const WM_XBUTTONDOWN_ID: u32 = 0x020B;
pub const WM_XBUTTONUP_ID: u32 = 0x020C;

const XBUTTON1_ID: u16 = 0x0001;
const XBUTTON2_ID: u16 = 0x0002;

#[inline(always)]
pub fn decode_ll_mouse_message(msg: u32, mouse_data: u32) -> Option<RawEventKind> {
    match msg {
        WM_MOUSEMOVE_ID => Some(RawEventKind::Move),
        WM_LBUTTONDOWN_ID => Some(RawEventKind::Button {
            button: MouseButton::Left,
            action: ButtonAction::Down,
        }),
        WM_LBUTTONUP_ID => Some(RawEventKind::Button {
            button: MouseButton::Left,
            action: ButtonAction::Up,
        }),
        WM_RBUTTONDOWN_ID => Some(RawEventKind::Button {
            button: MouseButton::Right,
            action: ButtonAction::Down,
        }),
        WM_RBUTTONUP_ID => Some(RawEventKind::Button {
            button: MouseButton::Right,
            action: ButtonAction::Up,
        }),
        WM_MBUTTONDOWN_ID => Some(RawEventKind::Button {
            button: MouseButton::Middle,
            action: ButtonAction::Down,
        }),
        WM_MBUTTONUP_ID => Some(RawEventKind::Button {
            button: MouseButton::Middle,
            action: ButtonAction::Up,
        }),
        WM_XBUTTONDOWN_ID => decode_xbutton(mouse_data).map(|button| RawEventKind::Button {
            button,
            action: ButtonAction::Down,
        }),
        WM_XBUTTONUP_ID => decode_xbutton(mouse_data).map(|button| RawEventKind::Button {
            button,
            action: ButtonAction::Up,
        }),
        _ => None,
    }
}

#[inline(always)]
fn decode_xbutton(mouse_data: u32) -> Option<MouseButton> {
    match (mouse_data >> 16) as u16 {
        XBUTTON1_ID => Some(MouseButton::X1),
        XBUTTON2_ID => Some(MouseButton::X2),
        _ => None,
    }
}

pub const RAW_MOUSE_BUTTON_MASK: u16 = 0x03FF;

const RAW_BUTTON_MAP: [(u16, MouseButton, ButtonAction); 10] = [
    (0x0001, MouseButton::Left, ButtonAction::Down),
    (0x0002, MouseButton::Left, ButtonAction::Up),
    (0x0004, MouseButton::Right, ButtonAction::Down),
    (0x0008, MouseButton::Right, ButtonAction::Up),
    (0x0010, MouseButton::Middle, ButtonAction::Down),
    (0x0020, MouseButton::Middle, ButtonAction::Up),
    (0x0040, MouseButton::X1, ButtonAction::Down),
    (0x0080, MouseButton::X1, ButtonAction::Up),
    (0x0100, MouseButton::X2, ButtonAction::Down),
    (0x0200, MouseButton::X2, ButtonAction::Up),
];

#[inline(always)]
pub fn decode_raw_mouse_buttons(flags: u16) -> ([Option<(MouseButton, ButtonAction)>; 10], usize) {
    let mut out = [None; 10];
    let masked = flags & RAW_MOUSE_BUTTON_MASK;
    if masked == 0 {
        return (out, 0);
    }
    let mut len = 0usize;
    for &(bit, button, action) in &RAW_BUTTON_MAP {
        if (masked & bit) != 0 {
            out[len] = Some((button, action));
            len += 1;
        }
    }
    (out, len)
}

#[inline(always)]
pub fn qpc_delta_to_us(delta_ticks: i64, qpc_freq: u64) -> u64 {
    if delta_ticks <= 0 || qpc_freq == 0 {
        return 0;
    }
    let us = (delta_ticks as u128).saturating_mul(1_000_000) / u128::from(qpc_freq);
    u64::try_from(us).unwrap_or(u64::MAX)
}

#[inline(always)]
pub fn qpc_delta_to_ns(delta_ticks: i64, qpc_freq: u64) -> u64 {
    if delta_ticks <= 0 || qpc_freq == 0 {
        return 0;
    }
    let ns = (delta_ticks as u128).saturating_mul(1_000_000_000) / u128::from(qpc_freq);
    u64::try_from(ns).unwrap_or(u64::MAX)
}

const FINE_BUCKETS: usize = 200;
const MED_BUCKETS: usize = 90;
const COARSE_BUCKETS: usize = 49;
const TOTAL_BUCKETS: usize = FINE_BUCKETS + MED_BUCKETS + COARSE_BUCKETS + 1;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CallbackTimingStats {
    pub count: u64,
    pub min_us: f64,
    pub mean_us: f64,
    pub p50_us: f64,
    pub p95_us: f64,
    pub p99_us: f64,
    pub max_us: f64,

    pub over_50us_count: u64,
}

pub struct CallbackHistogram {
    buckets: Box<[AtomicU64; TOTAL_BUCKETS]>,
    count: AtomicU64,
    sum_ns: AtomicU64,
    min_ns: AtomicU64,
    max_ns: AtomicU64,
    over_50us: AtomicU64,
}

impl Default for CallbackHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl CallbackHistogram {
    pub fn new() -> Self {
        let mut vec = Vec::with_capacity(TOTAL_BUCKETS);
        for _ in 0..TOTAL_BUCKETS {
            vec.push(AtomicU64::new(0));
        }
        let buckets: Box<[AtomicU64; TOTAL_BUCKETS]> = vec
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| panic!("histogram bucket count mismatch"));
        Self {
            buckets,
            count: AtomicU64::new(0),
            sum_ns: AtomicU64::new(0),
            min_ns: AtomicU64::new(u64::MAX),
            max_ns: AtomicU64::new(0),
            over_50us: AtomicU64::new(0),
        }
    }

    #[inline(always)]
    fn bucket_index(ns: u64) -> usize {
        if ns < 100_000 {
            (ns / 500) as usize
        } else if ns < 1_000_000 {
            FINE_BUCKETS + ((ns - 100_000) / 10_000) as usize
        } else if ns < 50_000_000 {
            FINE_BUCKETS + MED_BUCKETS + ((ns - 1_000_000) / 1_000_000) as usize
        } else {
            TOTAL_BUCKETS - 1
        }
    }

    fn bucket_upper_us(idx: usize) -> f64 {
        if idx < FINE_BUCKETS {
            ((idx + 1) as f64) * 0.5
        } else if idx < FINE_BUCKETS + MED_BUCKETS {
            100.0 + ((idx - FINE_BUCKETS + 1) as f64) * 10.0
        } else if idx < FINE_BUCKETS + MED_BUCKETS + COARSE_BUCKETS {
            1_000.0 + ((idx - FINE_BUCKETS - MED_BUCKETS + 1) as f64) * 1_000.0
        } else {
            50_000.0
        }
    }

    #[inline(always)]
    pub fn record_ns(&self, ns: u64) {
        let idx = Self::bucket_index(ns);
        self.buckets[idx].fetch_add(1, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_ns.fetch_add(ns, Ordering::Relaxed);
        self.min_ns.fetch_min(ns, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
        if ns > 50_000 {
            self.over_50us.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> CallbackTimingStats {
        let mut counts = [0u64; TOTAL_BUCKETS];
        let mut total = 0u64;
        for (dst, src) in counts.iter_mut().zip(self.buckets.iter()) {
            let c = src.load(Ordering::Relaxed);
            *dst = c;
            total = total.saturating_add(c);
        }
        if total == 0 {
            return CallbackTimingStats::default();
        }
        let min_ns = self.min_ns.load(Ordering::Relaxed);
        let max_ns = self.max_ns.load(Ordering::Relaxed);
        let sum_ns = self.sum_ns.load(Ordering::Relaxed);
        let min_us = if min_ns == u64::MAX {
            0.0
        } else {
            (min_ns as f64) / 1_000.0
        };
        let max_us = (max_ns as f64) / 1_000.0;
        let mean_us = (sum_ns as f64) / ((total as f64) * 1_000.0);

        let percentile = |num: u64, den: u64| -> f64 {
            let target = ((total.saturating_mul(num)).div_ceil(den)).max(1);
            let mut acc = 0u64;
            for (idx, &c) in counts.iter().enumerate() {
                acc = acc.saturating_add(c);
                if acc >= target {
                    return Self::bucket_upper_us(idx).min(max_us).max(min_us);
                }
            }
            max_us
        };

        CallbackTimingStats {
            count: total,
            min_us,
            mean_us,
            p50_us: percentile(50, 100),
            p95_us: percentile(95, 100),
            p99_us: percentile(99, 100),
            max_us,
            over_50us_count: self.over_50us.load(Ordering::Relaxed),
        }
    }

    pub fn format_summary(&self) -> String {
        let s = self.snapshot();
        let mut under_1 = 0u64;
        let mut us_1_5 = 0u64;
        let mut us_5_20 = 0u64;
        let mut us_20_50 = 0u64;
        let mut over_50 = 0u64;
        for (idx, b) in self.buckets.iter().enumerate() {
            let c = b.load(Ordering::Relaxed);
            if c == 0 {
                continue;
            }
            if idx < 2 {
                under_1 += c;
            } else if idx < 10 {
                us_1_5 += c;
            } else if idx < 40 {
                us_5_20 += c;
            } else if idx < 100 {
                us_20_50 += c;
            } else {
                over_50 += c;
            }
        }
        format!(
            "count={} min={:.2}us mean={:.2}us p50={:.2}us p95={:.2}us p99={:.2}us max={:.2}us | buckets: <1us={} 1-5us={} 5-20us={} 20-50us={} >=50us={}",
            s.count,
            s.min_us,
            s.mean_us,
            s.p50_us,
            s.p95_us,
            s.p99_us,
            s.max_us,
            under_1,
            us_1_5,
            us_5_20,
            us_20_50,
            over_50
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchdogConfig {
    pub poll_interval: Duration,

    pub silent_threshold: Duration,

    pub reinstall_cooldown: Duration,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(100),
            silent_threshold: Duration::from_millis(500),
            reinstall_cooldown: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WatchdogDecision {
    pub hook_gap_marker: Option<Marker>,

    pub reinstall_hook: bool,

    pub fallback_move: Option<(i32, i32)>,
}

#[derive(Debug, Clone)]
pub struct WatchdogState {
    silent_threshold_us: u64,
    reinstall_cooldown_us: u64,
    last_cursor_pos: Option<(i32, i32)>,
    last_hook_us: u64,
    in_gap: bool,
    gap_entered_hook_us: u64,
    gap_count: u64,
    reinstall_attempts: u64,
    last_reinstall_us: Option<u64>,
}

impl WatchdogState {
    pub fn new(config: WatchdogConfig, initial_pos: Option<(i32, i32)>, initial_us: u64) -> Self {
        Self {
            silent_threshold_us: config.silent_threshold.as_micros() as u64,
            reinstall_cooldown_us: config.reinstall_cooldown.as_micros() as u64,
            last_cursor_pos: initial_pos,
            last_hook_us: initial_us,
            in_gap: false,
            gap_entered_hook_us: initial_us,
            gap_count: 0,
            reinstall_attempts: 0,
            last_reinstall_us: None,
        }
    }

    pub fn observe_hook_event(&mut self, hook_us: u64, pos: Option<(i32, i32)>) {
        if hook_us > self.last_hook_us {
            self.last_hook_us = hook_us;
        }
        if let Some(p) = pos {
            self.last_cursor_pos = Some(p);
        }
        if self.in_gap && self.last_hook_us > self.gap_entered_hook_us {
            self.in_gap = false;
        }
    }

    pub fn in_gap(&self) -> bool {
        self.in_gap
    }

    pub fn gap_count(&self) -> u64 {
        self.gap_count
    }

    pub fn reinstall_attempts(&self) -> u64 {
        self.reinstall_attempts
    }

    pub fn poll(
        &mut self,
        now_us: u64,
        latest_hook_us: u64,
        current_pos: Option<(i32, i32)>,
    ) -> WatchdogDecision {
        if latest_hook_us > self.last_hook_us {
            self.last_hook_us = latest_hook_us;
            if self.in_gap && self.last_hook_us > self.gap_entered_hook_us {
                self.in_gap = false;
            }
        }

        let Some(cur) = current_pos else {
            return WatchdogDecision::default();
        };

        let Some(prev) = self.last_cursor_pos else {
            self.last_cursor_pos = Some(cur);
            return WatchdogDecision::default();
        };

        if cur == prev {
            return WatchdogDecision::default();
        }
        self.last_cursor_pos = Some(cur);

        let silent_us = now_us.saturating_sub(self.last_hook_us);
        if silent_us <= self.silent_threshold_us {
            return WatchdogDecision::default();
        }

        let mut decision = WatchdogDecision {
            hook_gap_marker: None,
            reinstall_hook: false,
            fallback_move: Some(cur),
        };

        if !self.in_gap {
            self.in_gap = true;
            self.gap_entered_hook_us = self.last_hook_us;
            self.gap_count = self.gap_count.saturating_add(1);
            self.reinstall_attempts = self.reinstall_attempts.saturating_add(1);
            self.last_reinstall_us = Some(now_us);
            decision.reinstall_hook = true;

            let mut metadata = BTreeMap::new();
            metadata.insert(
                "silent_ms".to_string(),
                MarkerValue::Uint(silent_us / 1_000),
            );
            metadata.insert(
                "reinstall_attempt".to_string(),
                MarkerValue::Uint(self.reinstall_attempts),
            );
            metadata.insert("cursor_x".to_string(), MarkerValue::Int(i64::from(cur.0)));
            metadata.insert("cursor_y".to_string(), MarkerValue::Int(i64::from(cur.1)));
            decision.hook_gap_marker = Some(Marker {
                kind: MarkerKind::HookGap,
                metadata,
            });
        } else {
            let cooldown_elapsed = self
                .last_reinstall_us
                .map(|t| now_us.saturating_sub(t) >= self.reinstall_cooldown_us)
                .unwrap_or(true);
            if cooldown_elapsed {
                self.reinstall_attempts = self.reinstall_attempts.saturating_add(1);
                self.last_reinstall_us = Some(now_us);
                decision.reinstall_hook = true;
            }
        }

        decision
    }
}

pub const RAW_INPUT_DEDUP_WINDOW_US: u64 = 25_000;
const MAX_PENDING_RAW_BUTTONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingBackupButton {
    pub t_us: u64,
    pub button: MouseButton,
    pub action: ButtonAction,
}

#[derive(Debug, Clone, Default)]
pub struct ButtonBackupDeduplicator {
    last_hook_button_us: [Option<u64>; 10],
    pending: VecDeque<PendingBackupButton>,
}

impl ButtonBackupDeduplicator {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot_index(button: MouseButton, action: ButtonAction) -> usize {
        (button as usize) * 2 + (action as usize)
    }

    pub fn observe_hook_button(&mut self, t_us: u64, button: MouseButton, action: ButtonAction) {
        let idx = Self::slot_index(button, action);
        self.last_hook_button_us[idx] = Some(t_us);

        if let Some(pos) = self.pending.iter().position(|p| {
            p.button == button
                && p.action == action
                && t_us.abs_diff(p.t_us) <= RAW_INPUT_DEDUP_WINDOW_US
        }) {
            self.pending.remove(pos);
        }
    }

    pub fn observe_raw_input_button(
        &mut self,
        t_us: u64,
        button: MouseButton,
        action: ButtonAction,
        in_hook_gap: bool,
    ) -> Option<PendingBackupButton> {
        let idx = Self::slot_index(button, action);
        if let Some(last_hook) = self.last_hook_button_us[idx] {
            if t_us.abs_diff(last_hook) <= RAW_INPUT_DEDUP_WINDOW_US {
                return None;
            }
        }

        let item = PendingBackupButton {
            t_us,
            button,
            action,
        };
        if in_hook_gap {
            return Some(item);
        }

        if self.pending.len() >= MAX_PENDING_RAW_BUTTONS {
            self.pending.pop_front();
        }
        self.pending.push_back(item);
        None
    }

    pub fn drain_matured(&mut self, now_us: u64, out: &mut Vec<PendingBackupButton>) {
        while let Some(&front) = self.pending.front() {
            if now_us.saturating_sub(front.t_us) >= RAW_INPUT_DEDUP_WINDOW_US {
                out.push(self.pending.pop_front().expect("checked front"));
            } else {
                break;
            }
        }
    }

    pub fn drain_all(&mut self, out: &mut Vec<PendingBackupButton>) {
        while let Some(item) = self.pending.pop_front() {
            out.push(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_ll_mouse_covers_move_all_buttons_and_ignores_wheel() {
        assert_eq!(
            decode_ll_mouse_message(WM_MOUSEMOVE_ID, 0),
            Some(RawEventKind::Move)
        );
        assert_eq!(
            decode_ll_mouse_message(WM_LBUTTONDOWN_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Left,
                action: ButtonAction::Down
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_LBUTTONUP_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Left,
                action: ButtonAction::Up
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_RBUTTONDOWN_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Right,
                action: ButtonAction::Down
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_RBUTTONUP_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Right,
                action: ButtonAction::Up
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_MBUTTONDOWN_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Middle,
                action: ButtonAction::Down
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_MBUTTONUP_ID, 0),
            Some(RawEventKind::Button {
                button: MouseButton::Middle,
                action: ButtonAction::Up
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_XBUTTONDOWN_ID, 1 << 16),
            Some(RawEventKind::Button {
                button: MouseButton::X1,
                action: ButtonAction::Down
            })
        );
        assert_eq!(
            decode_ll_mouse_message(WM_XBUTTONUP_ID, 2 << 16),
            Some(RawEventKind::Button {
                button: MouseButton::X2,
                action: ButtonAction::Up
            })
        );

        assert_eq!(decode_ll_mouse_message(WM_XBUTTONDOWN_ID, 3 << 16), None);
        assert_eq!(decode_ll_mouse_message(0x020A, 120 << 16), None);
        assert_eq!(decode_ll_mouse_message(0x020E, 120 << 16), None);
    }

    #[test]
    fn decode_raw_mouse_buttons_handles_single_combined_and_wheel_flags() {
        let (none, n0) = decode_raw_mouse_buttons(0x0400);
        assert_eq!(n0, 0);
        assert!(none[0].is_none());

        let flags = 0x0001 | 0x0008 | 0x0100;
        let (evts, count) = decode_raw_mouse_buttons(flags);
        assert_eq!(count, 3);
        assert_eq!(evts[0], Some((MouseButton::Left, ButtonAction::Down)));
        assert_eq!(evts[1], Some((MouseButton::Right, ButtonAction::Up)));
        assert_eq!(evts[2], Some((MouseButton::X2, ButtonAction::Down)));
    }

    #[test]
    fn callback_histogram_computes_accurate_percentiles_and_over_budget_count() {
        let hist = CallbackHistogram::new();
        for i in 1..=100u64 {
            hist.record_ns(i * 1_000);
        }
        let s = hist.snapshot();
        assert_eq!(s.count, 100);
        assert!((s.min_us - 1.0).abs() < 0.01);
        assert!((s.max_us - 100.0).abs() < 0.01);
        assert!((s.mean_us - 50.5).abs() < 0.1);
        assert!((s.p50_us - 50.5).abs() <= 0.6);
        assert!((s.p95_us - 95.5).abs() <= 0.6);
        assert!((s.p99_us - 99.5).abs() <= 0.6);
        assert_eq!(s.over_50us_count, 50);
        assert!(hist.format_summary().contains("count=100"));
    }

    #[test]
    fn watchdog_detects_silent_gap_requests_reinstall_and_recovers() {
        let mut wd = WatchdogState::new(WatchdogConfig::default(), Some((100, 100)), 0);

        let d1 = wd.poll(400_000, 0, Some((120, 100)));
        assert!(!wd.in_gap());
        assert!(d1.hook_gap_marker.is_none());
        assert!(!d1.reinstall_hook);
        assert!(d1.fallback_move.is_none());

        let d2 = wd.poll(700_000, 0, Some((120, 100)));
        assert!(!wd.in_gap());
        assert!(d2.hook_gap_marker.is_none());
        assert!(!d2.reinstall_hook);

        let d3 = wd.poll(800_000, 0, Some((250, 300)));
        assert!(wd.in_gap());
        assert_eq!(wd.gap_count(), 1);
        assert_eq!(wd.reinstall_attempts(), 1);
        assert!(d3.reinstall_hook);
        assert_eq!(d3.fallback_move, Some((250, 300)));
        let marker = d3.hook_gap_marker.expect("hook_gap marker expected");
        assert_eq!(marker.kind, MarkerKind::HookGap);
        assert_eq!(
            marker.metadata.get("silent_ms"),
            Some(&MarkerValue::Uint(800))
        );

        let d4 = wd.poll(900_000, 0, Some((260, 310)));
        assert!(wd.in_gap());
        assert!(d4.hook_gap_marker.is_none());
        assert!(!d4.reinstall_hook);
        assert_eq!(d4.fallback_move, Some((260, 310)));

        let d5 = wd.poll(1_350_000, 0, Some((270, 320)));
        assert!(d5.reinstall_hook);
        assert_eq!(wd.reinstall_attempts(), 2);

        wd.observe_hook_event(1_400_000, Some((275, 325)));
        assert!(!wd.in_gap());
    }

    #[test]
    fn raw_input_deduplicator_suppresses_healthy_duplicates_and_promotes_missed_clicks() {
        let mut dedup = ButtonBackupDeduplicator::new();

        dedup.observe_hook_button(100_000, MouseButton::Left, ButtonAction::Down);
        assert_eq!(
            dedup.observe_raw_input_button(105_000, MouseButton::Left, ButtonAction::Down, false),
            None
        );

        assert_eq!(
            dedup.observe_raw_input_button(200_000, MouseButton::Right, ButtonAction::Down, false),
            None
        );
        dedup.observe_hook_button(203_000, MouseButton::Right, ButtonAction::Down);
        let mut matured = Vec::new();
        dedup.drain_matured(300_000, &mut matured);
        assert!(matured.is_empty());

        assert_eq!(
            dedup.observe_raw_input_button(400_000, MouseButton::Left, ButtonAction::Up, false),
            None
        );
        dedup.drain_matured(420_000, &mut matured);
        assert!(matured.is_empty());
        dedup.drain_matured(425_000, &mut matured);
        assert_eq!(
            matured,
            vec![PendingBackupButton {
                t_us: 400_000,
                button: MouseButton::Left,
                action: ButtonAction::Up,
            }]
        );

        let immediate =
            dedup.observe_raw_input_button(500_000, MouseButton::Middle, ButtonAction::Down, true);
        assert_eq!(
            immediate,
            Some(PendingBackupButton {
                t_us: 500_000,
                button: MouseButton::Middle,
                action: ButtonAction::Down,
            })
        );
    }

    #[test]
    fn qpc_delta_helpers_handle_zero_negative_and_long_uptimes() {
        let freq = 10_000_000u64;
        assert_eq!(qpc_delta_to_us(0, freq), 0);
        assert_eq!(qpc_delta_to_us(-100, freq), 0);
        assert_eq!(qpc_delta_to_us(10_000_000, freq), 1_000_000);
        assert_eq!(qpc_delta_to_ns(10, freq), 1_000);
        assert_eq!(
            qpc_delta_to_us(10 * 3600 * 10_000_000, freq),
            36_000_000_000
        );
    }
}
