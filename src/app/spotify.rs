//! Spotify Web API with PKCE (no client secret). Read-only endpoints, which work on free accounts too.
use super::app;
use crate::core::infra::{Json, escape, get, log, post, url};
use crate::core::models::TrackQuery;
use crate::core::normalize::{clean_title, match_key};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use serde_json::Value;
use sha2::Digest;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const REDIRECT_URI: &str = "http://127.0.0.1:43821/callback";
const SCOPES: &str = "user-read-currently-playing user-read-playback-state";

#[derive(Clone, Debug)]
pub struct SpotifyTrack { pub id: String, pub title: String, pub artist: String, pub album: String, pub duration_ms: i64, pub isrc: Option<String>, pub image: Option<String> }

impl SpotifyTrack {
    pub fn to_query(&self) -> TrackQuery {
        TrackQuery { title: self.title.clone(), artist: self.artist.clone(), album: self.album.clone(),
            seconds: ((self.duration_ms + 500) / 1000) as i32, spotify_id: Some(self.id.clone()), isrc: self.isrc.clone(), ..Default::default() }
    }
}

#[derive(Default)]
struct State { access: Option<String>, expires: Option<Instant>, backoff_until: Option<Instant>, refresh_retry_at: Option<Instant> }

static STATE: Mutex<State> = Mutex::new(State { access: None, expires: None, backoff_until: None, refresh_retry_at: None });
pub static USER: Mutex<Option<String>> = Mutex::new(None);
pub static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn random(n: usize) -> Vec<u8> { let mut b = vec![0u8; n]; let _ = getrandom::fill(&mut b); b }

pub fn logged_in() -> bool {
    let s = app().settings.read().unwrap();
    s.spotify_refresh_token().is_some_and(|t| !t.is_empty()) && s.spotify_client_id.as_deref().is_some_and(|c| !c.trim().is_empty())
}

fn form(pairs: &[(&str, &str)]) -> String { pairs.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect::<Vec<_>>().join("&") }

/// Returns an error and whether it means the saved login is no longer valid.
fn exchange(pairs: &[(&str, &str)]) -> Result<(), (String, bool)> {
    let r = post("https://accounts.spotify.com/api/token", "application/x-www-form-urlencoded", &form(pairs), &[]);
    let j = r.json();
    if !r.ok() {
        let code = j.dig(&["error"]).str_().unwrap_or_default();
        // Only these mean the login is gone; a 5xx or network error must never delete the refresh token.
        let permanent = matches!(r.status, 400 | 401) && matches!(code.as_str(), "invalid_grant" | "invalid_client");
        return Err((j.dig(&["error_description"]).str_().unwrap_or(if code.is_empty() { format!("HTTP {}", r.status) } else { code }), permanent));
    }
    let Some(token) = j.dig(&["access_token"]).str_() else { return Err(("Spotify sent an unreadable token reply.".into(), false)) };
    {
        let mut st = STATE.lock().unwrap();
        st.access = Some(token);
        st.expires = Some(Instant::now() + Duration::from_secs((j.dig(&["expires_in"]).num() as u64).saturating_sub(60)));
    }
    if let Some(refresh) = j.dig(&["refresh_token"]).str_() {
        let mut s = app().settings.write().unwrap();
        s.set_spotify_refresh_token(Some(&refresh));
        s.save();
    }
    *LAST_ERROR.lock().unwrap() = None;
    Ok(())
}

pub fn logout() {
    let mut s = app().settings.write().unwrap();
    s.set_spotify_refresh_token(None);
    s.save();
    STATE.lock().unwrap().access = None;
    *USER.lock().unwrap() = None;
}

fn token() -> Option<String> {
    if !logged_in() { return None; }
    {
        let st = STATE.lock().unwrap();
        if let (Some(t), Some(exp)) = (&st.access, st.expires) && Instant::now() < exp { return Some(t.clone()); }
        if st.refresh_retry_at.is_some_and(|at| Instant::now() < at) { return None; }
    }
    let (refresh, client) = {
        let s = app().settings.read().unwrap();
        (s.spotify_refresh_token()?, s.spotify_client_id.clone()?)
    };
    match exchange(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", client.trim())]) {
        Ok(()) => STATE.lock().unwrap().access.clone(),
        Err((e, permanent)) => {
            log(&format!("spotify: refresh failed: {e}"));
            *LAST_ERROR.lock().unwrap() = Some(e);
            if permanent { logout(); } else { STATE.lock().unwrap().refresh_retry_at = Some(Instant::now() + Duration::from_secs(60)); }
            None
        }
    }
}

fn api(path: &str) -> Option<Value> {
    if STATE.lock().unwrap().backoff_until.is_some_and(|t| Instant::now() < t) { return None; }
    let tok = token()?;
    let auth = format!("Bearer {tok}");
    let r = get(&format!("https://api.spotify.com/v1/{path}"), &[("Authorization", &auth)]);
    match r.status {
        429 => {
            let wait = r.retry_after.unwrap_or(30);
            STATE.lock().unwrap().backoff_until = Some(Instant::now() + Duration::from_secs(wait));
            log(&format!("spotify: rate limited for {wait}s"));
            None
        }
        401 => { STATE.lock().unwrap().access = None; None }
        s if s == 204 || !r.ok() => None,
        _ => Some(r.json()),
    }
}

pub fn load_profile() {
    let me = api("me");
    *USER.lock().unwrap() = me.and_then(|m| m.dig(&["display_name"]).str_().or_else(|| m.dig(&["id"]).str_()));
}

fn track(t: &Value) -> Option<SpotifyTrack> {
    if t.dig(&["type"]).str_().as_deref() != Some("track") { return None; }
    let artists: Vec<String> = t.dig(&["artists"]).items().filter_map(|a| a.dig(&["name"]).str_()).collect();
    Some(SpotifyTrack {
        id: t.dig(&["id"]).str_()?,
        title: t.dig(&["name"]).str_().unwrap_or_default(),
        artist: artists.join(", "),
        album: t.dig(&["album", "name"]).str_().unwrap_or_default(),
        duration_ms: t.dig(&["duration_ms"]).num() as i64,
        isrc: t.dig(&["external_ids", "isrc"]).str_(),
        image: t.dig(&["album", "images"]).items().next().and_then(|i| i.dig(&["url"]).str_()),
    })
}

pub fn currently_playing() -> Option<SpotifyTrack> { track(api("me/player/currently-playing?additional_types=track")?.dig(&["item"])) }

pub fn queue() -> Vec<SpotifyTrack> { api("me/player/queue").map(|j| j.dig(&["queue"]).items().filter_map(track).collect()).unwrap_or_default() }

/// Adds Spotify's id, ISRC and length to the query, only when Spotify is playing the same song.
pub fn enrich(q: &mut TrackQuery) -> Option<SpotifyTrack> {
    if !logged_in() { return None; }
    let t = currently_playing()?;
    let (a, b) = (match_key(&clean_title(&t.title)), match_key(&clean_title(&q.title)));
    if a.is_empty() || !(a == b || a.starts_with(&b) || b.starts_with(&a)) { return None; }
    q.spotify_id = Some(t.id.clone());
    if q.isrc.is_none() { q.isrc = t.isrc.clone(); }
    // Spotify's own length is right even when the one Windows reported is still the last song's.
    let secs = ((t.duration_ms + 500) / 1000) as i32;
    if secs > 0 && (q.seconds <= 0 || (secs - q.seconds).abs() > 2) { q.seconds = secs; }
    if q.album.is_empty() { q.album = t.album.clone(); }
    log(&format!("spotify: matched {}", t.id));
    Some(t)
}

fn reply(stream: &mut std::net::TcpStream, message: &str) {
    let html = format!("<!doctype html><meta charset=utf-8><title>LycRomanise</title><body style=\"font-family:Segoe UI,sans-serif;background:#111;color:#eee;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><div style=\"font-size:42px\">&#9834;</div><h2>{}</h2></div>", html_escape::encode_text(message));
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
}

fn query_param(target: &str, name: &str) -> Option<String> {
    let q = target.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == name).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(&s[i + 1..i + 3], 16) { Ok(v) => { out.push(v); i += 3; continue; } Err(_) => out.push(b'%') }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Opens the browser and waits for Spotify to send the user back. Blocking: run it on a worker thread.
pub fn login() -> Result<(), String> {
    let client = app().settings.read().unwrap().spotify_client_id.clone().unwrap_or_default().trim().to_string();
    if client.is_empty() { return Err("Paste your Spotify app's Client ID first.".into()); }
    let verifier = B64URL.encode(random(48));
    let challenge = B64URL.encode(sha2::Sha256::digest(verifier.as_bytes()));
    let state = B64URL.encode(random(16));
    let auth = url("https://accounts.spotify.com/authorize", &[
        ("client_id", Some(&client)), ("response_type", Some("code")), ("redirect_uri", Some(REDIRECT_URI)),
        ("code_challenge_method", Some("S256")), ("code_challenge", Some(&challenge)), ("scope", Some(SCOPES)), ("state", Some(&state)),
    ]);
    let listener = TcpListener::bind(("127.0.0.1", 43821)).map_err(|e| format!("Port 43821 is in use: {e}"))?;
    listener.set_nonblocking(true).ok();
    super::open_url(&auth);
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if Instant::now() > deadline { return Err("The login timed out.".into()); }
        let (mut stream, _) = match listener.accept() {
            Ok(c) => c,
            Err(_) => { std::thread::sleep(Duration::from_millis(200)); continue; }
        };
        stream.set_nonblocking(false).ok();
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req.split("\r\n").next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
        if !target.starts_with("/callback") { reply(&mut stream, "Not found"); continue; }
        if query_param(&target, "state").as_deref() != Some(&state) {
            reply(&mut stream, "This login link is out of date. Try again from LycRomanise.");
            return Err("The login was not the one LycRomanise started.".into());
        }
        if let Some(err) = query_param(&target, "error") {
            reply(&mut stream, "Spotify login was cancelled. You can close this tab.");
            return Err(format!("Spotify said: {err}"));
        }
        let code = query_param(&target, "code").unwrap_or_default();
        let r = exchange(&[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", REDIRECT_URI), ("client_id", &client), ("code_verifier", &verifier)]);
        match &r {
            Ok(()) => reply(&mut stream, "You're logged in to LycRomanise. You can close this tab."),
            Err((e, _)) => reply(&mut stream, &format!("Login failed: {e}")),
        }
        if r.is_ok() { load_profile(); }
        return r.map_err(|(e, _)| e);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn callback_params() {
        assert_eq!(super::query_param("/callback?code=a%2Fb+c&state=x", "code").as_deref(), Some("a/b c"));
        assert_eq!(super::query_param("/callback?code=a&state=x", "state").as_deref(), Some("x"));
        assert_eq!(super::query_param("/callback?code=a", "error"), None);
    }
}
