//! Checks GitHub for a newer release and updates in place, after checking the download against GitHub's SHA-256.
use super::app;
use crate::core::infra::{Json, get, log};
use sha2::Digest;
use std::io::{Read, Write};
use std::path::PathBuf;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

pub const REPO: &str = "Lycro0/LycRomanise";
const EXE_NAME: &str = "LycRomanise.exe";
const SETUP_NAME: &str = "LycRomanise_Setup.exe";
const MAX_BYTES: u64 = 400 * 1024 * 1024;

pub struct Asset { pub name: String, pub url: String, pub size: u64, pub sha256: String }
pub struct Update { pub version: (u32, u32, u32), pub tag: String, pub page: String, pub assets: Vec<Asset> }

pub fn current() -> (u32, u32, u32) { parse(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0)) }

fn exe() -> PathBuf { std::env::current_exe().unwrap_or_default() }

/// Inno Setup leaves unins000.exe beside an installed copy.
pub fn installed() -> bool { exe().with_file_name("unins000.exe").exists() }

pub fn clean_up() { let _ = std::fs::remove_file(exe().with_extension("exe.old")); }

fn trusted(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or("");
    host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com")
}

pub fn parse(tag: &str) -> Option<(u32, u32, u32)> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = t.split(['.', '-', '+']).take(3).map(|p| p.parse::<u32>());
    let a = parts.next()?.ok()?;
    let b = parts.next().unwrap_or(Ok(0)).ok()?;
    let c = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((a, b, c))
}

pub fn check() -> Option<Update> {
    let agent = format!("LycRomanise/{}", env!("CARGO_PKG_VERSION"));
    let r = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), &[("Accept", "application/vnd.github+json"), ("User-Agent", &agent)]);
    if !r.ok() { log(&format!("update check: HTTP {}", r.status)); return None; }
    let j = r.json();
    if j.dig(&["draft"]).truthy() || j.dig(&["prerelease"]).truthy() { return None; }
    let tag = j.dig(&["tag_name"]).str_().unwrap_or_default();
    let v = parse(&tag)?;
    if v <= current() { log(&format!("up to date ({}, latest {tag})", env!("CARGO_PKG_VERSION"))); return None; }
    let assets = j.dig(&["assets"]).items().map(|a| {
        let digest = a.dig(&["digest"]).str_().unwrap_or_default().to_lowercase();
        Asset {
            name: a.dig(&["name"]).str_().unwrap_or_default(),
            url: a.dig(&["browser_download_url"]).str_().unwrap_or_default(),
            size: a.dig(&["size"]).num() as u64,
            sha256: digest.strip_prefix("sha256:").unwrap_or("").to_string(),
        }
    }).collect();
    let page = j.dig(&["html_url"]).str_().filter(|p| trusted(p)).unwrap_or_else(|| format!("https://github.com/{REPO}/releases"));
    log(&format!("update available: {tag}"));
    Some(Update { version: v, tag, page, assets })
}

fn asset(u: &Update) -> Option<&Asset> {
    let want = if installed() { SETUP_NAME } else { EXE_NAME };
    u.assets.iter().find(|a| a.name.eq_ignore_ascii_case(want) && trusted(&a.url) && a.sha256.len() == 64)
}

/// Downloads, checks and starts the update. The app should quit straight after Ok.
pub fn install(u: &Update) -> Result<(), String> {
    let a = asset(u).ok_or("This release has no file this copy can update itself with.")?;
    if a.size > MAX_BYTES { return Err("The download is unexpectedly large.".into()); }
    if !installed() {
        // A portable copy must be able to replace its own exe: find out now, while the app can still say so.
        let probe = exe().with_file_name(".lycromanise-write-test");
        std::fs::write(&probe, b"").and_then(|_| std::fs::remove_file(&probe))
            .map_err(|e| format!("This folder cannot be written to, so the update cannot replace the app ({e}). Download it from the release page instead."))?;
    }
    let dir = std::env::temp_dir().join("LycRomanise-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&a.name);
    let part = dest.with_extension("part");
    let resp = ureq::get(&a.url).call().map_err(|e| e.to_string())?;
    let mut body = resp.into_body();
    let mut reader = body.as_reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut sha = sha2::Sha256::new();
    let mut buf = vec![0u8; 81920];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        done += n as u64;
        if done > MAX_BYTES { return Err("The download is unexpectedly large.".into()); }
        sha.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(file);
    let hex: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if hex != a.sha256 { let _ = std::fs::remove_file(&part); return Err("The download did not match GitHub's checksum, so it was not installed.".into()); }
    // Only a complete, checked file ever takes the real name.
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    if installed() {
        std::process::Command::new(&dest).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1"]).spawn().map_err(|e| e.to_string())?;
    } else {
        // A running exe can be renamed, so swap now. The new exe starts once this process has exited.
        let me = exe();
        let old = me.with_extension("exe.old");
        std::fs::rename(&me, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&dest, &me).or_else(|_| std::fs::copy(&dest, &me).map(|_| ())) {
            let _ = std::fs::rename(&old, &me);
            return Err(e.to_string());
        }
        let quote = |v: &str| format!("'{}'", v.replace('\'', "''"));
        let ps = format!("Wait-Process -Id {} -Timeout 30 -ErrorAction SilentlyContinue; Start-Process -FilePath {}", std::process::id(), quote(&me.to_string_lossy()));
        let utf16: Vec<u8> = ps.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
        use std::os::windows::process::CommandExt;
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded])
            .creation_flags(0x0800_0000).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The start-up check: asks once per new version, in the background.
pub fn check_in_background(manual: bool) {
    std::thread::spawn(move || {
        if !manual && !app().settings.read().unwrap().check_updates { return; }
        if !manual { std::thread::sleep(std::time::Duration::from_secs(20)); }
        let Some(u) = check() else {
            if manual { message(&format!("You have the latest version ({}).", env!("CARGO_PKG_VERSION")), MB_OK | MB_ICONINFORMATION); }
            return;
        };
        if !manual && app().settings.read().unwrap().skipped_version.as_deref() == Some(u.tag.as_str()) { return; }
        let can = asset(&u).is_some();
        let text = if can {
            format!("LycRomanise {} is out (you have {}).\n\nYes updates now, No skips this version, Cancel asks again next time.", u.tag, env!("CARGO_PKG_VERSION"))
        } else {
            format!("LycRomanise {} is out (you have {}).\n\nYes opens the release page, No skips this version.", u.tag, env!("CARGO_PKG_VERSION"))
        };
        match message(&text, MB_YESNOCANCEL | MB_ICONINFORMATION) {
            IDYES if can => match install(&u) {
                Ok(()) => super::post(super::WM_QUIT_APP),
                Err(e) => { log(&format!("update: {e}")); message(&format!("The update didn't install: {e}"), MB_OK | MB_ICONWARNING); }
            },
            IDYES => super::open_url(&u.page),
            IDNO => { let mut s = app().settings.write().unwrap(); s.skipped_version = Some(u.tag.clone()); s.save(); }
            _ => {}
        }
    });
}

fn message(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("LycRomanise"), style | MB_SETFOREGROUND) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert_eq!(super::parse("v3.0.1"), Some((3, 0, 1)));
        assert_eq!(super::parse("2.3"), Some((2, 3, 0)));
        assert_eq!(super::parse("x"), None);
        assert!(super::trusted("https://objects.githubusercontent.com/a"));
        assert!(!super::trusted("https://evil.com/github.com"));
    }
}
