//! The notification-area icon and its menu, also shown by right-clicking the strip.
use super::{WM_TRAY, app};
use crate::core::normalize::song_key;
use crate::core::presets;
use crate::core::settings::DisplayMode;
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub fn icon() -> HICON {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(inst.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon();
    for (i, c) in "LycRomanise".encode_utf16().enumerate() { d.szTip[i] = c; }
    d
}

pub fn add(hwnd: HWND) { unsafe { let _ = Shell_NotifyIconW(NIM_ADD, &data(hwnd)); } }
pub fn remove(hwnd: HWND) { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd)); } }

pub fn on_tray(hwnd: HWND, lp: LPARAM) {
    match lp.0 as u32 & 0xFFFF {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => super::lyrics_window::open(),
        WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
        _ => {}
    }
}

const SHOW_LYRICS: usize = 1;
pub const LOCK: usize = 2;
pub const HIDE_STRIP: usize = 3;
const NEXT_LINE: usize = 5;
const REFETCH: usize = 7;
const PICK: usize = 16;
const UPDATES: usize = 17;
pub const EARLIER: usize = 8;
pub const LATER: usize = 9;
pub const RESET_TIMING: usize = 10;
const OPEN_SETTINGS: usize = 11;
const OPEN_FOLDER: usize = 12;
const TRANSLATION: usize = 13;
const HIDE_PAUSED: usize = 14;
pub const QUIT: usize = 99;
const DISPLAY_BASE: usize = 100;
const PRESET_BASE: usize = 200;

fn flag(on: bool) -> MENU_ITEM_FLAGS { if on { MF_CHECKED } else { MF_UNCHECKED } }

fn song() -> String {
    app().media.lock().unwrap().track.as_ref().map(|t| song_key(&t.artist, &t.title)).unwrap_or_default()
}

pub fn menu(hwnd: HWND) {
    let s = app().settings.read().unwrap().clone();
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let item = |m: HMENU, f: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let _ = AppendMenuW(m, f, id, PCWSTR(t.as_ptr()));
        };
        item(m, MF_STRING, SHOW_LYRICS, "Show lyrics window");
        item(m, MF_SEPARATOR, 0, "");
        item(m, MF_STRING | flag(s.locked), LOCK, "Lock strip (clicks pass through)");
        item(m, MF_STRING | flag(s.hide_desktop_strip), HIDE_STRIP, "Hide desktop strip");
        item(m, MF_STRING | flag(s.hide_when_paused), HIDE_PAUSED, "Hide strip when paused");
        item(m, MF_STRING | flag(s.show_next_line), NEXT_LINE, "Show next line");
        item(m, MF_STRING | flag(s.show_translation), TRANSLATION, "Show translation");
        if let Ok(d) = CreatePopupMenu() {
            for (i, (mode, name)) in [(DisplayMode::RomanizedOnly, "Romanized only"), (DisplayMode::OriginalAndRomanized, "Original and romanized"), (DisplayMode::OriginalOnly, "Original only")].iter().enumerate() {
                item(d, MF_STRING | flag(s.display == *mode), DISPLAY_BASE + i, name);
            }
            item(m, MF_POPUP, d.0 as usize, "Display");
        }
        if let Ok(p) = CreatePopupMenu() {
            let current = presets::matching(&s).map(|p| p.name);
            for (i, preset) in presets::ALL.iter().enumerate() { item(p, MF_STRING | flag(current == Some(preset.name)), PRESET_BASE + i, preset.name); }
            item(m, MF_POPUP, p.0 as usize, "Look");
        }
        item(m, MF_SEPARATOR, 0, "");
        let offset = s.song_offsets.get(&song()).copied().unwrap_or(0);
        item(m, MF_STRING, EARLIER, "Lyrics 0.25 s earlier");
        item(m, MF_STRING, LATER, "Lyrics 0.25 s later");
        item(m, MF_STRING | if offset == 0 { MF_GRAYED } else { MF_ENABLED }, RESET_TIMING, &format!("Reset timing for this song ({:+.2} s)", offset as f64 / 1000.0));
        item(m, MF_STRING, REFETCH, "Look for lyrics again");
        item(m, MF_STRING, PICK, "Choose lyrics source...");
        item(m, MF_SEPARATOR, 0, "");
        if s.web_enabled { item(m, MF_STRING, WEB, &format!("Open web view ({})", super::web::url())); }
        item(m, MF_STRING, OPEN_SETTINGS, "Settings...");
        item(m, MF_STRING, OPEN_FOLDER, "Open data folder");
        item(m, MF_STRING, UPDATES, "Check for updates");
        item(m, MF_STRING, QUIT, "Quit");
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, Some(0), hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        command(hwnd, id);
    }
}

pub fn run(hwnd: HWND, id: usize) { command(hwnd, id) }

const WEB: usize = 15;

fn command(hwnd: HWND, id: usize) {
    let a = app();
    let mut look_changed = false;
    {
        let mut s = a.settings.write().unwrap();
        match id {
            0 => return,
            SHOW_LYRICS => { drop(s); super::lyrics_window::open(); return; }
            LOCK => { s.locked = !s.locked; let l = s.locked; s.save(); drop(s); super::strip::apply_lock(hwnd, l); return; }
            HIDE_STRIP => s.hide_desktop_strip = !s.hide_desktop_strip,
            HIDE_PAUSED => s.hide_when_paused = !s.hide_when_paused,
            NEXT_LINE => s.show_next_line = !s.show_next_line,
            TRANSLATION => { s.show_translation = !s.show_translation; look_changed = true; }
            EARLIER | LATER | RESET_TIMING => {
                let key = song();
                if key.is_empty() { return; }
                let cur = s.song_offsets.get(&key).copied().unwrap_or(0);
                let next = match id { EARLIER => cur + 250, LATER => cur - 250, _ => 0 };
                if next == 0 { s.song_offsets.remove(&key); } else { s.song_offsets.insert(key, next); }
            }
            REFETCH => { drop(s); a.refetch(); return; }
            PICK => { drop(s); super::picker::open(); return; }
            UPDATES => { drop(s); super::updater::check_in_background(true); return; }
            OPEN_SETTINGS => { drop(s); super::settings_ui::open(); return; }
            WEB => { drop(s); open(&super::web::url()); return; }
            OPEN_FOLDER => { drop(s); open(&crate::core::infra::PATHS.data.to_string_lossy()); return; }
            QUIT => { drop(s); remove(hwnd); unsafe { let _ = DestroyWindow(hwnd); } return; }
            i if (DISPLAY_BASE..DISPLAY_BASE + 3).contains(&i) => {
                s.display = [DisplayMode::RomanizedOnly, DisplayMode::OriginalAndRomanized, DisplayMode::OriginalOnly][i - DISPLAY_BASE];
                look_changed = true;
            }
            i if (PRESET_BASE..PRESET_BASE + presets::ALL.len()).contains(&i) => {
                let p = &presets::ALL[i - PRESET_BASE];
                p.apply(&mut s);
                s.look_preset = p.name.into();
                look_changed = true;
            }
            _ => return,
        }
        s.save();
    }
    if look_changed { a.rebuild_rows(); }
    super::strip::settings_changed();
}

fn open(path: &str) {
    let p: Vec<u16> = path.encode_utf16().chain([0]).collect();
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), None, None, SW_SHOWNORMAL); }
}
