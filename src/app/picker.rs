//! Shows what every source has for the song playing, and lets you pin one for that song.
use super::app;
use super::settings_ui::{PickRow, PickerWindow};
use crate::core::models::{LyricsResult, Timing, TrackQuery};
use crate::core::normalize::song_key;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;

thread_local! { static WINDOW: RefCell<Option<PickerWindow>> = const { RefCell::new(None) }; }

fn summary(r: &Option<LyricsResult>) -> (String, String, bool) {
    match r {
        None => ("Nothing found".into(), String::new(), false),
        Some(r) if r.instrumental => ("Says the song is instrumental".into(), String::new(), true),
        Some(r) => {
            let timing = match r.timing { Timing::Word => "word by word", Timing::Line => "line by line", Timing::None => "not timed" };
            let preview: Vec<String> = r.lines.iter().take(3).map(|l| l.text()).collect();
            (format!("{} lines, {timing} ({})", r.lines.len(), r.provider), preview.join("\n"), true)
        }
    }
}

fn song() -> Option<(String, TrackQuery)> {
    let t = app().media.lock().unwrap().track.clone()?;
    Some((song_key(&t.artist, &t.title), TrackQuery { title: t.title, artist: t.artist, album: t.album, seconds: t.seconds, ..Default::default() }))
}

pub fn open() {
    let w = WINDOW.with(|c| {
        if let Some(w) = c.borrow().as_ref() { return w.clone_strong(); }
        let w = PickerWindow::new().expect("picker window");
        w.on_use_source(|key| {
            let Some((song, _)) = song() else { return };
            { let mut s = app().settings.write().unwrap(); s.song_source_override.insert(song, key.to_string()); s.save(); }
            app().refetch();
            refresh_marks();
        });
        w.on_automatic(|| {
            let Some((song, _)) = song() else { return };
            { let mut s = app().settings.write().unwrap(); s.song_source_override.remove(&song); s.save(); }
            app().refetch();
            refresh_marks();
        });
        *c.borrow_mut() = Some(w.clone_strong());
        w
    });
    let Some((_, q)) = song() else {
        w.set_song("Nothing is playing.".into());
        w.set_status("".into());
        w.set_rows(ModelRc::new(VecModel::from(Vec::<PickRow>::new())));
        let _ = w.show();
        return;
    };
    w.set_song(format!("{} - {}", q.artist, q.title).into());
    w.set_status("Asking every source...".into());
    w.set_rows(ModelRc::new(VecModel::from(Vec::<PickRow>::new())));
    let _ = w.show();
    std::thread::spawn(move || {
        let results = app().chain.fetch_all(q);
        let names: Vec<(String, String)> = results.iter().map(|(k, _)| (k.clone(), app().chain.source(k).map(|s| s.name().to_string()).unwrap_or_default())).collect();
        let rows: Vec<(String, String, String, String, bool)> = results.iter().zip(names).map(|((k, r), (_, name))| {
            let (sum, prev, usable) = summary(r);
            (k.clone(), name, sum, prev, usable)
        }).collect();
        let _ = slint::invoke_from_event_loop(move || {
            WINDOW.with(|c| if let Some(w) = c.borrow().as_ref() {
                let found = rows.iter().filter(|r| r.4).count();
                w.set_status(format!("{found} of {} sources have something. Your pick sticks to this song.", rows.len()).into());
                let model: Vec<PickRow> = rows.into_iter().map(|(key, name, summary, preview, usable)| PickRow {
                    key: key.into(), name: name.into(), summary: summary.into(), preview: preview.into(), chosen: false, usable,
                }).collect();
                w.set_rows(ModelRc::new(VecModel::from(model)));
            });
            refresh_marks();
        });
    });
}

/// Marks the source the lyrics on screen came from.
fn refresh_marks() {
    let shown = app().shown.lock().unwrap().result.as_ref().map(|r| r.source_key.clone());
    let pinned = song().and_then(|(k, _)| app().settings.read().unwrap().song_source_override.get(&k).cloned());
    let chosen = pinned.or(shown);
    WINDOW.with(|c| if let Some(w) = c.borrow().as_ref() {
        let rows: Vec<PickRow> = slint::Model::iter(&w.get_rows()).map(|mut r| { r.chosen = Some(r.key.to_string()) == chosen; r }).collect();
        w.set_rows(ModelRc::new(VecModel::from(rows)));
    });
}
