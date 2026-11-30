//! Global hotkeys and starting with Windows.
use super::app;
use crate::core::infra::log;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::core::{HSTRING, w};

/// Ctrl + Alt + key: (id, virtual key).
const KEYS: [(i32, u32); 6] = [(1, 0x4C), (2, 0x4B), (3, 0x48), (4, 0x25), (5, 0x27), (6, 0x20)];

pub fn register_hotkeys(hwnd: HWND) {
    unsafe { for (id, _) in KEYS { let _ = UnregisterHotKey(Some(hwnd), id); } }
    if !app().settings.read().unwrap().global_hotkeys { return; }
    let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    for (id, vk) in KEYS {
        if unsafe { RegisterHotKey(Some(hwnd), id, mods, vk) }.is_err() { log(&format!("hotkey 0x{vk:X} is taken by another app")); }
    }
}

pub fn on_hotkey(hwnd: HWND, id: i32) {
    match id {
        1 => super::lyrics_window::toggle(),
        2 => super::tray::run(hwnd, super::tray::LOCK),
        3 => super::tray::run(hwnd, super::tray::HIDE_STRIP),
        4 => super::tray::run(hwnd, super::tray::EARLIER),
        5 => super::tray::run(hwnd, super::tray::LATER),
        6 => super::media::toggle_play(),
        _ => {}
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: windows::core::PCWSTR = w!("LycRomanise");

/// Matches the Run entry to the setting, pointing at this exe.
pub fn sync_start_with_windows() {
    let on = app().settings.read().unwrap().start_with_windows;
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key).is_err() { return; }
        if on {
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let cmd: Vec<u16> = format!("\"{exe}\"").encode_utf16().chain([0]).collect();
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            let _ = RegSetValueExW(key, VALUE, None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, VALUE);
        }
        let _ = RegCloseKey(key);
    }
    let _ = HSTRING::new();
}
