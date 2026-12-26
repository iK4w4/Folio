//! Spell checking by Windows itself (`ISpellChecker`) — the same engine
//! and the same user dictionary the old web view used on this machine,
//! so words added there are known here and the other way round.
//!
//! A `Spell` belongs to the thread that made it (COM apartment rules);
//! make one per thread that checks. Nothing here is proven until it
//! runs on real Windows with a real language installed — the range
//! conversion is the part unit tests can reach.

use windows::Win32::Globalization::{
    GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IEnumString,
};
use windows::core::PWSTR;

use crate::sys::com::{pcw16, wide};

/// Longest text handed to the checker at once, in UTF-16 units. Whole
/// notes are chunked at line breaks below this, so a 1 MB note checks
/// in pieces instead of failing as one.
const CHUNK_UNITS: usize = 8_000;

/// A spell checker for one language.
pub struct Spell {
    checker: ISpellChecker,
    language: String,
}

impl Spell {
    /// The user's language if Windows can check it, else English.
    /// `None` when no checker is available at all — the app then simply
    /// shows no underlines, as it would with the setting off.
    pub fn new() -> Option<Spell> {
        let mut tags = Vec::new();
        if let Some(tag) = user_language() {
            // fa-IR may have no checker where fa does, and the other
            // way round; try the full tag, then its parents.
            let mut tag = tag.as_str();
            loop {
                tags.push(tag.to_string());
                match tag.rfind('-') {
                    Some(cut) => tag = &tag[..cut],
                    None => break,
                }
            }
        }
        tags.push("en-US".to_string());
        tags.push("en".to_string());
        tags.iter().find_map(|tag| Spell::with_language(tag))
    }

    /// A checker for one BCP 47 tag (`en-US`, `fa`, …), when Windows
    /// has that language installed.
    pub fn with_language(tag: &str) -> Option<Spell> {
        // COM for this thread; if the app already started it another
        // way, that apartment serves too, so the answer is not checked.
        let _ = crate::sys::com::init();
        // SAFETY: plain COM activation of the documented CLSID.
        let factory: ISpellCheckerFactory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let units = wide(tag);
        // SAFETY: the string outlives both calls.
        unsafe {
            if !factory.IsSupported(pcw16(&units)).ok()?.as_bool() {
                return None;
            }
            let checker = factory.CreateSpellChecker(pcw16(&units)).ok()?;
            Some(Spell {
                checker,
                language: tag.to_string(),
            })
        }
    }

    /// The language tag this checker was made for.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Byte ranges of the misspelt words in `text`, in order. Words the
    /// checker wants replaced or deleted (a doubled word, a known
    /// typo) are included; the app underlines them all the same.
    pub fn check(&self, text: &str) -> Vec<(usize, usize)> {
        let mut ranges = Vec::new();
        for (offset, chunk) in chunks(text) {
            self.check_chunk(chunk, offset, &mut ranges);
            if ranges.len() >= 10_000 {
                break;
            }
        }
        ranges
    }

    fn check_chunk(&self, chunk: &str, offset: usize, ranges: &mut Vec<(usize, usize)>) {
        let units = wide(chunk);
        // SAFETY: the string outlives the call; the enumerator is
        // drained until it answers S_FALSE (anything but S_OK).
        unsafe {
            let Ok(errors) = self.checker.Check(pcw16(&units)) else {
                return;
            };
            loop {
                let mut error = None;
                if errors.Next(&mut error).is_err() {
                    break;
                }
                let Some(error) = error else {
                    break;
                };
                let (Ok(start), Ok(length)) = (error.StartIndex(), error.Length()) else {
                    continue;
                };
                if length == 0 {
                    continue;
                }
                let end = offset + utf16_to_byte(chunk, (start + length) as usize);
                let start = offset + utf16_to_byte(chunk, start as usize);
                if end > start {
                    ranges.push((start, end));
                }
            }
        }
    }

    /// Suggestions for one word, best first, at most twenty.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let word = word.trim();
        if word.is_empty() {
            return Vec::new();
        }
        let units = wide(word);
        // SAFETY: as in check_chunk.
        let list = unsafe { self.checker.Suggest(pcw16(&units)) };
        match list {
            Ok(list) => drain_strings(&list, 20),
            Err(_) => Vec::new(),
        }
    }

    /// Ignore `word` for this session only. Says whether Windows took it.
    pub fn ignore(&self, word: &str) -> bool {
        self.word_call(word, |checker, units| unsafe {
            checker.Ignore(pcw16(units))
        })
    }

    /// Add `word` to the user's dictionary for this language, for good
    /// and for every program that uses the Windows checker.
    pub fn add(&self, word: &str) -> bool {
        self.word_call(word, |checker, units| unsafe { checker.Add(pcw16(units)) })
    }

    fn word_call(
        &self,
        word: &str,
        call: impl Fn(&ISpellChecker, &[u16]) -> windows::core::Result<()>,
    ) -> bool {
        let word = word.trim();
        if word.is_empty() {
            return false;
        }
        call(&self.checker, &wide(word)).is_ok()
    }
}

/// The user's locale as a BCP 47 tag (`en-US`, `fa-IR`, …).
fn user_language() -> Option<String> {
    // LOCALE_NAME_MAX_LENGTH is 85.
    let mut units = [0u16; 85];
    // SAFETY: plain call into a sized buffer; the answer counts the
    // closing zero.
    let length = unsafe { GetUserDefaultLocaleName(&mut units) };
    if length <= 1 {
        return None;
    }
    let text = String::from_utf16_lossy(&units[..length as usize - 1]);
    if text.is_empty() { None } else { Some(text) }
}

/// Drain an `IEnumString`, freeing each string as the API requires.
fn drain_strings(list: &IEnumString, most: usize) -> Vec<String> {
    let mut strings = Vec::new();
    while strings.len() < most {
        let mut slot = [PWSTR::null()];
        let mut fetched = 0u32;
        // SAFETY: one slot, and the count says whether it was filled.
        let answered = unsafe { list.Next(&mut slot, Some(&mut fetched)) };
        if answered.is_err() || fetched == 0 {
            break;
        }
        let text = unsafe { slot[0].to_string() }.unwrap_or_default();
        // SAFETY: the enumerator allocated it with CoTaskMemAlloc.
        unsafe { CoTaskMemFree(Some(slot[0].0 as *const core::ffi::c_void)) };
        if !text.is_empty() && !strings.contains(&text) {
            strings.push(text);
        }
    }
    strings
}

/// Split `text` into pieces of at most [`CHUNK_UNITS`] UTF-16 units,
/// breaking at line ends where possible so words are never cut. Each
/// piece carries its byte offset in the whole.
fn chunks(text: &str) -> Vec<(usize, &str)> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut units = 0;
    let mut last_break = None;
    for (offset, character) in text.char_indices() {
        if units + character.len_utf16() > CHUNK_UNITS && offset > start {
            let cut = last_break.filter(|cut| *cut > start).unwrap_or(offset);
            pieces.push((start, &text[start..cut]));
            // Recount the tail that carries over.
            units = text[cut..offset].chars().map(char::len_utf16).sum();
            start = cut;
            last_break = None;
        }
        units += character.len_utf16();
        if character == '\n' || character.is_whitespace() {
            // Break after whitespace, never mid-word: a cut word
            // flags both halves as misspellings.
            last_break = Some(offset + character.len_utf8());
        }
    }
    if start < text.len() || pieces.is_empty() {
        pieces.push((start, &text[start..]));
    }
    pieces
}

fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (offset, character) in text.char_indices() {
        if counted >= units {
            return offset;
        }
        counted += character.len_utf16();
        if counted > units {
            return offset;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_break_at_lines_and_cover_the_text() {
        let line = "word ".repeat(100);
        let text = format!("{line}\n").repeat(40);
        let pieces = chunks(&text);
        assert!(pieces.len() > 1);
        let mut joined = String::new();
        for (offset, piece) in &pieces {
            assert_eq!(*offset, joined.len());
            assert!(piece.encode_utf16().count() <= CHUNK_UNITS);
            joined.push_str(piece);
        }
        assert_eq!(joined, text);
    }

    #[test]
    fn chunks_break_at_spaces_not_mid_word() {
        // One line, no newlines: breaks must land after spaces.
        let text = "word ".repeat(4_000);
        let pieces = chunks(&text);
        for (_, piece) in &pieces[..pieces.len() - 1] {
            assert!(
                piece.ends_with(' '),
                "chunk cut mid-word: ...{:?}",
                &piece[piece.len() - 8..]
            );
        }
    }

    #[test]
    fn one_long_line_is_cut_without_splitting_characters() {
        let text = "é".repeat(CHUNK_UNITS + 500);
        let pieces = chunks(&text);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].1.len() + pieces[1].1.len(), text.len());
    }

    #[test]
    fn utf16_ranges_become_byte_ranges() {
        let text = "a élan teh";
        // "teh" starts at UTF-16 unit 7, byte 8.
        assert_eq!(utf16_to_byte(text, 7), 8);
        assert_eq!(utf16_to_byte(text, 10), 11);
    }

    #[test]
    fn english_checking_marks_the_misspelt_word() {
        // Needs a real Windows with English installed; where there is
        // none, there is nothing to assert.
        let Some(spell) = Spell::with_language("en-US") else {
            return;
        };
        let text = "This sentense has one mistake.";
        let ranges = spell.check(text);
        // Dictionaries differ between machines (a build server's may
        // flag more); the misspelt word must be among the ranges.
        assert!(
            ranges
                .iter()
                .any(|&(start, end)| &text[start..end] == "sentense"),
            "{ranges:?}"
        );
        assert!(spell.ignore("sentense"));
        let again = "This sentense again.";
        assert!(
            !spell
                .check(again)
                .iter()
                .any(|&(start, end)| &again[start..end] == "sentense"),
            "an ignored word is not marked again"
        );
    }
}
