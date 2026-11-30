use crate::text::{is_nonspacing_mark, is_punctuation, is_symbol};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub fn match_key(text: &str) -> String {
    let nfkc: String = text.nfkc().collect();
    nfkc.to_lowercase().chars()
        .filter(|&c| !(c.is_whitespace() || is_punctuation(c) || is_symbol(c) || is_nonspacing_mark(c)))
        .collect()
}

pub fn lead_artist(artist: &str) -> String {
    let mut a = artist.to_string();
    for sep in [" feat", " ft.", " featuring", " with ", " & ", ", ", " x ", ";", " / ", "、"] {
        if let Some(i) = a.to_ascii_lowercase().find(sep) { if i > 0 { a.truncate(i); } }
    }
    a.trim().to_string()
}

static CREDIT_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)、|，|,|;|&|/|\s+(?:feat\.?|ft\.|featuring|with|x)\s+").unwrap());

pub fn same_artist(credited: &str, artist: &str) -> bool {
    let name = match_key(credited);
    let lead = match_key(&lead_artist(artist));
    if name.is_empty() || lead.is_empty() { return false; }
    if name == match_key(artist) || one_artist(&name, &lead) { return true; }
    // Credit list: any one name will do. The whole string goes first so "AC/DC" still matches.
    CREDIT_SPLIT.split(credited).any(|part| {
        let p = match_key(part);
        !p.is_empty() && p != name && one_artist(&p, &lead)
    })
}

fn one_artist(name: &str, lead: &str) -> bool {
    // Short names ("V", "IU", "I") must match exactly, or "V" would match every artist with a v in it.
    if name.chars().count().min(lead.chars().count()) < 3 { return name == lead; }
    name.contains(lead) || lead.contains(name)
}

/// "Song - 2011 Remaster" matches "Song"; "YOLO (Japanese ver.)" does not match "YOLO".
pub fn same_title(found: &str, wanted: &str) -> bool {
    let a = match_key(&clean_title(found));
    let b = match_key(&clean_title(wanted));
    !a.is_empty() && a == b
}

static FEAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[](feat\.?|ft\.?|with|prod\.?)[^\)\]]*[\)\]]").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+-\s+(\d{4}\s+)?(remaster(ed)?|live|radio edit|single version|mono|stereo)\b.*$").unwrap()
});

pub fn clean_title(title: &str) -> String {
    let t = FEAT.replace_all(title, "");
    SUFFIX.replace_all(&t, "").trim().to_string()
}

pub fn song_key(artist: &str, title: &str) -> String {
    format!("{}|{}", match_key(&lead_artist(artist)), match_key(&clean_title(title)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert!(same_title("Song - 2011 Remaster", "Song"));
        assert!(same_title("Song (feat. Someone)", "song"));
        assert!(!same_title("YOLO (Japanese ver.)", "YOLO"));
    }

    #[test]
    fn artists() {
        assert!(same_artist("BTS", "BTS feat. Halsey"));
        assert!(same_artist("AC/DC", "AC/DC"));
        assert!(same_artist("Halsey, BTS", "BTS"));
        assert!(!same_artist("Vince", "V"));
        assert_eq!(lead_artist("IU & SUGA"), "IU");
    }

    #[test]
    fn keys() {
        assert_eq!(song_key("BTS feat. Halsey", "Boy With Luv (feat. Halsey)"), "bts|boywithluv");
        assert_eq!(match_key("Ｈｅｌｌｏ!"), "hello");
    }
}
