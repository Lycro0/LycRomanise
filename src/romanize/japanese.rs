//! Windows' Japanese phonetic analyzer (the IME dictionary) splits words and reads kanji in context;
//! the kana are then written in Hepburn.

use super::chinese;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, Mutex};
use unicode_normalization::UnicodeNormalization;

/// Lyric words the analyzer may read in a literary way.
static WORDS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| HashMap::from([
    ("こんにちは", "こんにちわ"), ("こんばんは", "こんばんわ"), ("今日は", "こんにちわ"),
    ("今日", "きょう"), ("明日", "あした"), ("昨日", "きのう"), ("一人", "ひとり"), ("二人", "ふたり"),
    ("大人", "おとな"), ("貴方", "あなた"), ("運命", "うんめい"), ("未来", "みらい"), ("永遠", "えいえん"),
    ("私", "わたし"), ("君", "きみ"), ("僕", "ぼく"), ("俺", "おれ"), ("心", "こころ"), ("夢", "ゆめ"), ("愛", "あい"),
    ("涙", "なみだ"), ("空", "そら"), ("声", "こえ"), ("風", "かぜ"), ("光", "ひかり"), ("花", "はな"), ("歌", "うた"),
    ("恋", "こい"), ("海", "うみ"), ("雨", "あめ"), ("星", "ほし"), ("雪", "ゆき"), ("道", "みち"), ("今", "いま"),
    ("夜", "よる"), ("月", "つき"), ("嘘", "うそ"), ("手", "て"), ("目", "め"),
]));

static KANA: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
    let mut d = HashMap::new();
    let mut add = |kana: &'static str, romaji: &'static str| {
        for (k, r) in kana.split(' ').zip(romaji.split(' ')) { d.insert(k.to_string(), r); }
    };
    add("あ い う え お か き く け こ さ し す せ そ た ち つ て と な に ぬ ね の は ひ ふ へ ほ ま み む め も や ゆ よ ら り る れ ろ わ ゐ ゑ を ん",
        "a i u e o ka ki ku ke ko sa shi su se so ta chi tsu te to na ni nu ne no ha hi fu he ho ma mi mu me mo ya yu yo ra ri ru re ro wa i e o n");
    add("が ぎ ぐ げ ご ざ じ ず ぜ ぞ だ ぢ づ で ど ば び ぶ べ ぼ ぱ ぴ ぷ ぺ ぽ ゔ",
        "ga gi gu ge go za ji zu ze zo da ji zu de do ba bi bu be bo pa pi pu pe po vu");
    add("ぁ ぃ ぅ ぇ ぉ ゃ ゅ ょ ゎ ゕ ゖ", "a i u e o ya yu yo wa ka ke");
    add("きゃ きゅ きょ しゃ しゅ しょ ちゃ ちゅ ちょ にゃ にゅ にょ ひゃ ひゅ ひょ みゃ みゅ みょ りゃ りゅ りょ",
        "kya kyu kyo sha shu sho cha chu cho nya nyu nyo hya hyu hyo mya myu myo rya ryu ryo");
    add("ぎゃ ぎゅ ぎょ じゃ じゅ じょ ぢゃ ぢゅ ぢょ びゃ びゅ びょ ぴゃ ぴゅ ぴょ",
        "gya gyu gyo ja ju jo ja ju jo bya byu byo pya pyu pyo");
    // Sounds katakana writes for loanwords (converted to hiragana first).
    add("ふぁ ふぃ ふぇ ふぉ ゔぁ ゔぃ ゔぇ ゔぉ てぃ でぃ とぅ どぅ うぃ うぇ うぉ ちぇ しぇ じぇ つぁ つぃ つぇ つぉ いぇ でゅ てゅ ふゅ くぁ ぐぁ",
        "fa fi fe fo va vi ve vo ti di tu du wi we wo che she je tsa tsi tse tso ye dyu tyu fyu kwa gwa");
    // ヷ to ヺ have no hiragana form, so to_hiragana leaves them as katakana. Small Ainu kana too.
    add("ヷ ヸ ヹ ヺ", "va vi ve vo");
    add("ㇰ ㇱ ㇲ ㇳ ㇴ ㇵ ㇶ ㇷ ㇸ ㇹ ㇺ ㇻ ㇼ ㇽ ㇾ ㇿ", "ku shi su to nu ha hi fu he ho mu ra ri ru re ro");
    d
});

fn to_hiragana(s: &str) -> String {
    s.chars().map(|c| if ('ァ'..='ヶ').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap() } else { c }).collect()
}

/// Iteration marks repeat the kana before them (ゞ and ヾ voiced). The analyzer reads a lone mark as
/// "kurikaeshi", so they are expanded first. Stray combining dakuten left after NFKC are dropped.
fn expand_marks(s: &str) -> String {
    if !s.contains(['ゝ', 'ゞ', 'ヽ', 'ヾ', '\u{3099}', '\u{309A}']) { return s.to_string(); }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\u{3099}' || c == '\u{309A}' { continue; }
        if matches!(c, 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ') {
            let Some(prev) = out.chars().last().filter(|p| ('ぁ'..='ゖ').contains(p) || ('ァ'..='ヺ').contains(p)) else { continue };
            if matches!(c, 'ゞ' | 'ヾ') {
                let voiced: Vec<char> = [prev, '\u{3099}'].into_iter().nfc().collect();
                out.push(if voiced.len() == 1 { voiced[0] } else { prev });
            } else {
                out.push(prev);
            }
            continue;
        }
        out.push(c);
    }
    out
}

pub fn is_kana(c: char) -> bool { ('\u{3040}'..='ヿ').contains(&c) || ('ㇰ'..='ㇿ').contains(&c) || ('ｦ'..='ﾟ').contains(&c) }

pub fn kana_to_romaji(kana: &str) -> String {
    let norm: String = kana.nfkc().collect();
    let h: Vec<char> = to_hiragana(&expand_marks(&norm)).chars().collect();
    let mut out = String::new();
    let mut geminate = false;
    let mut i = 0;
    while i < h.len() {
        let c = h[i];
        if c == 'っ' { geminate = true; i += 1; continue; }
        if c == 'ー' {
            if let Some(last) = out.chars().last().filter(|l| "aiueo".contains(*l)) { out.push(last); }
            i += 1;
            continue;
        }
        let two: Option<String> = (i + 1 < h.len()).then(|| h[i..i + 2].iter().collect());
        let (romaji, used) = match two.as_deref().and_then(|t| KANA.get(t)) {
            Some(r) => (Some(*r), 2),
            None => (KANA.get(&c.to_string()).copied(), 1),
        };
        let Some(romaji) = romaji else { out.push(c); i += 1; geminate = false; continue };
        if geminate {
            out.push(if romaji.starts_with("ch") { 't' } else { romaji.chars().next().unwrap() });
            geminate = false;
        }
        // ん before a vowel or y is written n' so "kan'i" does not read as "kani".
        if out.ends_with('n') && i > 0 && h[i - 1] == 'ん' && "aiueoy".contains(romaji.chars().next().unwrap()) { out.push('\''); }
        out.push_str(romaji);
        i += used;
    }
    // A trailing っ is a glottal stop.
    if geminate { out.push('t'); }
    out
}

fn punct_only(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| crate::text::is_punctuation(c) || crate::text::is_symbol(c) || c.is_whitespace())
}

static PARTICLES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "は が を に で と も へ や の か ね よ な さえ から まで より って だけ しか ばかり ほど など ぞ ぜ わ さ けど けれど のに ので し でも こそ \
     だ です じゃ では なら とか くらい ぐらい ずつ には とは へと".split_whitespace().collect()
});

fn punct(c: char) -> Option<&'static str> {
    Some(match c {
        '。' => ".", '、' => ",", '！' => "!", '？' => "?", '「' | '」' | '『' | '』' => "", '（' => "(", '）' => ")",
        '…' => "...", '～' | '〜' => "~", '・' => " ", '♪' => "♪",
        _ => return None,
    })
}

pub struct Phoneme { pub display: String, pub yomi: String, pub phrase_start: bool }

type Job = (String, Sender<Option<Vec<Phoneme>>>);

/// Windows' Japanese reader only reads kanji on a single-threaded apartment, so all calls go to one such thread.
static READER: LazyLock<Mutex<Sender<Job>>> = LazyLock::new(|| {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new().name("japanese reader".into()).spawn(move || {
        unsafe {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for (text, done) in rx { let _ = done.send(analyze_here(&text)); }
    }).expect("start japanese reader");
    Mutex::new(tx)
});

fn analyze_here(text: &str) -> Option<Vec<Phoneme>> {
    use windows::Globalization::JapanesePhoneticAnalyzer;
    let words = JapanesePhoneticAnalyzer::GetWords(&windows::core::HSTRING::from(text)).ok()?;
    let mut out = Vec::new();
    for w in words {
        out.push(Phoneme {
            display: w.DisplayText().ok()?.to_string_lossy(),
            yomi: w.YomiText().ok()?.to_string_lossy(),
            phrase_start: w.IsPhraseStart().ok()?,
        });
    }
    Some(out)
}

fn analyze(chunk: &str) -> Option<Vec<Phoneme>> {
    let (tx, rx) = channel();
    READER.lock().ok()?.send((chunk.to_string(), tx)).ok()?;
    rx.recv().ok().flatten()
}

fn furigana_base(c: char) -> bool { ('\u{4E00}'..='\u{9FFF}').contains(&c) || matches!(c, '々' | '〆' | 'ヶ') }
fn furigana_kana(c: char) -> bool { ('\u{3040}'..='\u{30FF}').contains(&c) || c == 'ー' }

/// Furigana written into the lyric itself, "天使（てんし）" or "天使(てんし)": the reading in brackets after kanji.
pub fn strip_furigana(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '（' | '(') && i > 0 && furigana_base(chars[i - 1]) {
            let mut j = i + 1;
            while j < chars.len() && furigana_kana(chars[j]) { j += 1; }
            if j > i + 1 && j < chars.len() && matches!(chars[j], '）' | ')') { i = j + 1; continue; }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Chunks under 100 UTF-16 units: the analyzer returns nothing for exactly 100.
fn chunks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut units = 0;
    for c in text.chars() {
        if units + c.len_utf16() > 99 { out.push(std::mem::take(&mut cur)); units = 0; }
        cur.push(c);
        units += c.len_utf16();
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

pub fn romanize(text: &str) -> String {
    let nfkc: String = text.nfkc().collect();
    let text = expand_marks(&strip_furigana(&nfkc));
    let mut parts: Vec<String> = Vec::new();
    for chunk in chunks(&text) {
        let Some(words) = analyze(&chunk) else { parts.push(kana_to_romaji(&chunk)); continue };
        for (i, w) in words.iter().enumerate() {
            let display = w.display.as_str();
            if display.trim().is_empty() { continue; }
            let yomi = WORDS.get(display).copied().unwrap_or(&w.yomi);
            // An emoji has a reading ("niyari" for a grin) but is not lyrics text, so it stays as it is.
            if display.chars().any(|c| c as u32 > 0xFFFF) && !display.chars().any(crate::text::is_letter_or_digit) {
                parts.push(display.to_string());
                continue;
            }
            if punct_only(display) {
                let p: String = display.chars().map(|c| punct(c).map(str::to_string).unwrap_or_else(|| c.to_string())).collect();
                let p = p.trim();
                if p.is_empty() { continue; }
                match parts.last_mut() {
                    Some(last) if ".,!?)~".contains(p.chars().next().unwrap()) => last.push_str(p),
                    _ => parts.push(p.to_string()),
                }
                continue;
            }
            let particle = !w.phrase_start && i > 0;
            let after_greeting = i > 0 && matches!(words[i - 1].display.as_str(), "こんにち" | "こんばん" | "今日" | "今晩");
            let reading = if display == "は" && (particle || after_greeting) { "wa".to_string() }
                else if particle && display == "へ" { "e".to_string() }
                else if display == "を" { "o".to_string() }
                // A character the Japanese dictionary does not know.
                else if yomi.chars().any(chinese::is_han) || (display.chars().any(chinese::is_han) && yomi == display) { chinese::romanize(display) }
                else if yomi.chars().all(|c| is_kana(c) || c == 'ー') { kana_to_romaji(yomi) }
                else { kana_to_romaji(display) };
            if reading.is_empty() { continue; }
            // Verb and adjective endings (て, る, ない, ます) run on into the word before;
            // particles stand apart, as Hepburn writes them.
            let hiragana_only = display.chars().all(|c| ('ぁ'..='ゟ').contains(&c));
            // A word that opens with small っ (って, っていた) always belongs to the word before: "natte", not "na tte".
            let small_tsu = display.starts_with(['っ', 'ッ']);
            let joinable = parts.last().is_some_and(|l| !punct_only(l)) && i > 0;
            if joinable && (small_tsu || (!w.phrase_start && hiragana_only && !PARTICLES.contains(display))) {
                parts.last_mut().unwrap().push_str(&reading);
            } else {
                parts.push(reading);
            }
        }
    }
    let joined = parts.join(" ");
    let mut squashed = String::with_capacity(joined.len());
    for c in joined.chars() { if c == ' ' && squashed.ends_with(' ') { continue; } squashed.push(c); }
    let joined = squashed.trim().to_string();
    // The analyzer can return nothing for odd mixes (katakana and hiragana in one word), so the kana are read directly.
    if joined.is_empty() && text.chars().any(is_kana) { kana_to_romaji(&text) } else { joined }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> String { s.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '\'').collect() }

    #[test]
    fn readings_match_the_csharp_app() {
        let cases = [
            ("こんにちは", "konnichiwa"), ("ありがとう", "arigatou"), ("東京", "toukyou"), ("きって", "kitte"),
            ("ラーメン", "raamen"), ("私は学生です", "watashiwagakuseidesu"), ("夢を見た", "yumeomita"),
            ("気づいたら大人になっていた", "kizuitaraotonaninatteita"), ("しゃしん", "shashin"), ("ちょっと", "chotto"),
            ("コンピューター", "konpyuutaa"), ("ヴァイオリン", "vaiorin"), ("君の名は", "kiminonawa"),
            ("空に広がる天使（てんし）の声", "soranihirogarutenshinokoe"), ("空に広がる天使の声", "soranihirogarutenshinokoe"),
            ("会いたい", "aitai"), ("空へ", "sorae"),
        ];
        for (text, want) in cases { assert_eq!(norm(&romanize(text)), want, "{text}: {}", romanize(text)); }
    }

    #[test]
    fn kana_rules() {
        assert_eq!(kana_to_romaji("かんい"), "kan'i");
        assert_eq!(kana_to_romaji("まっちゃ"), "matcha");
        assert_eq!(kana_to_romaji("あっ"), "at");
        assert_eq!(kana_to_romaji("いすゞ"), "isuzu");
        assert_eq!(strip_furigana("天使(てんし)と(あ)"), "天使と(あ)");
    }

    #[test]
    fn long_lines_are_split_under_100_units() {
        let long = "あ".repeat(250);
        assert!(chunks(&long).iter().all(|c| c.encode_utf16().count() <= 99));
        assert_eq!(norm(&romanize(&long)), "a".repeat(250));
    }
}
