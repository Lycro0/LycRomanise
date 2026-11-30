//! Reads what is playing from Windows' media controls (SMTC) and keeps a smooth clock for the song position.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track { pub title: String, pub artist: String, pub album: String, pub seconds: i32, pub app: String }

#[derive(Default)]
pub struct Now {
    pub track: Option<Track>,
    pub playing: bool,
    base_ms: i64,
    base_at: Option<Instant>,
    /// Bumped on every change the views should react to at once (track, play/pause, seek).
    pub generation: u64,
    /// The album art as the player gives it (usually JPEG), and a number that changes with it.
    pub cover: Option<std::sync::Arc<Vec<u8>>>,
    pub cover_version: u64,
}

impl Now {
    pub fn position_ms(&self) -> i64 {
        match self.base_at {
            Some(at) if self.playing => self.base_ms + at.elapsed().as_millis() as i64,
            _ => self.base_ms,
        }
    }
}

pub type Shared = Arc<Mutex<Now>>;

const MUSIC_APPS: [&str; 8] = ["spotify", "applemusic", "apple music", "tidal", "deezer", "amazon music", "youtube music", "foobar"];

fn filetime_now() -> i64 {
    unsafe { windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime() }
        .pipe(|f| ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64)
}

trait Pipe: Sized { fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R { f(self) } }
impl<T> Pipe for T {}

fn pick(manager: &Manager, only_music: bool) -> Option<Session> {
    let sessions: Vec<Session> = manager.GetSessions().ok()?.into_iter().collect();
    let app = |s: &Session| s.SourceAppUserModelId().map(|h| h.to_string().to_lowercase()).unwrap_or_default();
    let is_music = |s: &Session| { let a = app(s); MUSIC_APPS.iter().any(|m| a.contains(m)) };
    let playing = |s: &Session| s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).is_ok_and(|st| st == Status::Playing);
    let allowed: Vec<&Session> = sessions.iter().filter(|s| !only_music || is_music(s)).collect();
    allowed.iter().find(|s| playing(s) && is_music(s))
        .or_else(|| allowed.iter().find(|s| playing(s)))
        .map(|s| (*s).clone())
        .or_else(|| {
            let cur = manager.GetCurrentSession().ok()?;
            (!only_music || is_music(&cur)).then_some(cur)
        })
        .or_else(|| allowed.first().map(|s| (*s).clone()))
}

/// Polls the media controls on its own thread; `changed` runs after anything the views must see at once.
pub fn start(only_music: impl Fn() -> bool + Send + 'static, changed: impl Fn() + Send + 'static) -> Shared {
    let shared: Shared = Arc::default();
    let out = shared.clone();
    std::thread::Builder::new().name("media".into()).spawn(move || {
        mta();
        let manager = loop {
            match Manager::RequestAsync().and_then(|op| op.join()) {
                Ok(m) => break m,
                Err(_) => std::thread::sleep(Duration::from_secs(5)),
            }
        };
        let mut tick = 0u32;
        let mut last_props = None::<Track>;
        loop {
            tick = tick.wrapping_add(1);
            let session = pick(&manager, only_music());
            let mut notify = false;
            match session {
                None => {
                    let mut n = shared.lock().unwrap();
                    if n.track.is_some() || n.playing { n.track = None; n.playing = false; n.generation += 1; notify = true; }
                    last_props = None;
                }
                Some(s) => {
                    // Titles only change with the track, so they are read every other tick.
                    if tick % 2 == 0 || last_props.is_none() {
                        if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|op| op.join()) {
                            let title = p.Title().map(|h| h.to_string()).unwrap_or_default();
                            let mut artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
                            if artist.is_empty() { artist = p.AlbumArtist().map(|h| h.to_string()).unwrap_or_default(); }
                            let album = p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
                            let app = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
                            let fresh = (!title.is_empty()).then(|| Track { title, artist, album, seconds: 0, app });
                            let new_song = fresh.as_ref().map(|t| (&t.title, &t.artist)) != last_props.as_ref().map(|t| (&t.title, &t.artist));
                            if new_song {
                                let cover = p.Thumbnail().ok().and_then(|r| read_stream(&r)).map(std::sync::Arc::new);
                                let mut n = shared.lock().unwrap();
                                n.cover = cover;
                                n.cover_version += 1;
                            }
                            last_props = fresh;
                        }
                    }
                    let playing = s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).is_ok_and(|st| st == Status::Playing);
                    let tl = s.GetTimelineProperties().ok();
                    let (pos, end, updated) = tl.map(|t| (
                        t.Position().map(|x| x.Duration / 10_000).unwrap_or(0),
                        t.EndTime().map(|x| x.Duration / 10_000).unwrap_or(0),
                        t.LastUpdatedTime().map(|x| x.UniversalTime).unwrap_or(0),
                    )).unwrap_or_default();
                    let mut track = last_props.clone();
                    if let Some(t) = &mut track { t.seconds = ((end + 500) / 1000) as i32; }
                    let reported = if playing && updated > 0 { pos + ((filetime_now() - updated) / 10_000).clamp(0, 6 * 3_600_000) } else { pos };
                    let mut n = shared.lock().unwrap();
                    let same_song = n.track.as_ref().map(|t| (&t.title, &t.artist)) == track.as_ref().map(|t| (&t.title, &t.artist));
                    let drift = (reported - n.position_ms()).abs();
                    if !same_song || playing != n.playing || drift > 400 {
                        n.base_ms = reported.max(0);
                        n.base_at = Some(Instant::now());
                        n.playing = playing;
                        n.generation += 1;
                        notify = true;
                    }
                    if !same_song || n.track != track { n.track = track; notify = true; }
                }
            }
            if notify { changed(); }
            std::thread::sleep(Duration::from_millis(500));
        }
    }).expect("media thread");
    out
}

/// Asks the player to jump; the clock follows on the next poll.
pub fn seek(ms: i64) {
    std::thread::spawn(move || {
        mta();
        let Ok(m) = Manager::RequestAsync().and_then(|op| op.join()) else { return };
        if let Ok(s) = m.GetCurrentSession() { let _ = s.TryChangePlaybackPositionAsync(ms * 10_000).and_then(|op| op.join()); }
    });
}

pub fn toggle_play() {
    std::thread::spawn(|| {
        mta();
        let Ok(m) = Manager::RequestAsync().and_then(|op| op.join()) else { return };
        if let Ok(s) = m.GetCurrentSession() { let _ = s.TryTogglePlayPauseAsync().and_then(|op| op.join()); }
    });
}

pub fn skip(next: bool) {
    std::thread::spawn(move || {
        mta();
        let Ok(m) = Manager::RequestAsync().and_then(|op| op.join()) else { return };
        if let Ok(s) = m.GetCurrentSession() {
            let _ = if next { s.TrySkipNextAsync() } else { s.TrySkipPreviousAsync() }.and_then(|op| op.join());
        }
    });
}

fn read_stream(r: &windows::Storage::Streams::IRandomAccessStreamReference) -> Option<Vec<u8>> {
    use windows::Storage::Streams::{DataReader, InputStreamOptions};
    let stream = r.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?.min(8 << 20) as u32;
    if size == 0 { return None; }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    reader.SetInputStreamOptions(InputStreamOptions::None).ok()?;
    let got = reader.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; got as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

/// Worker threads join the process-wide multithreaded apartment; the UI thread is single-threaded for the windows.
fn mta() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }
