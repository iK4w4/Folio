//! Reading notes saved in older text formats. A note in UTF-16 or a
//! legacy single-byte encoding opens as its real text and is
//! flagged, so saving rewrites it in the standard format; opening
//! never changes a byte.
//!
//! The legacy code page is chosen from the letters actually in the
//! file. Persian and Arabic text keeps windows-1256,
//! exactly as 1.1.0 read it; Western, Turkish, Hebrew, Russian,
//! Greek, Central European and Baltic text each get the page whose
//! letters fit, instead of the garbling 1.1.0 produced by always
//! guessing 1256 first.

use crate::unicode::props;

/// Decode raw note bytes into text. Returns the text and whether
/// the file uses an older format that a save should rewrite.
pub fn decode_note_bytes(bytes: &[u8]) -> (String, bool) {
    // UTF-32 first: its little-endian mark starts with the UTF-16
    // mark, so the shorter check would read it as UTF-16 garbage.
    if let Some(text) = decode_utf32(bytes) {
        return (text, true);
    }
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
            let (text, _, _) = encoding.decode(bytes);
            return (text.into_owned(), true);
        }
        // UTF-8 byte-order mark: strip it and read the rest. A
        // body that is not UTF-8 under the mark is a legacy page
        // with a mark stuck on, and reads as that page, flagged.
        // Repeated marks are counted, not recursed into: a crafted
        // note of nothing but marks over an invalid byte recursed
        // once per mark and overflowed the stack on scan.
        let mut marks = 0usize;
        let mut rest = bytes;
        while let Some(body) = rest.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            marks += 1;
            rest = body;
        }
        if std::str::from_utf8(rest).is_ok() {
            // One mark over valid text strips clean. More marks
            // over valid text: the first body was already valid,
            // so the extra marks are text, kept as they were.
            let text = if marks == 1 { rest } else { &bytes[bom_len..] };
            return (String::from_utf8_lossy(text).into_owned(), false);
        }
        let (text, _) = decode_legacy_body(rest);
        return (text, true);
    }
    decode_legacy_body(bytes)
}

/// The no-mark reading: UTF-16 sniff, plain UTF-8, or a legacy page.
fn decode_legacy_body(bytes: &[u8]) -> (String, bool) {
    if let Some(text) = decode_utf32(bytes) {
        return (text, true);
    }
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes)
        && (encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE)
    {
        let (text, _, _) = encoding.decode(bytes);
        return (text.into_owned(), true);
    }
    // UTF-16 with no mark: valid UTF-8 only because every second
    // byte is a NUL. The NULs give it away.
    if let Some(encoding) = sniff_utf16_without_bom(bytes) {
        let (text, _, _) = encoding.decode(bytes);
        return (text.into_owned(), true);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), false);
    }
    let encoding = choose_legacy_encoding(bytes);
    let (text, _, _) = encoding.decode(bytes);
    (text.into_owned(), true)
}

/// UTF-32 with its byte-order mark, decoded scalar by scalar.
/// `None` when the mark is not there.
fn decode_utf32(bytes: &[u8]) -> Option<String> {
    let (body, little_endian) = match bytes.strip_prefix(&[0xFF, 0xFE, 0, 0]) {
        Some(body) => (body, true),
        None => (bytes.strip_prefix(&[0, 0, 0xFE, 0xFF])?, false),
    };
    let mut text = String::new();
    for chunk in body.chunks(4) {
        if chunk.len() < 4 {
            text.push('\u{fffd}');
            break;
        }
        let value = if little_endian {
            u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        } else {
            u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        };
        text.push(char::from_u32(value).unwrap_or('\u{fffd}'));
    }
    Some(text)
}

/// The UTF-16 flavour of a markless file, when the NUL bytes sit
/// on one side of every pair the way Latin text in UTF-16 puts
/// them. Conservative: a real note with stray NULs keeps its
/// UTF-8 reading.
fn sniff_utf16_without_bom(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    if bytes.len() < 8 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let pairs = bytes.len() / 2;
    let (mut nul_even, mut nul_odd, mut text_even, mut text_odd) = (0, 0, 0, 0);
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == 0 {
            if i % 2 == 0 {
                nul_even += 1;
            } else {
                nul_odd += 1;
            }
        } else if byte >= 0x20 {
            if i % 2 == 0 {
                text_even += 1;
            } else {
                text_odd += 1;
            }
        }
    }
    // Little-endian Latin: text on the even bytes, NULs on the odd.
    if nul_odd * 10 >= pairs * 9 && nul_even == 0 && text_even * 2 >= pairs {
        return Some(encoding_rs::UTF_16LE);
    }
    if nul_even * 10 >= pairs * 9 && nul_odd == 0 && text_odd * 2 >= pairs {
        return Some(encoding_rs::UTF_16BE);
    }
    None
}

/// One legacy candidate: its encoding and the letters its language
/// uses most, commonest first, for scoring a decode by how well
/// its letters fit the language.
struct Candidate {
    encoding: &'static encoding_rs::Encoding,
    /// Common letters of the language, in rough frequency order.
    common: &'static str,
}

const CANDIDATES: &[Candidate] = &[
    // Western European (French, German, Spanish, Italian, ...).
    Candidate {
        encoding: encoding_rs::WINDOWS_1252,
        common: "eaionrstludcmpéàèêëáâíóôõúùûüçñöäåæøœßÿ",
    },
    // Turkish.
    Candidate {
        encoding: encoding_rs::WINDOWS_1254,
        common: "aeinrlkdmtuyobsşzçğhpvöfcİıâîû",
    },
    // Hebrew.
    Candidate {
        encoding: encoding_rs::WINDOWS_1255,
        common: "הוימתרלבשאנךףץםןדקגצטפזסחע",
    },
    // Russian and kin (Cyrillic).
    Candidate {
        encoding: encoding_rs::WINDOWS_1251,
        common: "оеаинтсрвлкмдпуяыьгзбчйхжшюцщэфъё",
    },
    // Greek.
    Candidate {
        encoding: encoding_rs::WINDOWS_1253,
        common: "αειτοσνρπυκλμωδγβφχθξζάέήίόύώϊϋ",
    },
    // Central European (Polish, Czech, Hungarian, ...).
    Candidate {
        encoding: encoding_rs::WINDOWS_1250,
        common: "eaionrstwzłśćżźńąęčďěľňřšťžőűáéíóöúüýàâäèêëîïôùûÿçñ",
    },
    // Arabic and Persian. Reached only when the Arabic-share
    // test below is vetoed (vocalised text, or Hebrew-shaped
    // bytes): then the letters compete on score like the rest.
    Candidate {
        encoding: encoding_rs::WINDOWS_1256,
        common: "المنيهرتوبعدسفقكجحخضصشظزذثغپچگژآأإؤئءةى",
    },
    // Baltic (Latvian, Lithuanian, Estonian).
    Candidate {
        encoding: encoding_rs::WINDOWS_1257,
        common: "aieosnrtulmkpvdzāēīūģķļņčšžąčęėįšųūžõäöü",
    },
];

fn is_arabic_letter(c: char) -> bool {
    props::is_letter(c)
        && matches!(c as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// The bounded sample legacy scoring runs on: head, middle and
/// tail, so a long ASCII header cannot hide the legacy body and
/// a multi-megabyte file costs the same as a small one on every
/// scan. 64 KiB total.
const SCORE_SAMPLE_BYTES: usize = 64 * 1024;

fn score_sample(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() <= SCORE_SAMPLE_BYTES {
        return bytes.to_vec();
    }
    let head = SCORE_SAMPLE_BYTES / 2;
    let quarter = SCORE_SAMPLE_BYTES / 4;
    let mid = bytes.len() / 2 - quarter / 2;
    let mut sample = Vec::with_capacity(SCORE_SAMPLE_BYTES);
    sample.extend_from_slice(&bytes[..head]);
    sample.extend_from_slice(&bytes[mid..mid + quarter]);
    sample.extend_from_slice(&bytes[bytes.len() - quarter..]);
    sample
}

/// Does this file hold a real share of Arabic-script text? Read as
/// windows-1256, Arabic words are runs of high bytes that decode
/// to Arabic letters. A Western accented letter also decodes to an
/// Arabic letter under 1256, but it stands alone inside a Latin
/// word; a run of two or more, or Arabic making up half the
/// letters, is real Arabic-script text.
fn has_arabic_share(bytes: &[u8]) -> bool {
    let (text, _, had_errors) = encoding_rs::WINDOWS_1256.decode(bytes);
    if had_errors {
        return false;
    }
    let mut arabic = 0usize;
    let mut letters = 0usize;
    for c in text.chars() {
        if props::is_letter(c) {
            letters += 1;
            if is_arabic_letter(c) {
                arabic += 1;
            }
        }
    }
    if arabic == 0 || letters == 0 {
        return false;
    }
    // Hebrew bytes read as 1256 turn into Arabic letters mixed
    // with Latin-1 letters and a spray of vowel marks, which
    // real Arabic-script notes do not carry. Veto the shortcut
    // and let the pages compete on score instead.
    let marks = text.chars().filter(|&c| props::is_mark(c)).count();
    let latin1 = text
        .chars()
        .filter(|&c| matches!(c as u32, 0x00C0..=0x00FF) && props::is_letter(c))
        .count();
    if marks >= 3 || latin1 >= 3 {
        return false;
    }
    if arabic * 2 >= letters {
        return true;
    }
    // The longest run of consecutive bytes that decode, under
    // 1256, to Arabic letters.
    // One decode per byte value, not per byte of the file.
    let mut arabic_byte = [false; 256];
    for (value, slot) in arabic_byte.iter_mut().enumerate() {
        let single = [value as u8];
        let (decoded, _, errors) = encoding_rs::WINDOWS_1256.decode(&single);
        *slot = !errors && decoded.chars().next().is_some_and(is_arabic_letter);
    }
    let mut run = 0usize;
    let mut longest = 0usize;
    for &byte in bytes {
        if arabic_byte[byte as usize] {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest >= 2 && arabic * 20 >= letters * 3
}

/// Score one candidate decode: common letters of its language
/// score by frequency rank, letters of another script inside a
/// Latin word score against it, and the punctuation these pages
/// carry (curly quotes, dashes) scores for it.
fn script_of(c: char) -> u8 {
    match c as u32 {
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F => 1, // Latin
        0x0370..=0x03FF => 2,                                     // Greek
        0x0400..=0x04FF => 3,                                     // Cyrillic
        0x0590..=0x05FF => 4,                                     // Hebrew
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF => 5, // Arabic
        _ => 0,
    }
}

fn score(candidate: &Candidate, bytes: &[u8]) -> f64 {
    let (text, _, had_errors) = candidate.encoding.decode(bytes);
    let mut score = 0.0f64;
    if had_errors {
        score -= 25.0 * text.matches('\u{fffd}').count() as f64;
    }
    let chars: Vec<char> = text.chars().collect();
    for (at, &c) in chars.iter().enumerate() {
        if c.is_control() && !matches!(c, '\t' | '\n' | '\r') {
            score -= 10.0;
            continue;
        }
        if (c as u32) < 0x80 {
            continue;
        }
        if props::is_mark(c) {
            score -= 1.0;
            continue;
        }
        if matches!(
            c,
            '‘' | '’' | '“' | '”' | '–' | '—' | '…' | '•' | '€' | '™' | '«' | '»'
        ) {
            score += 4.0;
            continue;
        }
        if props::is_letter(c) {
            // A letter of one script touching a letter of another
            // inside a word is the wrong page, however common the
            // letter is at home (Caf\u{0439} is not French).
            let script = script_of(c);
            let mixed = script != 0
                && [at.checked_sub(1), Some(at + 1)]
                    .into_iter()
                    .flatten()
                    .filter_map(|near| chars.get(near))
                    .any(|&near| {
                        props::is_letter(near) && script_of(near) != 0 && script_of(near) != script
                    });
            if mixed {
                score -= 8.0;
                continue;
            }
            // Rank among the language's non-ASCII letters, so an
            // accented Latin letter is not buried behind the
            // alphabet every Western page shares.
            let rank = candidate
                .common
                .chars()
                .filter(|common| (*common as u32) >= 0x80)
                .position(|common| common == c);
            match rank {
                Some(rank) => score += 6.0 - (rank as f64).min(30.0) * 0.15,
                None => score -= 2.0,
            }
        } else if props::is_number(c) {
            score -= 3.0;
        } else {
            score -= 1.0;
        }
    }
    score
}

fn choose_legacy_encoding(bytes: &[u8]) -> &'static encoding_rs::Encoding {
    let sample = score_sample(bytes);
    // Repeated scans of an unchanged legacy note reuse the
    // choice: keyed by the sample's hash and length, capped so
    // the cache itself cannot grow without bound.
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static CHOICES: RefCell<HashMap<(u64, usize), &'static encoding_rs::Encoding>> =
            RefCell::new(HashMap::new());
    }
    let key = (crate::model::fnv::fnv1a(&sample), bytes.len());
    if let Some(known) = CHOICES.with(|cache| cache.borrow().get(&key).copied()) {
        return known;
    }
    let chosen = choose_legacy_encoding_uncached(&sample);
    CHOICES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, chosen);
    });
    chosen
}

fn choose_legacy_encoding_uncached(bytes: &[u8]) -> &'static encoding_rs::Encoding {
    if has_arabic_share(bytes) {
        return encoding_rs::WINDOWS_1256;
    }
    let mut best = CANDIDATES[0].encoding;
    let mut best_score = f64::NEG_INFINITY;
    for candidate in CANDIDATES {
        let score = score(candidate, bytes);
        // Strictly greater, so ties keep the earlier page in the
        // list: the Western page wins an even contest, as it should
        // for the text most likely to be ambiguous.
        if score > best_score {
            best_score = score;
            best = candidate.encoding;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode a fixture sentence in its legacy page, then read it
    /// back through the decoder: the page must be chosen from the
    /// letters alone and the text must come back whole.
    fn round_trip(encoding: &'static encoding_rs::Encoding, text: &str) {
        let (bytes, _, had_errors) = encoding.encode(text);
        assert!(!had_errors, "fixture must fit its page: {text}");
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, text, "page {}", encoding.name());
        assert!(needs_transcode);
    }

    #[test]
    fn decode_utf16le_note_with_bom() {
        // A common editor's UTF-16 save format: UTF-16LE with BOM.
        let text = "Hello سلام";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, text);
        assert!(needs_transcode, "UTF-16 must be flagged for transcode");
    }

    #[test]
    fn decode_strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("plain text".as_bytes());
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, "plain text");
        assert!(!needs_transcode);
    }

    #[test]
    fn decode_legacy_windows1256() {
        // "سلام" in windows-1256 (single-byte Arabic).
        let bytes: [u8; 4] = [0xD3, 0xE1, 0xC7, 0xE3];
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, "سلام");
        assert!(needs_transcode);
    }

    #[test]
    fn decode_utf32_and_markless_utf16() {
        let text = "Hello سلام";
        let mut le32 = vec![0xFF, 0xFE, 0, 0];
        for c in text.chars() {
            le32.extend_from_slice(&(c as u32).to_le_bytes());
        }
        assert_eq!(decode_note_bytes(&le32), (text.to_string(), true));
        let mut be32 = vec![0, 0, 0xFE, 0xFF];
        for c in text.chars() {
            be32.extend_from_slice(&(c as u32).to_be_bytes());
        }
        assert_eq!(decode_note_bytes(&be32), (text.to_string(), true));
        // No mark at all: the NULs on one side give it away.
        let plain = "a plain note with no mark";
        let mut le16 = Vec::new();
        for unit in plain.encode_utf16() {
            le16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_note_bytes(&le16), (plain.to_string(), true));
        let mut be16 = Vec::new();
        for unit in plain.encode_utf16() {
            be16.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_note_bytes(&be16), (plain.to_string(), true));
        // A UTF-8 mark stuck on legacy bytes still reads the page.
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend_from_slice(&[0xD3, 0xE1, 0xC7, 0xE3]);
        assert_eq!(decode_note_bytes(&marked), ("سلام".to_string(), true));
    }

    #[test]
    fn decode_plain_utf8_untouched() {
        let (decoded, needs_transcode) = decode_note_bytes("héllo".as_bytes());
        assert_eq!(decoded, "héllo");
        assert!(!needs_transcode);
    }

    #[test]
    fn persian_and_arabic_keep_windows1256() {
        round_trip(
            encoding_rs::WINDOWS_1256,
            "سلام دنيا امروز هوا خوب است و ما به پارک مي رويم",
        );
        round_trip(
            encoding_rs::WINDOWS_1256,
            "مرحبا بالعالم كيف حالك اليوم أنا بخير شكرا لك",
        );
        // Persian mixed with Latin words still reads as 1256.
        round_trip(
            encoding_rs::WINDOWS_1256,
            "يادداشت Folio براي امروز سلام دنيا اين يک متن فارسي است",
        );
    }

    #[test]
    fn repeated_boms_over_an_invalid_byte_do_not_recurse() {
        let mut bytes = [0xEF, 0xBB, 0xBF].repeat(100_000);
        bytes.push(0xFF);
        let (_, transcode) = decode_note_bytes(&bytes);
        assert!(transcode);
        // Two marks over valid text keep the second as text.
        let (text, transcode) = decode_note_bytes(b"\xef\xbb\xbf\xef\xbb\xbfhi");
        assert_eq!(text, "\u{feff}hi");
        assert!(!transcode);
    }

    #[test]
    fn western_text_is_not_read_as_arabic() {
        // Curly quotes and dashes: the bytes 1.1.0 garbled by
        // guessing windows-1256 first.
        round_trip(
            encoding_rs::WINDOWS_1252,
            "“Café fermé,” dit-elle — naïveté, façade, Noël, déjà vu, crème brûlée.",
        );
        round_trip(
            encoding_rs::WINDOWS_1252,
            "Schöne Grüße aus München: Öl, Übung, Straße, Weißwurst und Käse.",
        );
        round_trip(
            encoding_rs::WINDOWS_1252,
            "El niño comió jamón en Cádiz; mañana hará sol, ¿verdad? ¡Claro que sí!",
        );
    }

    #[test]
    fn each_legacy_page_is_chosen_by_its_letters() {
        round_trip(
            encoding_rs::WINDOWS_1254,
            "Şişli'de ızgara yedik; İstanbul çok güzeldi, ağaçlar çiçek açmıştı.",
        );
        round_trip(
            encoding_rs::WINDOWS_1255,
            "שלום עולם מה שלומך היום אני לומד עברית בבית הספר עם חברים",
        );
        round_trip(
            encoding_rs::WINDOWS_1251,
            "Привет мир как дела сегодня хорошая погода мы идём гулять в парк",
        );
        round_trip(
            encoding_rs::WINDOWS_1253,
            "Καλημέρα κόσμε τι κάνεις σήμερα ο καιρός είναι καλός και πάμε βόλτα",
        );
        round_trip(
            encoding_rs::WINDOWS_1250,
            "Zażółć gęślą jaźń. Łódź jest pięknym miastem, a książka leży na stole.",
        );
        round_trip(
            encoding_rs::WINDOWS_1257,
            "Labdien kā jums klājas Rīgā šodien ir saulains laiks un mēs ejam pastaigā",
        );
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    #[test]
    fn large_legacy_note_decodes_by_sample() {
        // 4 MiB of legacy Persian: scoring is bounded to a
        // sample, the decode itself is whole and exact.
        let sentence = "سلام دنيا امروز هوا خوب است ";
        let (unit, _, had_errors) = encoding_rs::WINDOWS_1256.encode(sentence);
        assert!(!had_errors);
        let mut bytes = Vec::new();
        while bytes.len() < 4 * 1024 * 1024 {
            bytes.extend_from_slice(&unit);
        }
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert!(needs_transcode);
        assert!(decoded.starts_with(sentence));
        assert_eq!(
            decoded.chars().count(),
            sentence.chars().count() * (bytes.len() / unit.len())
        );
    }
}
