#![cfg(target_os = "windows")]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use telemetry_format::{
    read_recovering, ButtonAction, Marker, MarkerKind, MarkerValue, MouseButton, ReadStopReason,
    TelemetryPayload,
};
use telemetry_win::{
    qpc_freq, qpc_now, InputRecorder, InputRecorderConfig, InputRecorderError, WatchdogConfig,
    WinInputRecorder,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
};

static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn temp_telemetry_path(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    p.push(format!(
        "recorder_m2_2_{tag}_{}_{}.bin",
        std::process::id(),
        nanos
    ));
    p
}

fn send_rel_mouse_move(dx: i32, dy: i32) {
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

#[test]
fn lifecycle_markers_raw_input_dedup_and_clean_restart() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let path1 = temp_telemetry_path("lifecycle_1");
    let path2 = temp_telemetry_path("lifecycle_2");

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut rec = WinInputRecorder::new(InputRecorderConfig::new(&path1, freq, t0));
    rec.start().expect("start recorder 1");
    assert!(rec.is_running());

    let mut dup_rec = WinInputRecorder::new(InputRecorderConfig::new(&path2, freq, t0));
    assert!(matches!(
        dup_rec.start(),
        Err(InputRecorderError::AlreadyRunning)
    ));

    rec.post_synthetic_hook_move(320, 240).unwrap();
    rec.post_synthetic_hook_button(320, 240, MouseButton::Left, ButtonAction::Down)
        .unwrap();
    rec.post_synthetic_raw_input_button(MouseButton::Left, ButtonAction::Down)
        .unwrap();
    rec.emit_marker(Marker {
        kind: MarkerKind::Pause,
        metadata: BTreeMap::new(),
    })
    .unwrap();
    rec.emit_marker(Marker {
        kind: MarkerKind::Resume,
        metadata: BTreeMap::new(),
    })
    .unwrap();

    std::thread::sleep(Duration::from_millis(60));
    let stats = rec.stop().expect("stop recorder 1");
    assert!(!rec.is_running());
    assert!(stats.raw_input_active, "RIDEV_INPUTSINK should be active");
    assert_eq!(stats.ring_drops, 0);
    assert_eq!(stats.raw_input_backup_buttons, 0);
    assert_eq!(stats.markers_written, 2);

    let log = read_recovering(BufReader::new(File::open(&path1).unwrap())).unwrap();
    assert_eq!(log.stop_reason, ReadStopReason::Eof);
    assert_eq!(log.header.qpc_freq, freq);
    assert_eq!(log.header.t0_qpc, t0);

    let move_count = log
        .records
        .iter()
        .filter(|r| matches!(r.payload, TelemetryPayload::Move { x: 320, y: 240 }))
        .count();
    let left_down_count = log
        .records
        .iter()
        .filter(|r| {
            matches!(
                r.payload,
                TelemetryPayload::Button {
                    x: 320,
                    y: 240,
                    button: MouseButton::Left,
                    action: ButtonAction::Down
                }
            )
        })
        .count();
    let markers: Vec<MarkerKind> = log
        .records
        .iter()
        .filter_map(|r| match &r.payload {
            TelemetryPayload::Marker(m) => Some(m.kind),
            _ => None,
        })
        .collect();

    assert_eq!(move_count, 1);
    assert_eq!(
        left_down_count, 1,
        "Raw Input duplicate button must be suppressed when WH_MOUSE_LL captured it"
    );
    assert_eq!(markers, vec![MarkerKind::Pause, MarkerKind::Resume]);

    for w in log.records.windows(2) {
        assert!(w[1].t_us >= w[0].t_us, "timestamps must be monotonic");
    }

    let mut rec2 = WinInputRecorder::new(InputRecorderConfig::new(&path2, freq, t0));
    rec2.start().expect("start recorder 2");
    rec2.post_synthetic_hook_move(640, 480).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let stats2 = rec2.stop().expect("stop recorder 2");
    assert!(stats2.move_records_written >= 1);

    let log2 = read_recovering(BufReader::new(File::open(&path2).unwrap())).unwrap();
    assert_eq!(log2.stop_reason, ReadStopReason::Eof);

    let _ = std::fs::remove_file(&path1);
    let _ = std::fs::remove_file(&path2);
}

#[test]
fn watchdog_detects_silent_gap_reinstalls_hook_and_uses_raw_input_backup() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let path = temp_telemetry_path("watchdog");

    let cur_x = Arc::new(AtomicI32::new(100));
    let cur_y = Arc::new(AtomicI32::new(100));
    let px = Arc::clone(&cur_x);
    let py = Arc::clone(&cur_y);

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut cfg = InputRecorderConfig::new(&path, freq, t0);
    cfg.heartbeat_interval = Duration::from_millis(120);
    cfg.watchdog = WatchdogConfig {
        poll_interval: Duration::from_millis(20),
        silent_threshold: Duration::from_millis(80),
        reinstall_cooldown: Duration::from_millis(100),
    };

    let mut rec = WinInputRecorder::new(cfg).with_cursor_pos_provider(Arc::new(move || {
        Some((px.load(Ordering::Relaxed), py.load(Ordering::Relaxed)))
    }));
    rec.start().expect("start watchdog recorder");

    std::thread::sleep(Duration::from_millis(110));
    cur_x.store(250, Ordering::Relaxed);
    cur_y.store(300, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(45));

    cur_x.store(400, Ordering::Relaxed);
    cur_y.store(450, Ordering::Relaxed);
    rec.post_synthetic_raw_input_button(MouseButton::Right, ButtonAction::Down)
        .unwrap();
    rec.post_synthetic_raw_input_button(MouseButton::Right, ButtonAction::Up)
        .unwrap();
    std::thread::sleep(Duration::from_millis(60));

    rec.post_synthetic_hook_move(410, 460).unwrap();
    std::thread::sleep(Duration::from_millis(40));

    let stats = rec.stop().expect("stop watchdog recorder");
    assert_eq!(stats.ring_drops, 0);
    assert!(
        stats.hook_gaps >= 1,
        "expected >= 1 hook_gap, got {}",
        stats.hook_gaps
    );
    assert!(
        stats.hook_reinstall_attempts >= 1,
        "expected >= 1 hook reinstall attempt"
    );
    assert!(
        stats.hook_reinstall_successes >= 1,
        "expected real WH_MOUSE_LL reinstall to succeed on hook thread, got {}",
        stats.hook_reinstall_successes
    );
    assert_eq!(stats.hook_reinstall_failures, 0);
    assert!(stats.watchdog_fallback_moves >= 1);
    assert!(stats.raw_input_backup_buttons >= 2);
    assert!(stats.heartbeats_written >= 1);

    let log = read_recovering(BufReader::new(File::open(&path).unwrap())).unwrap();
    assert_eq!(log.stop_reason, ReadStopReason::Eof);
    assert!(log.last_heartbeat.is_some());

    let hook_gap_markers: Vec<&Marker> = log
        .records
        .iter()
        .filter_map(|r| match &r.payload {
            TelemetryPayload::Marker(m) if m.kind == MarkerKind::HookGap => Some(m),
            _ => None,
        })
        .collect();
    assert!(!hook_gap_markers.is_empty());
    for m in &hook_gap_markers {
        for v in m.metadata.values() {
            assert!(
                !matches!(v, MarkerValue::Text(_)),
                "HookGap marker must not persist arbitrary text: {m:?}"
            );
        }
    }

    assert!(log
        .records
        .iter()
        .any(|r| matches!(r.payload, TelemetryPayload::Move { x: 250, y: 300 })));
    assert!(log.records.iter().any(|r| matches!(
        r.payload,
        TelemetryPayload::Button {
            button: MouseButton::Right,
            action: ButtonAction::Down,
            ..
        }
    )));
    assert!(log.records.iter().any(|r| matches!(
        r.payload,
        TelemetryPayload::Button {
            button: MouseButton::Right,
            action: ButtonAction::Up,
            ..
        }
    )));
    assert!(log
        .records
        .iter()
        .any(|r| matches!(r.payload, TelemetryPayload::Move { x: 410, y: 460 })));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn stress_1khz_under_100pct_cpu_saturation_zero_drops_under_50us_and_1hz_heartbeats() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let path = temp_telemetry_path("stress_1khz");

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut rec = WinInputRecorder::new(InputRecorderConfig::new(&path, freq, t0));
    rec.start().expect("start stress recorder");

    let stop_stress = Arc::new(AtomicBool::new(false));
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut stress_handles = Vec::with_capacity(cores);
    for c in 0..cores {
        let stop_c = Arc::clone(&stop_stress);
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

    let pre = rec.stats().hook_events_captured;
    send_rel_mouse_move(1, 0);
    send_rel_mouse_move(-1, 0);
    std::thread::sleep(Duration::from_millis(40));
    let live_sendinput = rec.stats().hook_events_captured > pre;

    const TOTAL_EVENTS: u64 = 2_200;
    let start = Instant::now();
    for i in 0..TOTAL_EVENTS {
        if live_sendinput {
            let dx = if i % 2 == 0 { 1 } else { -1 };
            send_rel_mouse_move(dx, 0);
        } else if i % 250 == 125 {
            rec.post_synthetic_hook_button(
                (i % 1920) as i32,
                (i % 1080) as i32,
                MouseButton::Left,
                ButtonAction::Down,
            )
            .unwrap();
        } else if i % 250 == 140 {
            rec.post_synthetic_hook_button(
                (i % 1920) as i32,
                (i % 1080) as i32,
                MouseButton::Left,
                ButtonAction::Up,
            )
            .unwrap();
        } else {
            rec.post_synthetic_hook_move((i % 1920) as i32, (i % 1080) as i32)
                .unwrap();
        }
        let target = start + Duration::from_micros((i + 1) * 1_000);
        while Instant::now() < target {
            std::hint::spin_loop();
        }
    }

    std::thread::sleep(Duration::from_millis(80));
    stop_stress.store(true, Ordering::Relaxed);
    for h in stress_handles {
        let _ = h.join();
    }

    let stats = rec.stop().expect("stop stress recorder");
    let hist = rec.format_callback_histogram();
    eprintln!(
        "[M2.2 stress] mode={} cores={} captured={} moves={} buttons={} heartbeats={} drops={} gaps={} | {}",
        if live_sendinput {
            "live_SendInput"
        } else {
            "TIME_CRITICAL_hook_loop"
        },
        cores,
        stats.hook_events_captured,
        stats.move_records_written,
        stats.button_records_written,
        stats.heartbeats_written,
        stats.ring_drops,
        stats.hook_gaps,
        hist
    );

    assert_eq!(stats.ring_drops, 0, "expected 0 SPSC ring drops under load");
    assert_eq!(stats.hook_gaps, 0, "expected 0 hook gaps under load");
    assert!(
        stats.hook_events_captured >= (TOTAL_EVENTS * 95) / 100,
        "expected >=95% of {TOTAL_EVENTS} events, got {}",
        stats.hook_events_captured
    );
    assert!(
        stats.callback_timing.p99_us < 50.0,
        "callback p99 {:.2} us exceeded < 50 us budget ({hist})",
        stats.callback_timing.p99_us
    );
    assert!(
        stats.heartbeats_written >= 2,
        "expected >= 2 1 Hz Heartbeat records in 2.2s run, got {}",
        stats.heartbeats_written
    );

    let log = read_recovering(BufReader::new(File::open(&path).unwrap())).unwrap();
    assert_eq!(log.stop_reason, ReadStopReason::Eof);
    assert!(log.last_heartbeat.is_some());
    assert!(log.records.len() >= stats.hook_events_captured as usize);
    for w in log.records.windows(2) {
        assert!(w[1].t_us >= w[0].t_us, "CTLM timestamps must be monotonic");
    }

    let _ = std::fs::remove_file(&path);
}
