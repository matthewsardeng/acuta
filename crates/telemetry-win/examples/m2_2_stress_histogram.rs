#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("m2_2_stress_histogram is Windows-only");
}

#[cfg(target_os = "windows")]
fn main() {
    use std::fs::File;
    use std::io::BufReader;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use telemetry_format::{read_recovering, ReadStopReason};
    use telemetry_win::{qpc_freq, qpc_now, InputRecorder, InputRecorderConfig, WinInputRecorder};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };

    let out_path = std::env::temp_dir().join(format!(
        "recorder_m2_2_stress_hist_{}.bin",
        std::process::id()
    ));
    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut rec = WinInputRecorder::new(InputRecorderConfig::new(&out_path, freq, t0));
    rec.start().expect("WinInputRecorder::start");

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

    let send_move = |dx: i32| {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy: 0,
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
    };

    let pre = rec.stats().hook_events_captured;
    send_move(1);
    send_move(-1);
    std::thread::sleep(Duration::from_millis(50));
    let live_sendinput = rec.stats().hook_events_captured > pre;

    const DURATION_SECS: u64 = 5;
    const TARGET_EVENTS: u64 = DURATION_SECS * 1_000;
    let start = Instant::now();
    for i in 0..TARGET_EVENTS {
        if live_sendinput {
            send_move(if i % 2 == 0 { 1 } else { -1 });
        } else {
            rec.post_synthetic_hook_move((i % 1920) as i32, (i % 1080) as i32)
                .expect("post synthetic move");
        }
        let target = start + Duration::from_micros((i + 1) * 1_000);
        while Instant::now() < target {
            std::hint::spin_loop();
        }
    }
    let wall_s = start.elapsed().as_secs_f64();

    std::thread::sleep(Duration::from_millis(100));
    stop_stress.store(true, Ordering::Relaxed);
    for h in stress_handles {
        let _ = h.join();
    }

    let stats = rec.stop().expect("WinInputRecorder::stop");
    let log = read_recovering(BufReader::new(File::open(&out_path).unwrap()))
        .expect("read_recovering telemetry.bin");
    let file_bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&out_path);

    let pass = stats.ring_drops == 0
        && stats.hook_gaps == 0
        && stats.callback_timing.p99_us < 50.0
        && stats.heartbeats_written >= 5
        && log.stop_reason == ReadStopReason::Eof;

    println!("=== M2.2 WinInputRecorder 1 kHz Stress & Timing Histogram ===");
    println!(
        "Mode: {}",
        if live_sendinput {
            "live WH_MOUSE_LL + SendInput (interactive Default desktop)"
        } else {
            "WH_MOUSE_LL + RIDEV_INPUTSINK installed; 1 kHz PostThreadMessageW -> TIME_CRITICAL hook loop (isolated desktop)"
        }
    );
    println!("Stress cores: {cores} (100% synthetic load) | wall={wall_s:.2}s");
    println!(
        "Events: injected={TARGET_EVENTS} ({:.1} Hz) captured={} moves={} heartbeats={} ring_drops={} hook_gaps={} raw_input_active={}",
        (TARGET_EVENTS as f64) / wall_s,
        stats.hook_events_captured,
        stats.move_records_written,
        stats.heartbeats_written,
        stats.ring_drops,
        stats.hook_gaps,
        stats.raw_input_active
    );
    println!("Callback histogram: {}", rec.format_callback_histogram());
    println!(
        "CTLM log: records={} valid_bytes={} file_bytes={} stop_reason={:?}",
        log.records.len(),
        log.valid_bytes,
        file_bytes,
        log.stop_reason
    );
    println!("Result: {}", if pass { "PASS" } else { "FAIL" });
    if !pass {
        std::process::exit(1);
    }
}
