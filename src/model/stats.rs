//! Words, characters, reading time, tags.
//!
//! From 1.1.0 `src/lib/utils.ts` (calculateTextStats,
//! extractNoteTags). Each Chinese or Japanese character counts as a
//! word, where 1.1.0 counted a whole unspaced sentence as one.
//!
//! ZWNJ/ZWJ are word-internal joiners, not separators: «می‌خواهم»
//! is one word and `#می‌خواهم` is one tag.

/// Whether `c` is a Chinese or Japanese character that stands as its
/// own word: Han ideographs, Hiragana, Katakana (including halfwidth
/// and the iteration marks). Hangul is not here — Korean spaces its
/// words like English.
fn is_cjk_word_char(c: char) -> bool {
    matches!(c,
        '\u{3005}'..='\u{3007}'   // 々 〆 〇
        | '\u{3021}'..='\u{3029}' // Hangzhou numerals (Han)
        | '\u{3038}'..='\u{303b}'
        | '\u{3040}'..='\u{309f}' // Hiragana
        | '\u{30a0}'..='\u{30ff}' // Katakana
        | '\u{3105}'..='\u{312f}' // Bopomofo
        | '\u{31a0}'..='\u{31bf}'
        | '\u{31c0}'..='\u{31ef}' // CJK strokes
        | '\u{31f0}'..='\u{31ff}' // Katakana phonetic extensions
        | '\u{3300}'..='\u{33ff}' // CJK compatibility
        | '\u{3400}'..='\u{4dbf}' // Han extension A
        | '\u{4e00}'..='\u{9fff}' // Han
        | '\u{f900}'..='\u{faff}' // Han compatibility ideographs
        | '\u{fe30}'..='\u{fe4f}' // CJK compatibility forms
        | '\u{ff66}'..='\u{ff9d}' // halfwidth Katakana
        | '\u{20000}'..='\u{2fa1f}' // Han extensions B and beyond
    )
}

/// ASCII byte classes for [`count_words_chars`]: bit 0 set for
/// alphanumeric, bit 1 for whitespace (`u8::is_ascii_whitespace`:
/// space, tab, newline, form feed, carriage return).
const ASCII_CLASS: [u8; 128] = {
    let mut table = [0u8; 128];
    let mut b = 0usize;
    while b < 128 {
        let byte = b as u8;
        if byte.is_ascii_alphanumeric() {
            table[b] |= 1;
        }
        if byte.is_ascii_whitespace() {
            table[b] |= 2;
        }
        b += 1;
    }
    table
};

fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// One scan for words and characters together. `any_non_ws` tracks
/// the 1.1.0 rule that empty or all-whitespace text counts as zero
/// of both.
fn count_words_chars(text: &str) -> (usize, usize) {
    let mut words = 0usize;
    let mut chars = 0usize;
    let mut in_run = false;
    let mut any_non_ws = false;
    // Byte loop with an ASCII fast path: stats recount on every
    // edit, and decoding every character of a huge ASCII note
    // cost ~55 ms a keystroke. Non-ASCII decodes one char at a
    // time with exactly the rules the char loop had.
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            i += 1;
            chars += 1;
            // One table lookup instead of two range tests a byte:
            // bit 0 = alphanumeric, bit 1 = whitespace.
            let class = ASCII_CLASS[b as usize];
            if class & 2 == 0 {
                any_non_ws = true;
            }
            if class & 1 != 0 {
                if !in_run {
                    words += 1;
                    in_run = true;
                }
            } else {
                in_run = false;
            }
            continue;
        }
        let c = text[i..].chars().next().expect("valid UTF-8");
        i += c.len_utf8();
        chars += 1;
        let (is_ws, is_alnum) = if matches!(c, '\u{0621}'..='\u{064a}' | '\u{0660}'..='\u{06d3}' | '\u{06f0}'..='\u{06f9}')
        {
            (false, !is_joiner(c) && c != '\u{0640}')
        } else {
            (c.is_whitespace(), c.is_alphanumeric())
        };
        if !is_ws {
            any_non_ws = true;
        }
        if is_cjk_word_char(c) {
            words += 1;
            in_run = false;
        } else if is_alnum {
            if !in_run {
                words += 1;
                in_run = true;
            }
        } else if is_joiner(c) || c == '\u{0640}' {
            // Inside a word it joins («می‌خواهم»); standing alone
            // it starts nothing.
        } else {
            in_run = false;
        }
    }
    if any_non_ws { (words, chars) } else { (0, 0) }
}

/// Words: runs of letters and digits (ZWNJ/ZWJ join inside a run),
/// with each CJK character its own word. Empty or all-whitespace
/// text is 0, as in 1.1.0.
pub fn words(text: &str) -> usize {
    count_words_chars(text).0
}

/// Characters: Unicode scalar values. Empty or all-whitespace text
/// is 0, as in 1.1.0's calculateTextStats.
pub fn characters(text: &str) -> usize {
    count_words_chars(text).1
}

/// Reading time in minutes: words ÷ 200, rounded up; 0 when there
/// are no words.
pub fn read_minutes(text: &str) -> usize {
    let w = words(text);
    if w == 0 { 0 } else { w.div_ceil(200) }
}

/// All three at once, as 1.1.0's calculateTextStats returned them.
/// One pass; reading time comes from the same word count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub words: usize,
    pub characters: usize,
    pub reading_time_minutes: usize,
}

pub fn stats(text: &str) -> Stats {
    let (words, characters) = count_words_chars(text);
    Stats {
        words,
        characters,
        reading_time_minutes: if words == 0 { 0 } else { words.div_ceil(200) },
    }
}

/// The display cap on [`tags`]. Indexing (search `tag:` filters)
/// uses [`tags_all`], which has no cap.
pub const TAGS_DISPLAY_CAP: usize = 5;

/// Hashtags in the text: `#` at a word start (after whitespace,
/// a zero-width space/joiner, a quote, a bracket or `>`), followed
/// by 1–29 letters, digits, `_`, `-` or internal ZWNJ/ZWJ with at
/// least one letter. The first five unique tags, in order — the
/// display form. (1.1.0 measured the length in UTF-16 units;
/// 2.0.0 counts characters.)
pub fn tags(text: &str) -> Vec<String> {
    tags_up_to(text, Some(TAGS_DISPLAY_CAP))
}

/// Every unique hashtag, no cap: the indexing form, so a note's
/// sixth tag is still findable by search's `tag:` filter even
/// though cards only display five.
pub fn tags_all(text: &str) -> Vec<String> {
    tags_up_to(text, None)
}

fn tags_up_to(text: &str, cap: Option<usize>) -> Vec<String> {
    // Jump from `#` to `#` with memchr instead of scanning every
    // character: indexing calls this on every note body, and most
    // bodies have no tags at all.
    let mut out: Vec<String> = Vec::new();
    let mut from = 0usize;
    while let Some(found) = text[from..].find('#') {
        let byte = from + found;
        let prev = text[..byte].chars().next_back();
        let at_word_start = match prev {
            None => true,
            Some(p) => {
                p.is_whitespace()
                    || matches!(p, '\u{200b}' | '\u{200d}' | '"' | '\'' | '(' | '>' | '[')
            }
        };
        if !at_word_start {
            from = byte + 1;
            continue;
        }
        // Tag body; a trailing joiner is not part of the tag
        // (`end` only advances past real tag characters).
        let start = byte + 1;
        let mut end = start;
        let mut body_chars = 0usize;
        let mut has_letter = false;
        for (b, tc) in text[start..].char_indices() {
            if tc.is_alphanumeric() || tc == '_' || tc == '-' {
                end = start + b + tc.len_utf8();
                body_chars += 1;
                has_letter |= tc.is_alphabetic();
            } else if is_joiner(tc) && end > start {
                body_chars += 1;
            } else {
                break;
            }
            if body_chars >= 30 {
                break;
            }
        }
        if end > start && body_chars < 30 && has_letter {
            let tag = &text[start..end];
            if !out.iter().any(|t| t == tag) {
                out.push(tag.to_string());
                if cap.is_some_and(|cap| out.len() >= cap) {
                    return out;
                }
            }
        }
        // Resume after the body (or after the `#` when there was
        // no body): a `#` inside the body is impossible, it is
        // not a tag character.
        from = end.max(byte + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // These pin the counting rules, including CJK words.

    #[test]
    fn extra_words_characters_and_reading_time() {
        assert_eq!(words(""), 0);
        assert_eq!(words("   \n "), 0);
        assert_eq!(characters("   "), 0);
        assert_eq!(words("hello world"), 2);
        assert_eq!(words("don't stop"), 3);
        assert_eq!(characters("héllo"), 5);
        assert_eq!(read_minutes(""), 0);
        assert_eq!(read_minutes(&"word ".repeat(200)), 1);
        assert_eq!(read_minutes(&"word ".repeat(201)), 2);
    }

    #[test]
    fn zwnj_joins_a_word_instead_of_splitting_it() {
        assert_eq!(words("می‌خواهم کتاب بخوانم"), 3);
        assert_eq!(words("می‌خواهم"), 1);
        assert_eq!(words("نمی‌دانم و نمی‌خواهم"), 3);
        assert_eq!(words("\u{200c} hello"), 1);
        let text = "hello brave new world";
        let s = stats(text);
        assert_eq!(s.words, words(text));
        assert_eq!(s.characters, characters(text));
        assert_eq!(s.reading_time_minutes, read_minutes(text));
    }

    #[test]
    fn tags_keep_zwnj_and_tags_all_has_no_cap() {
        assert_eq!(tags("#می‌خواهم کتاب"), vec!["می‌خواهم"]);
        assert_eq!(tags("#سلام\u{200c} دنیا"), vec!["سلام"]);
        assert_eq!(
            tags_all("#a #b #c #d #e #f #g"),
            vec!["a", "b", "c", "d", "e", "f", "g"]
        );
        assert_eq!(tags("#a #b #c #d #e #f #g").len(), TAGS_DISPLAY_CAP);
    }

    #[test]
    fn screenshot_counts_seven_words_forty_one_characters() {
        // The status bar in the screenshot: newlines count as
        // characters, the trailing one included.
        let text = "Youuuuuuuuu\nwhats up bitches\nheh heh\nwtf\n";
        assert_eq!(words(text), 7);
        assert_eq!(characters(text), 41);
    }

    #[test]
    fn extra_cjk_characters_each_count_as_a_word() {
        // Twenty-three Han characters: 1.1.0 said one word.
        assert_eq!(words("这是一个没有空格的中文句子用来测试字数统计功能"), 23);
        assert_eq!(words("こんにちは世界"), 7);
        assert_eq!(words("hello 世界 world"), 4);
        // Korean spaces its words; syllables in a run are one word.
        assert_eq!(words("안녕 하세요"), 2);
    }

    #[test]
    fn extra_tags_follow_the_110_rules() {
        assert_eq!(tags("#hello world"), vec!["hello"]);
        assert_eq!(tags("a (#hello) and '#two'"), vec!["hello", "two"]);
        assert_eq!(tags("#123 no letter"), Vec::<String>::new());
        assert_eq!(tags("mid#word"), Vec::<String>::new());
        assert_eq!(tags("#one #one #two"), vec!["one", "two"]);
        assert_eq!(tags("#a #b #c #d #e #f"), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(tags("#سلام دنیا"), vec!["سلام"]);
        assert_eq!(tags(&format!("#{}", "a".repeat(30))), Vec::<String>::new());
        assert_eq!(tags(&format!("#{}", "a".repeat(29))).len(), 1);
    }
}
