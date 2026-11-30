use crate::core::karaoke::{bare_text, estimated_lines, pronunciation, spread_words, static_lines, unspaced_script};
use crate::core::models::{LineAlign, LyricLine, LyricWord};
use crate::romanize;
use crate::text::utf16_len;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::sync::LazyLock;

// ------------------------------------------------------------------ LRC
static LRC_STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\d{1,3}):(\d{1,2})(?:[.:](\d{1,3}))?\]").unwrap());
static LRC_WORD_STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<(\d{1,3}):(\d{1,2})(?:[.:](\d{1,3}))?>").unwrap());
static LRC_OFFSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\[offset:\s*([+-]?\d+)\]").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn stamp_ms(m: &Captures) -> i64 {
    let minutes: i64 = m[1].parse().unwrap_or(0);
    let seconds: i64 = m[2].parse().unwrap_or(0);
    let fraction = m.get(3).map_or(0, |d| {
        let d = d.as_str();
        d.parse::<i64>().unwrap_or(0) * match d.len() { 1 => 100, 2 => 10, _ => 1 }
    });
    (minutes * 60 + seconds) * 1000 + fraction
}

fn is_note(text: &str) -> bool { let t = text.trim(); t.is_empty() || t == "♪" }

/// Enhanced LRC word stamps (<mm:ss.xx>) give word timing; None when no line is timed.
pub fn parse_lrc(lrc: &str) -> Option<Vec<LyricLine>> {
    if lrc.trim().is_empty() { return None; }
    // A byte order mark would hide the first line's stamp.
    let lrc = lrc.trim_start_matches('\u{FEFF}');
    let offset: i64 = LRC_OFFSET.captures(lrc).and_then(|c| c[1].parse().ok()).unwrap_or(0);
    let mut stamped: Vec<(i64, String)> = Vec::new();
    for raw in lrc.split('\n') {
        let row = raw.trim_end_matches('\r');
        let mut end = 0;
        let mut at = Vec::new();
        for m in LRC_STAMP.captures_iter(row) {
            let whole = m.get(0).unwrap();
            // Only the stamps a line opens with are its own.
            if whole.start() != end { break; }
            end = whole.end();
            at.push(stamp_ms(&m));
        }
        if at.is_empty() { continue; }
        let text = row[end..].trim();
        for ms in at { stamped.push((ms - offset, text.to_string())); }
    }
    if stamped.is_empty() { return None; }
    // Stable, so rows sharing a stamp (original then translation) keep the file's order.
    stamped.sort_by_key(|s| s.0);

    if !stamped.iter().any(|s| LRC_WORD_STAMP.is_match(&s.1)) {
        return parse_line_lrc(&stamped);
    }

    let mut lines: Vec<LyricLine> = Vec::new();
    for i in 0..stamped.len() {
        let (ms, text) = (stamped[i].0, stamped[i].1.as_str());
        // The next later stamp: a row at the same time would give this line no length at all.
        let next = stamped[i + 1..].iter().map(|s| s.0).find(|&s| s > ms).unwrap_or(ms + 5000);
        let marks: Vec<Captures> = LRC_WORD_STAMP.captures_iter(text).collect();
        if marks.is_empty() {
            let plain = text.trim();
            // The stamp still ends the row before.
            if is_note(plain) { continue; }
            // A second row at a line's time is its translation, not a line of its own.
            if let Some(last) = lines.last_mut().filter(|l| l.start == ms) {
                if last.translation.is_none() && bare_text(plain) != bare_text(&last.text()) { last.translation = Some(plain.to_string()); }
                continue;
            }
            // Capped like estimated_lines: a long gap after a line is a pause, not a slow sweep.
            let p_end = next.min(ms + (utf16_len(plain) as i64 * 400).max(2500));
            let mut est = spread_words(plain, ms, p_end);
            est.estimated = true;
            lines.push(est);
            continue;
        }
        let mut line = LyricLine { start: ms, ..Default::default() };
        let mut cursor = ms;
        let mut pos = 0;
        let mut spaced = true;
        for k in 0..=marks.len() {
            let to = if k < marks.len() { marks[k].get(0).unwrap().start() } else { text.len() };
            let seg = &text[pos..to];
            let seg_end = if k < marks.len() {
                stamp_ms(&marks[k]) - offset
            } else {
                // No closing stamp: the last word is sung for about its length, not until the next line.
                let tl = utf16_len(seg.trim()) as i64;
                if tl == 0 { next } else { cursor.max(next.min(cursor + (tl * 400).max(600))) }
            };
            add_segment(&mut line, seg, cursor, seg_end, &mut spaced);
            if k < marks.len() {
                cursor = stamp_ms(&marks[k]) - offset;
                pos = marks[k].get(0).unwrap().end();
            }
        }
        let Some(last) = line.words.last() else { continue };
        line.end = last.end.max(line.start);
        lines.push(line);
    }
    (!lines.is_empty()).then_some(lines)
}

fn parse_line_lrc(stamped: &[(i64, String)]) -> Option<Vec<LyricLine>> {
    struct Row { ms: i64, text: String, pron: Option<String>, trans: Option<String> }
    // Some files write each line twice at the same time: the original and its romanization.
    let mut merged: Vec<Row> = Vec::new();
    for (ms, text) in stamped {
        if let Some(prev) = merged.last_mut().filter(|p| p.ms == *ms && !p.text.is_empty() && !text.is_empty()) {
            let prev_latin = !romanize::needs(&prev.text);
            let cur_latin = !romanize::needs(text);
            if prev_latin != cur_latin && prev.pron.is_none() {
                if prev_latin { prev.pron = Some(std::mem::replace(&mut prev.text, text.clone())); }
                else { prev.pron = Some(text.clone()); }
                continue;
            }
            // Any other row at the same time is a translation; as its own line it would never be current.
            if bare_text(text) != bare_text(&prev.text) && prev.trans.is_none() { prev.trans = Some(text.clone()); }
            continue;
        }
        merged.push(Row { ms: *ms, text: text.clone(), pron: None, trans: None });
    }
    let starts: Vec<i64> = merged.iter().map(|m| m.ms).collect();
    let texts: Vec<String> = merged.iter().map(|m| m.text.clone()).collect();
    let mut est = estimated_lines(&starts, &texts);
    // estimated_lines skips empty rows; pair the rest back up with their romanization.
    let with_text: Vec<&Row> = merged.iter().filter(|m| !is_note(&m.text)).collect();
    for (line, row) in est.iter_mut().zip(with_text) {
        if let Some(p) = &row.pron { line.pronunciation = pronunciation(None, Some(p), line).map(Box::new); }
        if let Some(t) = &row.trans { line.translation = Some(t.clone()); }
    }
    (!est.is_empty()).then_some(est)
}

fn add_segment(line: &mut LyricLine, seg: &str, start: i64, end: i64, spaced: &mut bool) {
    if seg.is_empty() { return; }
    let text = seg.trim();
    if !text.is_empty() {
        let joined = !*spaced && !line.words.is_empty();
        line.words.push(LyricWord { text: text.to_string(), start, end: end.max(start), joined });
        *spaced = false;
    }
    if seg.ends_with(char::is_whitespace) { *spaced = true; }
    if seg.starts_with(char::is_whitespace) && !text.is_empty() && let Some(w) = line.words.last_mut() { w.joined = false; }
}

// ------------------------------------------------------------- yrc / krc
static PIECE_HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[(\d+),(\d+)\]").unwrap());
static YRC_PIECE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((\d+),(\d+),-?\d+\)").unwrap());
static KRC_PIECE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<(\d+),(\d+),-?\d+>").unwrap());

/// yrc "[start,len](t,d,0)word" or krc "[start,len]<t,d,0>word", whose piece times count from the line start.
pub fn parse_pieces(body: &str, krc: bool) -> Option<Vec<LyricLine>> {
    let piece_rx = if krc { &*KRC_PIECE } else { &*YRC_PIECE };
    let mut lines = Vec::new();
    for raw in body.split('\n') {
        let row = raw.trim_end_matches('\r');
        let Some(head) = PIECE_HEADER.captures(row) else { continue };
        // A number too big for an i64 is a broken row, not a reason to lose the whole file.
        let (Ok(line_start), Ok(line_len)) = (head[1].parse::<i64>(), head[2].parse::<i64>()) else { continue };
        let head_len = head.get(0).unwrap().end();
        let pieces: Vec<Captures> = piece_rx.captures_iter(&row[head_len..]).collect();
        let mut words: Vec<LyricWord> = Vec::new();
        let mut open: Option<usize> = None;
        let mut spaced = true;
        for i in 0..pieces.len() {
            let from = head_len + pieces[i].get(0).unwrap().end();
            let to = pieces.get(i + 1).map_or(row.len(), |p| head_len + p.get(0).unwrap().start());
            let raw_text = &row[from..to];
            let text = raw_text.trim();
            let (Ok(ps), Ok(pd)) = (pieces[i][1].parse::<i64>(), pieces[i][2].parse::<i64>()) else { continue };
            let start = ps + if krc { line_start } else { 0 };
            let end = start + pd.max(1);
            let unspaced = unspaced_script(text);
            if !text.is_empty() && let Some(o) = open.filter(|_| !unspaced) {
                words[o].text.push_str(text);
                words[o].end = end;
            } else if !text.is_empty() {
                words.push(LyricWord { text: text.to_string(), start, end, joined: !spaced && !words.is_empty() });
                open = if unspaced { None } else { Some(words.len() - 1) };
                spaced = false;
            }
            if raw_text.len() > text.len() || text.is_empty() { open = None; spaced = true; }
        }
        let Some(last_end) = words.last().map(|w| w.end) else { continue };
        lines.push(LyricLine { words, start: line_start, end: (line_start + line_len).max(last_end), ..Default::default() });
    }
    (!lines.is_empty()).then_some(lines)
}

// ------------------------------------------------------------------ TTML
/// "1.241", "0:01.241", "1:02:03.456", "1.5s", "500ms"; -1 when unreadable.
pub fn clock_ms(clock: Option<&str>) -> i64 {
    let Some(mut text) = clock.map(str::trim).filter(|t| !t.is_empty()) else { return -1 };
    let mut scale = 1000.0;
    if let Some(t) = text.strip_suffix("ms") { scale = 1.0; text = t; }
    else if let Some(t) = text.strip_suffix('s') { text = t; }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 { return -1; }
    let mut total = 0.0;
    for p in &parts {
        let Ok(v) = p.trim().parse::<f64>() else { return -1 };
        total = total * 60.0 + v;
    }
    let ms = total * if parts.len() > 1 { 1000.0 } else { scale };
    // Math.Round in C# rounds halves to even.
    ms.round_ties_even() as i64
}

#[derive(Default)]
struct Container { words: Vec<LyricWord>, spaced: bool }
impl Container { fn new() -> Self { Container { words: Vec::new(), spaced: true } } }

#[derive(Default)]
struct HeadText { words: Vec<LyricWord>, backing: Vec<LyricWord>, plain: String }

fn attr(e: &BytesStart, local: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.local_name().as_ref() == local)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

fn line_from(words: Vec<LyricWord>) -> Option<LyricLine> {
    let first = words.first()?.start;
    let end = words.last()?.end.max(first);
    Some(LyricLine { words, start: first, end, ..Default::default() })
}

pub fn parse_ttml(xml: &str, translation_language: Option<&str>) -> Option<Vec<LyricLine>> {
    if xml.trim().is_empty() || !xml.contains("<tt") { return None; }
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut keys: Vec<Option<String>> = Vec::new();
    let mut translations: HashMap<String, HashMap<String, HeadText>> = HashMap::new();
    let mut pronunciations: Vec<(String, HashMap<String, HeadText>)> = Vec::new();
    let mut translation_order: Vec<String> = Vec::new();

    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<Container> = Vec::new();
    let mut backing_open = false;
    // A finished backing span leaves the stack, so later words go back to the main line.
    let mut backing_done: Option<Vec<LyricWord>> = None;
    let (mut line_start, mut line_end) = (-1i64, -1i64);
    let (mut voice, mut key, mut language): (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut part = 0; // 1 translation, 2 transliteration
    let mut reading = 0;
    let mut plain = String::new();
    let mut word: Option<String> = None;
    let (mut word_start, mut word_end) = (0i64, 0i64);
    let (mut span_depth, mut bg_depth, mut word_depth) = (0, 0, 0);

    macro_rules! open_line { () => {{
        stack.clear();
        stack.push(Container::new());
        backing_open = false;
        backing_done = None;
        word = None;
        span_depth = 0; bg_depth = 0; word_depth = 0;
        plain.clear();
    }}; }

    loop {
        let ev = match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(ev) => ev,
            Err(_) => { if lines.is_empty() { return None; } break; }
        };
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let name = e.local_name();
                let name: &str = name.as_ref();
                if name == "p" {
                    open_line!();
                    reading = 0;
                    line_start = clock_ms(attr(e, "begin").as_deref());
                    line_end = clock_ms(attr(e, "end").as_deref());
                    voice = attr(e, "agent");
                    key = attr(e, "key");
                    if empty { stack.clear(); }
                    continue;
                }
                if name == "translation" || name == "transliteration" {
                    part = if name == "translation" { 1 } else { 2 };
                    let lang = attr(e, "lang").unwrap_or_default();
                    if part == 1 && !translation_order.contains(&lang) { translation_order.push(lang.clone()); }
                    language = Some(lang);
                    // An empty <translation/> never gets an end tag.
                    if empty { part = 0; }
                    continue;
                }
                if name == "text" && part != 0 && let Some(f) = attr(e, "for").filter(|f| !f.is_empty()) {
                    open_line!();
                    reading = part;
                    key = Some(f);
                    if empty { stack.clear(); reading = 0; }
                    continue;
                }
                if name != "span" || stack.is_empty() || empty { continue; }
                span_depth += 1;
                if attr(e, "role").as_deref() == Some("x-bg") && !backing_open {
                    backing_open = true;
                    stack.push(Container::new());
                    bg_depth = span_depth;
                    continue;
                }
                // Nested ruby and translation spans belong to the word.
                if word.is_some() { continue; }
                let start = clock_ms(attr(e, "begin").as_deref());
                let end = clock_ms(attr(e, "end").as_deref());
                if start < 0 { continue; }
                word = Some(String::new());
                word_start = start;
                word_end = end.max(start);
                word_depth = span_depth;
            }
            Event::Text(ref t) => {
                if stack.is_empty() { continue; }
                let chars = t.xml_content(XmlVersion::Implicit1_0).into_owned();
                text_event(&chars, &mut plain, &mut word, &mut stack);
            }
            Event::CData(ref t) => {
                if stack.is_empty() { continue; }
                let chars = t.xml_content(XmlVersion::Implicit1_0).into_owned();
                text_event(&chars, &mut plain, &mut word, &mut stack);
            }
            Event::GeneralRef(ref r) => {
                if stack.is_empty() { continue; }
                let chars = match r.resolve_char_ref() {
                    Ok(Some(c)) => c.to_string(),
                    _ => match r.xml_content(XmlVersion::Implicit1_0).as_ref() {
                        "amp" => "&".into(), "lt" => "<".into(), "gt" => ">".into(), "quot" => "\"".into(), "apos" => "'".into(),
                        _ => String::new(),
                    },
                };
                text_event(&chars, &mut plain, &mut word, &mut stack);
            }
            Event::End(ref e) => {
                let name = e.local_name();
                let name: &str = name.as_ref();
                if name == "p" && !stack.is_empty() {
                    let main = std::mem::take(&mut stack[0].words);
                    let mut line = line_from(main);
                    if line.is_none() {
                        let text = SPACES.replace_all(&plain, " ").trim().to_string();
                        if !text.is_empty() && line_start >= 0 {
                            let mut est = spread_words(&text, line_start, line_end.max(line_start));
                            est.estimated = true;
                            line = Some(est);
                        }
                    }
                    if let Some(mut line) = line {
                        if let Some(words) = take_backing(&mut backing_done, &mut stack) {
                            line.backing = line_from(words).map(Box::new);
                        }
                        // The <p> times may widen the line but never cut off words still being sung.
                        let timed = !line.estimated && !line.words.is_empty();
                        if line_start >= 0 { line.start = if timed { line_start.min(line.words[0].start) } else { line_start }; }
                        let mut end = line.end;
                        if line_end > line.start { end = if timed { end.max(line_end) } else { line_end }; }
                        if let Some(b) = &line.backing { end = end.max(b.end); }
                        line.end = end.max(line.start);
                        line.voice = voice.clone();
                        lines.push(line);
                        keys.push(key.clone());
                    }
                    stack.clear();
                    continue;
                }
                if name == "text" && reading != 0 {
                    let lang = language.clone().unwrap_or_default();
                    let head = HeadText {
                        words: stack.first_mut().map(|c| std::mem::take(&mut c.words)).unwrap_or_default(),
                        backing: take_backing(&mut backing_done, &mut stack).unwrap_or_default(),
                        plain: SPACES.replace_all(&plain, " ").trim().to_string(),
                    };
                    let k = key.clone().unwrap_or_default();
                    if reading == 1 {
                        translations.entry(lang).or_default().insert(k, head);
                    } else if let Some((_, map)) = pronunciations.iter_mut().find(|(l, _)| *l == lang) {
                        map.insert(k, head);
                    } else {
                        pronunciations.push((lang, HashMap::from([(k, head)])));
                    }
                    stack.clear();
                    reading = 0;
                    continue;
                }
                if name == "translation" || name == "transliteration" { part = 0; continue; }
                if name != "span" || stack.is_empty() { continue; }
                if word.is_some() && span_depth == word_depth {
                    let text = word.take().unwrap().trim().to_string();
                    let into = stack.last_mut().unwrap();
                    if !text.is_empty() {
                        let joined = !into.words.is_empty() && !into.spaced;
                        into.words.push(LyricWord { text, start: word_start, end: word_end, joined });
                        into.spaced = false;
                    }
                    word_depth = 0;
                }
                if bg_depth > 0 && span_depth == bg_depth {
                    backing_done = stack.pop().map(|c| c.words);
                    bg_depth = 0;
                }
                if span_depth > 0 { span_depth -= 1; }
            }
            _ => {}
        }
    }
    if lines.is_empty() { return None; }

    // Duets: the first voice keeps the leading side, any other voice takes the trailing side.
    let first_voice = lines.iter().find_map(|l| l.voice.clone());
    for l in &mut lines {
        if let (Some(v), Some(f)) = (&l.voice, &first_voice) && v != f && v != "v1000" { l.align = LineAlign::Trailing; }
        let align = l.align;
        if let Some(b) = &mut l.backing { b.align = align; }
    }

    let pron = pronunciations.first().map(|(_, m)| m);
    let trans = match translation_language.filter(|l| !l.is_empty()) {
        Some(want) => translation_order.iter()
            .find(|l| l.eq_ignore_ascii_case(want) || l.to_ascii_lowercase().starts_with(&format!("{}-", want.to_ascii_lowercase())))
            .and_then(|l| translations.get(l)),
        None => translation_order.first().and_then(|l| translations.get(l)),
    };

    for (line, k) in lines.iter_mut().zip(&keys) {
        let Some(k) = k else { continue };
        if let Some(p) = pron.and_then(|p| p.get(k)) {
            let words = (!p.words.is_empty()).then(|| p.words.clone());
            line.pronunciation = pronunciation(words, Some(&p.plain), line).map(Box::new);
            if let Some(b) = line.backing.as_mut().filter(|_| !p.backing.is_empty()) {
                b.pronunciation = pronunciation(Some(p.backing.clone()), None, b).map(Box::new);
            }
        }
        if let Some(t) = trans.and_then(|t| t.get(k))
            && !t.plain.is_empty() && bare_text(&t.plain) != bare_text(&line.text()) {
            line.translation = Some(t.plain.clone());
        }
    }
    Some(lines)
}

fn take_backing(done: &mut Option<Vec<LyricWord>>, stack: &mut [Container]) -> Option<Vec<LyricWord>> {
    done.take().or_else(|| (stack.len() > 1).then(|| std::mem::take(&mut stack[1].words)))
}

fn text_event(chars: &str, plain: &mut String, word: &mut Option<String>, stack: &mut [Container]) {
    plain.push_str(chars);
    if let Some(w) = word { w.push_str(chars); return; }
    if !chars.is_empty() && chars.trim().is_empty() && let Some(c) = stack.last_mut() { c.spaced = true; }
}

pub fn parse_plain(text: &str) -> Vec<LyricLine> {
    let t = text.replace('\r', "");
    static_lines(t.split('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::karaoke::timing_of;
    use crate::core::models::Timing;

    #[test]
    fn line_lrc_with_offset_bom_and_translation_rows() {
        let lrc = "\u{FEFF}[offset:+500]\n[00:01.00]Hello there\n[00:01.00]Bonjour\n[00:04.5]Next\n[00:10.000]";
        let lines = parse_lrc(lrc).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start, 500);
        assert_eq!(lines[0].end, 4000);
        assert_eq!(lines[0].translation.as_deref(), Some("Bonjour"));
        assert_eq!(lines[1].start, 4000);
        assert_eq!(timing_of(&lines), Timing::Line);
    }

    #[test]
    fn romanization_row_becomes_pronunciation() {
        let lines = parse_lrc("[00:01.00]사랑해\n[00:01.00]saranghae\n[00:03.00]x").unwrap();
        assert_eq!(lines[0].text(), "사랑해");
        assert_eq!(lines[0].pronunciation.as_ref().unwrap().text(), "saranghae");
    }

    #[test]
    fn repeated_stamps_on_one_row() {
        let lines = parse_lrc("[00:01.00][00:05.00]Chorus\n[00:03.00]Verse").unwrap();
        let starts: Vec<_> = lines.iter().map(|l| (l.start, l.text())).collect();
        assert_eq!(starts, vec![(1000, "Chorus".into()), (3000, "Verse".into()), (5000, "Chorus".into())]);
    }

    #[test]
    fn enhanced_lrc_word_times() {
        let lines = parse_lrc("[00:01.00]<00:01.00>Hel<00:01.50>lo <00:02.00>world<00:03.00>\n[00:06.00]x").unwrap();
        let w: Vec<_> = lines[0].words.iter().map(|w| (w.text.as_str(), w.start, w.end, w.joined)).collect();
        assert_eq!(w, vec![("Hel", 1000, 1500, false), ("lo", 1500, 2000, true), ("world", 2000, 3000, false)]);
        assert_eq!(lines[0].text(), "Hello world");
        assert_eq!(timing_of(&lines), Timing::Word);
    }

    #[test]
    fn yrc_and_krc_pieces() {
        let yrc = parse_pieces("[1000,2000](1000,500,0)Hel(1500,500,0)lo (2000,1000,0)world", false).unwrap();
        assert_eq!(yrc[0].text(), "Hello world");
        assert_eq!((yrc[0].words[0].start, yrc[0].words[0].end), (1000, 2000));
        let krc = parse_pieces("[1000,2000]<0,500,0>夢<500,500,0>を", true).unwrap();
        let w: Vec<_> = krc[0].words.iter().map(|w| (w.text.as_str(), w.start, w.joined)).collect();
        assert_eq!(w, vec![("夢", 1000, false), ("を", 1500, true)]);
        assert!(parse_pieces("[99999999999999999999,1](0,1,0)x", false).is_none());
    }

    #[test]
    fn clock_formats() {
        assert_eq!(clock_ms(Some("1.241")), 1241);
        assert_eq!(clock_ms(Some("0:01.241")), 1241);
        assert_eq!(clock_ms(Some("1:02:03.456")), 3_723_456);
        assert_eq!(clock_ms(Some("1.5s")), 1500);
        assert_eq!(clock_ms(Some("500ms")), 500);
        assert_eq!(clock_ms(Some("abc")), -1);
        assert_eq!(clock_ms(None), -1);
    }

    #[test]
    fn ttml_words_backing_duet_and_translation() {
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://music.apple.com/lyric-ttml-internal">
<head><metadata><iTunesMetadata><translations><translation xml:lang="en"><text for="L1">Love you</text></translation></translations>
<transliterations><transliteration xml:lang="ko-Latn"><text for="L1"><span begin="1.0" end="1.5">sa</span><span begin="1.5" end="2.0">rang</span></text></transliteration></transliterations></iTunesMetadata></metadata></head>
<body><div>
<p begin="1.0" end="2.5" ttm:agent="v1" itunes:key="L1"><span begin="1.0" end="1.5">사</span><span begin="1.5" end="2.0">랑</span> <span ttm:role="x-bg"><span begin="2.0" end="2.4">(oh)</span></span></p>
<p begin="3.0" end="4.0" ttm:agent="v2" itunes:key="L2">Plain &amp; line</p>
</div></body></tt>"#;
        let lines = parse_ttml(xml, None).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text(), "사랑");
        assert!(lines[0].words[1].joined);
        assert_eq!((lines[0].start, lines[0].end), (1000, 2500));
        assert_eq!(lines[0].backing.as_ref().unwrap().text(), "(oh)");
        assert_eq!(lines[0].translation.as_deref(), Some("Love you"));
        assert_eq!(lines[0].pronunciation.as_ref().unwrap().text(), "sarang");
        assert_eq!(lines[1].align, LineAlign::Trailing);
        assert!(lines[1].estimated);
        assert_eq!(lines[1].text(), "Plain & line");
    }

    #[test]
    fn words_after_backing_span_stay_on_the_main_line() {
        let xml = r#"<tt><body><p begin="1" end="4"><span begin="1" end="2">one</span> <span role="x-bg"><span begin="2" end="3">(two)</span></span> <span begin="3" end="4">three</span></p></body></tt>"#;
        let l = &parse_ttml(xml, None).unwrap()[0];
        assert_eq!(l.text(), "one three");
        assert_eq!(l.backing.as_ref().unwrap().text(), "(two)");
    }

    #[test]
    fn broken_ttml_keeps_lines_read_so_far() {
        assert!(parse_ttml("<tt><body><p begin=\"1\" end=\"2\">a</p><p", None).is_some());
        assert!(parse_ttml("not xml", None).is_none());
    }

    #[test]
    fn plain_text() {
        assert_eq!(parse_plain("a\r\n\r\nb\n♪").len(), 2);
    }
}
