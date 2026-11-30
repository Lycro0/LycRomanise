//! Revised Romanization with the sound changes between syllables
//! (liaison, nasalization, ㄹ assimilation, ㅎ aspiration, palatalization).

use unicode_normalization::UnicodeNormalization;

const CHO: [&str; 19] = ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const JUNG: [&str; 21] = ["a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu", "ui", "i"];
/// (sound at the end of a word, part kept before a vowel, lead it becomes before a vowel)
const JONG: [(&str, Option<&str>, Option<usize>); 28] = [
    ("", None, None), ("k", None, Some(0)), ("k", None, Some(1)), ("k", Some("k"), Some(9)), ("n", None, Some(2)),
    ("n", Some("n"), Some(12)), ("n", Some("n"), None), ("t", None, Some(3)), ("l", None, Some(5)), ("k", Some("l"), Some(0)),
    ("m", Some("l"), Some(6)), ("l", Some("l"), Some(7)), ("l", Some("l"), Some(9)), ("l", Some("l"), Some(16)),
    ("p", Some("l"), Some(17)), ("l", None, Some(5)), ("m", None, Some(6)), ("p", None, Some(7)), ("p", Some("p"), Some(9)),
    ("t", None, Some(9)), ("t", None, Some(10)), ("ng", Some("ng"), None), ("t", None, Some(12)), ("t", None, Some(14)),
    ("k", None, Some(15)), ("t", None, Some(16)), ("p", None, Some(17)), ("t", None, None),
];

fn k_tail(t: usize) -> bool { matches!(t, 1 | 2 | 3 | 9 | 24) }
fn t_tail(t: usize) -> bool { matches!(t, 7 | 19 | 20 | 22 | 23 | 25 | 27) }
fn p_tail(t: usize) -> bool { matches!(t, 14 | 17 | 18 | 26) }
fn aspirate(lead: usize) -> Option<usize> { match lead { 0 => Some(15), 3 => Some(16), 12 => Some(14), _ => None } }

fn compat(c: char) -> Option<&'static str> {
    Some(match c {
        'ㄱ' => "g", 'ㄲ' => "kk", 'ㄴ' => "n", 'ㄷ' => "d", 'ㄸ' => "tt", 'ㄹ' => "r", 'ㅁ' => "m", 'ㅂ' => "b", 'ㅃ' => "pp",
        'ㅅ' => "s", 'ㅆ' => "ss", 'ㅇ' => "ng", 'ㅈ' => "j", 'ㅉ' => "jj", 'ㅊ' => "ch", 'ㅋ' => "k", 'ㅌ' => "t", 'ㅍ' => "p",
        'ㅎ' => "h", 'ㅏ' => "a", 'ㅐ' => "ae", 'ㅑ' => "ya", 'ㅒ' => "yae", 'ㅓ' => "eo", 'ㅔ' => "e", 'ㅕ' => "yeo", 'ㅖ' => "ye",
        'ㅗ' => "o", 'ㅘ' => "wa", 'ㅙ' => "wae", 'ㅚ' => "oe", 'ㅛ' => "yo", 'ㅜ' => "u", 'ㅝ' => "wo", 'ㅞ' => "we", 'ㅟ' => "wi",
        'ㅠ' => "yu", 'ㅡ' => "eu", 'ㅢ' => "ui", 'ㅣ' => "i",
        // Compound finals typed on their own (slang like ㄳ, ㅄ), so no Hangul is left in the output.
        'ㄳ' => "gs", 'ㄵ' => "nj", 'ㄶ' => "nh", 'ㄺ' => "lg", 'ㄻ' => "lm", 'ㄼ' => "lb",
        'ㄽ' => "ls", 'ㄾ' => "lt", 'ㄿ' => "lp", 'ㅀ' => "lh", 'ㅄ' => "bs",
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Syl { lead: usize, vowel: usize, tail: usize, lead_s: Option<&'static str>, tail_s: Option<&'static str> }

fn is_syllable(c: char) -> bool { ('가'..='힣').contains(&c) }

fn apply_rules(sy: &mut [Syl]) {
    for i in 0..sy.len().saturating_sub(1) {
        let (left, right) = sy.split_at_mut(i + 1);
        let (a, b) = (&mut left[i], &mut right[0]);
        let mut t = a.tail;
        let (lead, vowel) = (b.lead, b.vowel);
        if t == 0 { continue; }
        if lead == 11 {
            if vowel == 20 && (t == 7 || t == 25) { a.tail = 0; b.lead = if t == 7 { 12 } else { 14 }; }
            continue;
        }
        if lead == 18 && vowel == 20 && t == 7 { a.tail = 0; b.lead = 14; continue; }
        if matches!(t, 27 | 6 | 15) && let Some(asp) = aspirate(lead) {
            b.lead = asp;
            a.tail = match t { 27 => 0, 6 => 4, _ => 8 };
            continue;
        }
        if t == 27 && lead == 9 { b.lead = 10; a.tail = 0; continue; }
        if t == 27 && (lead == 2 || lead == 6) { a.tail = 4; t = 4; }
        if lead == 18 {
            // Double finals before ㅎ keep their first consonant and aspirate the second.
            match t {
                9 => { a.tail = 8; b.lead = 15; continue; }       // ㄺ: 밝히다 balkida
                11 | 14 => { a.tail = 8; b.lead = 17; continue; } // ㄼ/ㄿ: 넓히다 neolpida
                13 => { a.tail = 8; b.lead = 16; continue; }      // ㄾ
                18 => { a.tail = 0; b.lead = 17; continue; }      // ㅄ: 값하다 gapada
                5 => { a.tail = 4; b.lead = 14; continue; }       // ㄵ: 앉히다 anchida
                _ => {}
            }
            if k_tail(t) || t_tail(t) || p_tail(t) {
                b.lead = match t { 1 | 24 | 2 | 3 => 15, 17 | 26 => 17, 22 | 23 => 14, _ => 16 };
                a.tail = 0;
                continue;
            }
        }
        let group = if k_tail(t) { Some('k') } else if t_tail(t) { Some('t') } else if p_tail(t) { Some('p') } else { None };
        if (lead == 2 || lead == 6) && let Some(g) = group {
            a.tail_s = Some(match g { 'k' => "ng", 't' => "n", _ => "m" });
            continue;
        }
        if lead == 5 {
            if t == 4 { a.tail_s = Some("l"); b.lead_s = Some("l"); }
            else if matches!(t, 8 | 11 | 12 | 13 | 15) { b.lead_s = Some("l"); }
            else if matches!(group, Some('k' | 'p')) || matches!(t, 16 | 21) {
                b.lead_s = Some("n");
                match group { Some('k') => a.tail_s = Some("ng"), Some('p') => a.tail_s = Some("m"), _ => {} }
            }
            continue;
        }
        if lead == 2 && matches!(t, 8 | 11 | 12 | 13 | 15) { b.lead_s = Some("l"); }
    }
}

pub fn romanize(text: &str) -> String {
    // Compose decomposed (NFD) jamo into syllables; NFC keeps compatibility jamo intact.
    let chars: Vec<char> = text.nfc().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(c) = compat(ch) { out.push_str(c); i += 1; continue; }
        if !is_syllable(ch) { out.push(ch); i += 1; continue; }
        let mut j = i;
        while j < chars.len() && is_syllable(chars[j]) { j += 1; }
        let mut sy: Vec<Syl> = chars[i..j].iter().map(|&c| {
            let idx = c as usize - 0xAC00;
            Syl { lead: idx / 588, vowel: idx % 588 / 28, tail: idx % 28, lead_s: None, tail_s: None }
        }).collect();
        apply_rules(&mut sy);
        for k in 0..sy.len() {
            let s = sy[k];
            out.push_str(s.lead_s.unwrap_or(CHO[s.lead]));
            out.push_str(JUNG[s.vowel]);
            if s.tail == 0 { continue; }
            if let Some(ts) = s.tail_s { out.push_str(ts); continue; }
            let (iso, remain, next) = JONG[s.tail];
            if sy.get(k + 1).is_some_and(|n| n.lead == 11) {
                if let Some(r) = remain { out.push_str(r); }
                if let Some(ni) = next { out.push_str(CHO[ni]); }
            } else {
                out.push_str(iso);
            }
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::romanize;

    #[test]
    fn readings_match_the_csharp_app() {
        let cases = [
            ("사랑해", "saranghae"), ("같이", "gachi"), ("좋아", "joa"), ("안녕하세요", "annyeonghaseyo"),
            ("신라", "silla"), ("먹는", "meongneun"), ("감사합니다", "gamsahamnida"), ("굳이", "guji"),
            ("없어", "eopseo"), ("읽어", "ilgeo"), ("밝은", "balgeun"), ("넣어", "neoeo"),
            ("오빠", "oppa"), ("꿈", "kkum"), ("별빛", "byeolbit"), ("국물", "gungmul"),
            ("한국어", "hangugeo"), ("좋다", "jota"), ("많이", "mani"), ("닭", "dak"), ("말해줄래", "malhaejullae"),
            ("멀리", "meolli"), ("멀어", "meoreo"), ("이유", "iyu"), ("싫어", "sireo"), ("밝히다", "balkida"),
            ("넓히다", "neolpida"), ("값하다", "gapada"), ("앉히다", "anchida"), ("ㅋㅋ ㅄ", "kk bs"),
        ];
        for (text, want) in cases {
            assert_eq!(romanize(text), want, "{text}");
        }
    }

    #[test]
    fn leaves_other_text_alone() {
        assert_eq!(romanize("Hello 사랑해!"), "Hello saranghae!");
    }
}
