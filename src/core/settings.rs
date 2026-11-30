use super::infra::{PATHS, log, write_atomic};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayMode { #[default] RomanizedOnly, OriginalAndRomanized, OriginalOnly }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice { System, #[default] Dark, Light }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NowPlayingFormat { ArtistTitle, TitleArtist, #[default] Title }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StripAlign { #[default] Center, Left, Right }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StripStyle { Classic, Modern, #[default] Minimal }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsMotion { #[default] AppleMusic, Glow, Float, Calm, Snappy }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsBackground { #[default] Cover, Black }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SourceEntry { pub key: String, pub enabled: bool }
impl Default for SourceEntry { fn default() -> Self { SourceEntry { key: String::new(), enabled: true } } }

pub const SOURCE_ORDER: [&str; 10] = ["spicy", "bini", "imported", "musixmatch", "unison", "netease", "lrclib", "qq", "kugou", "genius"];

pub fn default_sources() -> Vec<SourceEntry> {
    SOURCE_ORDER.iter().map(|k| SourceEntry { key: k.to_string(), enabled: true }).collect()
}

/// Raised when the default setup changes; existing installs then take the new one once.
pub const CURRENT_DEFAULTS: i32 = 3;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppSettings {
    // Look
    pub strip_style: StripStyle,
    pub word_lift: f64,
    pub word_glow: bool,
    pub look_preset: String,
    pub lyrics_motion: LyricsMotion,
    pub lyrics_background: LyricsBackground,
    pub lyrics_auto_hide_tools: bool,
    pub lyrics_panel_hidden: bool,
    pub unsung_color: String,
    pub sung_color: String,
    pub next_line_color: String,
    pub outline_color: String,
    pub sub_color: String,
    pub background_color: String,
    /// 0 is a see-through strip with only the text showing.
    pub background_opacity: f64,
    pub corner_radius: f64,
    pub font_family: String,
    pub font_size: f64,
    pub bold: bool,
    pub outline_width: f64,
    pub glow: bool,
    pub display: DisplayMode,
    pub show_translation: bool,
    pub translation_language: String,
    pub show_next_line: bool,
    pub show_backing_vocals: bool,
    pub show_title_card: bool,
    pub smooth_sweep: bool,
    pub theme: ThemeChoice,

    // Window
    pub strip_width: f64,
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub locked: bool,
    pub hide_lock_icon: bool,
    pub show_in_taskbar: bool,
    pub align: StripAlign,
    pub hide_when_paused: bool,

    // Timing
    pub global_offset_ms: i32,
    pub song_offsets: BTreeMap<String, i32>,

    // Sources
    pub sources: Vec<SourceEntry>,
    pub imported_folder: String,
    pub prefer_word_sync: bool,
    pub song_source_override: BTreeMap<String, String>,
    pub spicy_key_protected: Option<String>,

    // Web and OBS
    pub web_enabled: bool,
    pub web_port: i32,
    pub hide_desktop_strip: bool,
    pub hide_strip_with_lyrics_window: bool,
    pub now_playing_file: bool,
    pub now_playing_format: NowPlayingFormat,

    // Spotify
    pub spotify_client_id: Option<String>,
    pub spotify_refresh_protected: Option<String>,
    pub prefetch_next: bool,

    // Full lyrics window
    pub lyrics_font_size: f64,
    pub lyrics_left: Option<f64>,
    pub lyrics_top: Option<f64>,
    pub lyrics_width: f64,
    pub lyrics_height: f64,
    pub lyrics_maximized: bool,
    pub lyrics_always_on_top: bool,

    // General
    pub start_with_windows: bool,
    pub global_hotkeys: bool,
    pub check_updates: bool,
    pub skipped_version: Option<String>,
    pub only_music_apps: bool,

    /// 0 in files written before this existed, so those installs take the default setup once.
    pub defaults_version: i32,

    /// Settings from a newer build, kept so a save does not drop them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            strip_style: StripStyle::Minimal, word_lift: 4.0, word_glow: true, look_preset: "Minimal".into(),
            lyrics_motion: LyricsMotion::AppleMusic, lyrics_background: LyricsBackground::Cover, lyrics_auto_hide_tools: true,
            lyrics_panel_hidden: false, unsung_color: "#B3FFFFFF".into(), sung_color: "#FFFFFF".into(),
            next_line_color: "#80FFFFFF".into(), outline_color: "#000000".into(), sub_color: "#B3FFFFFF".into(),
            background_color: "#1C1C24".into(), background_opacity: 0.0, corner_radius: 22.0,
            font_family: "Segoe UI Variable Display".into(), font_size: 28.0, bold: false, outline_width: 1.5, glow: true,
            display: DisplayMode::RomanizedOnly, show_translation: false, translation_language: "en".into(), show_next_line: true,
            show_backing_vocals: true, show_title_card: true, smooth_sweep: true, theme: ThemeChoice::Dark,
            strip_width: 680.0, left: None, top: None, locked: false, hide_lock_icon: true, show_in_taskbar: false,
            align: StripAlign::Center, hide_when_paused: true, global_offset_ms: 0, song_offsets: BTreeMap::new(),
            sources: default_sources(), imported_folder: PATHS.default_imported().to_string_lossy().into_owned(),
            prefer_word_sync: true, song_source_override: BTreeMap::new(), spicy_key_protected: None,
            web_enabled: true, web_port: 8765, hide_desktop_strip: false, hide_strip_with_lyrics_window: true,
            now_playing_file: true, now_playing_format: NowPlayingFormat::Title,
            spotify_client_id: None, spotify_refresh_protected: None, prefetch_next: true,
            lyrics_font_size: 36.0, lyrics_left: None, lyrics_top: None, lyrics_width: 1180.0, lyrics_height: 760.0,
            lyrics_maximized: false, lyrics_always_on_top: false,
            start_with_windows: true, global_hotkeys: true, check_updates: true, skipped_version: None, only_music_apps: true,
            defaults_version: 0, extra: Map::new(),
        }
    }
}

/// Personal state (positions, lock, per-song choices, logins, keys, folders) is left out on purpose.
const SETUP_SETTINGS: &[&str] = &[
    "StripStyle", "WordLift", "WordGlow", "LookPreset", "LyricsMotion", "LyricsBackground", "LyricsAutoHideTools",
    "UnsungColor", "SungColor", "NextLineColor", "OutlineColor", "SubColor", "BackgroundColor", "BackgroundOpacity",
    "CornerRadius", "FontFamily", "FontSize", "Bold", "OutlineWidth", "Glow", "Display", "ShowTranslation",
    "TranslationLanguage", "ShowNextLine", "ShowBackingVocals", "ShowTitleCard", "SmoothSweep", "Theme", "StripWidth",
    "HideLockIcon", "ShowInTaskbar", "Align", "HideWhenPaused", "PreferWordSync", "WebEnabled", "HideDesktopStrip",
    "HideStripWithLyricsWindow", "NowPlayingFile", "NowPlayingFormat", "PrefetchNext", "StartWithWindows",
    "GlobalHotkeys", "CheckUpdates", "OnlyMusicApps",
];

/// Set when settings.json could not be read at all: this session runs on defaults and must not overwrite it.
static READ_ONLY: AtomicBool = AtomicBool::new(false);

impl AppSettings {
    /// The source is shown only where a source requires it; there is no option for it.
    pub fn show_source_credit(&self) -> bool { false }

    pub fn spotify_refresh_token(&self) -> Option<String> { unprotect(self.spotify_refresh_protected.as_deref()) }
    pub fn set_spotify_refresh_token(&mut self, v: Option<&str>) { self.spotify_refresh_protected = protect(v); }
    pub fn spicy_key(&self) -> Option<String> { unprotect(self.spicy_key_protected.as_deref()) }
    pub fn set_spicy_key(&mut self, v: Option<&str>) { self.spicy_key_protected = protect(v); }

    pub fn load() -> AppSettings {
        let path = PATHS.settings();
        let first = !path.exists();
        let mut text = None;
        if !first {
            // A backup or sync tool can hold the file briefly at logon; wait a little rather than treat it as broken.
            for i in 0.. {
                match std::fs::read_to_string(&path) {
                    Ok(t) => { text = Some(t); break; }
                    Err(e) if i >= 4 => {
                        log(&format!("ERROR settings read: {e}"));
                        READ_ONLY.store(true, Ordering::Relaxed);
                        let mut s = AppSettings::default();
                        s.sanitize();
                        return s;
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(150)),
                }
            }
        }
        READ_ONLY.store(false, Ordering::Relaxed);
        let mut s = match &text {
            None => AppSettings::default(),
            Some(t) => match parse(t) {
                Ok(s) => s,
                Err(e) => {
                    log(&format!("ERROR settings load: {e}"));
                    let stamp = super::infra::now_hms().replace([':', '.'], "");
                    let _ = std::fs::copy(&path, path.with_extension(format!("json.broken-{stamp}")));
                    salvage(t)
                }
            },
        };
        if first { s.import_from_v1(); }
        else if s.defaults_version < CURRENT_DEFAULTS {
            s.apply_current_defaults();
            log(&format!("settings: updated to the v{CURRENT_DEFAULTS} default setup"));
        }
        // Never lowered: an older build writing its own number back would make the newer one reset the look again.
        s.defaults_version = s.defaults_version.max(CURRENT_DEFAULTS);
        s.sanitize();
        if !first { s.save(); }
        s
    }

    pub fn save(&self) {
        if READ_ONLY.load(Ordering::Relaxed) { return; }
        match serde_json::to_string_pretty(self) {
            Ok(text) => if let Err(e) = write_atomic(&PATHS.settings(), &text) { log(&format!("ERROR settings save: {e}")); },
            Err(e) => log(&format!("ERROR settings save: {e}")),
        }
    }

    fn apply_current_defaults(&mut self) {
        let (Ok(Value::Object(defaults)), Ok(Value::Object(mut mine))) =
            (serde_json::to_value(AppSettings::default()), serde_json::to_value(&*self)) else { return };
        for name in SETUP_SETTINGS {
            if let Some(v) = defaults.get(*name) { mine.insert(name.to_string(), v.clone()); }
        }
        if let Ok(s) = serde_json::from_value(Value::Object(mine)) { *self = s; }
    }

    fn import_from_v1(&mut self) {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
        let path = std::path::PathBuf::from(local).join("LycRomanise").join("appearance.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        let Ok(j) = serde_json::from_str::<Value>(&text) else { log("ERROR import v1 settings: unreadable"); return };
        let rgb = |key: &str| -> Option<String> {
            let a = j.get(key)?.as_array()?;
            if a.len() < 3 { return None; }
            let c = |i: usize| a[i].as_f64().unwrap_or(0.0) as i64;
            Some(format!("#{:02X}{:02X}{:02X}", c(0), c(1), c(2)))
        };
        if let Some(c) = rgb("karaoke_unsung_rgb") { self.unsung_color = c; }
        if let Some(c) = rgb("karaoke_sung_rgb") { self.sung_color = c; }
        if let Some(c) = rgb("next_line_rgb") { self.next_line_color = c; }
        if let Some(c) = rgb("outline_rgb") { self.outline_color = c; }
        if let Some(w) = j.get("desktop_width").and_then(Value::as_f64) { self.strip_width = w.max(600.0); }
        if let Some(o) = j.get("lyric_offset_ms").and_then(Value::as_f64) { self.global_offset_ms = o as i32; }
        let flag = |key: &str| j.get(key).and_then(Value::as_bool);
        if let Some(b) = flag("hide_lock_icon") { self.hide_lock_icon = b; }
        if let Some(b) = flag("show_title_card") { self.show_title_card = b; }
        if let Some(b) = flag("mobile_enabled") { self.web_enabled = b; }
        if let Some(p) = j.get("mobile_port").and_then(Value::as_i64) { self.web_port = p as i32; }
        if let Some(b) = flag("hide_desktop_strip") { self.hide_desktop_strip = b; }
        if let Some(b) = flag("show_in_taskbar") { self.show_in_taskbar = b; }
        log("imported settings from LycRomanise 1.x");
    }

    pub fn sanitize(&mut self) {
        // A source added in a later version joins the end of the user's list; unknown ones drop out.
        let mut seen = std::collections::HashSet::new();
        self.sources.retain(|e| SOURCE_ORDER.contains(&e.key.as_str()) && seen.insert(e.key.clone()));
        for key in SOURCE_ORDER {
            if !self.sources.iter().any(|e| e.key == key) { self.sources.push(SourceEntry { key: key.into(), enabled: true }); }
        }
        let ok = |v: f64, fallback: f64| if v.is_finite() { v } else { fallback };
        self.word_lift = ok(self.word_lift, 0.0).clamp(0.0, 20.0);
        // The strip has only the Classic and Minimal layouts now, and no card behind the text.
        if self.strip_style == StripStyle::Modern { self.strip_style = StripStyle::Minimal; }
        self.background_opacity = 0.0;
        self.corner_radius = ok(self.corner_radius, 16.0).clamp(0.0, 60.0);
        self.lyrics_font_size = ok(self.lyrics_font_size, 36.0).clamp(18.0, 110.0);
        self.lyrics_width = ok(self.lyrics_width, 1180.0).clamp(520.0, 10000.0);
        self.lyrics_height = ok(self.lyrics_height, 760.0).clamp(420.0, 10000.0);
        self.font_size = ok(self.font_size, 34.0).clamp(12.0, 120.0);
        self.strip_width = ok(self.strip_width, 900.0).clamp(300.0, 4000.0);
        self.background_opacity = ok(self.background_opacity, 0.0).clamp(0.0, 1.0);
        self.outline_width = ok(self.outline_width, 3.0).clamp(0.0, 10.0);
        self.left = self.left.filter(|v| v.is_finite());
        self.top = self.top.filter(|v| v.is_finite());
        self.global_offset_ms = self.global_offset_ms.clamp(-30000, 30000);
        self.web_port = self.web_port.clamp(1024, 65535);
        if self.imported_folder.trim().is_empty() { self.imported_folder = PATHS.default_imported().to_string_lossy().into_owned(); }
        self.imported_folder = PATHS.from_old(&self.imported_folder);
    }
}

/// Accepts what the C# reader accepted: trailing commas, comments and NaN/Infinity literals.
fn lenient(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let (mut i, mut in_str) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() { out.push(chars[i + 1]); i += 2; continue; }
            if c == '"' { in_str = false; }
            i += 1;
            continue;
        }
        match c {
            '"' => { in_str = true; out.push(c); }
            '/' if chars.get(i + 1) == Some(&'/') => { while i < chars.len() && chars[i] != '\n' { i += 1; } continue; }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') { i += 1; }
                i += 2;
                continue;
            }
            ',' => {
                let mut j = i + 1;
                loop {
                    while j < chars.len() && chars[j].is_whitespace() { j += 1; }
                    if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'/') {
                        while j < chars.len() && chars[j] != '\n' { j += 1; }
                    } else if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'*') {
                        j += 2;
                        while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') { j += 1; }
                        j += 2;
                    } else {
                        break;
                    }
                }
                if !matches!(chars.get(j), Some('}') | Some(']')) { out.push(c); }
            }
            _ => {
                let rest: String = chars[i..chars.len().min(i + 9)].iter().collect();
                if let Some(word) = ["-Infinity", "Infinity", "NaN"].into_iter().find(|w| rest.starts_with(w)) {
                    out.push_str("null");
                    i += word.chars().count();
                    continue;
                }
                out.push(c);
            }
        }
        i += 1;
    }
    out
}

fn parse(text: &str) -> Result<AppSettings, serde_json::Error> {
    let clean = lenient(text.trim_start_matches('\u{FEFF}'));
    let mut v: Value = serde_json::from_str(&clean)?;
    // null for a number (NaN in the old file) falls back to the default instead of failing the whole file.
    if let Value::Object(m) = &mut v {
        let defaults = serde_json::to_value(AppSettings::default()).unwrap_or(Value::Null);
        for (k, val) in m.iter_mut() {
            if val.is_null() && defaults.get(k).is_some_and(Value::is_number) { *val = defaults[k].clone(); }
        }
    }
    serde_json::from_value(v)
}

/// Each setting is tried on its own, so one bad value only resets that setting.
fn salvage(text: &str) -> AppSettings {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&lenient(text.trim_start_matches('\u{FEFF}'))) else {
        return AppSettings::default();
    };
    let mut kept = Map::new();
    for (name, value) in obj {
        let one = Value::Object(Map::from_iter([(name.clone(), value.clone())]));
        if serde_json::from_value::<AppSettings>(one).is_ok() { kept.insert(name, value); }
        else { log(&format!("settings: ignored unreadable value for {name}")); }
    }
    serde_json::from_value(Value::Object(kept)).unwrap_or_default()
}

// ------------------------------------------------------------------ DPAPI
fn protect(v: Option<&str>) -> Option<String> {
    let v = v.map(str::trim).filter(|v| !v.is_empty())?;
    dpapi(v.as_bytes(), true).map(|b| B64.encode(b))
}

fn unprotect(p: Option<&str>) -> Option<String> {
    let bytes = B64.decode(p.filter(|p| !p.is_empty())?).ok()?;
    String::from_utf8(dpapi(&bytes, false)?).ok()
}

fn dpapi(input: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};
    let blob_in = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let r = if encrypt { CryptProtectData(&blob_in, None, None, None, None, 0, &mut out) }
                else { CryptUnprotectData(&blob_in, None, None, None, None, 0, &mut out) };
        r.ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_csharp_settings_file_and_keeps_unknown_keys() {
        let text = r##"{
  "StripStyle": "Classic", "FontSize": 40, "UnsungColor": "#000000", "Display": "OriginalAndRomanized",
  "Sources": [ { "Key": "lrclib", "Enabled": false }, { "Key": "gone" } ],
  "SongOffsets": { "bts|outro": 250 }, "Left": null, "FutureSetting": { "x": 1 },
  "WordLift": NaN, // a comment
}"##;
        let mut s = parse(text).unwrap();
        s.sanitize();
        assert_eq!(s.strip_style, StripStyle::Classic);
        assert_eq!(s.font_size, 40.0);
        assert_eq!(s.display, DisplayMode::OriginalAndRomanized);
        assert_eq!(s.sources[0], SourceEntry { key: "lrclib".into(), enabled: false });
        assert_eq!(s.sources.len(), SOURCE_ORDER.len());
        assert_eq!(s.song_offsets["bts|outro"], 250);
        assert_eq!(s.word_lift, 4.0);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["FutureSetting"]["x"], 1);
        assert_eq!(back["UnsungColor"], "#000000");
    }

    #[test]
    fn one_bad_value_only_resets_that_setting() {
        let s = salvage(r##"{"FontSize": "huge", "SungColor": "#123456"}"##);
        assert_eq!(s.font_size, 28.0);
        assert_eq!(s.sung_color, "#123456");
    }

    #[test]
    fn default_setup_update_keeps_personal_state() {
        let mut s = AppSettings { font_size: 50.0, locked: true, global_offset_ms: 300, ..Default::default() };
        s.apply_current_defaults();
        assert_eq!(s.font_size, 28.0);
        assert!(s.locked);
        assert_eq!(s.global_offset_ms, 300);
    }

    #[test]
    fn secrets_round_trip_through_dpapi() {
        let mut s = AppSettings::default();
        s.set_spicy_key(Some(" key123 "));
        assert_ne!(s.spicy_key_protected.as_deref(), Some("key123"));
        assert_eq!(s.spicy_key().as_deref(), Some("key123"));
        s.set_spicy_key(None);
        assert_eq!(s.spicy_key(), None);
    }

    #[test]
    fn clamps_out_of_range_values() {
        let mut s = AppSettings { font_size: 500.0, web_port: 80, strip_width: f64::NAN, ..Default::default() };
        s.sanitize();
        assert_eq!((s.font_size, s.web_port, s.strip_width), (120.0, 1024, 900.0));
    }

    #[test]
    #[ignore]
    fn reads_the_real_file_without_losing_anything() {
        let path = std::env::var("LYC_SETTINGS").unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let s = parse(&text).unwrap();
        let orig: Value = serde_json::from_str(&lenient(text.trim_start_matches('\u{FEFF}'))).unwrap();
        let back = serde_json::to_value(&s).unwrap();
        let mut differ = Vec::new();
        for (k, v) in orig.as_object().unwrap() { let same = match (back.get(k), v) { (Some(Value::Number(a)), Value::Number(b)) => a.as_f64() == b.as_f64(), (b, v) => b == Some(v) };
            if !same { differ.push(k.clone()); } }
        println!("keys {} differing {:?}", orig.as_object().unwrap().len(), differ);
        assert!(differ.is_empty());
    }
}
