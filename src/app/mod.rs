//! The running app: what is playing, the lyrics for it, and the windows that show them.
pub mod gfx;
pub mod lyrics_window;
pub mod media;
pub mod picker;
pub mod settings_ui;
pub mod spotify;
pub mod strip;
pub mod system;
pub mod tray;
pub mod updater;
pub mod web;

use crate::core::infra::log;
use crate::core::models::{LyricLine, LyricsResult, TrackQuery};
use crate::core::normalize::song_key;
use crate::core::settings::{AppSettings, DisplayMode};
use crate::romanize;
use crate::sources::chain::LyricsChain;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_MEDIA: u32 = WM_APP + 1;
pub const WM_LYRICS: u32 = WM_APP + 2;
pub const WM_TRAY: u32 = WM_APP + 3;
pub const WM_OPEN_LYRICS: u32 = WM_APP + 4;
pub const WM_QUIT_APP: u32 = WM_APP + 5;
pub const WM_PICKER: u32 = WM_APP + 6;

pub fn open_url(target: &str) {
    use windows::core::{PCWSTR, w};
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL); }
}

/// One lyric line as the views draw it.
#[derive(Clone, Debug, Default)]
pub struct Row {
    /// The big text with its word timing: romanized when there is a reading and Display asks for it.
    pub main: LyricLine,
    /// The original under it, in "Original and romanized".
    pub sub: Option<LyricLine>,
    pub translation: Option<String>,
    /// Backing vocals, romanized the same way as the main line.
    pub backing: Option<LyricLine>,
}

#[derive(Default)]
pub struct Shown {
    pub key: String,
    pub loading: bool,
    pub result: Option<LyricsResult>,
    pub rows: Vec<Row>,
    /// Bumped whenever rows change, so views rebuild their cached text.
    pub version: u64,
}

impl Shown {
    // Both views retain their own layout. Only copy new data under the lock,
    // then release it before doing layout or calling Direct2D.
    fn change_since<T>(&self, version: u64, metadata: impl FnOnce(&LyricsResult) -> T)
        -> Option<(u64, Vec<Row>, bool, Option<T>)>
    {
        if self.version == version { return None; }
        let rows = if self.loading { Vec::new() } else { self.rows.clone() };
        Some((self.version, rows, self.loading, self.result.as_ref().map(metadata)))
    }
}

#[cfg(test)]
mod view_updates {
    use super::Shown;

    #[test]
    fn each_view_consumes_a_revision_independently() {
        let mut shown = Shown::default();
        let (version, _, _, _) = shown.change_since(u64::MAX, |_| ()).unwrap();
        assert!(shown.change_since(version, |_| ()).is_none());
        shown.loading = true;
        shown.version += 1;
        for _ in 0..2 {
            let (next, rows, loading, _) = shown.change_since(version, |_| ()).unwrap();
            assert!(loading && rows.is_empty());
            assert!(shown.change_since(next, |_| ()).is_none());
        }
    }
}

pub struct App {
    pub settings: Arc<RwLock<AppSettings>>,
    pub chain: Arc<LyricsChain>,
    pub media: media::Shared,
    pub shown: Arc<Mutex<Shown>>,
    pub main_hwnd: Mutex<isize>,
    /// Set by "look again": the next fetch skips the cache.
    pub skip_cache: std::sync::atomic::AtomicBool,
}

static APP: OnceLock<App> = OnceLock::new();

pub fn app() -> &'static App { APP.get().expect("app not started") }

pub fn post(msg: u32) {
    let h = *app().main_hwnd.lock().unwrap();
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as *mut _)), msg, WPARAM(0), LPARAM(0)); } }
}

/// Saves and ends the process at once. Tearing the windows and the UI toolkit down one by one
/// crashed on quit (exception 0x87a), above all with the settings window open during an update.
pub fn exit_now() -> ! {
    if let Some(a) = APP.get() && let Ok(s) = a.settings.read() { s.save(); }
    crate::core::infra::log("quit");
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

pub fn init() -> &'static App {
    let settings = Arc::new(RwLock::new(AppSettings::load()));
    let chain = Arc::new(LyricsChain::new(settings.clone()));
    let s = settings.clone();
    let media = media::start(move || s.read().unwrap().only_music_apps, || post(WM_MEDIA));
    let _ = APP.set(App { settings, chain, media, shown: Arc::default(), main_hwnd: Mutex::new(0), skip_cache: Default::default() });
    app()
}

pub fn build_rows(r: &LyricsResult, display: DisplayMode) -> Vec<Row> {
    let hint = romanize::song_script(&r.lines);
    r.lines.iter().map(|l| {
        let backing = l.backing.as_deref().map(|b| {
            let r = if display == DisplayMode::OriginalOnly { None } else { b.pronunciation.as_deref().cloned().or_else(|| romanize::for_line(b, hint)) };
            r.unwrap_or_else(|| strip_parts(b))
        });
        let roman = if display == DisplayMode::OriginalOnly { None } else { l.pronunciation.as_deref().cloned().or_else(|| romanize::for_line(l, hint)) };
        match roman {
            Some(ro) => Row {
                sub: (display == DisplayMode::OriginalAndRomanized).then(|| strip_parts(l)),
                main: ro,
                translation: l.translation.clone(),
                backing,
            },
            None => Row { main: strip_parts(l), sub: None, translation: l.translation.clone(), backing },
        }
    }).collect()
}

fn strip_parts(l: &LyricLine) -> LyricLine { LyricLine { backing: None, pronunciation: None, ..l.clone() } }

impl App {
    /// The song position the lyrics should follow, with the user's offsets.
    pub fn lyric_time(&self) -> (i64, bool) {
        let (pos, playing, key) = {
            let n = self.media.lock().unwrap();
            (n.position_ms(), n.playing, n.track.as_ref().map(|t| song_key(&t.artist, &t.title)).unwrap_or_default())
        };
        let s = self.settings.read().unwrap();
        (pos + s.global_offset_ms as i64 + s.song_offsets.get(&key).copied().unwrap_or(0) as i64, playing)
    }

    /// Runs on the UI thread when the media watcher reports a change.
    pub fn media_changed(&'static self) {
        let track = self.media.lock().unwrap().track.clone();
        let key = track.as_ref().map(|t| song_key(&t.artist, &t.title)).unwrap_or_default();
        {
            let mut sh = self.shown.lock().unwrap();
            if sh.key == key { return; }
            *sh = Shown { key: key.clone(), loading: track.is_some(), version: sh.version + 1, ..Default::default() };
        }
        let Some(t) = track else { post(WM_LYRICS); return };
        post(WM_LYRICS);
        std::thread::spawn(move || {
            // Players report the length a moment after the title; give it a beat so the duration checks work.
            let mut t = t;
            for _ in 0..6 {
                if t.seconds > 0 { break; }
                std::thread::sleep(std::time::Duration::from_millis(250));
                match self.media.lock().unwrap().track.clone() { Some(n) if n.title == t.title => t = n, _ => return }
            }
            let mut q = TrackQuery { title: t.title.clone(), artist: t.artist.clone(), album: t.album.clone(), seconds: t.seconds, ..Default::default() };
            let spot = spotify::enrich(&mut q);
            // The player gave no art: use Spotify's.
            if let Some(img) = spot.as_ref().and_then(|s| s.image.clone()) && self.media.lock().unwrap().cover.is_none() {
                if let Ok(resp) = ureq::get(&img).call() && let Ok(bytes) = resp.into_body().read_to_vec() {
                    let mut n = self.media.lock().unwrap();
                    n.cover = Some(Arc::new(bytes));
                    n.cover_version += 1;
                }
            }
            let fresh = self.skip_cache.swap(false, std::sync::atomic::Ordering::Relaxed);
            let found = self.chain.fetch(q.clone(), !fresh);
            let display = self.settings.read().unwrap().display;
            let rows = found.as_ref().map(|r| build_rows(r, display)).unwrap_or_default();
            log(&format!("lyrics: {} -> {}", key, found.as_ref().map(|r| r.provider.as_str()).unwrap_or("none")));
            let mut sh = self.shown.lock().unwrap();
            if sh.key != key { return; }
            sh.loading = false;
            sh.result = found;
            sh.rows = rows;
            sh.version += 1;
            drop(sh);
            post(WM_LYRICS);
            self.prefetch_next(q.spotify_id.clone());
        });
    }

    /// Fetches the next song in the Spotify queue ahead of time, so its lyrics show at once.
    fn prefetch_next(&self, current: Option<String>) {
        if !self.settings.read().unwrap().prefetch_next || !spotify::logged_in() { return; }
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let Some(next) = spotify::queue().into_iter().next() else { return };
        if Some(&next.id) == current.as_ref() { return; }
        log(&format!("prefetch: {} - {}", next.artist, next.title));
        let _ = self.chain.fetch(next.to_query(), true);
    }

    /// Display changed: rebuild the rows from the result already fetched.
    pub fn rebuild_rows(&self) {
        let display = self.settings.read().unwrap().display;
        let mut sh = self.shown.lock().unwrap();
        if let Some(r) = sh.result.clone() { sh.rows = build_rows(&r, display); sh.version += 1; }
    }

    pub fn refetch(&'static self) {
        self.skip_cache.store(true, std::sync::atomic::Ordering::Relaxed);
        self.shown.lock().unwrap().key = "\u{0}".into();
        self.media_changed();
    }
}

/// Which line is current at `t`: the last one started, or the next one once a long gap opens after it.
pub fn current_line(rows: &[Row], t: i64) -> Option<(usize, bool)> {
    if rows.is_empty() { return None; }
    let i = rows.partition_point(|r| r.main.start <= t);
    if i == 0 { return Some((0, true)); }
    let cur = &rows[i - 1].main;
    if i < rows.len() && t > cur.end + 1500 { return Some((i, true)); }
    Some((i - 1, false))
}

/// UTF-16 ranges of each word inside `LyricLine::text()`.
pub fn word_ranges(l: &LyricLine) -> Vec<(u32, u32)> {
    let mut at = 0u32;
    let mut out = Vec::with_capacity(l.words.len());
    for (i, w) in l.words.iter().enumerate() {
        if i > 0 && !w.joined { at += 1; }
        let len = w.text.encode_utf16().count() as u32;
        out.push((at, len));
        at += len;
    }
    out
}
