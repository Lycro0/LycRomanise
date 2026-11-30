use unicode_general_category::{GeneralCategory as G, get_general_category};

pub fn is_punctuation(c: char) -> bool {
    matches!(get_general_category(c), G::ConnectorPunctuation | G::DashPunctuation | G::OpenPunctuation | G::ClosePunctuation
        | G::InitialPunctuation | G::FinalPunctuation | G::OtherPunctuation)
}

pub fn is_symbol(c: char) -> bool {
    matches!(get_general_category(c), G::MathSymbol | G::CurrencySymbol | G::ModifierSymbol | G::OtherSymbol)
}

pub fn is_nonspacing_mark(c: char) -> bool {
    get_general_category(c) == G::NonspacingMark
}

pub fn is_letter_or_digit(c: char) -> bool {
    matches!(get_general_category(c), G::UppercaseLetter | G::LowercaseLetter | G::TitlecaseLetter | G::ModifierLetter
        | G::OtherLetter | G::DecimalNumber)
}

/// Length in UTF-16 units, the way the C# app measured text.
pub fn utf16_len(s: &str) -> usize { s.encode_utf16().count() }
