//! The phone / OBS view. Pages poll /state and draw the sweep themselves, so the PC sends almost nothing.
use super::{Row, app};
use crate::core::infra::log;
use crate::core::models::LyricLine;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

const INDEX: &str = include_str!("../../assets/index.html");
const OBS: &str = include_str!("../../assets/obs.html");

/// The address other devices on the network reach this PC at. Connecting a UDP socket sends nothing.
pub fn lan_address() -> String {
    UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("8.8.8.8:80")?; s.local_addr() })
        .map(|a| a.ip().to_string()).unwrap_or_else(|_| "127.0.0.1".into())
}

pub fn url() -> String { format!("http://{}:{}/", lan_address(), app().settings.read().unwrap().web_port) }

pub fn start() {
    let s = app().settings.read().unwrap();
    if !s.web_enabled { return; }
    let port = s.web_port.clamp(1024, 65535) as u16;
    drop(s);
    // Dual-stack first, so http://localhost (which tries ::1 first) connects at once.
    let listener = TcpListener::bind(SocketAddr::from(([0u16; 8], port))).or_else(|_| TcpListener::bind(("0.0.0.0", port)));
    let listener = match listener {
        Ok(l) => l,
        Err(e) => { log(&format!("web: port {port} unavailable: {e}")); return; }
    };
    log(&format!("web view on {}", url()));
    std::thread::Builder::new().name("web".into()).spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || { let _ = serve(conn); });
        }
    }).ok();
}

fn word_line(l: &LyricLine) -> Value {
    json!({ "s": l.start, "e": l.end, "w": l.words.iter().map(|w| json!({"t": w.text, "s": w.start, "e": w.end, "j": w.joined})).collect::<Vec<_>>() })
}

fn lyrics_json() -> String {
    let sh = app().shown.lock().unwrap();
    let r = sh.result.as_ref();
    let rows: &[Row] = &sh.rows;
    json!({
        "v": sh.version,
        "synced": r.map(|r| r.synced()).unwrap_or(true),
        "credit": r.filter(|r| r.has_lines() && r.credit_required).map(|r| r.provider.clone()),
        "lines": rows.iter().enumerate().map(|(i, row)| {
            let backing = r.and_then(|r| r.lines.get(i)).and_then(|l| l.backing.as_deref()).map(word_line);
            json!({ "m": word_line(&row.main), "sub": row.sub.as_ref().map(word_line), "b": backing, "tr": row.translation,
                "a": if row.main.align == crate::core::models::LineAlign::Trailing { 1 } else { 0 } })
        }).collect::<Vec<_>>(),
    }).to_string()
}

fn state_json() -> String {
    let a = app();
    let (pos, _) = a.lyric_time();
    let n = a.media.lock().unwrap();
    let s = a.settings.read().unwrap();
    let t = n.track.as_ref();
    json!({
        "v": a.shown.lock().unwrap().version,
        "title": t.map(|t| &t.title), "artist": t.map(|t| &t.artist), "album": t.map(|t| &t.album),
        "playing": n.playing, "pos": pos, "dur": t.map(|t| t.seconds as i64 * 1000).unwrap_or(0),
        "cover": if n.cover.is_some() { n.cover_version } else { 0 },
        "colors": { "unsung": s.unsung_color, "sung": s.sung_color, "next": s.next_line_color, "outline": s.outline_color, "sub": s.sub_color },
        "font": s.font_family, "size": s.font_size, "bold": s.bold, "outlineWidth": s.outline_width, "glow": s.glow,
        "layout": format!("{:?}", s.strip_style), "lift": s.word_lift, "wordGlow": s.word_glow, "motion": format!("{:?}", s.lyrics_motion),
        "showNext": s.show_next_line, "showTr": s.show_translation, "showBacking": s.show_backing_vocals,
    }).to_string()
}

/// Only names that really point at this machine: stops a DNS-rebinding page from reading what is playing.
fn host_allowed(request: &str) -> bool {
    let Some(line) = request.split("\r\n").find(|l| l.len() > 5 && l[..5].eq_ignore_ascii_case("host:")) else { return true };
    let mut host = line[5..].trim();
    if let Some(rest) = host.strip_prefix('[') { host = rest.split(']').next().unwrap_or(""); }
    else if host.matches(':').count() == 1 { host = host.split(':').next().unwrap_or(""); }
    let h = host.to_ascii_lowercase();
    let machine = std::env::var("COMPUTERNAME").unwrap_or_default().to_ascii_lowercase();
    h == "localhost" || h.parse::<std::net::IpAddr>().is_ok() || (!machine.is_empty() && h == machine) || h.ends_with(".local") || h.ends_with(".localhost")
}

fn serve(mut c: TcpStream) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(10)))?;
    c.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut buf = [0u8; 4096];
    let n = c.read(&mut buf)?;
    if n == 0 { return Ok(()); }
    let req = String::from_utf8_lossy(&buf[..n]);
    let first: Vec<&str> = req.split("\r\n").next().unwrap_or("").split(' ').collect();
    if first.len() < 2 || first[0] != "GET" { return send(&mut c, 405, "text/plain", b"method not allowed"); }
    if !host_allowed(&req) { return send(&mut c, 403, "text/plain", b"forbidden"); }
    let target = first[1];
    let path = target.split('?').next().unwrap_or("");
    match path {
        "/obs" => send(&mut c, 200, "text/html; charset=utf-8", OBS.as_bytes()),
        "/" if target.contains("obs=1") => send(&mut c, 200, "text/html; charset=utf-8", OBS.as_bytes()),
        "/" | "/index.html" => send(&mut c, 200, "text/html; charset=utf-8", INDEX.as_bytes()),
        "/state" => send(&mut c, 200, "application/json", state_json().as_bytes()),
        "/lyrics" => send(&mut c, 200, "application/json", lyrics_json().as_bytes()),
        "/cover" => match app().media.lock().unwrap().cover.clone() {
            Some(b) => send(&mut c, 200, "image/jpeg", &b),
            None => send(&mut c, 404, "text/plain", b"no cover"),
        },
        _ => send(&mut c, 404, "text/plain", b"not found"),
    }
}

fn send(c: &mut TcpStream, status: u16, kind: &str, body: &[u8]) -> std::io::Result<()> {
    // No CORS header: the pages are same-origin, and other sites must not read this.
    let head = format!("HTTP/1.1 {status} {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        if status == 200 { "OK" } else { "Error" }, body.len());
    c.write_all(head.as_bytes())?;
    c.write_all(body)
}

#[cfg(test)]
mod tests {
    #[test]
    fn hosts() {
        assert!(super::host_allowed("GET / HTTP/1.1\r\nHost: localhost:8765\r\n"));
        assert!(super::host_allowed("GET / HTTP/1.1\r\nHost: 192.168.1.5:8765\r\n"));
        assert!(super::host_allowed("GET / HTTP/1.1\r\nHost: [::1]:8765\r\n"));
        assert!(!super::host_allowed("GET / HTTP/1.1\r\nHost: evil.example.com\r\n"));
    }
}
