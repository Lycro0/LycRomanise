//! Cyrillic, Greek, Arabic, Hebrew and Devanagari.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

fn cased(src: char, out: &str) -> String {
    let mut cs = out.chars();
    match cs.next() {
        Some(first) if src.is_uppercase() => first.to_uppercase().chain(cs).collect(),
        _ => out.to_string(),
    }
}

fn lower(c: char) -> char { c.to_lowercase().next().unwrap_or(c) }

/// Runs of letters and runs of everything else, in order.
fn split_words(text: &str, is_letter: impl Fn(char) -> bool) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for ch in text.chars() {
        let m = is_letter(ch);
        match out.last_mut() {
            Some((mode, s)) if *mode == m => s.push(ch),
            _ => out.push((m, ch.to_string())),
        }
    }
    out
}

fn table(pairs: &[(char, &'static str)]) -> HashMap<char, &'static str> { pairs.iter().copied().collect() }

// ------------------------------------------------------------------ Cyrillic
static CYR: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('а', "a"), ('б', "b"), ('в', "v"), ('г', "g"), ('д', "d"), ('е', "e"), ('ё', "yo"), ('ж', "zh"), ('з', "z"),
    ('и', "i"), ('й', "y"), ('к', "k"), ('л', "l"), ('м', "m"), ('н', "n"), ('о', "o"), ('п', "p"), ('р', "r"),
    ('с', "s"), ('т', "t"), ('у', "u"), ('ф', "f"), ('х', "kh"), ('ц', "ts"), ('ч', "ch"), ('ш', "sh"), ('щ', "shch"),
    ('ъ', ""), ('ы', "y"), ('ь', ""), ('э', "e"), ('ю', "yu"), ('я', "ya"), ('є', "ye"), ('і', "i"), ('ї', "yi"),
    ('ґ', "g"), ('ў', "u"), ('ђ', "dj"), ('ј', "j"), ('љ', "lj"), ('њ', "nj"), ('ћ', "c"), ('џ', "dz"), ('ѓ', "gj"),
    ('ќ', "kj"), ('ѕ', "dz"),
]));

pub fn cyrillic(text: &str) -> String {
    text.chars().map(|ch| CYR.get(&lower(ch)).map_or_else(|| ch.to_string(), |r| cased(ch, r))).collect()
}

// ------------------------------------------------------------------ Greek
static GR: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('α', "a"), ('β', "v"), ('γ', "g"), ('δ', "d"), ('ε', "e"), ('ζ', "z"), ('η', "i"), ('θ', "th"), ('ι', "i"),
    ('κ', "k"), ('λ', "l"), ('μ', "m"), ('ν', "n"), ('ξ', "x"), ('ο', "o"), ('π', "p"), ('ρ', "r"), ('σ', "s"),
    ('ς', "s"), ('τ', "t"), ('υ', "i"), ('φ', "f"), ('χ', "ch"), ('ψ', "ps"), ('ω', "o"),
]));
static GR_DI: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| HashMap::from([
    ("ου", "ou"), ("ει", "i"), ("οι", "i"), ("αι", "e"), ("υι", "i"), ("μπ", "b"), ("ντ", "d"), ("γκ", "g"),
    ("γγ", "ng"), ("γχ", "nch"), ("τσ", "ts"), ("τζ", "tz"),
]));

pub fn greek(text: &str) -> String {
    let mut src: Vec<char> = Vec::new();
    // A diaeresis splits a digraph: the letter after the one it marks starts a new sound.
    let mut split_before: HashSet<usize> = HashSet::new();
    for c in text.nfd() {
        if c == '\u{0308}' { if !src.is_empty() { split_before.insert(src.len() - 1); } }
        else if !crate::text::is_nonspacing_mark(c) { src.push(c); }
    }
    let mut o = String::new();
    let mut i = 0;
    while i < src.len() {
        if i + 1 < src.len() && !split_before.contains(&(i + 1)) {
            let low: String = [lower(src[i]), lower(src[i + 1])].iter().collect();
            if let Some(di) = GR_DI.get(low.as_str()) { o.push_str(&cased(src[i], di)); i += 2; continue; }
            if low == "αυ" || low == "ευ" {
                let nxt = src.get(i + 2).map(|&c| lower(c));
                let voiceless = nxt.is_none_or(|n| "κξπσςτφχψθ".contains(n) || !n.is_alphabetic());
                let r = format!("{}{}", if low == "αυ" { "a" } else { "e" }, if voiceless { "f" } else { "v" });
                o.push_str(&cased(src[i], &r));
                i += 2;
                continue;
            }
        }
        let ch = src[i];
        o.push_str(&GR.get(&lower(ch)).map_or_else(|| ch.to_string(), |r| cased(ch, r)));
        i += 1;
    }
    o
}

// ------------------------------------------------------------------ vowel guessing
#[derive(Clone, PartialEq)]
enum Kind { C, V }

/// Unvowelled Arabic and Hebrew: an "a" between every other pair of consonants.
fn fill_vowels(tokens: &[(Kind, String)]) -> String {
    let mut out = String::new();
    let mut just_inserted = false;
    for (i, (kind, text)) in tokens.iter().enumerate() {
        out.push_str(text);
        if *kind == Kind::C && tokens.get(i + 1).is_some_and(|t| t.0 == Kind::C) {
            if !just_inserted { out.push('a'); }
            just_inserted = !just_inserted;
        } else {
            just_inserted = false;
        }
    }
    out
}

fn join(tokens: &[(Kind, String)]) -> String { tokens.iter().map(|t| t.1.as_str()).collect() }

// ------------------------------------------------------------------ Arabic
static AR_CONS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('ب', "b"), ('ت', "t"), ('ث', "th"), ('ج', "j"), ('ح', "h"), ('خ', "kh"), ('د', "d"), ('ذ', "dh"), ('ر', "r"),
    ('ز', "z"), ('س', "s"), ('ش', "sh"), ('ص', "s"), ('ض', "d"), ('ط', "t"), ('ظ', "z"), ('ع', "'"), ('غ', "gh"),
    ('ف', "f"), ('ق', "q"), ('ك', "k"), ('ل', "l"), ('م', "m"), ('ن', "n"), ('ه', "h"), ('پ', "p"), ('چ', "ch"),
    ('ژ', "zh"), ('گ', "g"), ('ک', "k"), ('ٹ', "t"), ('ڈ', "d"), ('ڑ', "r"), ('ں', "n"), ('ھ', "h"), ('ہ', "h"),
]));
static AR_ALEF: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('ا', "a"), ('أ', "a"), ('إ', "i"), ('آ', "aa"), ('ٱ', "a"), ('ى', "a"), ('ة', "a"), ('ؤ', "u"), ('ئ', "i"),
]));
static AR_SHORT: LazyLock<HashMap<char, &'static str>> =
    LazyLock::new(|| table(&[('\u{064E}', "a"), ('\u{064F}', "u"), ('\u{0650}', "i"), ('\u{0670}', "a")]));
static AR_TANWIN: LazyLock<HashMap<char, &'static str>> =
    LazyLock::new(|| table(&[('\u{064B}', "an"), ('\u{064C}', "un"), ('\u{064D}', "in")]));
fn ar_glide(c: char) -> Option<(&'static str, &'static str)> {
    match c { 'و' => Some(("w", "u")), 'ي' | 'ی' => Some(("y", "i")), 'ے' => Some(("y", "e")), _ => None }
}
fn ar_silent(c: char) -> bool { matches!(c, 'ء' | 'ـ' | '\u{0654}' | '\u{0655}') }
const SUKUN: char = '\u{0652}';
const SHADDA: char = '\u{0651}';

fn is_arabic_letter(c: char) -> bool {
    AR_CONS.contains_key(&c) || AR_ALEF.contains_key(&c) || ar_silent(c) || AR_SHORT.contains_key(&c)
        || AR_TANWIN.contains_key(&c) || ar_glide(c).is_some() || c == SUKUN || c == SHADDA
}

fn arabic_word(word: &str) -> String {
    let w: Vec<char> = word.chars().collect();
    let mut tokens: Vec<(Kind, String)> = Vec::new();
    let mut marks = false;
    for i in 0..w.len() {
        let (ch, nxt) = (w[i], w.get(i + 1).copied().unwrap_or('\0'));
        if let Some(c) = AR_CONS.get(&ch) { tokens.push((Kind::C, c.to_string())); }
        else if let Some(a) = AR_ALEF.get(&ch) { tokens.push((Kind::V, a.to_string())); }
        else if let Some((gc, gv)) = ar_glide(ch) {
            let prev_cons = tokens.last().is_some_and(|t| t.0 == Kind::C);
            let consonant = i == 0 || AR_SHORT.contains_key(&nxt) || AR_ALEF.contains_key(&nxt) || AR_TANWIN.contains_key(&nxt) || !prev_cons;
            tokens.push(if consonant { (Kind::C, gc.to_string()) } else { (Kind::V, gv.to_string()) });
        }
        else if let Some(s) = AR_SHORT.get(&ch) {
            if ch == '\u{0670}' && tokens.last().is_some_and(|t| t.0 == Kind::V) { continue; }
            tokens.push((Kind::V, s.to_string()));
            marks = true;
        }
        else if let Some(t) = AR_TANWIN.get(&ch) { tokens.push((Kind::V, t.to_string())); marks = true; }
        else if ch == SHADDA {
            if let Some(last) = tokens.last_mut().filter(|t| t.0 == Kind::C && t.1.chars().count() == 1) { last.1 = last.1.repeat(2); }
            marks = true;
        }
        else if ch == SUKUN { marks = true; }
    }
    if marks { join(&tokens) } else { fill_vowels(&tokens) }
}

pub fn arabic(text: &str) -> String {
    split_words(text, is_arabic_letter).into_iter().map(|(word, chunk)| if word { arabic_word(&chunk) } else { chunk }).collect()
}

// ------------------------------------------------------------------ Hebrew
static HE_CONS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('א', ""), ('ב', "v"), ('ג', "g"), ('ד', "d"), ('ה', "h"), ('ז', "z"), ('ח', "kh"), ('ט', "t"), ('י', "y"),
    ('כ', "kh"), ('ך', "kh"), ('ל', "l"), ('מ', "m"), ('ם', "m"), ('נ', "n"), ('ן', "n"), ('ס', "s"), ('ע', ""),
    ('פ', "f"), ('ף', "f"), ('צ', "ts"), ('ץ', "ts"), ('ק', "k"), ('ר', "r"), ('ש', "sh"), ('ת', "t"), ('װ', "v"), ('ײ', "ey"),
]));
static HE_NIQQUD: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('\u{05B7}', "a"), ('\u{05B8}', "a"), ('\u{05B2}', "a"), ('\u{05B3}', "o"), ('\u{05B1}', "e"), ('\u{05B5}', "e"),
    ('\u{05B6}', "e"), ('\u{05B4}', "i"), ('\u{05B9}', "o"), ('\u{05BB}', "u"),
]));
fn he_hard(c: char) -> Option<&'static str> { match c { 'ב' => Some("b"), 'כ' | 'ך' => Some("k"), 'פ' | 'ף' => Some("p"), _ => None } }
const SHEVA: char = '\u{05B0}';
const DAGESH: char = '\u{05BC}';
const SHIN_DOT: char = '\u{05C1}';
const SIN_DOT: char = '\u{05C2}';
const QAMATS_QATAN: char = '\u{05C7}';

fn is_hebrew_letter(c: char) -> bool {
    HE_CONS.contains_key(&c) || c == 'ו' || HE_NIQQUD.contains_key(&c)
        || matches!(c, SHEVA | DAGESH | SHIN_DOT | SIN_DOT | QAMATS_QATAN | '־' | '׳')
}

fn hebrew_word(word: &str) -> String {
    let w: Vec<char> = word.chars().filter(|&c| c != '־').collect();
    let mut tokens: Vec<(Kind, String)> = Vec::new();
    let mut marks = false;
    for i in 0..w.len() {
        let (ch, nxt) = (w[i], w.get(i + 1).copied().unwrap_or('\0'));
        let last_cons = tokens.last().is_some_and(|t| t.0 == Kind::C);
        if let Some(v) = HE_NIQQUD.get(&ch) { tokens.push((Kind::V, v.to_string())); marks = true; }
        else if ch == SHEVA || ch == QAMATS_QATAN { marks = true; }
        else if ch == DAGESH {
            if last_cons && let Some(hard) = he_hard(w[i.saturating_sub(1)]) { tokens.last_mut().unwrap().1 = hard.to_string(); }
            marks = true;
        }
        else if ch == SIN_DOT { if last_cons { tokens.last_mut().unwrap().1 = "s".into(); } }
        else if ch == SHIN_DOT {}
        else if ch == 'ו' {
            if nxt == '\u{05B9}' && i > 0 { continue; }
            tokens.push(if i == 0 || HE_NIQQUD.contains_key(&nxt) { (Kind::C, "v".into()) } else { (Kind::V, "o".into()) });
        }
        else if ch == 'י' && i > 0 && last_cons && nxt == '\0' { tokens.push((Kind::V, "i".into())); }
        else if ch == 'ה' && nxt == '\0' && i > 0 { continue; }
        else if ch == '׳' || ch == '\'' {
            if let Some(last) = tokens.last_mut().filter(|t| t.0 == Kind::C) {
                last.1 = match last.1.as_str() { "g" => "j", "z" => "zh", "ts" => "ch", x => x }.to_string();
            }
        }
        else if let Some(c) = HE_CONS.get(&ch) {
            if i == 0 && !c.is_empty() && let Some(h) = he_hard(ch) { tokens.push((Kind::C, h.into())); }
            else if c.is_empty() { if i == 0 && !HE_NIQQUD.contains_key(&nxt) { tokens.push((Kind::V, "a".into())); } }
            else { tokens.push((Kind::C, c.to_string())); }
        }
    }
    tokens.retain(|t| !t.1.is_empty() || t.0 == Kind::V);
    if marks { join(&tokens) } else { fill_vowels(&tokens) }
}

pub fn hebrew(text: &str) -> String {
    split_words(text, is_hebrew_letter).into_iter().map(|(word, chunk)| if word { hebrew_word(&chunk) } else { chunk }).collect()
}

// ------------------------------------------------------------------ Devanagari
static DEV_CONS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('क', "k"), ('ख', "kh"), ('ग', "g"), ('घ', "gh"), ('ङ', "ng"), ('च', "ch"), ('छ', "chh"), ('ज', "j"), ('झ', "jh"),
    ('ञ', "ny"), ('ट', "t"), ('ठ', "th"), ('ड', "d"), ('ढ', "dh"), ('ण', "n"), ('त', "t"), ('थ', "th"), ('द', "d"),
    ('ध', "dh"), ('न', "n"), ('प', "p"), ('फ', "ph"), ('ब', "b"), ('भ', "bh"), ('म', "m"), ('य', "y"), ('र', "r"),
    ('ल', "l"), ('व', "v"), ('श', "sh"), ('ष', "sh"), ('स', "s"), ('ह', "h"), ('ळ', "l"),
]));
static DEV_NUKTA: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('ड', "r"), ('ढ', "rh"), ('फ', "f"), ('ज', "z"), ('क', "q"), ('ख', "kh"), ('ग', "gh"),
]));
static DEV_VOWELS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('अ', "a"), ('आ', "aa"), ('इ', "i"), ('ई', "ee"), ('उ', "u"), ('ऊ', "oo"), ('ऋ', "ri"), ('ए', "e"), ('ऐ', "ai"),
    ('ओ', "o"), ('औ', "au"), ('ऑ', "o"),
]));
static DEV_MATRAS: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| table(&[
    ('\u{093E}', "aa"), ('\u{093F}', "i"), ('\u{0940}', "ee"), ('\u{0941}', "u"), ('\u{0942}', "oo"), ('\u{0943}', "ri"),
    ('\u{0947}', "e"), ('\u{0948}', "ai"), ('\u{094B}', "o"), ('\u{094C}', "au"), ('\u{0949}', "o"),
]));
static DEV_MARKS: LazyLock<HashMap<char, &'static str>> =
    LazyLock::new(|| table(&[('\u{0902}', "n"), ('\u{0901}', "n"), ('\u{0903}', "h")]));
const VIRAMA: char = '\u{094D}';
const NUKTA: char = '\u{093C}';

fn is_dev(c: char) -> bool {
    DEV_CONS.contains_key(&c) || DEV_VOWELS.contains_key(&c) || DEV_MATRAS.contains_key(&c) || DEV_MARKS.contains_key(&c)
        || c == VIRAMA || c == NUKTA
}

fn dev_word(word: &str) -> String {
    let w: Vec<char> = word.chars().collect();
    // (text, still carries the inherent "a")
    let mut o: Vec<(&str, bool)> = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let ch = w[i];
        if let Some(&r) = DEV_CONS.get(&ch) {
            let mut r = r;
            if w.get(i + 1) == Some(&NUKTA) { r = DEV_NUKTA.get(&ch).copied().unwrap_or(r); i += 1; }
            o.push((r, true));
        } else if ch == VIRAMA {
            if let Some(last) = o.last_mut() { last.1 = false; }
        } else if let Some(&m) = DEV_MATRAS.get(&ch) {
            if let Some(last) = o.last_mut() { last.1 = false; }
            o.push((m, false));
        } else if let Some(&v) = DEV_VOWELS.get(&ch) {
            o.push((v, false));
        } else if let Some(&mk) = DEV_MARKS.get(&ch) {
            o.push((mk, false));
        }
        i += 1;
    }
    let mut out = String::new();
    for (i, (text, pending)) in o.iter().enumerate() {
        out.push_str(text);
        // The inherent vowel is dropped at the end of a word.
        if *pending && i != o.len() - 1 { out.push('a'); }
    }
    out
}

pub fn devanagari(text: &str) -> String {
    let digits: String = text.chars()
        .map(|c| if ('०'..='९').contains(&c) { char::from_u32('0' as u32 + (c as u32 - '०' as u32)).unwrap() } else { c })
        .collect();
    split_words(&digits, is_dev).into_iter().map(|(word, chunk)| if word { dev_word(&chunk) } else { chunk }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_match_the_csharp_app() {
        assert_eq!(cyrillic("Привет"), "Privet");
        assert_eq!(cyrillic("Москва"), "Moskva");
        assert_eq!(greek("Ελλάδα"), "Ellada");
        assert_eq!(devanagari("नमस्ते"), "namaste");
    }

    #[test]
    fn greek_digraphs() {
        assert_eq!(greek("αυτός"), "aftos");
        assert_eq!(greek("Ευρώπη"), "Evropi");
        assert_eq!(greek("μπορώ"), "boro");
        assert_eq!(greek("προϊόν"), "proion");
    }

    #[test]
    fn arabic_and_hebrew() {
        assert_eq!(arabic("مرحبا بك"), "marhaba bak");
        assert_eq!(arabic("كِتَاب"), "kitaab");
        assert_eq!(hebrew("שָׁלוֹם"), "shalom");
        assert_eq!(devanagari("१२३"), "123");
    }
}
