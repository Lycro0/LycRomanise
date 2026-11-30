use serde_json::Value;
use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

// ------------------------------------------------------------------ paths
pub struct Paths { pub data: PathBuf, pub old_data: PathBuf }

pub static PATHS: LazyLock<Paths> = LazyLock::new(|| {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let p = Paths { data: appdata.join("LycRomanise"), old_data: appdata.join("LycRomanise Modern") };
    migrate_old_folder(&p);
    for d in [p.data.clone(), p.cache(), p.logs(), p.default_imported()] { let _ = fs::create_dir_all(d); }
    p
});

impl Paths {
    pub fn settings(&self) -> PathBuf { self.data.join("settings.json") }
    pub fn cache(&self) -> PathBuf { self.data.join("lyrics-cache") }
    pub fn logs(&self) -> PathBuf { self.data.join("logs") }
    pub fn default_imported(&self) -> PathBuf { self.data.join("Imported Lyrics") }

    /// A path saved under the v2.0 to v2.1 data folder, moved to the current one.
    pub fn from_old(&self, path: &str) -> String {
        let old = self.old_data.to_string_lossy();
        let lower = path.to_lowercase();
        let old_lower = old.to_lowercase();
        if lower == old_lower || lower.starts_with(&format!("{old_lower}\\")) {
            format!("{}{}", self.data.to_string_lossy(), &path[old.len()..])
        } else {
            path.to_string()
        }
    }
}

fn migrate_old_folder(p: &Paths) {
    if !p.old_data.exists() { return; }
    // A file in use leaves the old folder for the next start.
    if !p.data.exists() { let _ = fs::rename(&p.old_data, &p.data); return; }
    if merge_into(&p.old_data, &p.data).is_ok() { let _ = fs::remove_dir_all(&p.old_data); }
}

fn merge_into(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() { merge_into(&entry.path(), &dest)?; }
        else if !dest.exists() { fs::rename(entry.path(), dest)?; }
    }
    Ok(())
}

pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()));
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

// ------------------------------------------------------------------ log
static LOG_GATE: Mutex<()> = Mutex::new(());

pub fn now_hms() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}.{:03}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

pub fn log(message: &str) {
    let line = format!("{} {message}\r\n", now_hms());
    let _g = LOG_GATE.lock();
    let path = PATHS.logs().join("lycromanise.log");
    // Logging must never break the app.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 2_000_000) {
        let _ = fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) { let _ = f.write_all(line.as_bytes()); }
}

#[macro_export]
macro_rules! log { ($($t:tt)*) => { $crate::core::infra::log(&format!($($t)*)) }; }

// ------------------------------------------------------------------ http
pub const BROWSER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
pub const APP_AGENT: &str = "LycRomanise/3.0 (https://github.com/Lycro0/LycRomanise)";

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .user_agent(APP_AGENT)
        .build()
        .into()
});

pub struct Reply { pub status: u16, pub body: String, pub retry_after: Option<u64> }

impl Reply {
    pub fn ok(&self) -> bool { (200..300).contains(&self.status) }
    pub fn json(&self) -> Value { serde_json::from_str(&self.body).unwrap_or(Value::Null) }
}

thread_local! {
    static DEGRADED: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Runs `f` with failed requests (network, 429, 5xx) recorded in `flag`, so a miss they cause is not cached as final.
pub fn with_degraded<R>(flag: Arc<AtomicBool>, f: impl FnOnce() -> R) -> R {
    let prev = DEGRADED.with(|d| d.replace(Some(flag)));
    let r = f();
    DEGRADED.with(|d| *d.borrow_mut() = prev);
    r
}

pub fn degraded_flag() -> Option<Arc<AtomicBool>> { DEGRADED.with(|d| d.borrow().clone()) }

pub fn mark_degraded() {
    DEGRADED.with(|d| if let Some(f) = &*d.borrow() { f.store(true, Ordering::Relaxed); });
}

fn note(r: Reply) -> Reply {
    if r.status == 0 || r.status == 429 || r.status >= 500 { mark_degraded(); }
    r
}

pub fn url(base: &str, query: &[(&str, Option<&str>)]) -> String {
    let mut s = base.to_string();
    let mut first = !base.contains('?');
    for (k, v) in query {
        let Some(v) = v else { continue };
        s.push(if first { '?' } else { '&' });
        s.push_str(&escape(k));
        s.push('=');
        s.push_str(&escape(v));
        first = false;
    }
    s
}

/// Percent-encoding with the same unreserved set as .NET's Uri.EscapeDataString.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

fn host(url: &str) -> &str { url.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url) }

fn finish(url: &str, res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Reply {
    match res {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
            let body = resp.body_mut().with_config().limit(32 * 1024 * 1024).read_to_string().unwrap_or_default();
            note(Reply { status, body, retry_after })
        }
        Err(e) => {
            log(&format!("http {}: {e}", host(url)));
            note(Reply { status: 0, body: String::new(), retry_after: None })
        }
    }
}

pub fn get(url: &str, headers: &[(&str, &str)]) -> Reply {
    let mut req = AGENT.get(url);
    for (k, v) in headers { req = req.header(*k, *v); }
    finish(url, req.call())
}

pub fn post(url: &str, content_type: &str, body: &str, headers: &[(&str, &str)]) -> Reply {
    let mut req = AGENT.post(url).header("Content-Type", content_type);
    for (k, v) in headers { req = req.header(*k, *v); }
    finish(url, req.send(body))
}

pub fn post_json(url: &str, body: &Value, headers: &[(&str, &str)]) -> Reply {
    post(url, "application/json", &body.to_string(), headers)
}

/// Windows' curl.exe, for sites whose Cloudflare front turns away other TLS handshakes (Genius).
pub fn curl_get(url: &str, user_agent: &str) -> Reply {
    let curl = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("curl.exe"));
    let Some(curl) = curl.filter(|c| c.exists()) else { return get(url, &[("User-Agent", user_agent)]) };
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(curl)
        .args(["-s", "-L", "--compressed", "--max-time", "8", "-A", user_agent, "-w", "\n%{http_code}", url])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let (body, status) = match text.rfind('\n') {
                Some(nl) => (text[..nl].to_string(), text[nl + 1..].trim().parse().unwrap_or(0)),
                None => (text, 0),
            };
            note(Reply { status, body, retry_after: None })
        }
        Err(e) => { log(&format!("curl {url}: {e}")); note(Reply { status: 0, body: String::new(), retry_after: None }) }
    }
}

// ------------------------------------------------------------------ JSON helpers: forgiving reads, never panic
pub trait Json {
    fn dig(&self, path: &[&str]) -> &Value;
    fn str_(&self) -> Option<String>;
    fn num(&self) -> f64;
    fn truthy(&self) -> bool;
    fn items(&self) -> std::slice::Iter<'_, Value>;
    fn ms(&self) -> i64;
}

static NULL: Value = Value::Null;

impl Json for Value {
    fn dig(&self, path: &[&str]) -> &Value {
        let mut node = self;
        for key in path {
            match node.get(*key) { Some(n) => node = n, None => return &NULL }
        }
        node
    }

    fn str_(&self) -> Option<String> {
        match self {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    fn num(&self) -> f64 {
        match self {
            Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).unwrap_or(0.0),
            Value::String(s) => s.trim().parse().unwrap_or(0.0),
            Value::Bool(b) => if *b { 1.0 } else { 0.0 },
            _ => 0.0,
        }
    }

    fn truthy(&self) -> bool { self.num() != 0.0 }

    fn items(&self) -> std::slice::Iter<'_, Value> {
        match self { Value::Array(a) => a.iter(), _ => [].iter() }
    }

    fn ms(&self) -> i64 { (self.num() * 1000.0).round() as i64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn query_urls() {
        assert_eq!(url("https://x/a", &[("q", Some("a b&c")), ("skip", None), ("n", Some("1"))]), "https://x/a?q=a%20b%26c&n=1");
        assert_eq!(url("https://x/a?k=1", &[("q", Some("é"))]), "https://x/a?k=1&q=%C3%A9");
    }

    #[test]
    fn forgiving_json() {
        let v = json!({"a": {"b": [1, "2", null]}, "s": "", "t": true, "n": "1.5"});
        assert_eq!(v.dig(&["a", "b"]).items().count(), 3);
        assert!(v.dig(&["a", "x", "y"]).is_null());
        assert_eq!(v.dig(&["s"]).str_(), None);
        assert!(v.dig(&["t"]).truthy());
        assert_eq!(v.dig(&["n"]).ms(), 1500);
    }

    #[test]
    fn degraded_is_scoped() {
        let flag = Arc::new(AtomicBool::new(false));
        with_degraded(flag.clone(), mark_degraded);
        assert!(flag.load(Ordering::Relaxed));
        mark_degraded();
    }
}
