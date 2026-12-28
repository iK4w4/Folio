//! A small JSON reader and writer for the settings and registries.
//! It reads and writes exactly the shapes 1.1.0 wrote with serde_json:
//! objects keep their key order, pretty printing indents by two
//! spaces, and whole numbers print without a fraction (1.1.0's
//! integer fields never carried one).

/// One JSON value. Object entries keep the order they were read or
/// built in, because the settings file's key order is part of the
/// format.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The value under `key` in an object. When a hand-edited file
    /// repeats a key, the last one wins, as it did when 1.1.0 read
    /// the file into a map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(entries) => entries
                .iter()
                .rev()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// A whole number that fits in an `i64`, when this is one.
    pub fn as_i64(&self) -> Option<i64> {
        let value = self.as_f64()?;
        if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.223_372_036_854_776e18 {
            Some(value as i64)
        } else {
            None
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Object(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Pretty printing with two-space indents, byte for byte the way
    /// serde_json's `to_string_pretty` wrote these files in 1.1.0:
    /// empty arrays and objects stay on one line, strings escape
    /// only what JSON requires, and non-ASCII text is written as is.
    pub fn to_string_pretty(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    /// The same value on one line, with no spaces.
    pub fn to_string_compact(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn write_pretty(&self, out: &mut String, depth: usize) {
        match self {
            Value::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (at, item) in items.iter().enumerate() {
                    push_indent(out, depth + 1);
                    item.write_pretty(out, depth + 1);
                    if at + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, depth);
                out.push(']');
            }
            Value::Object(entries) if !entries.is_empty() => {
                out.push_str("{\n");
                for (at, (key, value)) in entries.iter().enumerate() {
                    push_indent(out, depth + 1);
                    write_string(out, key);
                    out.push_str(": ");
                    value.write_pretty(out, depth + 1);
                    if at + 1 < entries.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, depth);
                out.push('}');
            }
            _ => self.write_compact(out),
        }
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Number(value) => write_number(out, *value),
            Value::String(text) => write_string(out, text),
            Value::Array(items) => {
                out.push('[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            Value::Object(entries) => {
                out.push('{');
                for (at, (key, value)) in entries.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write_string(out, key);
                    out.push(':');
                    value.write_compact(out);
                }
                out.push('}');
            }
        }
    }
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_number(out: &mut String, value: f64) {
    if !value.is_finite() {
        // JSON has no infinity or not-a-number; serde_json wrote null.
        out.push_str("null");
    } else if value.fract() == 0.0 && value.abs() < 1e16 {
        // Whole numbers print as integers, as 1.1.0's integer fields did.
        out.push_str(&(value as i64).to_string());
    } else {
        // Rust's shortest round-trip form matches what serde_json
        // wrote for the fractions these files can hold.
        out.push_str(&format!("{value:?}"));
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Read one JSON value. A leading byte-order mark is skipped: a settings or registry file saved by an editor that adds
/// one still reads, instead of reading as empty and being wiped by
/// the next write. Anything malformed is `None`.
pub fn parse(text: &str) -> Option<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader {
        bytes: text.as_bytes(),
        text,
        at: 0,
    };
    reader.skip_space();
    let value = reader.value(0)?;
    reader.skip_space();
    if reader.at == reader.bytes.len() {
        Some(value)
    } else {
        None
    }
}

/// Nesting deeper than this is refused, as serde_json refused it, so
/// a crafted file cannot exhaust the stack.
const MAX_DEPTH: usize = 128;

struct Reader<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn skip_space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Some(())
        } else {
            None
        }
    }

    fn word(&mut self, word: &str) -> Option<()> {
        if self.text[self.at..].starts_with(word) {
            self.at += word.len();
            Some(())
        } else {
            None
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            b'n' => {
                self.word("null")?;
                Some(Value::Null)
            }
            b't' => {
                self.word("true")?;
                Some(Value::Bool(true))
            }
            b'f' => {
                self.word("false")?;
                Some(Value::Bool(false))
            }
            b'"' => Some(Value::String(self.string()?)),
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                self.skip_space();
                if self.expect(b']').is_some() {
                    return Some(Value::Array(items));
                }
                loop {
                    self.skip_space();
                    items.push(self.value(depth + 1)?);
                    self.skip_space();
                    if self.expect(b']').is_some() {
                        return Some(Value::Array(items));
                    }
                    self.expect(b',')?;
                }
            }
            b'{' => {
                self.at += 1;
                let mut entries = Vec::new();
                self.skip_space();
                if self.expect(b'}').is_some() {
                    return Some(Value::Object(entries));
                }
                loop {
                    self.skip_space();
                    let key = self.string()?;
                    self.skip_space();
                    self.expect(b':')?;
                    self.skip_space();
                    let value = self.value(depth + 1)?;
                    entries.push((key, value));
                    self.skip_space();
                    if self.expect(b'}').is_some() {
                        return Some(Value::Object(entries));
                    }
                    self.expect(b',')?;
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.at;
        self.expect(b'-');
        match self.peek()? {
            b'0' => self.at += 1,
            b'1'..=b'9' => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.at += 1;
                }
            }
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.at += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.at += 1;
            }
        }
        self.text[start..self.at]
            .parse::<f64>()
            .ok()
            .map(Value::Number)
    }

    fn string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let byte = self.peek()?;
            match byte {
                b'"' => {
                    self.at += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.at += 1;
                    let escape = self.peek()?;
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            if (0xD800..0xDC00).contains(&first) {
                                // A high surrogate must be followed by
                                // its low half, as \uXXXX\uXXXX.
                                self.expect(b'\\')?;
                                self.expect(b'u')?;
                                let second = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&second) {
                                    return None;
                                }
                                let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                                out.push(char::from_u32(code)?);
                            } else if (0xDC00..0xE000).contains(&first) {
                                return None;
                            } else {
                                out.push(char::from_u32(first)?);
                            }
                        }
                        _ => return None,
                    }
                }
                0x00..=0x1F => return None,
                _ => {
                    // Copy one whole character; the input is text,
                    // so its bytes are already well formed.
                    let rest = &self.text[self.at..];
                    let c = rest.chars().next()?;
                    out.push(c);
                    self.at += c.len_utf8();
                }
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let part = self.text.get(self.at..self.at + 4)?;
        if !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.at += 4;
        u32::from_str_radix(part, 16).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretty_output_matches_the_110_shape() {
        let value = Value::Object(vec![
            ("version".into(), Value::Number(2.0)),
            (
                "pins".into(),
                Value::Array(vec![Value::String("\nnote.md".into())]),
            ),
            ("empty".into(), Value::Array(vec![])),
            ("nothing".into(), Value::Object(vec![])),
        ]);
        assert_eq!(
            value.to_string_pretty(),
            "{\n  \"version\": 2,\n  \"pins\": [\n    \"\\nnote.md\"\n  ],\n  \"empty\": [],\n  \"nothing\": {}\n}"
        );
    }

    #[test]
    fn a_byte_order_mark_is_skipped() {
        let value = parse("\u{feff}{\"a\": [1, true, null, \"سلام\"]}").unwrap();
        assert_eq!(value.get("a").unwrap().as_array().unwrap().len(), 4);
        assert_eq!(
            value.get("a").unwrap().as_array().unwrap()[3].as_str(),
            Some("سلام")
        );
    }

    #[test]
    fn malformed_input_is_refused() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\":}",
            "01",
            "1.",
            "\"unterminated",
            "nul",
            "[1] x",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        assert_eq!(parse("  -12.5e2 ").unwrap().as_f64(), Some(-1250.0));
        assert_eq!(parse("\"\\ud83d\\ude00\"").unwrap().as_str(), Some("😀"));
        assert_eq!(parse("\"\\ud83d x\""), None);
    }

    #[test]
    fn strings_escape_only_what_json_requires() {
        let value = Value::String("a\"b\\c\nd\u{1}سلام".into());
        assert_eq!(value.to_string_compact(), "\"a\\\"b\\\\c\\nd\\u0001سلام\"");
        assert_eq!(parse(&value.to_string_compact()), Some(value));
    }
}

#[cfg(test)]
mod hostile_json_tests {
    use super::*;

    #[test]
    fn deep_nesting_and_huge_numbers_are_bounded() {
        let deep = "[".repeat(100_000) + &"]".repeat(100_000);
        assert_eq!(parse(&deep), None);
        let deep_object = "{\"a\":".repeat(50_000) + "1" + &"}".repeat(50_000);
        assert_eq!(parse(&deep_object), None);
        // A number past f64 range reads as infinity, never a
        // whole number, and writes back as null.
        let value = parse("1e999").unwrap();
        assert_eq!(value.as_i64(), None);
        assert_eq!(value.to_string_compact(), "null");
        assert_eq!(parse(&"9".repeat(100_000)).unwrap().as_i64(), None);
        // Duplicate keys: the last wins for `get`.
        let value = parse("{\"a\":1,\"a\":2}").unwrap();
        assert_eq!(value.get("a").unwrap().as_i64(), Some(2));
        // Control characters and lone surrogates are refused.
        assert_eq!(parse("\"\u{1}\""), None);
        assert_eq!(parse("\"\\ud800\""), None);
        assert_eq!(parse("\"\\udc00\""), None);
    }
}
