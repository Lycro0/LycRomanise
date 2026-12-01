use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricWord {
    pub text: String,
    pub start: i64,
    pub end: i64,
    /// No space before this piece: a syllable of the same word.
    pub joined: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineAlign { #[default] Leading, Trailing }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricLine {
    pub words: Vec<LyricWord>,
    pub start: i64,
    pub end: i64,
    /// TTML agent ("v1", "v2").
    pub voice: Option<String>,
    pub align: LineAlign,
    pub backing: Option<Box<LyricLine>>,
    pub pronunciation: Option<Box<LyricLine>>,
    pub translation: Option<String>,
    /// Word times were estimated, not given by the source.
    pub estimated: bool,
}

impl LyricLine {
    /// When word i should be fully sung. Some sources let a word run past the next word's start,
    /// which made the next words start filling before this one finished; cut it at that start.
    pub fn sung_end(&self, i: usize) -> i64 {
        let w = &self.words[i];
        match self.words.get(i + 1) {
            Some(n) if n.start > w.start && n.start < w.end => n.start,
            _ => w.end,
        }
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        for w in &self.words {
            if !s.is_empty() && !w.joined { s.push(' '); }
            s.push_str(&w.text);
        }
        s
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Timing { #[default] None = 0, Line = 1, Word = 2 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreditLink { pub title: String, pub url: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsResult {
    pub provider: String,
    pub source_key: String,
    pub credit_links: Vec<CreditLink>,
    pub credit_required: bool,
    pub lines: Vec<LyricLine>,
    pub timing: Timing,
    pub instrumental: bool,
    // What the source learned about the track, for the sources asked after it.
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub seconds: i32,
}

impl LyricsResult {
    pub fn synced(&self) -> bool { self.timing != Timing::None }
    pub fn has_lines(&self) -> bool { !self.lines.is_empty() }
}

#[derive(Clone, Debug, Default)]
pub struct TrackQuery {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: i32,
    pub spotify_id: Option<String>,
    pub isrc: Option<String>,
    pub musixmatch_commontrack: Option<String>,
}

impl TrackQuery {
    pub fn key(&self) -> String { super::normalize::song_key(&self.artist, &self.title) }
}
