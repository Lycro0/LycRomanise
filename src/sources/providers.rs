use super::formats::{parse_lrc, parse_pieces, parse_plain, parse_ttml};
use super::{LyricsSource, close_length, result, sort_by_start};
use crate::core::infra::{APP_AGENT, BROWSER_AGENT, Json, PATHS, curl_get, get, log, mark_degraded, post_json, url};
use crate::core::karaoke::{bare_text, estimated_lines, pronunciation, static_lines, timing_of, unspaced_script};
use crate::core::models::{CreditLink, LineAlign, LyricLine, LyricWord, LyricsResult, Timing, TrackQuery};
use crate::core::normalize::{clean_title, lead_artist, match_key, same_artist, same_title};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

pub type Shared<T> = Arc<RwLock<T>>;

fn secs(n: i32) -> Option<String> { (n > 0).then(|| n.to_string()) }
fn nonempty(s: &str) -> Option<&str> { (!s.is_empty()).then_some(s) }

// ------------------------------------------------------------------ Spicy Lyrics
/// The Spicy Lyrics API's terms ask for the credit to show (credit_required).
pub struct SpicyLyrics {
    key: Box<dyn Fn() -> Option<String> + Send + Sync>,
    state: Mutex<SpicyState>,
}

#[derive(Default)]
struct SpicyState { wait_until: Option<Instant>, refused_until: Option<Instant>, status: Option<String> }

impl SpicyLyrics {
    pub fn new(key: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        SpicyLyrics { key: Box::new(key), state: Mutex::default() }
    }

    pub fn status(&self) -> Option<String> { self.state.lock().unwrap().status.clone() }

    pub fn reset_refusal(&self) {
        let mut s = self.state.lock().unwrap();
        s.refused_until = None;
        s.status = None;
    }

    pub fn key_problem(key: &str) -> Option<&'static str> {
        if key.starts_with("sl_sk_") { return Some("That is a secret key, which belongs on a server. Paste the publishable one (sl_pk_...)."); }
        if !key.starts_with("sl_pk_") || key.len() < 12 || key.chars().any(|c| !('\x21'..='\x7E').contains(&c)) {
            return Some("That is not a publishable key (sl_pk_...).");
        }
        None
    }

    fn syllable_line(part: &Value, field: &str) -> Option<LyricLine> {
        let mut words = Vec::new();
        let mut runs_on = false;
        for syl in part.dig(&["Syllables"]).items() {
            let Some(text) = syl.dig(&[field]).str_().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) else { continue };
            let start = syl.dig(&["StartTime"]).ms();
            let joined = !words.is_empty() && runs_on;
            words.push(LyricWord { text, start, end: syl.dig(&["EndTime"]).ms().max(start), joined });
            runs_on = syl.dig(&["IsPartOfWord"]).truthy();
        }
        let (first, last) = (words.first()?.start, words.last()?.end);
        let ls = if part.get("StartTime").is_some() { part.dig(&["StartTime"]).ms() } else { first };
        let le = if part.get("EndTime").is_some() { part.dig(&["EndTime"]).ms() } else { last };
        Some(LyricLine { words, start: ls, end: le.max(ls), ..Default::default() })
    }

    pub fn parse(root: &Value) -> Option<LyricsResult> {
        let body = root.dig(&["Body"]);
        if !body.is_object() { return None; }
        let s = |o: &Value, name: &str| o.dig(&[name]).str_();
        let mut lines = Vec::new();
        match s(body, "Type").as_deref() {
            Some("Syllable") => for item in body.dig(&["Content"]).items() {
                let lead = item.dig(&["Lead"]);
                let Some(mut line) = Self::syllable_line(lead, "Text") else { continue };
                line.align = if item.dig(&["OppositeAligned"]).truthy() { LineAlign::Trailing } else { LineAlign::Leading };
                let mut bg_syl = Vec::new();
                let mut spelt = Vec::new();
                let mut translated: Vec<String> = s(lead, "TranslatedText").into_iter().collect();
                for g in item.dig(&["Background"]).items() {
                    bg_syl.extend(g.dig(&["Syllables"]).items().cloned());
                    spelt.extend(s(g, "TransliteratedText"));
                    translated.extend(s(g, "TranslatedText"));
                }
                let bg = json!({ "Syllables": bg_syl });
                line.backing = Self::syllable_line(&bg, "Text").map(Box::new);
                if let Some(b) = &mut line.backing { b.align = line.align; }
                let lead_words = Self::syllable_line(lead, "TransliteratedText").map(|l| l.words);
                line.pronunciation = pronunciation(lead_words, s(lead, "TransliteratedText").as_deref(), &line).map(Box::new);
                if let Some(b) = line.backing.as_mut() {
                    let bg_words = Self::syllable_line(&bg, "TransliteratedText").map(|l| l.words);
                    b.pronunciation = pronunciation(bg_words, Some(&spelt.join(" ")), b).map(Box::new);
                }
                let tr = translated.join(" ");
                if !tr.is_empty() && bare_text(&tr) != bare_text(&line.text()) { line.translation = Some(tr); }
                lines.push(line);
            },
            Some("Line") => {
                let mut kept: Vec<&Value> = body.dig(&["Content"]).items()
                    .filter(|i| s(i, "Text").is_some_and(|t| { let t = t.trim(); !t.is_empty() && t != "♪" }))
                    .collect();
                // Stable: ends come from the next start.
                kept.sort_by_key(|i| i.dig(&["StartTime"]).ms());
                let (mut starts, mut texts) = (Vec::new(), Vec::new());
                for (i, k) in kept.iter().enumerate() {
                    starts.push(k.dig(&["StartTime"]).ms());
                    texts.push(s(k, "Text").unwrap_or_default());
                    let end = k.dig(&["EndTime"]).ms();
                    if end > 0 && kept.get(i + 1).is_some_and(|n| n.dig(&["StartTime"]).ms() > end) { starts.push(end); texts.push(String::new()); }
                }
                lines = estimated_lines(&starts, &texts);
                for (line, k) in lines.iter_mut().zip(&kept) {
                    if k.dig(&["OppositeAligned"]).truthy() { line.align = LineAlign::Trailing; }
                    line.pronunciation = pronunciation(None, s(k, "TransliteratedText").as_deref(), line).map(Box::new);
                    if let Some(tr) = s(k, "TranslatedText").filter(|tr| bare_text(tr) != bare_text(&line.text())) { line.translation = Some(tr); }
                }
            }
            Some("Static") => {
                let rows: Vec<String> = body.dig(&["Lines"]).items().map(|r| s(r, "Text").unwrap_or_default()).collect();
                lines = static_lines(rows.iter().map(String::as_str));
            }
            _ => {}
        }
        if lines.is_empty() { return None; }
        sort_by_start(&mut lines);
        let timing = timing_of(&lines);
        let mut r = LyricsResult { source_key: "spicy".into(), lines, timing, credit_required: true, ..Default::default() };
        let source = s(body, "source");
        r.provider = match source.as_deref() {
            Some("apple_music") => "Apple Music via Spicy Lyrics",
            Some("spotify") => "Spotify via Spicy Lyrics",
            _ => "Spicy Lyrics",
        }.into();
        if source.as_deref() == Some("spicy_lyrics") {
            let people = body.dig(&["UploadAttribution"]);
            let maker = people.dig(&["Maker", "username"]).str_();
            let uploader = people.dig(&["Uploader", "username"]).str_();
            for role in ["Uploader", "Maker"] {
                let (Some(name), Some(link)) = (people.dig(&[role, "username"]).str_(), people.dig(&[role, "url"]).str_()) else { continue };
                if (link.starts_with("http://") || link.starts_with("https://")) && r.credit_links.iter().all(|l| l.url != link) {
                    r.credit_links.push(CreditLink { title: format!("{role}: {name}"), url: link });
                }
            }
            r.provider = match (&maker, &uploader) {
                (Some(m), Some(u)) if m != u => format!("Spicy Lyrics, synced by {m}, uploaded by {u}"),
                (Some(who), _) | (None, Some(who)) => format!("Spicy Lyrics, synced by {who}"),
                _ => r.provider,
            };
        }
        Some(r)
    }
}

impl LyricsSource for SpicyLyrics {
    fn key(&self) -> &'static str { "spicy" }
    fn name(&self) -> &'static str { "Spicy Lyrics" }
    fn detail(&self) -> &'static str { "Community syllable syncs, duets and backing vocals (needs your free key)" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        let Some(key) = (self.key)().filter(|k| !k.is_empty()) else { self.state.lock().unwrap().status = Some("Needs a key".into()); return None };
        let id = q.spotify_id.as_deref().filter(|id| id.len() == 22)?;
        {
            let s = self.state.lock().unwrap();
            let now = Instant::now();
            if s.refused_until.is_some_and(|t| now < t) || s.wait_until.is_some_and(|t| now < t) { mark_degraded(); return None; }
        }
        let auth = format!("Bearer {key}");
        let reply = get(&format!("https://api.spicylyrics.org/v1/lyrics/{id}"),
            &[("Authorization", &auth), ("Accept", "application/json"), ("User-Agent", APP_AGENT)]);
        let mut s = self.state.lock().unwrap();
        if matches!(reply.status, 429 | 503) {
            let wait = reply.retry_after.unwrap_or(60).min(3600);
            s.wait_until = Some(Instant::now() + Duration::from_secs(wait));
            return None;
        }
        if matches!(reply.status, 401 | 403) {
            let j = reply.json();
            let code = j.dig(&["Body", "error"]).str_().or_else(|| j.dig(&["error"]).str_()).unwrap_or_default();
            s.status = Some(match code.as_str() {
                "origin_not_allowed" | "origins_not_configured" => "Key rejected: allow \"No origin header\"",
                "application_paused" => "Key rejected: paused",
                "key_revoked" => "Key rejected: revoked",
                "key_not_found" | "key_malformed" | "malformed_authorization" => "Key rejected: not found",
                _ => "Key rejected",
            }.into());
            s.refused_until = Some(Instant::now() + Duration::from_secs(600));
            mark_degraded();
            log(&format!("spicy: key refused ({} {code})", reply.status));
            return None;
        }
        if reply.status != 200 { return None; }
        s.status = None;
        Self::parse(&reply.json())
    }
}

// ------------------------------------------------------------------ BiniLyrics
pub struct BiniLyrics;

impl BiniLyrics {
    fn from(ttml: &str) -> Option<LyricsResult> { result("bini", "BiniLyrics", parse_ttml(ttml, None), None) }
}

impl LyricsSource for BiniLyrics {
    fn key(&self) -> &'static str { "bini" }
    fn name(&self) -> &'static str { "BiniLyrics" }
    fn detail(&self) -> &'static str { "Apple Music style word sync, duets, backing vocals and romanization" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        if let Some(isrc) = q.isrc.as_deref().filter(|i| !i.is_empty()) {
            let r = get(&format!("https://lrc.red/s/{}.ttml", crate::core::infra::escape(isrc)), &[]);
            if r.ok() && let Some(hit) = Self::from(&r.body) { return Some(hit); }
        }
        if q.title.is_empty() || q.artist.is_empty() { return None; }
        let dur = secs(q.seconds);
        let search = get(&url("https://lyrics-api.binimum.org/", &[
            ("track", Some(&q.title)), ("artist", Some(&q.artist)), ("album", nonempty(&q.album)), ("duration", dur.as_deref()),
        ]), &[]).json();
        let mut best: Option<(&Value, bool, i32)> = None;
        for f in search.dig(&["results"]).items() {
            if f.dig(&["lyricsUrl"]).str_().is_none() { continue; }
            let len = f.dig(&["duration"]).num() as i32;
            let off = if q.seconds > 0 && len > 0 { (len - q.seconds).abs() } else { 0 };
            if off > 4 { continue; }
            let word = f.dig(&["timing_type"]).str_().as_deref() == Some("word");
            if let Some((_, best_word, best_off)) = best && !(word && !best_word) && (best_word != word || off >= best_off) { continue; }
            best = Some((f, word, off));
        }
        let ttml = get(&best?.0.dig(&["lyricsUrl"]).str_()?, &[]);
        if ttml.ok() { Self::from(&ttml.body) } else { None }
    }
}

// ------------------------------------------------------------------ imported files
pub struct Imported { folder: Box<dyn Fn() -> String + Send + Sync> }

pub const IMPORTED_EXTENSIONS: [&str; 3] = ["ttml", "lrc", "txt"];

impl Imported {
    pub fn new(folder: impl Fn() -> String + Send + Sync + 'static) -> Self { Imported { folder: Box::new(folder) } }

    pub fn find(&self, q: &TrackQuery) -> Option<std::path::PathBuf> {
        let folder = std::path::PathBuf::from((self.folder)());
        if !folder.is_dir() { return None; }
        let title = match_key(&clean_title(&q.title));
        let artist = match_key(&lead_artist(&q.artist));
        let mut title_only = None;
        let mut stack = vec![folder];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let path = e.path();
                if path.is_dir() { stack.push(path); continue; }
                let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !IMPORTED_EXTENSIONS.contains(&ext.as_str()) { continue; }
                let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if let Some(dash) = name.find(" - ").filter(|&d| d > 0) {
                    let (a, t) = (match_key(&name[..dash]), match_key(&name[dash + 3..]));
                    let close = |x: &str| !x.is_empty() && (x.contains(&artist) || artist.contains(x));
                    if t == title && close(&a) { return Some(path); }
                    // "Title - Artist" works too.
                    if a == title && close(&t) { return Some(path); }
                } else if match_key(&name) == title && title_only.is_none() {
                    title_only = Some(path);
                }
            }
        }
        title_only
    }

    pub fn load(&self, path: &std::path::Path) -> Option<LyricsResult> {
        let text = std::fs::read_to_string(path).ok()?;
        let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let lines = if ext == "ttml" || text.trim_start().starts_with('<') { parse_ttml(&text, None) }
            else { parse_lrc(&text).or_else(|| Some(parse_plain(&text))) };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        result("imported", &format!("Imported: {name}"), lines, None)
    }
}

impl LyricsSource for Imported {
    fn key(&self) -> &'static str { "imported" }
    fn name(&self) -> &'static str { "Imported lyrics" }
    fn detail(&self) -> &'static str { "Your own .lrc / .ttml / .txt files from the imported lyrics folder" }
    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> { self.load(&self.find(q)?) }
}

// ------------------------------------------------------------------ Musixmatch
/// Uses the mobile app's anonymous token. Also the matcher that finds the Spotify id and ISRC Spicy Lyrics and BiniLyrics need.
pub struct Musixmatch {
    token: Mutex<(Option<String>, Option<Instant>)>,
    macros: Mutex<HashMap<String, (Value, Instant)>>,
}

const MXM_API: &str = "https://apic-appmobile.musixmatch.com/ws/1.1/";
const MXM_HEADERS: [(&str, &str); 4] = [
    ("Accept", "application/json"),
    ("x-mxm-app-version", "10.1.1"),
    ("X-User-Agent", "Musixmatch/2025120901 CFNetwork/3860.300.31 Darwin/25.2.0"),
    ("User-Agent", "Musixmatch/2025120901 CFNetwork/3860.300.31 Darwin/25.2.0"),
];

static MXM_FOOTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\n\*{7}.*$").unwrap());
static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

impl Default for Musixmatch { fn default() -> Self { Self::new() } }

impl Musixmatch {
    pub fn new() -> Self { Musixmatch { token: Mutex::new((None, None)), macros: Mutex::default() } }

    fn token_file() -> std::path::PathBuf { PATHS.data.join("mxm.token") }

    fn call(method: &str, query: &[(&str, Option<&str>)]) -> Value {
        let mut q: Vec<(&str, Option<&str>)> = vec![("format", Some("json")), ("app_id", Some("mac-ios-v2.0"))];
        q.extend_from_slice(query);
        get(&url(&format!("{MXM_API}{method}"), &q), &MXM_HEADERS).json().dig(&["message"]).clone()
    }

    fn get_token(&self, renew: bool) -> Option<String> {
        let mut t = self.token.lock().unwrap();
        if renew { t.0 = None; let _ = std::fs::remove_file(Self::token_file()); }
        if t.0.is_none() { t.0 = std::fs::read_to_string(Self::token_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()); }
        if let Some(tok) = &t.0 { return Some(tok.clone()); }
        if t.1.is_some_and(|at| at.elapsed() < Duration::from_secs(600)) { return None; }
        let msg = Self::call("token.get", &[]);
        match msg.dig(&["body", "user_token"]).str_().filter(|f| f != "UpgradeRequired") {
            Some(fresh) => {
                let _ = std::fs::write(Self::token_file(), &fresh);
                t.0 = Some(fresh.clone());
                Some(fresh)
            }
            None => {
                t.1 = Some(Instant::now());
                log(&format!("musixmatch: token refused ({})", msg.dig(&["header", "status_code"]).str_().unwrap_or_default()));
                None
            }
        }
    }

    /// One macro.subtitles.get runs the matcher and every lyrics lookup.
    fn macro_calls(&self, q: &TrackQuery) -> Option<Value> {
        let cache_key = format!("{}|{}", q.key(), q.seconds);
        if let Some((calls, at)) = self.macros.lock().unwrap().get(&cache_key) && at.elapsed() < Duration::from_secs(7200) {
            return Some(calls.clone());
        }
        for attempt in 0..2 {
            let token = self.get_token(attempt > 0)?;
            let dur = secs(q.seconds);
            let mut query: Vec<(&str, Option<&str>)> = vec![
                ("usertoken", Some(&token)), ("namespace", Some("lyrics_richsynched")), ("subtitle_format", Some("mxm")),
                ("optional_calls", Some("track.richsync")), ("richsync_compact_type", Some("words")),
                ("q_track", Some(&q.title)), ("q_artist", Some(&q.artist)), ("q_album", nonempty(&q.album)), ("q_duration", dur.as_deref()),
            ];
            if let Some(id) = &q.spotify_id { query.push(("track_spotify_id", Some(id))); }
            let msg = Self::call("macro.subtitles.get", &query);
            let status = msg.dig(&["header", "status_code"]).num() as i32;
            if status == 401 && attempt == 0 { continue; }
            let calls = msg.dig(&["body", "macro_calls"]);
            if status != 200 || !calls.is_object() { return None; }
            let mut cache = self.macros.lock().unwrap();
            if cache.len() > 60 { cache.clear(); }
            cache.insert(cache_key, (calls.clone(), Instant::now()));
            return Some(calls.clone());
        }
        None
    }

    pub fn identify(&self, q: &mut TrackQuery) {
        if q.title.is_empty() { return; }
        let Some(calls) = self.macro_calls(q) else { return };
        let track = calls.dig(&["matcher.track.get", "message", "body", "track"]);
        if !track.is_object() { return; }
        let len = track.dig(&["track_length"]).num() as i32;
        // A matcher hit for another recording (a live version, a cover) would mislead the id sources.
        if q.seconds > 0 && len > 0 && (len - q.seconds).abs() > 8 { return; }
        if q.spotify_id.is_none() { q.spotify_id = track.dig(&["track_spotify_id"]).str_(); }
        if q.isrc.is_none() { q.isrc = track.dig(&["track_isrc"]).str_(); }
        q.musixmatch_commontrack = track.dig(&["commontrack_id"]).str_();
        if q.seconds <= 0 { q.seconds = len; }
        if q.album.is_empty() && let Some(album) = track.dig(&["album_name"]).str_() { q.album = album; }
    }

    fn parse(s: Option<String>) -> Option<Value> { serde_json::from_str(&s?).ok() }

    /// [{ts, te, x, l:[{c, o}]}]: o counts from the line start; a space entry ends the word before it.
    fn richsync_line(entry: &Value, start: i64, end: i64) -> Option<LyricLine> {
        let mut words: Vec<LyricWord> = Vec::new();
        let (mut open, mut spaced) = (false, true);
        for part in entry.dig(&["l"]).items() {
            let Some(text) = part.dig(&["c"]).as_str() else { continue };
            let at = start + part.dig(&["o"]).ms();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                if let Some(last) = words.last_mut() { last.end = at.max(last.start); }
                open = false; spaced = true;
                continue;
            }
            if open && let Some(last) = words.last_mut().filter(|_| !unspaced_script(trimmed)) { last.text.push_str(trimmed); continue; }
            if !spaced && let Some(last) = words.last_mut() { last.end = at.max(last.start); }
            let joined = !spaced && !words.is_empty();
            words.push(LyricWord { text: trimmed.to_string(), start: at, end: end.max(at), joined });
            open = !unspaced_script(trimmed);
            spaced = false;
        }
        let last_end = words.last()?.end;
        Some(LyricLine { words, start, end: end.max(last_end), ..Default::default() })
    }

    /// Keyed by line_key of the original line.
    pub fn translations(&self, q: &mut TrackQuery, language: &str) -> Option<HashMap<String, String>> {
        if q.musixmatch_commontrack.is_none() { self.identify(q); }
        let common = q.musixmatch_commontrack.clone()?;
        let token = self.get_token(false)?;
        let codes: &[&str] = match language { "zh-Hans" => &["zh"], "zh-Hant" => &["z1"], "nb" => &["nb", "no"], other => &[other][..0] };
        let codes: Vec<&str> = if codes.is_empty() { vec![language] } else { codes.to_vec() };
        let mut found = HashMap::new();
        for code in codes {
            for page in 1..=5 {
                let page_s = page.to_string();
                let msg = Self::call("crowd.track.translations.get", &[
                    ("usertoken", Some(&token)), ("commontrack_id", Some(&common)), ("selected_language", Some(code)),
                    ("comment_format", Some("text")), ("part", Some("user")), ("translation_fields_set", Some("minimal")),
                    ("page", Some(&page_s)), ("page_size", Some("100")),
                ]);
                if msg.dig(&["header", "status_code"]).num() as i32 != 200 { break; }
                let before = found.len();
                let list: Vec<&Value> = msg.dig(&["body", "translations_list"]).items().collect();
                for e in &list {
                    let (Some(snippet), Some(text)) = (e.dig(&["translation", "snippet"]).str_(), e.dig(&["translation", "description"]).str_()) else { continue };
                    if text == snippet { continue; }
                    let k = line_key(&snippet);
                    if !k.is_empty() { found.insert(k, text); }
                }
                if found.len() == before || list.len() < 20 { break; }
            }
            if !found.is_empty() { break; }
        }
        (!found.is_empty()).then_some(found)
    }
}

pub fn line_key(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let folded: String = text.nfd().filter(|&c| !crate::text::is_nonspacing_mark(c)).collect::<String>().to_lowercase();
    NOT_WORD.split(&folded).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

impl LyricsSource for Musixmatch {
    fn key(&self) -> &'static str { "musixmatch" }
    fn name(&self) -> &'static str { "Musixmatch" }
    fn detail(&self) -> &'static str { "Huge licensed catalog with word sync (richsync) on many tracks" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        let calls = self.macro_calls(q)?;
        let track = calls.dig(&["matcher.track.get", "message", "body", "track"]);
        if track.dig(&["instrumental"]).truthy() {
            return Some(LyricsResult { source_key: "musixmatch".into(), provider: "Musixmatch".into(), instrumental: true, ..Default::default() });
        }
        if !close_length(track.dig(&["track_length"]).num() as i32, q.seconds, 8) { return None; }

        let rich = calls.dig(&["track.richsync.get", "message", "body", "richsync"]);
        if rich.is_object() && !rich.dig(&["restricted"]).truthy() && let Some(rbody) = Self::parse(rich.dig(&["richsync_body"]).str_()) {
            let lines: Vec<LyricLine> = rbody.items()
                .filter_map(|e| Self::richsync_line(e, e.dig(&["ts"]).ms(), e.dig(&["te"]).ms()))
                .collect();
            if !lines.is_empty() { return result("musixmatch", "Musixmatch", Some(lines), Some(Timing::Word)); }
        }
        let sub = calls.dig(&["track.subtitles.get", "message", "body", "subtitle_list"]).items().next().map(|s| s.dig(&["subtitle"]));
        if let Some(sub) = sub.filter(|s| s.is_object() && !s.dig(&["restricted"]).truthy())
            && let Some(Value::Array(rows)) = Self::parse(sub.dig(&["subtitle_body"]).str_()) && !rows.is_empty() {
            let mut rows: Vec<&Value> = rows.iter().filter(|r| !r.is_null()).collect();
            // Stable sort: ends come from the next start.
            rows.sort_by_key(|r| r.dig(&["time", "total"]).ms());
            let starts: Vec<i64> = rows.iter().map(|r| r.dig(&["time", "total"]).ms()).collect();
            let texts: Vec<String> = rows.iter().map(|r| r.dig(&["text"]).str_().unwrap_or_default()).collect();
            let est = estimated_lines(&starts, &texts);
            if !est.is_empty() { return result("musixmatch", "Musixmatch", Some(est), Some(Timing::Line)); }
        }
        let plain = calls.dig(&["track.lyrics.get", "message", "body", "lyrics"]);
        if plain.is_object() && !plain.dig(&["restricted"]).truthy() && let Some(pb) = plain.dig(&["lyrics_body"]).str_() {
            // The "not for commercial use" footer.
            let pb = MXM_FOOTER.replace(&pb, "");
            return result("musixmatch", "Musixmatch", Some(parse_plain(&pb)), Some(Timing::None));
        }
        None
    }
}

// ------------------------------------------------------------------ Unison
pub struct Unison;

impl LyricsSource for Unison {
    fn key(&self) -> &'static str { "unison" }
    fn name(&self) -> &'static str { "Unison" }
    fn detail(&self) -> &'static str { "Community TTML library with word sync" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        if q.title.is_empty() || q.artist.is_empty() { return None; }
        let dur = secs(q.seconds);
        let r = get(&url("https://unison.boidu.dev/lyrics", &[
            ("song", Some(&q.title)), ("artist", Some(&q.artist)), ("album", nonempty(&q.album)), ("duration", dur.as_deref()),
        ]), &[]).json();
        let data = r.dig(&["data"]);
        if !data.is_object() || !close_length(data.dig(&["duration"]).num() as i32, q.seconds, 4) { return None; }
        let lyrics = data.dig(&["lyrics"]).str_().unwrap_or_default();
        let lines = match data.dig(&["format"]).str_().as_deref() {
            Some("ttml") => parse_ttml(&lyrics, None),
            Some("lrc") => parse_lrc(&lyrics),
            _ => None,
        };
        result("unison", "Unison", lines, None)
    }
}

// ------------------------------------------------------------------ NetEase
pub struct NetEase;

impl NetEase {
    fn call(path: &str, q: &[(&str, Option<&str>)]) -> Value {
        get(&url(&format!("https://music.163.com/api/{path}"), q), &[("Referer", "https://music.163.com"), ("User-Agent", BROWSER_AGENT)]).json()
    }
}

impl LyricsSource for NetEase {
    fn key(&self) -> &'static str { "netease" }
    fn name(&self) -> &'static str { "NetEase Cloud Music" }
    fn detail(&self) -> &'static str { "Word timing (yrc) for many tracks others only line-time; strong on Chinese music" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        let lead = lead_artist(&q.artist);
        if q.title.is_empty() || lead.is_empty() || q.seconds <= 0 { return None; }
        let search = format!("{} {lead}", clean_title(&q.title));
        let found = Self::call("search/get", &[("s", Some(&search)), ("type", Some("1")), ("limit", Some("10"))]);
        let off = |s: &Value| ((s.dig(&["duration"]).num() / 1000.0) as i32 - q.seconds).abs();
        let mut fitting: Vec<&Value> = found.dig(&["result", "songs"]).items()
            .filter(|s| off(s) <= 3)
            .filter(|s| same_title(&s.dig(&["name"]).str_().unwrap_or_default(), &q.title))
            .filter(|s| s.dig(&["artists"]).items().any(|a| same_artist(&a.dig(&["name"]).str_().unwrap_or_default(), &lead)))
            .collect();
        fitting.sort_by_key(|s| off(s));
        let mut line_timed = None;
        for song in fitting.into_iter().take(3) {
            let Some(id) = song.dig(&["id"]).str_() else { continue };
            let lr = Self::call("song/lyric/v1", &[("id", Some(&id)), ("lv", Some("1")), ("yv", Some("1")), ("tv", Some("-1"))]);
            if let Some(words) = lr.dig(&["yrc", "lyric"]).str_().and_then(|y| parse_pieces(&y, false)) {
                return result("netease", "NetEase Cloud Music", Some(words), Some(Timing::Word));
            }
            if line_timed.is_none() {
                line_timed = result("netease", "NetEase Cloud Music", lr.dig(&["lrc", "lyric"]).str_().and_then(|l| parse_lrc(&l)), Some(Timing::Line));
            }
        }
        line_timed
    }
}

// ------------------------------------------------------------------ LRCLIB
pub struct LrcLib;

impl LrcLib {
    fn from(rec: &Value) -> Option<LyricsResult> {
        if !rec.is_object() { return None; }
        if rec.dig(&["instrumental"]).truthy() {
            return Some(LyricsResult { source_key: "lrclib".into(), provider: "LRCLIB".into(), instrumental: true, ..Default::default() });
        }
        if let Some(synced) = rec.dig(&["syncedLyrics"]).str_().and_then(|s| parse_lrc(&s)) { return result("lrclib", "LRCLIB", Some(synced), None); }
        let plain = rec.dig(&["plainLyrics"]).str_()?;
        result("lrclib", "LRCLIB", Some(parse_plain(&plain)), Some(Timing::None))
    }
}

impl LyricsSource for LrcLib {
    fn key(&self) -> &'static str { "lrclib" }
    fn name(&self) -> &'static str { "LRCLIB" }
    fn detail(&self) -> &'static str { "Open library of line-synced lyrics, no key needed" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        if q.title.is_empty() || q.artist.is_empty() { return None; }
        let h = [("User-Agent", APP_AGENT)];
        if q.seconds > 0 {
            let dur = q.seconds.to_string();
            let r = get(&url("https://lrclib.net/api/get", &[
                ("track_name", Some(&q.title)), ("artist_name", Some(&q.artist)), ("album_name", nonempty(&q.album)), ("duration", Some(&dur)),
            ]), &h);
            if r.ok() && let Some(hit) = Self::from(&r.json()) { return Some(hit); }
        }
        let s = get(&url("https://lrclib.net/api/search", &[("track_name", Some(&q.title)), ("artist_name", Some(&q.artist))]), &h).json();
        let mut best: Option<&Value> = None;
        for rec in s.items() {
            let len = rec.dig(&["duration"]).num() as i32;
            if q.seconds > 0 && len > 0 && (len - q.seconds).abs() > 4 { continue; }
            let Some(b) = best else { best = Some(rec); continue };
            let (synced, was) = (rec.dig(&["syncedLyrics"]).str_().is_some(), b.dig(&["syncedLyrics"]).str_().is_some());
            if synced != was { if synced { best = Some(rec); } continue; }
            if q.seconds > 0 && (len - q.seconds).abs() < (b.dig(&["duration"]).num() as i32 - q.seconds).abs() { best = Some(rec); }
        }
        Self::from(best?)
    }
}

// ------------------------------------------------------------------ QQ Music
pub struct QqMusic;

impl QqMusic {
    fn call(name: &str, request: Value) -> Value {
        let body = json!({ "comm": { "ct": "19", "cv": "1859", "uin": "0" }, name: request });
        post_json("https://u.y.qq.com/cgi-bin/musicu.fcg", &body,
            &[("Referer", "https://y.qq.com/"), ("User-Agent", BROWSER_AGENT), ("Accept", "application/json")])
            .json().dig(&[name, "data"]).clone()
    }
}

impl LyricsSource for QqMusic {
    fn key(&self) -> &'static str { "qq" }
    fn name(&self) -> &'static str { "QQ Music" }
    fn detail(&self) -> &'static str { "Mandarin, Cantonese and other Asian catalog, line synced" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        let lead = lead_artist(&q.artist);
        let title_key = match_key(&clean_title(&q.title));
        if title_key.is_empty() || match_key(&lead).is_empty() { return None; }
        let data = Self::call("req", json!({
            "module": "music.search.SearchCgiService", "method": "DoSearchForQQMusicDesktop",
            "param": { "query": format!("{} {lead}", clean_title(&q.title)), "search_type": 0, "grp": 1, "num_per_page": 8, "page_num": 1 },
        }));
        let song_id = data.dig(&["body", "song", "list"]).items().find_map(|song| {
            let name = song.dig(&["title"]).str_().or_else(|| song.dig(&["songname"]).str_()).unwrap_or_default();
            if match_key(&name) != title_key || !close_length(song.dig(&["interval"]).num() as i32, q.seconds, 6) { return None; }
            if !song.dig(&["singer"]).items().any(|s| same_artist(&s.dig(&["name"]).str_().unwrap_or_default(), &q.artist)) { return None; }
            song.dig(&["id"]).str_()
        })?;
        let lyr = Self::call("music.musichallSong.PlayLyricInfo.GetPlayLyricInfo", json!({
            "module": "music.musichallSong.PlayLyricInfo", "method": "GetPlayLyricInfo",
            "param": { "crypt": 0, "qrc": 0, "songID": song_id.parse::<i64>().ok()? },
        }));
        let lrc = String::from_utf8(B64.decode(lyr.dig(&["lyric"]).str_()?).ok()?).ok()?;
        result("qq", "QQ Music", parse_lrc(&lrc), Some(Timing::Line))
    }
}

// ------------------------------------------------------------------ KuGou
pub struct KuGou;

const KRC_KEY: [u8; 16] = [64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105];

impl KuGou {
    pub fn decode(content: &str) -> Option<Vec<LyricLine>> {
        use std::io::Read;
        let packed = B64.decode(content).ok()?;
        if packed.len() <= 4 || packed.len() > (1 << 20) || &packed[..4] != b"krc1" { return None; }
        let zipped: Vec<u8> = packed[4..].iter().enumerate().map(|(i, b)| b ^ KRC_KEY[i % KRC_KEY.len()]).collect();
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(&zipped[..]).take((1 << 20) + 1).read_to_end(&mut out).ok()?;
        if out.len() > (1 << 20) { return None; }
        let text = String::from_utf8_lossy(&out);
        parse_pieces(text.trim_start_matches('\u{FEFF}'), true)
    }
}

impl LyricsSource for KuGou {
    fn key(&self) -> &'static str { "kugou" }
    fn name(&self) -> &'static str { "KuGou" }
    fn detail(&self) -> &'static str { "Word timing (krc) for Mandarin, Cantonese and other Asian songs" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        let title_key = match_key(&clean_title(&q.title));
        let lead = lead_artist(&q.artist);
        if title_key.is_empty() || match_key(&lead).is_empty() { return None; }
        let ms = q.seconds as i64 * 1000;
        let h = [("User-Agent", BROWSER_AGENT)];
        let keyword = format!("{lead} - {}", clean_title(&q.title));
        let dur = (ms > 0).then(|| ms.to_string());
        let search = get(&url("https://krcs.kugou.com/search", &[
            ("ver", Some("1")), ("man", Some("yes")), ("client", Some("mobi")), ("hash", Some("")), ("album_audio_id", Some("")),
            ("keyword", Some(&keyword)), ("duration", dur.as_deref()),
        ]), &h).json();
        let off = |c: &Value| (c.dig(&["duration"]).num() as i64 - ms).abs();
        let mut fitting: Vec<&Value> = search.dig(&["candidates"]).items()
            .filter(|c| c.dig(&["id"]).str_().is_some() && c.dig(&["accesskey"]).str_().is_some() && c.dig(&["product_from"]).str_().as_deref() != Some("ugc"))
            .filter(|c| match_key(&c.dig(&["song"]).str_().unwrap_or_default()) == title_key && same_artist(&c.dig(&["singer"]).str_().unwrap_or_default(), &lead))
            .filter(|c| ms <= 0 || c.dig(&["duration"]).num() <= 0.0 || off(c) <= 8000)
            .collect();
        fitting.sort_by_key(|c| off(c));
        for c in fitting.into_iter().take(3) {
            let (id, key) = (c.dig(&["id"]).str_(), c.dig(&["accesskey"]).str_());
            let dl = get(&url("https://lyrics.kugou.com/download", &[
                ("ver", Some("1")), ("client", Some("pc")), ("id", id.as_deref()), ("accesskey", key.as_deref()), ("fmt", Some("krc")), ("charset", Some("utf8")),
            ]), &h).json();
            if dl.dig(&["status"]).num() as i32 == 200 && let Some(lines) = dl.dig(&["content"]).str_().and_then(|c| Self::decode(&c)) {
                return result("kugou", "KuGou", Some(lines), Some(Timing::Word));
            }
        }
        None
    }
}

// ------------------------------------------------------------------ Genius
pub struct Genius;

static SECTION_HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[[^\]]*\]$").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<(/?)([a-zA-Z0-9]+)([^>]*)>").unwrap());
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

impl Genius {
    /// Genius marks headers and ads inside the lyrics containers with data-exclude-from-selection.
    pub fn extract_lyrics(html: &str) -> String {
        let mut out = String::new();
        let mut pos = 0;
        while let Some(rel) = html[pos..].find("data-lyrics-container=\"true\"") {
            let at = pos + rel;
            let (Some(_open), Some(tag_end)) = (html[..at].rfind('<'), html[at..].find('>').map(|e| at + e)) else { break };
            let (mut depth, mut skip_depth, mut i) = (1, 0, tag_end + 1);
            while i < html.len() && depth > 0 {
                let Some(lt) = html[i..].find('<').map(|x| i + x) else { break };
                if skip_depth == 0 { out.push_str(&html_escape::decode_html_entities(&html[i..lt])); }
                let Some(m) = TAG.captures(&html[lt..]) else {
                    if skip_depth == 0 { out.push('<'); }
                    i = lt + 1;
                    continue;
                };
                let closing = &m[1] == "/";
                let name = m[2].to_ascii_lowercase();
                let attrs = &m[3];
                let self_close = attrs.ends_with('/') || matches!(name.as_str(), "br" | "img" | "hr" | "input" | "meta");
                if name == "br" && skip_depth == 0 { out.push('\n'); }
                if !self_close {
                    if closing {
                        if skip_depth > 0 && depth == skip_depth { skip_depth = 0; }
                        depth -= 1;
                    } else {
                        depth += 1;
                        if skip_depth == 0 && attrs.contains("data-exclude-from-selection") { skip_depth = depth; }
                    }
                }
                i = lt + m.get(0).unwrap().end();
            }
            out.push('\n');
            pos = i.max(at + 1);
        }
        BLANKS.replace_all(&out, "\n\n").trim().to_string()
    }
}

impl LyricsSource for Genius {
    fn key(&self) -> &'static str { "genius" }
    fn name(&self) -> &'static str { "Genius" }
    fn detail(&self) -> &'static str { "Untimed lyrics as a last resort, so you at least see the words" }

    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult> {
        if q.title.is_empty() { return None; }
        let lead = lead_artist(&q.artist);
        let title = clean_title(&q.title);
        let query = format!("{title} {lead}");
        let s = curl_get(&url("https://genius.com/api/search/song", &[("q", Some(&query)), ("per_page", Some("5"))]), APP_AGENT);
        if !s.ok() { log(&format!("genius: search answered {} {}", s.status, s.body.chars().take(120).collect::<String>())); }
        let title_key = match_key(&title);
        let j = s.json();
        let page_url = j.dig(&["response", "sections"]).items().flat_map(|sec| sec.dig(&["hits"]).items()).find_map(|hit| {
            let r = hit.dig(&["result"]);
            let t = match_key(&r.dig(&["title"]).str_().unwrap_or_default());
            if !(t == title_key || t.starts_with(&title_key) || title_key.starts_with(&t)) { return None; }
            let artist = r.dig(&["primary_artist", "name"]).str_().or_else(|| r.dig(&["artist_names"]).str_()).unwrap_or_default();
            if !same_artist(&artist, &lead) { return None; }
            r.dig(&["url"]).str_()
        }).filter(|u| u.starts_with("https://genius.com/"))?;
        let page = curl_get(&page_url, APP_AGENT);
        if !page.ok() { return None; }
        let text = Self::extract_lyrics(&page.body);
        if text.trim().is_empty() { return None; }
        // Section headers like [Chorus] are not sung.
        let rows: Vec<&str> = text.split('\n').filter(|l| !SECTION_HEADER.is_match(l.trim())).collect();
        let mut r = result("genius", "Genius", Some(static_lines(rows)), Some(Timing::None))?;
        r.credit_links.push(CreditLink { title: "Genius".into(), url: page_url });
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spicy_syllables_backing_and_credits() {
        let j = json!({"Body": {"Type": "Syllable", "source": "spicy_lyrics",
            "UploadAttribution": {"Maker": {"username": "a", "url": "https://x/a"}, "Uploader": {"username": "b", "url": "javascript:x"}},
            "Content": [{"OppositeAligned": true,
                "Lead": {"StartTime": 1.0, "EndTime": 2.0, "TranslatedText": "Hi",
                    "Syllables": [{"Text": "안", "StartTime": 1.0, "EndTime": 1.5, "IsPartOfWord": true}, {"Text": "녕", "StartTime": 1.5, "EndTime": 2.0}]},
                "Background": [{"Syllables": [{"Text": "(oh)", "StartTime": 2.0, "EndTime": 2.5}]}]}]}});
        let r = SpicyLyrics::parse(&j).unwrap();
        let l = &r.lines[0];
        assert_eq!(l.text(), "안녕");
        assert_eq!(l.align, LineAlign::Trailing);
        assert_eq!(l.backing.as_ref().unwrap().text(), "(oh)");
        assert_eq!(l.translation.as_deref(), Some("Hi"));
        assert_eq!(r.provider, "Spicy Lyrics, synced by a, uploaded by b");
        assert_eq!(r.credit_links.len(), 1);
        assert!(r.credit_required);
    }

    #[test]
    fn spicy_key_checks() {
        assert!(SpicyLyrics::key_problem("sl_sk_123456789").is_some());
        assert!(SpicyLyrics::key_problem("abc").is_some());
        assert!(SpicyLyrics::key_problem("sl_pk_123456789").is_none());
    }

    #[test]
    fn musixmatch_richsync_words() {
        let entry = json!({"l": [{"c": "Hel", "o": 0}, {"c": "lo", "o": 0.3}, {"c": " ", "o": 0.5}, {"c": "world", "o": 0.6}]});
        let l = Musixmatch::richsync_line(&entry, 1000, 2000).unwrap();
        let w: Vec<_> = l.words.iter().map(|w| (w.text.as_str(), w.start, w.end)).collect();
        assert_eq!(w, vec![("Hello", 1000, 1500), ("world", 1600, 2000)]);
        assert_eq!(line_key("Café, au LAIT!"), "cafe au lait");
    }

    #[test]
    fn genius_lyrics_skip_excluded_parts() {
        let html = r#"<div data-lyrics-container="true">Line &amp; one<br/><div data-exclude-from-selection="true">ad<span>x</span></div>Line two</div><p>after</p>"#;
        assert_eq!(Genius::extract_lyrics(html), "Line & one\nLine two");
    }

    #[test]
    fn kugou_rejects_bad_content() {
        assert!(KuGou::decode("bm90a3Jj").is_none());
        // "krc1" plus the key-encrypted zlib stream of "[0,1000]<0,500,0>a".
        let plain = b"[0,1000]<0,500,0>a";
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut z, plain).unwrap();
        let zipped = z.finish().unwrap();
        let mut packed = b"krc1".to_vec();
        packed.extend(zipped.iter().enumerate().map(|(i, b)| b ^ KRC_KEY[i % 16]));
        let lines = KuGou::decode(&B64.encode(packed)).unwrap();
        assert_eq!(lines[0].text(), "a");
    }

    #[test]
    fn imported_files_match_either_order() {
        let dir = std::env::temp_dir().join(format!("lyc-imp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("Dynamite - BTS.lrc"), "[00:01.00]Cause I").unwrap();
        let d = dir.to_string_lossy().into_owned();
        let imp = Imported::new(move || d.clone());
        let q = TrackQuery { title: "Dynamite".into(), artist: "BTS".into(), ..Default::default() };
        let r = imp.ask(&q).unwrap();
        assert_eq!(r.provider, "Imported: Dynamite - BTS.lrc");
        let _ = std::fs::remove_dir_all(dir);
    }
}
