//! Unicode questions the model asks, answered from the generated
//! tables in `tables.rs`: letters, numbers and marks, case, NFKD
//! decomposition and NFC composition, and text direction. Hangul
//! syllables decompose and compose by formula, as Unicode defines.

use super::tables;

fn in_ranges(ranges: &[(u32, u32)], code: u32) -> bool {
    ranges
        .binary_search_by(|&(first, last)| {
            if code < first {
                std::cmp::Ordering::Greater
            } else if code > last {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

fn mapped<'a>(table: &[(u32, &'a str)], code: u32) -> Option<&'a str> {
    table
        .binary_search_by_key(&code, |&(key, _)| key)
        .ok()
        .map(|at| table[at].1)
}

/// Is this a letter (general category L*)?
pub fn is_letter(c: char) -> bool {
    in_ranges(tables::LETTER_RANGES, c as u32)
}

/// Is this a number (general category N*)?
pub fn is_number(c: char) -> bool {
    in_ranges(tables::NUMBER_RANGES, c as u32)
}

/// Is this a letter or a number?
pub fn is_alphanumeric(c: char) -> bool {
    is_letter(c) || is_number(c)
}

/// Is this a combining mark or other mark (general category M*)?
pub fn is_mark(c: char) -> bool {
    in_ranges(tables::MARK_RANGES, c as u32)
}

/// The canonical combining class: 0 for starters, non-zero for marks
/// that reorder among themselves.
pub fn combining_class(c: char) -> u8 {
    let code = c as u32;
    tables::CCC_RANGES
        .binary_search_by(|&(first, last, _)| {
            if code < first {
                std::cmp::Ordering::Greater
            } else if code > last {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .map(|at| tables::CCC_RANGES[at].2)
        .unwrap_or(0)
}

/// Is this a strong right-to-left character (Hebrew, Arabic, and kin)?
pub fn is_strong_rtl(c: char) -> bool {
    in_ranges(tables::STRONG_RTL_RANGES, c as u32)
}

/// Is this a strong left-to-right character?
pub fn is_strong_ltr(c: char) -> bool {
    in_ranges(tables::STRONG_LTR_RANGES, c as u32)
}

/// The direction a paragraph takes from its first strong character:
/// `Some(true)` for right-to-left, `Some(false)` for left-to-right,
/// `None` when the text has no strong character at all.
pub fn first_strong_rtl(text: &str) -> Option<bool> {
    for c in text.chars() {
        if is_strong_rtl(c) {
            return Some(true);
        }
        if is_strong_ltr(c) {
            return Some(false);
        }
    }
    None
}

/// Is this a Chinese, Japanese or Korean character that stands as a
/// word of its own (ideographs, kana, Hangul syllables)?
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF
        | 0x2E80..=0x31EF
        | 0x31F0..=0x31FF
        | 0x3300..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA960..=0xA97F
        | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0x20000..=0x2FA1F
    )
}

fn push_mapped(table: &[(u32, &str)], c: char, out: &mut String) {
    match mapped(table, c as u32) {
        Some(text) => out.push_str(text),
        None => out.push(c),
    }
}

/// Lowercase, the full mapping (one character may become several, as
/// İ becomes i with a dot above). A word-final Greek capital sigma
/// becomes ς, as it does in the standard library.
pub fn to_lowercase(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (at, &c) in chars.iter().enumerate() {
        if c == 'Σ' {
            let cased = |other: char| {
                mapped(tables::LOWERCASE, other as u32).is_some()
                    || mapped(tables::UPPERCASE, other as u32).is_some()
            };
            let ignorable = |other: char| {
                is_mark(other) || matches!(other, '\'' | '\u{2019}' | '·' | ':' | '.')
            };
            let before = chars[..at]
                .iter()
                .rev()
                .find(|&&other| !ignorable(other))
                .is_some_and(|&other| cased(other));
            let after = chars[at + 1..]
                .iter()
                .find(|&&other| !ignorable(other))
                .is_some_and(|&other| cased(other));
            out.push(if before && !after { 'ς' } else { 'σ' });
        } else {
            push_mapped(tables::LOWERCASE, c, &mut out);
        }
    }
    out
}

/// Uppercase, the full mapping (ß becomes SS).
pub fn to_uppercase(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_mapped(tables::UPPERCASE, c, &mut out);
    }
    out
}

/// Case folding for matching: ß and SS both fold to ss.
pub fn case_fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_mapped(tables::CASE_FOLD, c, &mut out);
    }
    out
}

// Hangul, by formula (Unicode Standard, Hangul syllable decomposition).
const HANGUL_FIRST: u32 = 0xAC00;
const HANGUL_LAST: u32 = 0xD7A3;
const JAMO_LEAD: u32 = 0x1100;
const JAMO_VOWEL: u32 = 0x1161;
const JAMO_TAIL: u32 = 0x11A7;
const VOWELS: u32 = 21;
const TAILS: u32 = 28;

fn decompose_hangul(code: u32, out: &mut String) -> bool {
    if !(HANGUL_FIRST..=HANGUL_LAST).contains(&code) {
        return false;
    }
    let offset = code - HANGUL_FIRST;
    let lead = JAMO_LEAD + offset / (VOWELS * TAILS);
    let vowel = JAMO_VOWEL + (offset % (VOWELS * TAILS)) / TAILS;
    let tail = offset % TAILS;
    out.push(char::from_u32(lead).unwrap_or('\u{fffd}'));
    out.push(char::from_u32(vowel).unwrap_or('\u{fffd}'));
    if tail > 0 {
        out.push(char::from_u32(JAMO_TAIL + tail).unwrap_or('\u{fffd}'));
    }
    true
}

/// Append the full NFKD decomposition of one character: é becomes e
/// plus a combining accent, ﬁ becomes fi, ① becomes 1.
pub fn decompose_char(c: char, out: &mut String) {
    if decompose_hangul(c as u32, out) {
        return;
    }
    match mapped(tables::DECOMPOSE, c as u32) {
        Some(text) => out.push_str(text),
        None => out.push(c),
    }
}

/// NFKD of a whole string, with combining marks put in canonical
/// order (a stable sort by combining class within each run of marks).
pub fn decompose_nfkd(text: &str) -> String {
    let mut chars: Vec<char> = Vec::with_capacity(text.len());
    let mut piece = String::new();
    for c in text.chars() {
        piece.clear();
        decompose_char(c, &mut piece);
        chars.extend(piece.chars());
    }
    for at in 1..chars.len() {
        let class = combining_class(chars[at]);
        if class == 0 {
            continue;
        }
        let mut place = at;
        while place > 0 {
            let before = combining_class(chars[place - 1]);
            if before == 0 || before <= class {
                break;
            }
            chars.swap(place - 1, place);
            place -= 1;
        }
    }
    chars.into_iter().collect()
}

fn compose_pair(first: char, second: char) -> Option<char> {
    let (a, b) = (first as u32, second as u32);
    if (JAMO_LEAD..JAMO_LEAD + 19).contains(&a) && (JAMO_VOWEL..JAMO_VOWEL + VOWELS).contains(&b) {
        let code = HANGUL_FIRST + ((a - JAMO_LEAD) * VOWELS + (b - JAMO_VOWEL)) * TAILS;
        return char::from_u32(code);
    }
    if (HANGUL_FIRST..=HANGUL_LAST).contains(&a)
        && (a - HANGUL_FIRST).is_multiple_of(TAILS)
        && (JAMO_TAIL + 1..JAMO_TAIL + TAILS).contains(&b)
    {
        return char::from_u32(a + (b - JAMO_TAIL));
    }
    tables::COMPOSE
        .binary_search_by_key(&(a, b), |&(x, y, _)| (x, y))
        .ok()
        .and_then(|at| char::from_u32(tables::COMPOSE[at].2))
}

/// NFC of a whole string: decompose, order the marks, then compose
/// each starter with the marks that follow it where a composed
/// character exists and no intervening mark blocks it.
pub fn compose_nfc(text: &str) -> String {
    // NFC starts from the canonical decomposition, not NFKD: a
    // compatibility character (ﬁ, ①) survives NFC unchanged.
    let decomposed: Vec<char> = canonical_decompose(text).chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(decomposed.len());
    let mut starter: Option<usize> = None;
    let mut last_class: u8 = 0;
    for c in decomposed {
        let class = combining_class(c);
        if let Some(at) = starter
            && (last_class < class || last_class == 0)
            && let Some(composed) = compose_pair(out[at], c)
        {
            out[at] = composed;
            continue;
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push(c);
    }
    out.into_iter().collect()
}

/// Canonical (NFD) decomposition, from the generated table, with
/// marks put in canonical order.
fn canonical_decompose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if decompose_hangul(c as u32, &mut out) {
            continue;
        }
        match mapped(tables::DECOMPOSE_CANONICAL, c as u32) {
            Some(decomposed) => out.push_str(decomposed),
            None => out.push(c),
        }
    }
    let mut chars: Vec<char> = out.chars().collect();
    for at in 1..chars.len() {
        let class = combining_class(chars[at]);
        if class == 0 {
            continue;
        }
        let mut place = at;
        while place > 0 {
            let before = combining_class(chars[place - 1]);
            if before == 0 || before <= class {
                break;
            }
            chars.swap(place - 1, place);
            place -= 1;
        }
    }
    chars.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_numbers_and_marks() {
        assert!(is_letter('a') && is_letter('س') && is_letter('漢'));
        assert!(!is_letter('5') && !is_letter(' '));
        assert!(is_number('5') && is_number('۵') && is_number('½'));
        assert!(is_mark('\u{301}') && !is_mark('a'));
        assert_eq!(combining_class('\u{301}'), 230);
        assert_eq!(combining_class('a'), 0);
    }

    #[test]
    fn case_mappings_are_the_full_ones() {
        assert_eq!(to_lowercase("İSTANBUL"), "i\u{307}stanbul");
        assert_eq!(to_uppercase("straße"), "STRASSE");
        assert_eq!(case_fold("Straße"), "strasse");
        assert_eq!(to_lowercase("ΟΔΟΣ"), "οδος");
        assert_eq!(to_lowercase("ΟΣΑ"), "οσα");
    }

    #[test]
    fn decomposition_and_composition_round_trip() {
        assert_eq!(decompose_nfkd("é"), "e\u{301}");
        assert_eq!(decompose_nfkd("ﬁ"), "fi");
        assert_eq!(decompose_nfkd("①"), "1");
        assert_eq!(compose_nfc("e\u{301}"), "é");
        assert_eq!(compose_nfc("é"), "é");
        assert_eq!(
            compose_nfc("ﬁ"),
            "ﬁ",
            "NFC leaves compatibility forms alone"
        );
        assert_eq!(compose_nfc("\u{212b}"), "Å");
        assert_eq!(decompose_nfkd("한"), "\u{1112}\u{1161}\u{11ab}");
        assert_eq!(compose_nfc("\u{1112}\u{1161}\u{11ab}"), "한");
        assert_eq!(compose_nfc("a\u{315}\u{300}"), "à\u{315}");
    }

    #[test]
    fn direction_comes_from_the_first_strong_character() {
        assert_eq!(first_strong_rtl("سلام"), Some(true));
        assert_eq!(first_strong_rtl("123 hello"), Some(false));
        assert_eq!(first_strong_rtl("123 ..."), None);
        assert!(is_strong_rtl('א'));
        assert!(is_cjk('漢') && is_cjk('あ') && is_cjk('한') && !is_cjk('a'));
    }
}
