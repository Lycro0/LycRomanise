use pinyin::ToPinyin;
use std::collections::HashMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Characters whose first dictionary reading is the wrong one in everyday lyrics.
static PREFERRED: LazyLock<HashMap<char, &'static str>> = LazyLock::new(|| {
    let simplified = "的de5 了le5 着zhe5 得de5 么me5 们men5 个ge4 和he2 还hai2 都dou1 行xing2 长chang2 为wei4 觉jue2 只zhi3 没mei2 \
        重zhong4 一yi1 不bu4 说shuo1 会hui4 吗ma5 呢ne5 吧ba5 啊a5 乐le4 便bian4 发fa1 少shao3 传chuan2 弹tan2 空kong1 落luo4 \
        那na4 哪na3 什shen2 看kan4 散san4 曾ceng2 数shu4 间jian1 种zhong3 背bei4 似si4 大da4 要yao4 相xiang1 将jiang1 差cha4 \
        地di4 好hao3 给gei3 中zhong1 当dang1 教jiao4 把ba3 分fen1 倒dao4 兴xing4 调diao4 应ying1 转zhuan3 奔ben1 尽jin4 \
        藏cang2 角jiao3 朝chao2 仿fang3 佛fu2 恶e4 冲chong1 处chu4 降jiang4 正zheng4 结jie2 睡shui4 熟shu2 血xue4 薄bo2 露lu4 \
        裳shang5 弄nong4 识shi2 恐kong3 于yu2 与yu3 许xu3 几ji3 晃huang4";
    // Traditional forms of the above, for Taiwanese and Hong Kong lyrics.
    let traditional = "許xu3 幾ji3 們men5 個ge4 還hai2 長chang2 為wei4 覺jue2 沒mei2 說shuo1 會hui4 嗎ma5 樂le4 發fa1 傳chuan2 \
        彈tan2 數shu4 間jian1 種zhong3 將jiang1 給gei3 當dang1 應ying1 轉zhuan3 盡jin4 處chu4 結jie2 識shi2 與yu3 麼me5 著zhe5 \
        裡li3 裏li3 里li3 誰shei2 谁shei2 這zhe4 这zhe4 卻que4 却que4 勁jin4 載zai4";
    let mut m = HashMap::new();
    for item in simplified.split_whitespace().chain(traditional.split_whitespace()) {
        let mut cs = item.chars();
        let c = cs.next().unwrap();
        m.insert(c, &item[c.len_utf8()..]);
    }
    m
});

fn punct(c: char) -> Option<&'static str> {
    Some(match c {
        '。' => ".", '、' | '，' => ",", '；' => ";", '：' => ":", '！' => "!", '？' => "?", '「' | '」' | '『' | '』' | '《' | '》' | '“' | '”' => "",
        '‘' | '’' => "'", '（' => "(", '）' => ")", '…' | '⋯' => "...", '～' => "~", '·' => " ",
        _ => return None,
    })
}

pub fn is_han(c: char) -> bool {
    let c = c as u32;
    (0x3400..=0x4DBF).contains(&c) || (0x4E00..=0x9FFF).contains(&c) || (0xF900..=0xFAFF).contains(&c)
}

/// "zhong1" with its tone number; None for a character the dictionary does not know.
pub fn numbered(c: char) -> Option<String> {
    if let Some(p) = PREFERRED.get(&c) { return Some(p.to_string()); }
    c.to_pinyin().map(|p| p.with_tone_num_end().to_lowercase())
}

fn tone_of(numbered: Option<&str>) -> u32 {
    numbered.and_then(|n| n.chars().last()).and_then(|c| c.to_digit(10)).unwrap_or(5)
}

/// "zhong1" to "zhōng", "lv4" to "lǜ".
pub fn marked(numbered: &str) -> String {
    let tone = tone_of(Some(numbered));
    let base = numbered.trim_end_matches(|c: char| c.is_ascii_digit());
    let s: Vec<char> = base.replace('v', "ü").replace("u:", "ü").chars().collect();
    if !(1..=4).contains(&tone) { return s.iter().collect(); }
    let find = |ch: char| s.iter().position(|&c| c == ch);
    let at = find('a').or_else(|| find('e'))
        .or_else(|| if s.windows(2).any(|w| w == ['o', 'u']) { find('o') } else { None })
        .or_else(|| s.iter().rposition(|c| "iouü".contains(*c)));
    let Some(at) = at else { return s.iter().collect() };
    const MARKS: [&str; 4] = ["āēīōūǖ", "áéíóúǘ", "ǎěǐǒǔǚ", "àèìòùǜ"];
    let Some(vi) = "aeiouü".chars().position(|v| v == s[at]) else { return s.iter().collect() };
    let mut out = s.clone();
    out[at] = MARKS[tone as usize - 1].chars().nth(vi).unwrap();
    out.into_iter().collect()
}

/// Two-character words whose polyphone differs from the per-character default ("" keeps the default).
static WORDS: LazyLock<HashMap<&'static str, [&'static str; 2]>> = LazyLock::new(|| {
    let groups: [(&str, &str, &str); 12] = [
        ("chong2", "", "重新 重来 重來 重逢 重复 重複 重生 重温 重溫"),
        ("", "zhang3", "成长 成長 生长 生長"),
        ("zhang3", "", "长大 長大"),
        ("de2", "", "得到 得不"),
        ("", "de2", "取得 获得 獲得"),
        ("", "wei2", "成为 成為 以为 以為 认为 認為 作为 作為 化为 化為 变为 變為 视为 視為"),
        ("", "jiao4", "睡觉 睡覺 一觉 一覺"),
        ("jue2", "de5", "觉得 覺得"),
        ("liao3", "", "了解"),
        ("zhao1", "", "朝阳 朝陽 朝夕"),
        ("shu3", "", "数不 數不"),
        ("", "zhi1", "一只 一隻"),
    ];
    let mut m = HashMap::new();
    for (a, b, words) in groups { for w in words.split(' ') { m.insert(w, [a, b]); } }
    m
});

pub fn romanize(text: &str) -> String {
    let text: Vec<char> = text.nfkc().collect();
    let mut readings: Vec<Option<String>> = text.iter().map(|&c| if is_han(c) { numbered(c) } else { None }).collect();
    // Polyphones read differently inside common words; fix them before sandhi so 不 and 一 see the right tone.
    for i in 0..text.len().saturating_sub(1) {
        if readings[i].is_none() || readings[i + 1].is_none() { continue; }
        let pair: String = text[i..i + 2].iter().collect();
        let Some(w) = WORDS.get(pair.as_str()) else { continue };
        if !w[0].is_empty() { readings[i] = Some(w[0].to_string()); }
        if !w[1].is_empty() { readings[i + 1] = Some(w[1].to_string()); }
    }
    // 地 after a doubled character (轻轻地, 慢慢地) is the adverb particle de.
    for i in 2..text.len() {
        if text[i] == '地' && text[i - 1] == text[i - 2] && readings[i - 1].is_some() { readings[i] = Some("de5".into()); }
    }
    // Tone changes: 不 before a 4th tone is bú; 一 before a 4th tone is yí, before tones 1 to 3 yì.
    for i in 0..text.len() {
        if readings[i].is_none() { continue; }
        let next = readings.get(i + 1).cloned().flatten();
        if text[i] == '不' && tone_of(next.as_deref()) == 4 { readings[i] = Some("bu2".into()); }
        // Ordinals and numbers (第一, 唯一, 十一, 一二三) keep yī.
        let prev = if i > 0 { text[i - 1] } else { '\0' };
        let keep = "第唯统統万萬初十〇一二三四五六七八九".contains(prev)
            || text.get(i + 1).is_some_and(|c| "〇一二三四五六七八九".contains(*c));
        if text[i] == '一' && next.is_some() && !keep {
            readings[i] = Some(if tone_of(next.as_deref()) == 4 { "yi2" } else { "yi4" }.into());
        }
    }
    let mut parts: Vec<String> = Vec::new();
    let mut latin = String::new();
    let flush = |latin: &mut String, parts: &mut Vec<String>| {
        let l = latin.trim();
        if !l.is_empty() { parts.push(l.to_string()); }
        latin.clear();
    };
    for (i, &c) in text.iter().enumerate() {
        if let Some(r) = &readings[i] { flush(&mut latin, &mut parts); parts.push(marked(r)); continue; }
        if let Some(p) = punct(c) {
            flush(&mut latin, &mut parts);
            if p.trim().is_empty() { continue; }
            match parts.last_mut() {
                Some(last) if ".,;:!?)~'".contains(p.chars().next().unwrap()) => last.push_str(p),
                _ => parts.push(p.to_string()),
            }
            continue;
        }
        if c.is_whitespace() { flush(&mut latin, &mut parts); continue; }
        if crate::text::is_punctuation(c) && latin.is_empty() && let Some(last) = parts.last_mut() { last.push(c); continue; }
        latin.push(c);
    }
    flush(&mut latin, &mut parts);
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_match_the_csharp_app() {
        let cases = [
            ("也許", "yě xǔ"), ("幾分", "jǐ fēn"), ("晃到", "huàng dào"), ("我們", "wǒ men"), ("你好", "nǐ hǎo"),
            ("我爱你", "wǒ ài nǐ"), ("月光", "yuè guāng"), ("中国", "zhōng guó"), ("重要", "zhòng yào"),
            ("重新", "chóng xīn"), ("觉得", "jué de"), ("不是", "bú shì"), ("一个", "yí gè"), ("第一", "dì yī"),
            ("慢慢地", "màn màn de"), ("你好，世界！", "nǐ hǎo, shì jiè!"),
        ];
        for (text, want) in cases { assert_eq!(romanize(text), want, "{text}"); }
    }

    #[test]
    fn tone_marks() {
        assert_eq!(marked("lv4"), "lǜ");
        assert_eq!(marked("gou3"), "gǒu");
        assert_eq!(marked("gui4"), "guì");
        assert_eq!(marked("de5"), "de");
    }
}
