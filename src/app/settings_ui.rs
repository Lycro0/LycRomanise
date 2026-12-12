//! The settings window (Slint), laid out like the C# one: a sidebar of pages and Fluent cards.
//! Every change is applied and saved at once.
use super::app;
use crate::core::presets;
use crate::core::settings::{AppSettings, DisplayMode, LyricsMotion, SourceEntry, StripAlign, StripStyle, ThemeChoice};
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

thread_local! { static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) }; }

const DISPLAYS: [DisplayMode; 3] = [DisplayMode::RomanizedOnly, DisplayMode::OriginalAndRomanized, DisplayMode::OriginalOnly];
const STYLES: [StripStyle; 2] = [StripStyle::Classic, StripStyle::Minimal];
const ALIGNS: [StripAlign; 3] = [StripAlign::Center, StripAlign::Left, StripAlign::Right];
const MOTIONS: [LyricsMotion; 5] = [LyricsMotion::AppleMusic, LyricsMotion::Glow, LyricsMotion::Float, LyricsMotion::Calm, LyricsMotion::Snappy];
const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light];
const LANGUAGES: [&str; 17] = ["en", "es", "pt", "fr", "de", "it", "ja", "ko", "zh-Hans", "zh-Hant", "ru", "tr", "id", "vi", "th", "ar", "hi"];

fn idx<T: PartialEq>(all: &[T], v: &T) -> i32 { all.iter().position(|x| x == v).unwrap_or(0) as i32 }

fn source_rows(s: &AppSettings) -> Vec<SourceRow> {
    let chain = &app().chain;
    s.sources.iter().filter_map(|e| {
        let src = chain.source(&e.key)?;
        Some(SourceRow { key: e.key.clone().into(), name: src.name().into(), detail: src.detail().into(), enabled: e.enabled })
    }).collect()
}

fn colour(hex: &str, fallback: Color) -> Color {
    let c = super::gfx::color(hex);
    if hex.trim().is_empty() { return fallback; }
    Color::from_argb_f32(c.a, c.r, c.g, c.b)
}

fn look_cards(s: &AppSettings) -> Vec<LookCard> {
    let chosen = presets::matching(s).map(|p| p.name);
    presets::ALL.iter().map(|p| {
        let mut t = s.clone();
        p.apply(&mut t);
        let bg = colour(&t.background_color, Color::from_rgb_u8(0, 0, 0));
        let face = if t.background_opacity > 0.05 { bg.with_alpha(t.background_opacity.max(0.6) as f32) } else { Color::from_rgb_u8(0x0E, 0x0E, 0x12) };
        LookCard {
            name: p.name.into(), description: p.description.into(),
            sung: colour(&t.sung_color, Color::from_rgb_u8(255, 255, 255)),
            unsung: colour(&t.unsung_color, Color::from_rgb_u8(255, 255, 255)),
            next: colour(&t.next_line_color, Color::from_rgb_u8(255, 255, 255)),
            face, bold: t.bold, minimal: t.strip_style == StripStyle::Minimal, chosen: chosen == Some(p.name),
        }
    }).collect()
}

/// Windows' app theme, for "Use Windows setting".
fn windows_dark() -> bool {
    use windows::Win32::System::Registry::*;
    let mut v = 1u32;
    let mut n = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), windows::core::w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)) };
    r.is_ok() && v == 0
}

fn song_key() -> Option<String> {
    app().media.lock().unwrap().track.as_ref().map(|t| crate::core::normalize::song_key(&t.artist, &t.title))
}

/// The song card, the sidebar's lyrics bar and the timing page's per-song line.
fn song_info(w: &SettingsWindow, s: &AppSettings) {
    let a = app();
    let track = a.media.lock().unwrap().track.clone();
    let result = a.shown.lock().unwrap().result.as_ref().map(|r| (r.provider.clone(), r.timing, r.instrumental && r.lines.is_empty()));
    let offset = song_key().and_then(|k| s.song_offsets.get(&k).copied()).unwrap_or(0);
    match &track {
        None => {
            w.set_song_title("Nothing playing".into());
            w.set_song_info("Play something in Spotify, Apple Music or another player.".into());
            w.set_lyrics_bar_song("Open the lyrics screen".into());
            w.set_this_song("Nothing playing".into());
        }
        Some(t) => {
            use crate::core::models::Timing;
            let lyrics = match result {
                None => "Lyrics: searching or none found".to_string(),
                Some((_, _, true)) => "Instrumental".into(),
                Some((p, timing, _)) => format!("Lyrics: {p} \u{B7} {}", match timing { Timing::Word => "word synced", Timing::Line => "line synced", Timing::None => "not synced" }),
            };
            let album = if t.album.is_empty() { String::new() } else { format!(" \u{B7} {}", t.album) };
            w.set_song_title(t.title.clone().into());
            w.set_song_info(format!("{}{album}\n{lyrics}", t.artist).into());
            w.set_lyrics_bar_song(format!("{} \u{B7} {}", t.title, t.artist).into());
            w.set_this_song(format!("{} - {}", t.artist, t.title).into());
        }
    }
    w.set_song_offset(format!("Timing for this song: {}{:.2} s", if offset >= 0 { "+" } else { "" }, offset as f64 / 1000.0).into());
    w.set_saved_offsets(s.song_offsets.len() as i32);
}

fn fill(w: &SettingsWindow, s: &AppSettings) {
    w.set_dark(match s.theme { ThemeChoice::Dark => true, ThemeChoice::Light => false, ThemeChoice::System => windows_dark() });
    w.set_version(env!("CARGO_PKG_VERSION").into());
    w.set_looks(ModelRc::new(VecModel::from(look_cards(s))));
    w.set_custom_look(presets::matching(s).is_none());
    w.set_display_index(idx(&DISPLAYS, &s.display));
    w.set_style_index(idx(&STYLES, &s.strip_style));
    w.set_word_lift(s.word_lift as f32);
    w.set_word_glow(s.word_glow);
    w.set_motion_index(idx(&MOTIONS, &s.lyrics_motion));
    w.set_lyrics_font_size(s.lyrics_font_size as f32);
    w.set_lyrics_on_top(s.lyrics_always_on_top);
    w.set_unsung(s.unsung_color.clone().into());
    w.set_sung(s.sung_color.clone().into());
    w.set_next_line(s.next_line_color.clone().into());
    w.set_sub_colour(s.sub_color.clone().into());
    w.set_outline_colour(s.outline_color.clone().into());
    w.set_font_family(s.font_family.clone().into());
    w.set_font_size(s.font_size as f32);
    w.set_bold(s.bold);
    w.set_outline_width(s.outline_width as f32);
    w.set_glow(s.glow);
    w.set_smooth(s.smooth_sweep);
    w.set_theme_index(idx(&THEMES, &s.theme));
    w.set_translation(s.show_translation);
    w.set_language_index(LANGUAGES.iter().position(|l| *l == s.translation_language).unwrap_or(0) as i32);
    w.set_backing(s.show_backing_vocals);
    w.set_next_line_shown(s.show_next_line);
    w.set_title_card(s.show_title_card);
    w.set_sources(ModelRc::new(VecModel::from(source_rows(s))));
    w.set_prefer_word(s.prefer_word_sync);
    w.set_spicy_key(s.spicy_key().unwrap_or_default().into());
    w.set_spicy_status(app().chain.spicy.status().unwrap_or_default().into());
    w.set_imported_folder(s.imported_folder.clone().into());
    w.set_spotify_client_id(s.spotify_client_id.clone().unwrap_or_default().into());
    w.set_redirect_uri(super::spotify::REDIRECT_URI.into());
    w.set_prefetch(s.prefetch_next);
    w.set_locked(s.locked);
    w.set_hide_lock_icon(s.hide_lock_icon);
    w.set_strip_width(s.strip_width as f32);
    w.set_align_index(idx(&ALIGNS, &s.align));
    w.set_hide_paused(s.hide_when_paused);
    w.set_hide_with_lyrics(s.hide_strip_with_lyrics_window);
    w.set_taskbar(s.show_in_taskbar);
    w.set_offset_ms(s.global_offset_ms as f32);
    w.set_web_enabled(s.web_enabled);
    w.set_web_port(s.web_port);
    w.set_web_url(super::web::url().into());
    w.set_hide_strip(s.hide_desktop_strip);
    w.set_now_playing_file(s.now_playing_file);
    w.set_data_folder(crate::core::infra::PATHS.data.to_string_lossy().to_string().into());
    w.set_start_with_windows(s.start_with_windows);
    w.set_only_music_apps(s.only_music_apps);
    w.set_check_updates(s.check_updates);
    w.set_hotkeys(s.global_hotkeys);
    spotify_status(w);
    song_info(w, s);
}

fn read(w: &SettingsWindow, s: &mut AppSettings) {
    let pick = |i: i32, n: usize| (i.max(0) as usize).min(n - 1);
    s.display = DISPLAYS[pick(w.get_display_index(), 3)];
    s.strip_style = STYLES[pick(w.get_style_index(), 2)];
    s.word_lift = w.get_word_lift() as f64;
    s.word_glow = w.get_word_glow();
    s.lyrics_motion = MOTIONS[pick(w.get_motion_index(), 5)];
    s.lyrics_font_size = w.get_lyrics_font_size().round() as f64;
    s.lyrics_always_on_top = w.get_lyrics_on_top();
    s.unsung_color = w.get_unsung().into();
    s.sung_color = w.get_sung().into();
    s.next_line_color = w.get_next_line().into();
    s.sub_color = w.get_sub_colour().into();
    s.outline_color = w.get_outline_colour().into();
    s.font_family = w.get_font_family().into();
    s.font_size = w.get_font_size().round() as f64;
    s.bold = w.get_bold();
    s.outline_width = w.get_outline_width() as f64;
    s.glow = w.get_glow();
    s.smooth_sweep = w.get_smooth();
    s.theme = THEMES[pick(w.get_theme_index(), 3)];
    s.show_translation = w.get_translation();
    s.translation_language = LANGUAGES[pick(w.get_language_index(), LANGUAGES.len())].into();
    s.show_backing_vocals = w.get_backing();
    s.show_next_line = w.get_next_line_shown();
    s.show_title_card = w.get_title_card();
    let rows: Vec<SourceRow> = slint::Model::iter(&w.get_sources()).collect();
    s.sources = rows.iter().map(|r| SourceEntry { key: r.key.to_string(), enabled: r.enabled }).collect();
    s.prefer_word_sync = w.get_prefer_word();
    let id = w.get_spotify_client_id().trim().to_string();
    s.spotify_client_id = (!id.is_empty()).then_some(id);
    s.prefetch_next = w.get_prefetch();
    s.locked = w.get_locked();
    s.hide_lock_icon = w.get_hide_lock_icon();
    s.strip_width = w.get_strip_width().round() as f64;
    s.align = ALIGNS[pick(w.get_align_index(), 3)];
    s.hide_when_paused = w.get_hide_paused();
    s.hide_strip_with_lyrics_window = w.get_hide_with_lyrics();
    s.show_in_taskbar = w.get_taskbar();
    s.global_offset_ms = w.get_offset_ms().round() as i32;
    s.web_enabled = w.get_web_enabled();
    s.web_port = w.get_web_port();
    s.hide_desktop_strip = w.get_hide_strip();
    s.now_playing_file = w.get_now_playing_file();
    s.start_with_windows = w.get_start_with_windows();
    s.only_music_apps = w.get_only_music_apps();
    s.check_updates = w.get_check_updates();
    s.global_hotkeys = w.get_hotkeys();
    s.look_preset = presets::matching(s).map(|p| p.name.to_string()).unwrap_or_default();
}

/// Applies the window's values to the running app.
fn apply(w: &SettingsWindow) {
    let a = app();
    let before = a.settings.read().unwrap().clone();
    let after = {
        let mut s = a.settings.write().unwrap();
        read(w, &mut s);
        s.sanitize();
        s.save();
        s.clone()
    };
    committed(w, &before, &after);
}

/// Pushes a settings change out to the strip, the lyrics window and the rest.
fn committed(w: &SettingsWindow, before: &AppSettings, after: &AppSettings) {
    let a = app();
    if before.display != after.display || before.show_translation != after.show_translation || before.show_backing_vocals != after.show_backing_vocals
        || before.translation_language != after.translation_language { a.rebuild_rows(); }
    if before.start_with_windows != after.start_with_windows { super::system::sync_start_with_windows(); }
    if before.global_hotkeys != after.global_hotkeys { super::system::register_hotkeys(main_hwnd()); }
    if before.locked != after.locked { super::strip::apply_lock(main_hwnd(), after.locked); }
    if before.sources != after.sources || before.prefer_word_sync != after.prefer_word_sync { a.refetch(); }
    if before.theme != after.theme { w.set_dark(match after.theme { ThemeChoice::Dark => true, ThemeChoice::Light => false, ThemeChoice::System => windows_dark() }); }
    w.set_looks(ModelRc::new(VecModel::from(look_cards(after))));
    w.set_custom_look(presets::matching(after).is_none());
    w.set_saved_text(format!("Saved \u{B7} {}", chrono_now()).into());
    super::lyrics_window::settings_changed();
    super::strip::settings_changed();
}

fn chrono_now() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

fn spotify_status(w: &SettingsWindow) {
    let on = super::spotify::logged_in();
    w.set_spotify_logged_in(on);
    let user = super::spotify::USER.lock().unwrap().clone();
    let err = super::spotify::LAST_ERROR.lock().unwrap().clone();
    w.set_spotify_status(match (on, user, err) {
        (true, Some(u), _) => format!("Logged in as {u}"),
        (true, None, _) => "Logged in".into(),
        (false, _, Some(e)) => e,
        _ => "Not logged in".into(),
    }.into());
}

fn main_hwnd() -> windows::Win32::Foundation::HWND { windows::Win32::Foundation::HWND(*app().main_hwnd.lock().unwrap() as *mut _) }

fn open_path(p: &str) {
    use windows::core::{PCWSTR, w};
    let wide: Vec<u16> = p.encode_utf16().chain([0]).collect();
    unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL); }
}

/// The Windows file or folder picker; None when cancelled.
fn pick(folder: bool, title: &str, start: Option<&str>) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folder { let _ = dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS); }
        let _ = dlg.SetTitle(&windows::core::HSTRING::from(title));
        if let Some(start) = start && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&windows::core::HSTRING::from(start), None) { let _ = dlg.SetFolder(&item); }
        dlg.Show(None).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Copies a lyrics file into the imported folder as "Artist - Title", so this song finds it.
fn import_for_song() {
    let Some(t) = app().media.lock().unwrap().track.clone() else { return };
    let Some(src) = pick(false, &format!("Lyrics for {} - {}", t.artist, t.title), None) else { return };
    let folder = app().settings.read().unwrap().imported_folder.clone();
    let safe: String = format!("{} - {}", t.artist, t.title).chars().map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let ext = std::path::Path::new(&src).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "lrc".into());
    let _ = std::fs::create_dir_all(&folder);
    match std::fs::copy(&src, std::path::Path::new(&folder).join(format!("{safe}.{ext}"))) {
        Ok(_) => app().refetch(),
        Err(e) => crate::core::infra::log(&format!("import: {e}")),
    }
}

/// Edits the settings directly (for buttons), then refreshes the window.
fn change(w: &SettingsWindow, f: impl FnOnce(&mut AppSettings)) {
    let a = app();
    let before = a.settings.read().unwrap().clone();
    let after = {
        let mut s = a.settings.write().unwrap();
        f(&mut s);
        s.sanitize();
        s.save();
        s.clone()
    };
    fill(w, &after);
    committed(w, &before, &after);
}

pub fn open() {
    let existing = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.clone_strong()));
    let w = match existing {
        Some(w) => w,
        None => {
            let Ok(w) = SettingsWindow::new() else { crate::core::infra::log("settings window failed to open"); return };
            w.global::<Util>().on_parse_colour(|h| colour(&h, Color::from_argb_u8(0, 0, 0, 0)));
            w.global::<Util>().on_to_hex(|c| if c.alpha() == 255 {
                format!("#{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue()).into()
            } else {
                format!("#{:02X}{:02X}{:02X}{:02X}", c.alpha(), c.red(), c.green(), c.blue()).into()
            });
            let weak = w.as_weak();
            w.on_changed(move || if let Some(w) = weak.upgrade() { apply(&w); });
            let weak = w.as_weak();
            w.on_look_picked(move |i| {
                let Some(w) = weak.upgrade() else { return };
                let Some(p) = presets::ALL.get(i.max(0) as usize) else { return };
                change(&w, |s| { p.apply(s); s.look_preset = p.name.into(); });
                app().rebuild_rows();
            });
            let weak = w.as_weak();
            w.on_move_source(move |i, dir| {
                let Some(w) = weak.upgrade() else { return };
                let mut rows: Vec<SourceRow> = slint::Model::iter(&w.get_sources()).collect();
                let j = i + dir;
                if i < 0 || j < 0 || j as usize >= rows.len() { return; }
                rows.swap(i as usize, j as usize);
                w.set_sources(ModelRc::new(Rc::new(VecModel::from(rows))));
                apply(&w);
            });
            let weak = w.as_weak();
            w.on_restore_sources(move || if let Some(w) = weak.upgrade() { change(&w, |s| s.sources = crate::core::settings::default_sources()); });
            w.on_refetch(|| app().refetch());
            w.on_check_updates_now(|| super::updater::check_in_background(true));
            w.on_open_lyrics(super::lyrics_window::open);
            w.on_open_picker(super::picker::open);
            w.on_import_file(import_for_song);
            w.on_open_folder(|| { let f = app().settings.read().unwrap().imported_folder.clone(); let _ = std::fs::create_dir_all(&f); open_path(&f); });
            w.on_open_data(|| open_path(&crate::core::infra::PATHS.data.to_string_lossy()));
            w.on_open_url(|u| open_path(&u));
            w.on_copy(|t| super::lyrics_window::clipboard(None, &t));
            let weak = w.as_weak();
            w.on_change_folder(move || {
                let Some(w) = weak.upgrade() else { return };
                let cur = app().settings.read().unwrap().imported_folder.clone();
                if let Some(f) = pick(true, "Folder with your lyric files", Some(&cur)) { change(&w, |s| s.imported_folder = f); app().refetch(); }
            });
            let weak = w.as_weak();
            w.on_nudge(move |ms| {
                let Some(w) = weak.upgrade() else { return };
                let id = match ms { 0 => super::tray::RESET_TIMING, m if m > 0 => super::tray::EARLIER, _ => super::tray::LATER };
                super::tray::run(main_hwnd(), id);
                song_info(&w, &app().settings.read().unwrap());
            });
            let weak = w.as_weak();
            w.on_clear_offsets(move || if let Some(w) = weak.upgrade() { change(&w, |s| s.song_offsets.clear()); });
            let weak = w.as_weak();
            w.on_reset_position(move || if let Some(w) = weak.upgrade() { change(&w, |s| { s.left = None; s.top = None; }); });
            let weak = w.as_weak();
            w.on_spotify_logout(move || { super::spotify::logout(); if let Some(w) = weak.upgrade() { spotify_status(&w); } });
            let weak = w.as_weak();
            w.on_spotify_login(move || {
                let Some(w) = weak.upgrade() else { return };
                apply(&w);
                w.set_spotify_status("Waiting for you to log in in your browser\u{2026}".into());
                let weak = w.as_weak();
                std::thread::spawn(move || {
                    let r = super::spotify::login();
                    if let Err(e) = &r { *super::spotify::LAST_ERROR.lock().unwrap() = Some(format!("Login failed: {e}")); }
                    let _ = slint::invoke_from_event_loop(move || if let Some(w) = weak.upgrade() { spotify_status(&w); });
                    if r.is_ok() { app().refetch(); }
                });
            });
            let weak = w.as_weak();
            w.on_save_key(move || {
                let Some(w) = weak.upgrade() else { return };
                let key = w.get_spicy_key().trim().to_string();
                if !key.is_empty() && let Some(problem) = crate::sources::providers::SpicyLyrics::key_problem(&key) {
                    w.set_spicy_status(problem.into());
                    return;
                }
                {
                    let mut s = app().settings.write().unwrap();
                    s.set_spicy_key((!key.is_empty()).then_some(key.as_str()));
                    s.save();
                }
                app().chain.spicy.reset_refusal();
                w.set_spicy_status(if key.is_empty() { "Key removed.".into() } else { "Saved. Spicy Lyrics will be asked first.".into() });
                app().refetch();
            });
            // The song card follows the music while the window is open.
            let weak = w.as_weak();
            let timer = slint::Timer::default();
            timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(1000), move || {
                if let Some(w) = weak.upgrade() && w.window().is_visible() { song_info(&w, &app().settings.read().unwrap()); }
            });
            std::mem::forget(timer);
            WINDOW.with(|c| *c.borrow_mut() = Some(w.clone_strong()));
            w
        }
    };
    fill(&w, &app().settings.read().unwrap());
    let _ = w.show();
}

#[allow(dead_code)]
fn unused(_: SharedString) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_saved_settings_control_round_trips() {
        let w = SettingsWindow::new().expect("settings window");
        w.set_display_index(1);
        w.set_style_index(0);
        w.set_word_lift(3.5);
        w.set_word_glow(false);
        w.set_motion_index(4);
        w.set_lyrics_font_size(54.0);
        w.set_lyrics_on_top(true);
        w.set_unsung("#112233".into());
        w.set_sung("#445566".into());
        w.set_next_line("#778899".into());
        w.set_sub_colour("#AABBCC".into());
        w.set_outline_colour("#010203".into());
        w.set_font_family("Arial".into());
        w.set_font_size(42.0);
        w.set_bold(false);
        w.set_outline_width(2.5);
        w.set_glow(false);
        w.set_smooth(false);
        w.set_theme_index(2);
        w.set_translation(true);
        w.set_language_index(7);
        w.set_backing(false);
        w.set_next_line_shown(false);
        w.set_title_card(false);
        w.set_sources(ModelRc::new(VecModel::from(vec![SourceRow {
            key: "lrclib".into(),
            name: "LRCLIB".into(),
            detail: "test".into(),
            enabled: false,
        }])));
        w.set_prefer_word(false);
        w.set_spotify_client_id(" client-id ".into());
        w.set_prefetch(false);
        w.set_locked(true);
        w.set_hide_lock_icon(true);
        w.set_strip_width(1230.0);
        w.set_align_index(2);
        w.set_hide_paused(true);
        w.set_hide_with_lyrics(true);
        w.set_taskbar(true);
        w.set_offset_ms(750.0);
        w.set_web_enabled(true);
        w.set_web_port(9123);
        w.set_hide_strip(true);
        w.set_now_playing_file(false);
        w.set_start_with_windows(true);
        w.set_only_music_apps(false);
        w.set_check_updates(false);
        w.set_hotkeys(false);

        let mut s = AppSettings::default();
        read(&w, &mut s);

        assert_eq!(s.display, DisplayMode::OriginalAndRomanized);
        assert_eq!(s.strip_style, StripStyle::Classic);
        assert_eq!(s.word_lift, 3.5);
        assert!(!s.word_glow);
        assert_eq!(s.lyrics_motion, LyricsMotion::Snappy);
        assert_eq!(s.lyrics_font_size, 54.0);
        assert!(s.lyrics_always_on_top);
        assert_eq!((&s.unsung_color, &s.sung_color, &s.next_line_color), (&"#112233".into(), &"#445566".into(), &"#778899".into()));
        assert_eq!((&s.sub_color, &s.outline_color), (&"#AABBCC".into(), &"#010203".into()));
        assert_eq!(s.font_family, "Arial");
        assert_eq!(s.font_size, 42.0);
        assert!(!s.bold && !s.glow && !s.smooth_sweep);
        assert_eq!(s.outline_width, 2.5);
        assert_eq!(s.theme, ThemeChoice::Light);
        assert!(s.show_translation);
        assert_eq!(s.translation_language, "ko");
        assert!(!s.show_backing_vocals && !s.show_next_line && !s.show_title_card);
        assert_eq!(s.sources, vec![SourceEntry { key: "lrclib".into(), enabled: false }]);
        assert!(!s.prefer_word_sync);
        assert_eq!(s.spotify_client_id.as_deref(), Some("client-id"));
        assert!(!s.prefetch_next);
        assert!(s.locked && s.hide_lock_icon);
        assert_eq!(s.strip_width, 1230.0);
        assert_eq!(s.align, StripAlign::Right);
        assert!(s.hide_when_paused && s.hide_strip_with_lyrics_window && s.show_in_taskbar);
        assert_eq!(s.global_offset_ms, 750);
        assert!(s.web_enabled && s.hide_desktop_strip);
        assert_eq!(s.web_port, 9123);
        assert!(!s.now_playing_file);
        assert!(s.start_with_windows);
        assert!(!s.only_music_apps && !s.check_updates && !s.global_hotkeys);
    }
}
