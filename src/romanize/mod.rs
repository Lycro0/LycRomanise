//! Han characters are read as Japanese in a Japanese song, otherwise as Chinese.

pub mod chinese;
pub mod japanese;
pub mod korean;
pub mod others;

use crate::core::karaoke::unspaced_script;
use crate::core::models::{LyricLine, LyricWord};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Script { Ko, Kana, Han, Ja, Zh, Ar, Ru, El, He, Hi }

impl Script {
    pub fn code(self) -> &'static str {
        match self {
            Script::Ko => "ko", Script::Kana => "kana", Script::Han => "han", Script::Ja => "ja", Script::Zh => "zh",
            Script::Ar => "ar", Script::Ru => "ru", Script::El => "el", Script::He => "he", Script::Hi => "hi",
        }
    }
}

fn class(ch: char) -> Option<Script> {
    let o = ch as u32;
    if o < 0x0370 { return None; }
    let r = |a: u32, b: u32| (a..=b).contains(&o);
    if r(0x1100, 0x11FF) || r(0x3130, 0x318F) || r(0xAC00, 0xD7A3) { return Some(Script::Ko); }
    if r(0x3040, 0x30FF) || r(0x31F0, 0x31FF) || r(0xFF66, 0xFF9F) { return Some(Script::Kana); }
    if r(0x3400, 0x4DBF) || r(0x4E00, 0x9FFF) || r(0xF900, 0xFAFF) { return Some(Script::Han); }
    if r(0x0600, 0x06FF) || r(0x0750, 0x077F) || r(0x08A0, 0x08FF) || r(0xFB50, 0xFDFF) || r(0xFE70, 0xFEFF) { return Some(Script::Ar); }
    if r(0x0400, 0x052F) { return Some(Script::Ru); }
    if r(0x0370, 0x03FF) || r(0x1F00, 0x1FFF) { return Some(Script::El); }
    if r(0x0590, 0x05FF) || r(0xFB1D, 0xFB4F) { return Some(Script::He); }
    if r(0x0900, 0x097F) { return Some(Script::Hi); }
    // 々 〆 〇 〻 belong to the kanji word, so 人々 reaches the reader whole.
    if r(0x3005, 0x3007) || o == 0x303B { return Some(Script::Han); }
    None
}

/// Long marks and middle dots also appear as dashes in Chinese and Korean text, so they say nothing about the script.
fn script_neutral_kana(ch: char) -> bool { matches!(ch, '゠' | '・' | 'ー' | '･' | 'ｰ') }

fn counts(text: &str) -> HashMap<Script, usize> {
    let mut c = HashMap::new();
    for ch in text.chars() {
        if script_neutral_kana(ch) { continue; }
        if let Some(s) = class(ch) { *c.entry(s).or_insert(0) += 1; }
    }
    c
}

fn pick(mut counts: HashMap<Script, usize>) -> Option<Script> {
    if counts.is_empty() { return None; }
    if let Some(han) = counts.remove(&Script::Han) { counts.insert(Script::Zh, han); }
    let ko = counts.get(&Script::Ko).copied().unwrap_or(0);
    if ko > 0 && ko >= counts.get(&Script::Zh).copied().unwrap_or(0) { return Some(Script::Ko); }
    // Ties go to the script seen with the lowest enum value, so the result never depends on hash order.
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|kv| kv.0)
}

pub fn needs(text: &str) -> bool { text.chars().any(|c| class(c).is_some()) }

pub fn detect_script(text: &str) -> Option<Script> {
    let c = counts(text);
    if c.contains_key(&Script::Kana) { return Some(Script::Ja); }
    pick(c)
}

/// Kana must be a real share of the CJK text, so one の or a credit line cannot turn a Chinese song Japanese.
pub fn song_script(lines: &[LyricLine]) -> Option<Script> {
    let all: String = lines.iter().map(|l| l.text()).collect();
    let mut c = counts(&all);
    let get = |c: &HashMap<Script, usize>, s| c.get(&s).copied().unwrap_or(0);
    let (kana, han, ko) = (get(&c, Script::Kana), get(&c, Script::Han), get(&c, Script::Ko));
    if kana > 0 && (kana >= 20 || kana * 10 >= kana + han) && kana >= ko { return Some(Script::Ja); }
    c.remove(&Script::Kana);
    pick(c).or(if kana > 0 { Some(Script::Ja) } else { None })
}

fn engine(script: Script, chunk: &str) -> String {
    match script {
        Script::Ko => korean::romanize(chunk),
        Script::Ja | Script::Kana => japanese::romanize(chunk),
        Script::Zh | Script::Han => chinese::romanize(chunk),
        Script::Ar => others::arabic(chunk),
        Script::Ru => others::cyrillic(chunk),
        Script::El => others::greek(chunk),
        Script::He => others::hebrew(chunk),
        Script::Hi => others::devanagari(chunk),
    }
}

static LINE_CACHE: LazyLock<Mutex<HashMap<(String, Option<Script>), String>>> = LazyLock::new(Default::default);

pub fn line(text: &str, hint: Option<Script>) -> String {
    if !needs(text) { return text.to_string(); }
    let key = (text.to_string(), hint);
    if let Some(known) = LINE_CACHE.lock().unwrap().get(&key) { return known.clone(); }
    let result = line_uncached(text, hint);
    let mut cache = LINE_CACHE.lock().unwrap();
    if cache.len() > 4000 { cache.clear(); }
    cache.insert(key, result.clone());
    result
}

fn line_uncached(text: &str, hint: Option<Script>) -> String {
    let line_script = detect_script(text);
    let han_as = match (line_script, hint) {
        (Some(Script::Ja), _) | (None, Some(Script::Ja)) | (Some(Script::Zh), Some(Script::Ja)) => Script::Ja,
        _ => Script::Zh,
    };
    // Runs by script; neutral characters between two runs of the same script stay inside it.
    let mut raw: Vec<(Option<Script>, String)> = Vec::new();
    for ch in text.chars() {
        let cls = class(ch).map(|c| if matches!(c, Script::Han | Script::Kana) { han_as } else { c });
        match raw.last_mut() {
            Some((c, s)) if *c == cls => s.push(ch),
            _ => raw.push((cls, ch.to_string())),
        }
    }
    let mut merged: Vec<(Option<Script>, String)> = Vec::new();
    for i in 0..raw.len() {
        let (cls, s) = (raw[i].0, &raw[i].1);
        if let Some(last) = merged.last_mut() {
            let bridges = cls.is_none() && last.0.is_some() && raw.get(i + 1).is_some_and(|n| n.0 == last.0);
            if bridges || last.0 == cls { last.1.push_str(s); continue; }
        }
        merged.push((cls, s.clone()));
    }
    let mut out = String::new();
    let mut prev_script = false;
    for (cls, chunk) in merged {
        let reading = match cls { None => chunk, Some(c) => engine(c, &chunk) };
        // Latin straight after romanized text ("上anyway") needs the space the script change implied.
        let latin_after = cls.is_none() && prev_script && reading.chars().next().is_some_and(char::is_alphanumeric);
        prev_script = cls.is_some();
        if (cls.is_some() || latin_after) && !out.is_empty() && !reading.is_empty() && !out.ends_with(' ') && !reading.starts_with(' ') {
            out.push(' ');
        }
        out.push_str(&reading);
    }
    let mut squashed = String::with_capacity(out.len());
    for ch in out.chars() {
        if ch == ' ' && squashed.ends_with(' ') { continue; }
        squashed.push(ch);
    }
    squashed.trim().to_string()
}

/// Japanese and Chinese need the whole line for context, so their reading is spread along the line's timing.
pub fn for_line(src: &LyricLine, hint: Option<Script>) -> Option<LyricLine> {
    let text = src.text();
    if !needs(&text) { return None; }
    let script = detect_script(&text).or(hint);
    let unspaced = matches!(script, Some(Script::Ja | Script::Zh)) || unspaced_script(&text);
    let mut out = LyricLine { start: src.start, end: src.end, align: src.align, estimated: src.estimated, ..Default::default() };
    if !unspaced {
        // Joined syllables are romanized as one word so sound changes across them (멀어 meoreo) come out right.
        let mut i = 0;
        while i < src.words.len() {
            let mut j = i + 1;
            while j < src.words.len() && src.words[j].joined { j += 1; }
            let whole: String = src.words[i..j].iter().map(|w| w.text.as_str()).collect();
            out.words.push(LyricWord { text: line(&whole, hint), start: src.words[i].start, end: src.words[j - 1].end, joined: false });
            i = j;
        }
        return Some(out);
    }
    let roman = line(&text, hint);
    if roman.is_empty() { return None; }
    // Each romanized word gets a point in time by how far through the original characters it falls.
    let mut chars: Vec<(i64, i64)> = Vec::new();
    for w in &src.words {
        let n = crate::text::utf16_len(&w.text).max(1) as i64;
        for i in 0..n {
            chars.push((w.start + (w.end - w.start) * i / n, w.start + (w.end - w.start) * (i + 1) / n));
        }
    }
    if chars.is_empty() { return None; }
    let pieces: Vec<&str> = roman.split(' ').filter(|p| !p.is_empty()).collect();
    let total: f64 = pieces.iter().map(|p| crate::text::utf16_len(p) as f64).sum();
    let last = chars.len() as i64 - 1;
    let mut at = 0.0;
    for p in pieces {
        let len = crate::text::utf16_len(p) as f64;
        let (from, to) = (at / total, (at + len) / total);
        at += len;
        let a = ((from * chars.len() as f64) as i64).clamp(0, last) as usize;
        let b = (((to * chars.len() as f64).ceil() as i64) - 1).clamp(a as i64, last) as usize;
        out.words.push(LyricWord { text: p.to_string(), start: chars[a].0, end: chars[b].1.max(chars[a].0), joined: false });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::karaoke::spread_words;

    #[test]
    fn every_case_from_the_csharp_self_test() {
        let cases = [
            ("사랑해", "saranghae"), ("같이", "gachi"), ("좋아", "joa"), ("안녕하세요", "annyeonghaseyo"),
            ("신라", "silla"), ("먹는", "meongneun"), ("감사합니다", "gamsahamnida"), ("굳이", "guji"),
            ("없어", "eopseo"), ("읽어", "ilgeo"), ("밝은", "balgeun"), ("넣어", "neoeo"),
            ("오빠", "oppa"), ("꿈", "kkum"), ("별빛", "byeolbit"), ("국물", "gungmul"),
            ("한국어", "hangugeo"), ("좋다", "jota"), ("많이", "mani"), ("닭", "dak"), ("말해줄래", "malhaejullae"),
            ("멀리", "meolli"), ("멀어", "meoreo"), ("이유", "iyu"),
            ("こんにちは", "konnichiwa"), ("ありがとう", "arigatou"), ("東京", "toukyou"), ("きって", "kitte"),
            ("ラーメン", "raamen"), ("私は学生です", "watashiwagakuseidesu"), ("夢を見た", "yumeomita"),
            ("気づいたら大人になっていた", "kizuitaraotonaninatteita"), ("しゃしん", "shashin"), ("ちょっと", "chotto"),
            ("コンピューター", "konpyuutaa"), ("ヴァイオリン", "vaiorin"), ("君の名は", "kiminonawa"),
            ("空に広がる天使（てんし）の声", "soranihirogarutenshinokoe"), ("空に広がる天使の声", "soranihirogarutenshinokoe"),
            ("会いたい", "aitai"), ("空へ", "sorae"),
            ("也許", "yěxǔ"), ("幾分", "jǐfēn"), ("晃到", "huàngdào"), ("我們", "wǒmen"), ("你好", "nǐhǎo"),
            ("我爱你", "wǒàinǐ"), ("路上anyway", "lùshàng anyway"), ("月光", "yuèguāng"), ("中国", "zhōngguó"), ("重要", "zhòngyào"),
            ("Привет", "privet"), ("Москва", "moskva"), ("Ελλάδα", "ellada"), ("नमस्ते", "namaste"),
        ];
        let norm = |x: &str| -> String { x.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '\'').collect() };
        for (text, want) in cases {
            let hint = if text == "東京" { Some(Script::Ja) } else { detect_script(text) };
            let got = line(text, hint);
            assert_eq!(norm(&got), norm(want), "{text}: got {got}");
        }
    }

    #[test]
    fn detects_scripts() {
        assert_eq!(detect_script("사랑해"), Some(Script::Ko));
        assert_eq!(detect_script("夢を見た"), Some(Script::Ja));
        assert_eq!(detect_script("我爱你"), Some(Script::Zh));
        assert_eq!(detect_script("hello"), None);
        assert_eq!(detect_script("ー"), None);
    }

    #[test]
    fn one_kana_does_not_make_a_chinese_song_japanese() {
        let lines = vec![spread_words("我爱你我爱你我爱你の", 0, 0), spread_words("月光月光月光", 0, 0)];
        assert_eq!(song_script(&lines), Some(Script::Zh));
    }

    #[test]
    fn mixed_line_spaces_between_scripts() {
        assert_eq!(line("Hello사랑해", None), "Hello saranghae");
        assert_eq!(line("plain", None), "plain");
    }

    #[test]
    fn joined_korean_syllables_are_romanized_together() {
        let mut l = spread_words("멀어", 0, 1000);
        l.words = vec![
            LyricWord { text: "멀".into(), start: 0, end: 500, joined: false },
            LyricWord { text: "어".into(), start: 500, end: 1000, joined: true },
        ];
        let r = for_line(&l, None).unwrap();
        assert_eq!(r.text(), "meoreo");
        assert_eq!((r.words[0].start, r.words[0].end), (0, 1000));
    }
}
