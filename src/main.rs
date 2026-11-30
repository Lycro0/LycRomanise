#![windows_subsystem = "windows"]

use lycromanise::app::{self, gfx::Gfx, strip};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn main() {
    std::panic::set_hook(Box::new(|info| lycromanise::core::infra::log(&format!("crash: {info}"))));
    let open_settings = std::env::args().any(|a| a == "--settings");
    let open_lyrics = std::env::args().any(|a| a == "--lyrics");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // One copy at a time; a second launch just asks the first to show its lyrics window.
        let name = windows::core::HSTRING::from(format!("LycRomanise.v3.single{}", std::env::var("LYC_INSTANCE").unwrap_or_default()));
        let _mutex = CreateMutexW(None, true, &name);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(w!("LycRomaniseStrip"), None) {
                let _ = PostMessageW(Some(h), app::WM_OPEN_LYRICS, WPARAM(open_settings as usize), LPARAM(0));
            }
            return;
        }
        let a = app::init();
        let g = match Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                lycromanise::core::infra::log(&format!("graphics: {e}"));
                let _ = MessageBoxW(None, w!("LycRomanise could not start Direct2D on this PC."), w!("LycRomanise"), MB_ICONERROR);
                return;
            }
        };
        strip::GFX.with(|c| *c.borrow_mut() = Some(g));
        let hwnd: HWND = match strip::GFX.with(|c| strip::create(c.borrow().as_ref().unwrap())) {
            Ok(h) => h,
            Err(e) => { lycromanise::core::infra::log(&format!("strip: {e}")); return; }
        };
        *a.main_hwnd.lock().unwrap() = hwnd.0 as isize;
        app::tray::add(hwnd);
        app::system::register_hotkeys(hwnd);
        app::web::start();
        app::updater::clean_up();
        app::updater::check_in_background(false);
        std::thread::spawn(|| if app::spotify::logged_in() { app::spotify::load_profile(); });
        lycromanise::core::infra::log("started");
        a.media_changed();
        strip::tick();
        if open_lyrics { app::lyrics_window::open(); }
        if open_settings { app::settings_ui::open(); }
        // Slint's event loop also dispatches the strip's and lyrics window's messages, since they share this thread.
        if let Err(e) = slint::run_event_loop_until_quit() { lycromanise::core::infra::log(&format!("event loop: {e}")); }
        app::tray::remove(hwnd);
        a.settings.read().unwrap().save();
    }
}
