pub mod chain;
pub mod formats;
pub mod providers;

use crate::core::karaoke::timing_of;
use crate::core::models::{LyricLine, LyricsResult, Timing, TrackQuery};
use crate::romanize::{chinese, japanese};
use regex::Regex;
use std::sync::LazyLock;

pub trait LyricsSource: Send + Sync {
    fn key(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn detail(&self) -> &'static str;
    fn ask(&self, q: &TrackQuery) -> Option<LyricsResult>;
}

/// The credits Chinese catalogs put at the top of the lyrics: "作词：…", "Composed by: …", "编曲 : …".
static CREDIT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)^\s*(作?词|作?曲|词曲|編曲|编曲|作詞|制作人|製作人|制作|監製|监制|混音|母带|和声|和音|吉他|贝斯|鼓|弦乐|录音|錄音|出品|发行|發行|统筹|企划|OP|SP|ISRC|Lyrics?(\s+by)?|Lyricist|Composed\s+by|Composer|Music(\s+by)?|Produced\s+by|Producer|Written\s+by|Arranged\s+by|Arranger|Mixed\s+by|Mastered\s+by|Vocals?\s+by)\s*[:：]"
).unwrap());

/// Readings after kanji, "天使（てんし）", come either as their own timed pieces (KuGou, one character each) or inside a word.
pub fn drop_furigana(line: &mut LyricLine) {
    let kanji = |c: char| chinese::is_han(c) || matches!(c, '々' | '〆' | 'ヶ');
    let kana = |t: &str| !t.is_empty() && t.chars().all(|c| japanese::is_kana(c) || c == 'ー');
    let w = &mut line.words;
    let mut i = 1;
    while i < w.len() {
        let opens = matches!(w[i].text.as_str(), "（" | "(") && w[i - 1].text.chars().last().is_some_and(kanji);
        if opens {
            let mut j = i + 1;
            while j < w.len() && kana(&w[j].text) { j += 1; }
            if j < w.len() && j > i + 1 && matches!(w[j].text.as_str(), "）" | ")") {
                w[i - 1].end = w[j].end;
                w.drain(i..=j);
                continue;
            }
        }
        i += 1;
    }
    for x in w.iter_mut() { x.text = japanese::strip_furigana(&x.text); }
    w.retain(|x| !x.text.is_empty());
}

pub fn result(key: &str, provider: &str, lines: Option<Vec<LyricLine>>, timing: Option<Timing>) -> Option<LyricsResult> {
    let lines = lines.filter(|l| !l.is_empty())?;
    let mut lines: Vec<LyricLine> = lines.into_iter().enumerate()
        .filter(|(i, l)| !(*i < 16 && CREDIT_LINE.is_match(&l.text())))
        .map(|(_, l)| l)
        .collect();
    for l in &mut lines { drop_furigana(l); }
    if lines.is_empty() { return None; }
    sort_by_start(&mut lines);
    let timing = timing.unwrap_or_else(|| timing_of(&lines));
    Some(LyricsResult { source_key: key.into(), provider: provider.into(), lines, timing, ..Default::default() })
}

/// The views find the current line by scanning starts; the sort is stable, so lines sharing a start keep the source's order.
pub fn sort_by_start(lines: &mut [LyricLine]) { lines.sort_by_key(|l| l.start); }

pub fn close_length(a: i32, b: i32, slack: i32) -> bool { a <= 0 || b <= 0 || (a - b).abs() <= slack }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::LyricWord;

    fn words(parts: &[&str]) -> LyricLine {
        LyricLine { words: parts.iter().enumerate().map(|(i, t)| LyricWord { text: t.to_string(), start: i as i64 * 100, end: i as i64 * 100 + 100, joined: i > 0 }).collect(), ..Default::default() }
    }

    #[test]
    fn furigana_pieces_are_dropped() {
        let mut l = words(&["天", "使", "（", "て", "ん", "し", "）", "の"]);
        drop_furigana(&mut l);
        assert_eq!(l.text().replace(' ', ""), "天使の");
        assert_eq!(l.words[1].end, 700);
    }

    #[test]
    fn credit_lines_are_dropped_only_near_the_top() {
        let mut lines = vec![words(&["作词：某人"]), words(&["hello"])];
        lines[0].start = 0; lines[1].start = 1000;
        let r = result("x", "X", Some(lines), None).unwrap();
        assert_eq!(r.lines.len(), 1);
    }
}
