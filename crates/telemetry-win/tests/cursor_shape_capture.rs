#![cfg(target_os = "windows")]

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use telemetry_format::{
    read_recovering, ButtonAction, CursorShapeDef, MouseButton, ReadStopReason, SystemCursorKind,
    TelemetryPayload,
};
use telemetry_win::{
    qpc_freq, qpc_now, query_win32_cursor_state, sha256_hex, CursorBitmap, CursorHandleState,
    CursorShapeTracker, CursorSnapshotProvider, InputRecorder, InputRecorderConfig,
    WinCursorProvider, WinInputRecorder,
};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetCursor, LoadCursorW,
    RegisterClassExW, SendMessageW, SetCursor, HCURSOR, HICON, HTCLIENT, HTRIGHT, HTTOP, IDC_ARROW,
    IDC_HAND, IDC_IBEAM, IDC_SIZENS, IDC_SIZEWE, WINDOW_EX_STYLE, WM_MOUSEMOVE, WM_SETCURSOR,
    WNDCLASSEXW, WS_CHILD, WS_OVERLAPPEDWINDOW,
};

static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn temp_recording_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "recorder_m2_3_{tag}_{}_{}",
        std::process::id(),
        nanos
    ))
}

struct ControlledWinCursorProvider {
    inner: WinCursorProvider,
    current: Mutex<Option<CursorHandleState>>,
}

impl ControlledWinCursorProvider {
    fn new(initial: Option<CursorHandleState>) -> Self {
        Self {
            inner: WinCursorProvider::new(),
            current: Mutex::new(initial),
        }
    }

    fn set(&self, state: Option<CursorHandleState>) {
        *self.current.lock().unwrap() = state;
    }

    fn handle_for(&self, kind: SystemCursorKind) -> usize {
        self.inner
            .standard_handle_for(kind)
            .unwrap_or_else(|| panic!("missing OS shared HCURSOR for {kind:?}"))
            .0 as usize
    }
}

impl CursorSnapshotProvider for ControlledWinCursorProvider {
    fn poll_state(&self) -> Option<CursorHandleState> {
        *self.current.lock().unwrap()
    }

    fn is_shared_system_handle(&self, handle: usize) -> bool {
        self.inner.is_shared_system_handle(handle)
    }

    fn extract_bitmap(&self, handle: usize) -> Option<CursorBitmap> {
        self.inner.extract_bitmap(handle)
    }
}

fn decode_png_dimensions(path: &Path) -> (u32, u32, usize) {
    let file = File::open(path).expect("open cursor png");
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info().expect("decode png header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("png output buffer size")];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    let opaque_pixels = buf[..info.buffer_size()]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 0)
        .count();
    (info.width, info.height, opaque_pixels)
}

#[test]
fn win_input_recorder_records_arrow_ibeam_hand_resize_clicks_without_duplicate_pngs() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let rec_dir = temp_recording_dir("transitions");
    let bin_path = rec_dir.join("telemetry.bin");
    let cursors_dir = rec_dir.join("cursors");

    let provider = Arc::new(ControlledWinCursorProvider::new(None));
    let h_arrow = provider.handle_for(SystemCursorKind::Arrow);
    let h_ibeam = provider.handle_for(SystemCursorKind::Ibeam);
    let h_hand = provider.handle_for(SystemCursorKind::Hand);
    let h_resize_ew = provider.handle_for(SystemCursorKind::ResizeEw);
    let h_resize_ns = provider.handle_for(SystemCursorKind::ResizeNs);

    provider.set(Some(CursorHandleState {
        handle: h_arrow,
        visible: true,
    }));

    let freq = qpc_freq();
    let t0 = qpc_now().max(0) as u64;
    let mut cfg = InputRecorderConfig::new(&bin_path, freq, t0);
    cfg.cursor_poll_interval = Duration::from_millis(5);

    let mut recorder = WinInputRecorder::new(cfg).with_cursor_snapshot_provider(provider.clone());
    recorder.start().expect("start WinInputRecorder");

    let step_click = |handle: usize, visible: bool, x: i32, y: i32| {
        provider.set(Some(CursorHandleState { handle, visible }));
        recorder.post_synthetic_hook_move(x, y).unwrap();
        recorder
            .post_synthetic_hook_button(x, y, MouseButton::Left, ButtonAction::Down)
            .unwrap();
        recorder
            .post_synthetic_hook_button(x, y, MouseButton::Left, ButtonAction::Up)
            .unwrap();
        std::thread::sleep(Duration::from_millis(25));
    };

    std::thread::sleep(Duration::from_millis(25));

    step_click(h_ibeam, true, 420, 220);

    step_click(h_hand, true, 540, 310);

    step_click(h_resize_ew, true, 800, 310);

    step_click(h_resize_ns, true, 540, 600);

    step_click(h_ibeam, true, 430, 225);

    step_click(h_hand, true, 545, 315);

    step_click(h_arrow, true, 120, 120);

    provider.set(Some(CursorHandleState {
        handle: h_ibeam,
        visible: false,
    }));
    std::thread::sleep(Duration::from_millis(25));

    provider.set(Some(CursorHandleState {
        handle: h_ibeam,
        visible: true,
    }));
    std::thread::sleep(Duration::from_millis(25));

    let stats = recorder.stop().expect("stop WinInputRecorder");
    assert_eq!(stats.ring_drops, 0);
    assert_eq!(stats.cursor_shape_defs_written, 5);
    assert_eq!(stats.cursor_shapes_written, 10);

    let log = read_recovering(BufReader::new(File::open(&bin_path).unwrap())).unwrap();
    assert_eq!(log.stop_reason, ReadStopReason::Eof);

    let mut defs_by_id: HashMap<u32, CursorShapeDef> = HashMap::new();
    let mut transitions: Vec<(Option<SystemCursorKind>, bool)> = Vec::new();
    let mut button_count = 0usize;

    for rec in &log.records {
        match &rec.payload {
            TelemetryPayload::CursorShapeDef(def) => {
                assert!(
                    defs_by_id.insert(def.id, def.clone()).is_none(),
                    "duplicate CursorShapeDef for id {}",
                    def.id
                );
            }
            TelemetryPayload::CursorShape { shape_id, visible } => {
                let kind = defs_by_id.get(shape_id).and_then(|d| d.system_kind);
                transitions.push((kind, *visible));
            }
            TelemetryPayload::Button { .. } => button_count += 1,
            _ => {}
        }
    }

    assert_eq!(defs_by_id.len(), 5);
    assert!(
        button_count >= 14,
        "expected 7 click pairs (14 button events), got {button_count}"
    );
    assert_eq!(
        transitions,
        vec![
            (Some(SystemCursorKind::Arrow), true),
            (Some(SystemCursorKind::Ibeam), true),
            (Some(SystemCursorKind::Hand), true),
            (Some(SystemCursorKind::ResizeEw), true),
            (Some(SystemCursorKind::ResizeNs), true),
            (Some(SystemCursorKind::Ibeam), true),
            (Some(SystemCursorKind::Hand), true),
            (Some(SystemCursorKind::Arrow), true),
            (Some(SystemCursorKind::Arrow), false),
            (Some(SystemCursorKind::Ibeam), true),
        ]
    );

    let expected_hashes: BTreeSet<String> = defs_by_id.values().map(|d| d.hash.clone()).collect();
    let disk_entries: Vec<_> = std::fs::read_dir(&cursors_dir)
        .expect("read cursors dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(
        disk_entries.len(),
        expected_hashes.len(),
        "disk PNG count must match unique SHA-256 hash count with zero duplicates or leftover tmp files"
    );
    assert_eq!(stats.cursor_pngs_written as usize, expected_hashes.len());

    for def in defs_by_id.values() {
        let rel = def.png_file.as_deref().expect("png_file present");
        assert_eq!(rel, format!("cursors/{}.png", def.hash));
        let full = rec_dir.join(rel);
        assert!(full.exists(), "missing cursor PNG {}", full.display());
        let bytes = std::fs::read(&full).unwrap();
        assert_eq!(sha256_hex(&bytes), def.hash);
        let (w, h, opaque) = decode_png_dimensions(&full);
        assert_eq!((w, h), (def.w, def.h));
        assert!(
            opaque > 0,
            "PNG for {:?} had zero visible pixels",
            def.system_kind
        );
    }

    let _ = std::fs::remove_dir_all(&rec_dir);
}

unsafe extern "system" fn test_surface_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETCURSOR {
        let hit_test = (lparam.0 & 0xFFFF) as u32;
        if hit_test == HTCLIENT && wparam.0 == hwnd.0 as usize {
            if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
                let _ = SetCursor(Some(arrow));
                return LRESULT(1);
            }
        } else if hit_test == HTRIGHT {
            if let Ok(ew) = LoadCursorW(None, IDC_SIZEWE) {
                let _ = SetCursor(Some(ew));
                return LRESULT(1);
            }
        } else if hit_test == HTTOP {
            if let Ok(ns) = LoadCursorW(None, IDC_SIZENS) {
                let _ = SetCursor(Some(ns));
                return LRESULT(1);
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn link_control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETCURSOR {
        if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
            let _ = SetCursor(Some(hand));
            return LRESULT(1);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[test]
fn win32_window_controls_cursor_transitions_and_copy_icon_dedup() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let rec_dir = temp_recording_dir("win32_controls");
    let cursors_dir = rec_dir.join("cursors");

    let _ = query_win32_cursor_state();

    let provider = WinCursorProvider::new();
    let mut tracker = CursorShapeTracker::new(&cursors_dir);

    let (h_client, h_edit, h_link, h_border_ew, h_border_ns, h_hand_clone) = unsafe {
        let hmodule = GetModuleHandleW(None).expect("GetModuleHandleW");
        let hinstance = HINSTANCE(hmodule.0);

        let host_class = w!("RecorderM23CursorHost");
        let wc_host = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(test_surface_wnd_proc),
            hInstance: hinstance,
            lpszClassName: host_class,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc_host);

        let link_class = w!("RecorderM23CursorLink");
        let wc_link = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(link_control_wnd_proc),
            hInstance: hinstance,
            lpszClassName: link_class,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc_link);

        let host = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            host_class,
            w!("M2.3 Cursor Test Host"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            400,
            300,
            None,
            None,
            Some(hinstance),
            None,
        )
        .expect("create host window");

        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            WS_CHILD,
            10,
            10,
            180,
            28,
            Some(host),
            None,
            Some(hinstance),
            None,
        )
        .expect("create EDIT text field");

        let link = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            link_class,
            w!("Open Docs"),
            WS_CHILD,
            10,
            50,
            120,
            24,
            Some(host),
            None,
            Some(hinstance),
            None,
        )
        .expect("create link child control");

        let trigger = |hwnd: HWND, hit: u32| -> usize {
            let _ = SendMessageW(
                hwnd,
                WM_SETCURSOR,
                Some(WPARAM(hwnd.0 as usize)),
                Some(LPARAM(
                    (hit as usize | ((WM_MOUSEMOVE as usize) << 16)) as isize,
                )),
            );
            GetCursor().0 as usize
        };

        let h_client = trigger(host, HTCLIENT);
        let h_edit = trigger(edit, HTCLIENT);
        let h_link = trigger(link, HTCLIENT);
        let h_border_ew = trigger(host, HTRIGHT);
        let h_border_ns = trigger(host, HTTOP);

        let std_hand = LoadCursorW(None, IDC_HAND).expect("LoadCursorW(IDC_HAND)");
        let cloned_icon = CopyIcon(HICON(std_hand.0)).expect("CopyIcon(IDC_HAND)");

        let _ = DestroyWindow(link);
        let _ = DestroyWindow(edit);
        let _ = DestroyWindow(host);

        (
            h_client,
            h_edit,
            h_link,
            h_border_ew,
            h_border_ns,
            cloned_icon,
        )
    };

    let std_ibeam = unsafe { LoadCursorW(None, IDC_IBEAM).unwrap().0 as usize };
    let std_hand = unsafe { LoadCursorW(None, IDC_HAND).unwrap().0 as usize };
    let std_arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap().0 as usize };
    let std_ew = unsafe { LoadCursorW(None, IDC_SIZEWE).unwrap().0 as usize };
    let std_ns = unsafe { LoadCursorW(None, IDC_SIZENS).unwrap().0 as usize };

    assert_eq!(h_client, std_arrow);
    assert_eq!(h_edit, std_ibeam);
    assert_eq!(h_link, std_hand);
    assert_eq!(h_border_ew, std_ew);
    assert_eq!(h_border_ns, std_ns);

    let c_arrow = tracker
        .observe_state(
            CursorHandleState {
                handle: h_client,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();
    let c_edit = tracker
        .observe_state(
            CursorHandleState {
                handle: h_edit,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();
    let c_link = tracker
        .observe_state(
            CursorHandleState {
                handle: h_link,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();
    let c_ew = tracker
        .observe_state(
            CursorHandleState {
                handle: h_border_ew,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();
    let c_ns = tracker
        .observe_state(
            CursorHandleState {
                handle: h_border_ns,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();

    assert_ne!(h_hand_clone.0 as usize, std_hand);
    let c_link_clone = tracker
        .observe_state(
            CursorHandleState {
                handle: h_hand_clone.0 as usize,
                visible: true,
            },
            &provider,
        )
        .unwrap()
        .unwrap();
    unsafe {
        let _ = DestroyIcon(h_hand_clone);
    }

    assert_eq!(
        c_arrow.shape_def.as_ref().unwrap().system_kind,
        Some(SystemCursorKind::Arrow)
    );
    assert_eq!(
        c_edit.shape_def.as_ref().unwrap().system_kind,
        Some(SystemCursorKind::Ibeam)
    );
    assert_eq!(
        c_link.shape_def.as_ref().unwrap().system_kind,
        Some(SystemCursorKind::Hand)
    );
    assert_eq!(
        c_ew.shape_def.as_ref().unwrap().system_kind,
        Some(SystemCursorKind::ResizeEw)
    );
    assert_eq!(
        c_ns.shape_def.as_ref().unwrap().system_kind,
        Some(SystemCursorKind::ResizeNs)
    );

    assert_eq!(c_link_clone.shape_id, c_link.shape_id);
    assert!(c_link_clone.shape_def.is_none());
    assert!(!c_link_clone.png_written);
    assert_eq!(tracker.unique_shapes_count(), 5);

    let png_files: Vec<_> = std::fs::read_dir(&cursors_dir)
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    assert_eq!(png_files.len(), tracker.unique_pngs_count());

    let _ = std::fs::remove_dir_all(&rec_dir);
    let _ = HCURSOR::default();
}

#[test]
fn bundled_vector_svg_cursor_set_matches_all_system_cursor_kinds() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cursors_assets = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("assets")
        .join("cursors");

    assert!(
        cursors_assets.is_dir(),
        "expected bundled vector cursor directory at {}",
        cursors_assets.display()
    );

    assert_eq!(SystemCursorKind::Unknown.asset_filename(), None);
    assert_eq!(SystemCursorKind::Unknown.vector_hotspot_32(), None);

    let mut expected_files = BTreeSet::new();
    for kind in SystemCursorKind::STANDARD_KINDS {
        let filename = kind
            .asset_filename()
            .expect("standard kind must map to an SVG asset");
        let (hx, hy) = kind
            .vector_hotspot_32()
            .expect("standard kind must define a 32x32 hotspot");
        expected_files.insert(filename.to_string());

        let path = cursors_assets.join(filename);
        let svg = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let trimmed = svg.trim();

        assert!(
            trimmed.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32""#),
            "{filename} must start with canonical 32x32 SVG header"
        );
        assert!(
            trimmed.ends_with("</svg>"),
            "{filename} must end with </svg>"
        );

        let expected_hx = format!(r#"data-hotspot-x="{}""#, hx as i32);
        let expected_hy = format!(r#"data-hotspot-y="{}""#, hy as i32);
        assert!(
            trimmed.contains(&expected_hx) && trimmed.contains(&expected_hy),
            "{filename} missing expected hotspot metadata {expected_hx} {expected_hy}"
        );

        assert!(
            trimmed.contains("<path ")
                || trimmed.contains("<circle ")
                || trimmed.contains("<line "),
            "{filename} must contain vector geometry"
        );
        for forbidden in ["<script", "<filter", "<foreignObject", "javascript:"] {
            assert!(
                !trimmed.to_ascii_lowercase().contains(forbidden),
                "{filename} contains forbidden construct {forbidden}"
            );
        }
    }

    let actual_files: BTreeSet<String> = std::fs::read_dir(&cursors_assets)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        actual_files, expected_files,
        "assets/cursors/ must contain the exact 11 bundled vector SVG cursors"
    );
}
