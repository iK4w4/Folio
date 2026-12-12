//! Words, characters, reading time, tags.
//!
//! From 1.1.0 `src/lib/utils.ts` (calculateTextStats,
//! extractNoteTags). Each Chinese or Japanese character counts as a
//! word, where 1.1.0 counted a whole unspaced sentence as one.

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

/// Words: runs of letters and digits, with each CJK character its
/// own word. Empty or all-whitespace text is 0, as in 1.1.0.
pub fn words(text: &str) -> usize {
    if text.trim().is_empty() {
        return 0;
    }
    let mut count = 0;
    let mut in_run = false;
    for c in text.chars() {
        if is_cjk_word_char(c) {
            count += 1;
            in_run = false;
        } else if c.is_alphanumeric() {
            if !in_run {
                count += 1;
                in_run = true;
            }
        } else {
            in_run = false;
        }
    }
    count
}

/// Characters: Unicode scalar values. Empty or all-whitespace text
/// is 0, as in 1.1.0's calculateTextStats.
pub fn characters(text: &str) -> usize {
    if text.trim().is_empty() {
        0
    } else {
        text.chars().count()
    }
}

/// Reading time in minutes: words ÷ 200, rounded up; 0 when there
/// are no words.
pub fn read_minutes(text: &str) -> usize {
    let w = words(text);
    if w == 0 { 0 } else { w.div_ceil(200) }
}

/// All three at once, as 1.1.0's calculateTextStats returned them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub words: usize,
    pub characters: usize,
    pub reading_time_minutes: usize,
}

pub fn stats(text: &str) -> Stats {
    Stats {
        words: words(text),
        characters: characters(text),
        reading_time_minutes: read_minutes(text),
    }
}

/// Hashtags in the text: `#` at a word start (after whitespace,
/// a zero-width space/joiner, a quote, a bracket or `>`), followed
/// by 1–29 letters, digits, `_` or `-` with at least one letter.
/// The first five unique tags, in order. (1.1.0 measured the length
/// in UTF-16 units; 2.0.0 counts characters.)
pub fn tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte, c) = chars[i];
        if c != '#' {
            i += 1;
            continue;
        }
        // The separator run before the '#': start of text, or one of
        // the allowed separator characters immediately before it.
        let at_word_start = i == 0
            || matches!(
                chars[i - 1].1,
                c if c.is_whitespace()
                    || matches!(c, '\u{200b}' | '\u{200d}' | '"' | '\'' | '(' | '>' | '[')
            );
        if !at_word_start {
            i += 1;
            continue;
        }
        let start = byte + 1;
        let mut end = start;
        let mut j = i + 1;
        while j < chars.len() {
            let (b, c) = chars[j];
            if c.is_alphanumeric() || c == '_' || c == '-' {
                end = b + c.len_utf8();
                j += 1;
            } else {
                break;
            }
        }
        if end > start {
            let tag = &text[start..end];
            if tag.chars().count() < 30
                && tag.chars().any(|c| c.is_alphabetic())
                && !out.iter().any(|t| t == tag)
            {
                out.push(tag.to_string());
                if out.len() == 5 {
                    return out;
                }
            }
        }
        i = j.max(i + 1);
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
