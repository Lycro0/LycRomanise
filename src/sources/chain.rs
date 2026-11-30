use super::LyricsSource;
use super::providers::{BiniLyrics, Genius, Imported, KuGou, LrcLib, Musixmatch, NetEase, QqMusic, SpicyLyrics, Unison};
use crate::core::infra::{PATHS, log, with_degraded, write_atomic};
use crate::core::models::{LyricsResult, Timing, TrackQuery};
use crate::core::settings::AppSettings;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Bumped when parsing changes, so older cache files are fetched again.
const CACHE_VERSION: u32 = 30;
const MISS_SECS: u64 = 86_400;
const HIT_SECS: u64 = 30 * 86_400;

#[derive(Serialize, Deserialize)]
struct CacheFile { version: u32, order: String, at: u64, result: Option<LyricsResult> }

pub struct LyricsChain {
    pub settings: Arc<RwLock<AppSettings>>,
    pub musixmatch: Arc<Musixmatch>,
    pub spicy: Arc<SpicyLyrics>,
    pub imported: Arc<Imported>,
    sources: Vec<Arc<dyn LyricsSource>>,
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// Word sync beats line sync beats plain text.
pub fn rank(r: &LyricsResult) -> i32 {
    if r.instrumental { return 1; }
    match r.timing { Timing::Word => 4, Timing::Line => 3, Timing::None => 2 }
}

impl LyricsChain {
    pub fn new(settings: Arc<RwLock<AppSettings>>) -> Self {
        let s1 = settings.clone();
        let spicy = Arc::new(SpicyLyrics::new(move || s1.read().unwrap().spicy_key()));
        let s2 = settings.clone();
        let imported = Arc::new(Imported::new(move || s2.read().unwrap().imported_folder.clone()));
        let musixmatch = Arc::new(Musixmatch::new());
        let sources: Vec<Arc<dyn LyricsSource>> = vec![
            spicy.clone(), Arc::new(BiniLyrics), imported.clone(), musixmatch.clone(), Arc::new(Unison),
            Arc::new(NetEase), Arc::new(LrcLib), Arc::new(QqMusic), Arc::new(KuGou), Arc::new(Genius),
        ];
        LyricsChain { settings, musixmatch, spicy, imported, sources }
    }

    pub fn all(&self) -> &[Arc<dyn LyricsSource>] { &self.sources }

    pub fn source(&self, key: &str) -> Option<&Arc<dyn LyricsSource>> { self.sources.iter().find(|s| s.key() == key) }

    fn ordered(&self) -> Vec<Arc<dyn LyricsSource>> {
        let s = self.settings.read().unwrap();
        s.sources.iter().filter(|e| e.enabled).filter_map(|e| self.source(&e.key).cloned()).collect()
    }

    fn signature(&self) -> String {
        let s = self.settings.read().unwrap();
        let mut sig: Vec<&str> = s.sources.iter().filter(|e| e.enabled).map(|e| e.key.as_str()).collect();
        if s.prefer_word_sync { sig.push("+word"); }
        sig.join(",")
    }

    fn cache_path(q: &TrackQuery) -> std::path::PathBuf {
        let hex = sha1_smol::Sha1::from(format!("{}|{}", q.key(), q.seconds)).digest().to_string();
        PATHS.cache().join(format!("{}.json", &hex[..20]))
    }

    fn read_cache(&self, q: &TrackQuery) -> Option<Option<LyricsResult>> {
        let text = std::fs::read_to_string(Self::cache_path(q)).ok()?;
        let c: CacheFile = serde_json::from_str(&text).ok()?;
        if c.version != CACHE_VERSION || c.order != self.signature() { return None; }
        let life = if c.result.is_some() { HIT_SECS } else { MISS_SECS };
        (now().saturating_sub(c.at) < life).then_some(c.result)
    }

    fn write_cache(&self, q: &TrackQuery, r: Option<&LyricsResult>) {
        if r.is_some_and(|r| r.source_key == "imported") { return; }
        let c = CacheFile { version: CACHE_VERSION, order: self.signature(), at: now(), result: r.cloned() };
        if let Ok(text) = serde_json::to_string(&c) { let _ = write_atomic(&Self::cache_path(q), &text); }
    }

    pub fn forget(&self, q: &TrackQuery) { let _ = std::fs::remove_file(Self::cache_path(q)); }

    /// The best result for the track, asking the sources in the user's order.
    pub fn fetch(&self, mut q: TrackQuery, use_cache: bool) -> Option<LyricsResult> {
        if use_cache && let Some(hit) = self.read_cache(&q) { return hit; }
        // Imported files win over the cache's view of other sources.
        if let Some(r) = self.imported.ask(&q).filter(|_| self.ordered().iter().any(|s| s.key() == "imported")) { return Some(r); }
        let degraded = Arc::new(AtomicBool::new(false));
        let found = with_degraded(degraded.clone(), || {
            self.musixmatch.identify(&mut q);
            let pinned = self.settings.read().unwrap().song_source_override.get(&q.key()).cloned();
            if let Some(src) = pinned.as_deref().and_then(|k| self.source(k))
                && let Some(r) = src.ask(&q).filter(|r| r.has_lines() || r.instrumental) { return Some(r); }
            let prefer_word = self.settings.read().unwrap().prefer_word_sync;
            let mut best: Option<LyricsResult> = None;
            for src in self.ordered() {
                let Some(r) = src.ask(&q).filter(|r| r.has_lines() || r.instrumental) else { continue };
                let stop = r.timing == Timing::Word || r.instrumental || (!prefer_word && r.synced());
                if best.as_ref().is_none_or(|b| rank(&r) > rank(b)) { best = Some(r); }
                if stop { break; }
            }
            best
        });
        let is_degraded = degraded.load(Ordering::Relaxed);
        if !is_degraded || found.as_ref().is_some_and(|r| r.timing == Timing::Word) { self.write_cache(&q, found.as_ref()); }
        if is_degraded { log(&format!("chain: some sources failed for {}", q.key())); }
        found
    }

    /// Every enabled source at once, for the picker.
    pub fn fetch_all(&self, mut q: TrackQuery) -> Vec<(String, Option<LyricsResult>)> {
        self.musixmatch.identify(&mut q);
        let sources = self.ordered();
        std::thread::scope(|scope| {
            let handles: Vec<_> = sources.iter().map(|src| {
                let q = &q;
                scope.spawn(move || {
                    let flag = Arc::new(AtomicBool::new(false));
                    (src.key().to_string(), with_degraded(flag, || src.ask(q)))
                })
            }).collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_order_word_line_plain() {
        let r = |t| LyricsResult { timing: t, ..Default::default() };
        assert!(rank(&r(Timing::Word)) > rank(&r(Timing::Line)));
        assert!(rank(&r(Timing::Line)) > rank(&r(Timing::None)));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore]
    fn fetches_a_real_song() {
        let chain = LyricsChain::new(Arc::new(RwLock::new(AppSettings::default())));
        let q = TrackQuery { title: "Dynamite".into(), artist: "BTS".into(), seconds: 199, ..Default::default() };
        let r = chain.fetch(q.clone(), false).expect("no lyrics");
        println!("{} {:?} {} lines", r.provider, r.timing, r.lines.len());
        for (k, r) in chain.fetch_all(q) { println!("{k}: {:?}", r.map(|r| (r.timing, r.lines.len()))); }
    }
}
