use super::models::{LyricLine, LyricWord, Timing};
use crate::text::{is_letter_or_digit, is_punctuation, utf16_len};
use unicode_segmentation::UnicodeSegmentation;

/// CJK, kana and Thai: each timed syllable stands as a word of its own.
pub fn unspaced_script(text: &str) -> bool {
    text.chars().any(|ch| {
        let c = ch as u32;
        (0x3040..=0x30FF).contains(&c) || (0x3400..=0x4DBF).contains(&c) || (0x4E00..=0x9FFF).contains(&c)
            || (0xF900..=0xFAFF).contains(&c) || (0x0E00..=0x0E7F).contains(&c) || (0xFF66..=0xFF9F).contains(&c)
    })
}

/// Line-synced sources: words are spread across the line by length so the sweep still moves.
pub fn estimated_lines(starts: &[i64], texts: &[String]) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for (i, raw) in texts.iter().enumerate() {
        let text = raw.trim();
        if text.is_empty() || text == "♪" { continue; }
        let start = starts[i];
        let len = utf16_len(text) as i64;
        // The next later start: a row sharing this stamp (original + translation) is not an end.
        let mut end = starts[i + 1..].iter().copied().find(|&s| s > start).unwrap_or(start + 5000);
        if end <= start { end = start + (len * 120).max(1500); }
        // A line is sung over at most about 400 ms a character; a long gap after it is a pause.
        end = end.min(start + (len * 400).max(2500));
        let mut line = spread_words(text, start, end);
        line.estimated = true;
        lines.push(line);
    }
    lines
}

pub fn spread_words(text: &str, start: i64, end: i64) -> LyricLine {
    let pieces = split_pieces(text);
    let total: f64 = pieces.iter().map(|(p, _)| utf16_len(p).max(1) as f64).sum();
    let mut line = LyricLine { start, end, ..Default::default() };
    let mut at = start as f64;
    let span = ((end - start) as f64).max(1.0);
    for (piece, joined) in pieces {
        let len = span * utf16_len(&piece).max(1) as f64 / total;
        line.words.push(LyricWord { start: at as i64, end: (at + len) as i64, text: piece, joined });
        at += len;
    }
    line
}

fn split_pieces(text: &str) -> Vec<(String, bool)> {
    let mut result = Vec::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        if !unspaced_script(word) { result.push((word.to_string(), false)); continue; }
        let mut first = true;
        let mut pending = String::new();
        for el in word.graphemes(true) {
            let mut cs = el.chars();
            let lone = match (cs.next(), cs.next()) { (Some(c), None) if (c as u32) < 0x10000 => Some(c), _ => None };
            // Punctuation hugs the character before it.
            if !pending.is_empty() && lone.is_some_and(is_punctuation) { pending.push_str(el); continue; }
            if !pending.is_empty() { result.push((std::mem::take(&mut pending), !first)); first = false; }
            pending.push_str(el);
        }
        if !pending.is_empty() { result.push((pending, !first)); }
    }
    result
}

pub fn static_lines<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<LyricLine> {
    texts.into_iter().filter_map(|t| {
        let text = t.trim();
        if text.is_empty() || text == "♪" { return None; }
        let mut line = spread_words(text, 0, 0);
        line.estimated = true;
        Some(line)
    }).collect()
}

pub fn timing_of(lines: &[LyricLine]) -> Timing {
    if lines.is_empty() || lines.iter().all(|l| l.start == 0 && l.end == 0) { return Timing::None; }
    if lines.iter().any(|l| !l.estimated) { Timing::Word } else { Timing::Line }
}

/// None when the pronunciation reads the same as the line.
pub fn pronunciation(words: Option<Vec<LyricWord>>, plain: Option<&str>, of: &LyricLine) -> Option<LyricLine> {
    if let Some(words) = words.filter(|w| !w.is_empty()) {
        let start = words[0].start;
        let end = words[words.len() - 1].end.max(start);
        let line = LyricLine { words, start, end, ..Default::default() };
        return if bare_text(&line.text()) == bare_text(&of.text()) { None } else { Some(line) };
    }
    let plain = plain.filter(|p| !p.trim().is_empty())?;
    if bare_text(plain) == bare_text(&of.text()) { return None; }
    let mut est = spread_words(plain.trim(), of.start, of.end);
    est.estimated = true;
    Some(est)
}

pub fn bare_text(text: &str) -> String {
    text.to_lowercase().chars().filter(|&c| is_letter_or_digit(c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_words_by_length() {
        let l = spread_words("ab abcd", 0, 600);
        assert_eq!((l.words[0].start, l.words[0].end), (0, 200));
        assert_eq!((l.words[1].start, l.words[1].end), (200, 600));
        assert_eq!(l.text(), "ab abcd");
    }

    #[test]
    fn splits_cjk_into_joined_syllables_with_punctuation_attached() {
        let l = spread_words("夢を、見た", 0, 1000);
        let parts: Vec<_> = l.words.iter().map(|w| (w.text.as_str(), w.joined)).collect();
        assert_eq!(parts, vec![("夢", false), ("を、", true), ("見", true), ("た", true)]);
        assert_eq!(l.text(), "夢を、見た");
    }

    #[test]
    fn estimated_lines_end_at_next_later_start_and_cap_long_gaps() {
        let starts = [1000, 1000, 3000, 100_000];
        let texts: Vec<String> = ["hello", "translation", "a", "last"].iter().map(|s| s.to_string()).collect();
        let lines = estimated_lines(&starts, &texts);
        assert_eq!(lines[0].end, 3000);
        assert_eq!(lines[2].end, 3000 + 2500);
        assert_eq!(lines[3].end, 100_000 + 2500);
        assert_eq!(timing_of(&lines), Timing::Line);
    }

    #[test]
    fn skips_empty_and_note_lines() {
        assert_eq!(static_lines(["", " ♪ ", "x"]).len(), 1);
        assert_eq!(timing_of(&static_lines(["x"])), Timing::None);
    }

    #[test]
    fn pronunciation_same_as_line_is_dropped() {
        let of = spread_words("Hello, World", 0, 100);
        assert!(pronunciation(None, Some("hello world"), &of).is_none());
        assert!(pronunciation(None, Some("annyeong"), &of).is_some());
    }
}
