use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_HOTKEY: &str = "Ctrl+Shift+R";
pub const DEFAULT_COUNTDOWN_SECONDS: u8 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub global_hotkey: String,
    pub countdown_seconds: u8,
    pub recordings_dir: String,
    #[serde(default)]
    pub show_debug_stats: bool,
    #[serde(default)]
    pub first_run_completed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            global_hotkey: DEFAULT_HOTKEY.to_string(),
            countdown_seconds: DEFAULT_COUNTDOWN_SECONDS,
            recordings_dir: default_recordings_dir().to_string_lossy().into_owned(),
            show_debug_stats: false,
            first_run_completed: false,
        }
    }
}

impl AppSettings {
    pub fn sanitize(mut self) -> Result<Self, String> {
        let parsed = parse_hotkey(&self.global_hotkey)?;
        self.global_hotkey = parsed.canonical();
        self.countdown_seconds = match self.countdown_seconds {
            0 | 3 | 5 => self.countdown_seconds,
            other => {
                return Err(format!(
                    "unsupported countdown value {other}s (allowed: 0, 3, 5)"
                ))
            }
        };
        if self.recordings_dir.trim().is_empty() {
            self.recordings_dir = default_recordings_dir().to_string_lossy().into_owned();
        }
        Ok(self)
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw)
            .ok()
            .and_then(|s| s.sanitize().ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create settings dir failed: {e}"))?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize settings failed: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("write temp settings failed: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("commit settings failed: {e}")
        })
    }
}

pub fn default_settings_path() -> PathBuf {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local_app_data)
            .join("Recorder")
            .join("settings.json")
    } else {
        std::env::temp_dir().join("recorder_settings.json")
    }
}

pub fn default_recordings_dir() -> PathBuf {
    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        PathBuf::from(user_profile).join("Videos").join("Recorder")
    } else if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local_app_data)
            .join("Recorder")
            .join("Recordings")
    } else {
        std::env::temp_dir().join("Recorder")
    }
}

pub const MOD_ALT_BIT: u32 = 0x0001;
pub const MOD_CONTROL_BIT: u32 = 0x0002;
pub const MOD_SHIFT_BIT: u32 = 0x0004;
pub const MOD_WIN_BIT: u32 = 0x0008;
pub const MOD_NOREPEAT_BIT: u32 = 0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: u32,
    pub vk: u32,
}

impl HotkeySpec {
    pub fn canonical(self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if (self.modifiers & MOD_CONTROL_BIT) != 0 {
            parts.push("Ctrl".to_string());
        }
        if (self.modifiers & MOD_ALT_BIT) != 0 {
            parts.push("Alt".to_string());
        }
        if (self.modifiers & MOD_SHIFT_BIT) != 0 {
            parts.push("Shift".to_string());
        }
        if (self.modifiers & MOD_WIN_BIT) != 0 {
            parts.push("Win".to_string());
        }
        parts.push(vk_to_name(self.vk));
        parts.join("+")
    }
}

pub fn parse_hotkey(input: &str) -> Result<HotkeySpec, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("hotkey cannot be empty".to_string());
    }

    let mut modifiers = 0u32;
    let mut key: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err(format!("invalid hotkey syntax: '{input}'"));
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL_BIT,
            "alt" => modifiers |= MOD_ALT_BIT,
            "shift" => modifiers |= MOD_SHIFT_BIT,
            "win" | "super" | "meta" => modifiers |= MOD_WIN_BIT,
            other => {
                if key.is_some() {
                    return Err(format!("hotkey '{input}' specifies more than one key"));
                }
                key = Some(name_to_vk(other)?);
            }
        }
    }

    let vk = key.ok_or_else(|| format!("hotkey '{input}' is missing a main key"))?;
    if modifiers == 0 {
        return Err(
            "global hotkey must include at least one modifier (Ctrl, Alt, Shift, or Win)"
                .to_string(),
        );
    }

    Ok(HotkeySpec { modifiers, vk })
}

fn name_to_vk(name: &str) -> Result<u32, String> {
    if name.len() == 1 {
        let ch = name.as_bytes()[0].to_ascii_uppercase();
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            return Ok(u32::from(ch));
        }
    }
    if let Some(rest) = name.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Ok(0x70 + (n - 1));
            }
        }
    }
    match name {
        "space" => Ok(0x20),
        _ => Err(format!(
            "unsupported hotkey key '{name}' (use A-Z, 0-9, F1-F12, or Space)"
        )),
    }
}

fn vk_to_name(vk: u32) -> String {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }
    if (0x70..=0x7B).contains(&vk) {
        return format!("F{}", vk - 0x70 + 1);
    }
    if vk == 0x20 {
        return "Space".to_string();
    }
    format!("0x{vk:02X}")
}

pub struct GlobalHotkeyManager {
    #[cfg(target_os = "windows")]
    inner: win_impl::WinHotkeyHandle,
}

impl GlobalHotkeyManager {
    pub fn start<F>(initial: HotkeySpec, on_trigger: F) -> Result<Self, String>
    where
        F: Fn() + Send + 'static,
    {
        #[cfg(target_os = "windows")]
        {
            Ok(Self {
                inner: win_impl::WinHotkeyHandle::start(initial, on_trigger)?,
            })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (initial, on_trigger);
            Ok(Self {})
        }
    }

    pub fn rebind(&self, spec: HotkeySpec) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            self.inner.rebind(spec)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = spec;
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::{HotkeySpec, MOD_NOREPEAT_BIT};
    use std::sync::mpsc;
    use std::sync::Mutex;
    use std::thread::{self, JoinHandle};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY, WM_QUIT,
    };

    const HOTKEY_ID: i32 = 0x5245;
    const WM_REBIND_HOTKEY: u32 = WM_APP + 1;

    struct RebindCommand {
        spec: HotkeySpec,
        reply: mpsc::Sender<Result<(), String>>,
    }

    pub struct WinHotkeyHandle {
        thread_id: u32,
        rebind_slot: std::sync::Arc<Mutex<Option<RebindCommand>>>,
        join: Option<JoinHandle<()>>,
    }

    impl WinHotkeyHandle {
        pub fn start<F>(initial: HotkeySpec, on_trigger: F) -> Result<Self, String>
        where
            F: Fn() + Send + 'static,
        {
            let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
            let rebind_slot: std::sync::Arc<Mutex<Option<RebindCommand>>> =
                std::sync::Arc::new(Mutex::new(None));
            let rebind_clone = std::sync::Arc::clone(&rebind_slot);

            let join = thread::Builder::new()
                .name("recorder-hotkey".to_string())
                .spawn(move || {
                    let tid = unsafe { GetCurrentThreadId() };

                    let mut msg = MSG::default();
                    unsafe {
                        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    }

                    let mut registered = false;
                    let init_res = register_spec(initial);
                    match init_res {
                        Ok(()) => {
                            registered = true;
                            let _ = ready_tx.send(Ok(tid));
                        }
                        Err(err) => {
                            let _ = ready_tx.send(Err(err));
                        }
                    }

                    let mut current = initial;
                    loop {
                        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                        if ret.0 <= 0 {
                            break;
                        }
                        match msg.message {
                            WM_HOTKEY if msg.wParam.0 as i32 == HOTKEY_ID => {
                                on_trigger();
                            }
                            WM_REBIND_HOTKEY => {
                                let cmd = rebind_clone.lock().ok().and_then(|mut g| g.take());
                                if let Some(cmd) = cmd {
                                    if registered {
                                        unsafe {
                                            let _ = UnregisterHotKey(None, HOTKEY_ID);
                                        }
                                        registered = false;
                                    }
                                    match register_spec(cmd.spec) {
                                        Ok(()) => {
                                            current = cmd.spec;
                                            registered = true;
                                            let _ = cmd.reply.send(Ok(()));
                                        }
                                        Err(err) => {
                                            if register_spec(current).is_ok() {
                                                registered = true;
                                            }
                                            let _ = cmd.reply.send(Err(err));
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }

                    if registered {
                        unsafe {
                            let _ = UnregisterHotKey(None, HOTKEY_ID);
                        }
                    }
                })
                .map_err(|e| format!("failed to spawn hotkey thread: {e}"))?;

            let thread_id = match ready_rx.recv() {
                Ok(Ok(tid)) => tid,
                Ok(Err(err)) => {
                    return Err(err);
                }
                Err(_) => return Err("hotkey thread exited unexpectedly".to_string()),
            };

            Ok(Self {
                thread_id,
                rebind_slot,
                join: Some(join),
            })
        }

        pub fn rebind(&self, spec: HotkeySpec) -> Result<(), String> {
            let (tx, rx) = mpsc::channel();
            {
                let mut slot = self
                    .rebind_slot
                    .lock()
                    .map_err(|_| "hotkey lock poisoned".to_string())?;
                *slot = Some(RebindCommand { spec, reply: tx });
            }
            unsafe {
                PostThreadMessageW(self.thread_id, WM_REBIND_HOTKEY, WPARAM(0), LPARAM(0))
                    .map_err(|e| format!("PostThreadMessageW(rebind) failed: {e}"))?;
            }
            rx.recv()
                .map_err(|_| "hotkey thread did not answer rebind".to_string())?
        }
    }

    impl Drop for WinHotkeyHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    fn register_spec(spec: HotkeySpec) -> Result<(), String> {
        let mods = HOT_KEY_MODIFIERS(spec.modifiers | MOD_NOREPEAT_BIT);
        unsafe { RegisterHotKey(None, HOTKEY_ID, mods, spec.vk) }.map_err(|e| {
            format!(
                "failed to register global hotkey '{}': {e} (may already be in use)",
                spec.canonical()
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hotkey_accepts_modifiers_letters_digits_function_keys_and_canonicalizes() {
        let spec = parse_hotkey("shift + ctrl + r").expect("parse Ctrl+Shift+R");
        assert_eq!(spec.modifiers, MOD_CONTROL_BIT | MOD_SHIFT_BIT);
        assert_eq!(spec.vk, u32::from(b'R'));
        assert_eq!(spec.canonical(), "Ctrl+Shift+R");

        let f9 = parse_hotkey("Alt+F9").expect("parse Alt+F9");
        assert_eq!(f9.modifiers, MOD_ALT_BIT);
        assert_eq!(f9.vk, 0x78);
        assert_eq!(f9.canonical(), "Alt+F9");

        let space = parse_hotkey("Ctrl+Alt+Space").expect("parse Space");
        assert_eq!(space.vk, 0x20);
        assert_eq!(space.canonical(), "Ctrl+Alt+Space");
    }

    #[test]
    fn parse_hotkey_rejects_unmodified_empty_or_invalid_specs() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("R").is_err());
        assert!(parse_hotkey("Ctrl+").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
        assert!(parse_hotkey("Ctrl+F13").is_err());
    }

    #[test]
    fn settings_round_trip_and_sanitize() {
        let tmp = std::env::temp_dir().join(format!(
            "recorder_settings_test_{}.json",
            std::process::id()
        ));
        let settings = AppSettings {
            global_hotkey: "shift+ctrl+f10".to_string(),
            countdown_seconds: 3,
            recordings_dir: tmp.parent().unwrap().to_string_lossy().into_owned(),
            show_debug_stats: true,
            first_run_completed: true,
        }
        .sanitize()
        .expect("sanitize settings");
        assert_eq!(settings.global_hotkey, "Ctrl+Shift+F10");

        settings.save(&tmp).expect("save settings");
        let loaded = AppSettings::load(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded, settings);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn global_hotkey_manager_starts_rebinds_and_stops_cleanly() {
        let initial = parse_hotkey("Ctrl+Alt+Shift+F11").expect("initial hotkey");
        let manager = GlobalHotkeyManager::start(initial, || {});
        if let Ok(mgr) = manager {
            let next = parse_hotkey("Ctrl+Alt+Shift+F12").expect("rebind hotkey");
            mgr.rebind(next).expect("rebind should succeed");
        }
    }
}
