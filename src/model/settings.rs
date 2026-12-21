//! The settings file: eleven keys in a fixed order, defaults for
//! anything missing, and validation that clamps or falls back
//! instead of trusting a hand-edited file. Loading with recovery
//! from the previous copy lives in the store.

use crate::model::json::{self, Value};
use crate::model::names::PALETTE_IDS;

/// The settings, as `settings.json` holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: String,
    pub palette: String,
    pub zoom: i32,
    pub editor_font_family: String,
    pub ui_bold: bool,
    pub spell_check: bool,
    pub line_numbers: bool,
    pub glassiness: i32,
    pub editor_font_size: i32,
    pub view_mode: String,
    pub version: i32,
    /// Keys this version does not know, kept verbatim (key and
    /// compact JSON value) so saving never destroys a newer
    /// version's settings. Written back after the known keys.
    pub extra_keys: Vec<(String, String)>,
}

/// The settings format version this build writes.
pub const SETTINGS_VERSION: i32 = 1;

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: "dark".to_string(),
            palette: "tangerine".to_string(),
            zoom: 100,
            editor_font_family: "system".to_string(),
            ui_bold: false,
            spell_check: true,
            line_numbers: false,
            glassiness: 70,
            editor_font_size: 14,
            view_mode: "edit".to_string(),
            version: SETTINGS_VERSION,
            extra_keys: Vec::new(),
        }
    }
}

impl Settings {
    /// Bring every value inside its allowed range: unknown themes,
    /// palettes, fonts and view modes fall back to their defaults,
    /// numbers clamp. A bad file can never push the window
    /// off-screen or break the theme.
    pub fn sanitize(&mut self) {
        if self.theme != "dark" && self.theme != "light" {
            self.theme = "dark".to_string();
        }
        if !PALETTE_IDS.contains(&self.palette.as_str()) {
            self.palette = "tangerine".to_string();
        }
        self.zoom = self.zoom.clamp(90, 150);
        self.glassiness = self.glassiness.clamp(0, 100);
        self.editor_font_size = self.editor_font_size.clamp(12, 26);
        if !matches!(
            self.editor_font_family.as_str(),
            "system" | "serif" | "mono"
        ) {
            self.editor_font_family = "system".to_string();
        }
        if !matches!(self.view_mode.as_str(), "edit" | "split" | "preview") {
            self.view_mode = "edit".to_string();
        }
    }

    /// The file content: eleven keys in 1.1.0's order, pretty
    /// printed with two-space indents.
    pub fn to_json(&self) -> String {
        let mut pairs = vec![
            ("theme".into(), Value::String(self.theme.clone())),
            ("palette".into(), Value::String(self.palette.clone())),
            ("zoom".into(), Value::Number(f64::from(self.zoom))),
            (
                "editorFontFamily".into(),
                Value::String(self.editor_font_family.clone()),
            ),
            ("uiBold".into(), Value::Bool(self.ui_bold)),
            ("spellCheck".into(), Value::Bool(self.spell_check)),
            ("lineNumbers".into(), Value::Bool(self.line_numbers)),
            (
                "glassiness".into(),
                Value::Number(f64::from(self.glassiness)),
            ),
            (
                "editorFontSize".into(),
                Value::Number(f64::from(self.editor_font_size)),
            ),
            ("viewMode".into(), Value::String(self.view_mode.clone())),
            ("version".into(), Value::Number(f64::from(self.version))),
        ];
        for (key, compact) in &self.extra_keys {
            let value = json::parse(compact).unwrap_or(Value::String(compact.clone()));
            pairs.push((key.clone(), value));
        }
        Value::Object(pairs).to_string_pretty()
    }

    /// Written by a newer Folio than this one. Its known keys
    /// still load, its unknown keys are preserved, and its
    /// version number is kept on save rather than downgraded.
    pub fn is_from_newer_version(&self) -> bool {
        self.version > SETTINGS_VERSION
    }

    /// Read a settings file's text. Missing keys take their
    /// defaults and unknown keys are preserved verbatim for the
    /// next save; a key
    /// with the wrong kind of value, a repeated key, or text that
    /// is not a settings object at all is refused, so the store can
    /// fall back to the previous copy. A file from before the
    /// version key existed (version 0) is brought to version 1.
    pub fn from_json(text: &str) -> Option<Settings> {
        if text.trim().is_empty() {
            return None;
        }
        let value = json::parse(text)?;
        let entries = value.as_object()?;
        // Version starts at 0 here so an absent key migrates to 1
        // below, exactly as a pre-versioning file did in 1.1.0.
        let mut settings = Settings {
            version: 0,
            ..Settings::default()
        };
        let mut seen: Vec<&str> = Vec::new();
        for (key, item) in entries {
            let known = matches!(
                key.as_str(),
                "theme"
                    | "palette"
                    | "zoom"
                    | "editorFontFamily"
                    | "uiBold"
                    | "spellCheck"
                    | "lineNumbers"
                    | "glassiness"
                    | "editorFontSize"
                    | "viewMode"
                    | "version"
            );
            if seen.contains(&key.as_str()) {
                return None;
            }
            seen.push(key.as_str());
            if !known {
                settings
                    .extra_keys
                    .push((key.clone(), item.to_string_compact()));
                continue;
            }
            match key.as_str() {
                "theme" => settings.theme = item.as_str()?.to_string(),
                "palette" => settings.palette = item.as_str()?.to_string(),
                "zoom" => settings.zoom = whole_number(item)?,
                "editorFontFamily" => settings.editor_font_family = item.as_str()?.to_string(),
                "uiBold" => settings.ui_bold = item.as_bool()?,
                "spellCheck" => settings.spell_check = item.as_bool()?,
                "lineNumbers" => settings.line_numbers = item.as_bool()?,
                "glassiness" => settings.glassiness = whole_number(item)?,
                "editorFontSize" => settings.editor_font_size = whole_number(item)?,
                "viewMode" => settings.view_mode = item.as_str()?.to_string(),
                "version" => settings.version = whole_number(item)?,
                _ => unreachable!(),
            }
        }
        if settings.version == 0 {
            settings.version = 1;
        }
        settings.sanitize();
        Some(settings)
    }
}

/// A non-negative whole number, as 1.1.0's unsigned fields required:
/// a negative or fractional value refuses the whole file.
fn whole_number(value: &Value) -> Option<i32> {
    let number = value.as_i64()?;
    i32::try_from(number).ok().filter(|n| *n >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_settings_clamps_zoom_and_glassiness() {
        let mut s = Settings {
            theme: "light".to_string(),
            palette: "forest".to_string(),
            zoom: 999,
            spell_check: true,
            line_numbers: false,
            glassiness: 500,
            editor_font_size: 999,
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(s.zoom, 150);
        assert_eq!(s.glassiness, 100);
        assert_eq!(s.editor_font_size, 26);
        let mut s = Settings {
            theme: "weird".to_string(),
            palette: String::new(),
            zoom: 1,
            spell_check: true,
            line_numbers: false,
            glassiness: 0,
            editor_font_size: 1,
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(s.theme, "dark");
        assert_eq!(s.palette, "tangerine");
        assert_eq!(s.zoom, 90);
        assert_eq!(s.editor_font_size, 12);
    }

    #[test]
    fn the_file_holds_eleven_keys_in_order() {
        let text = Settings::default().to_json();
        assert_eq!(
            text,
            "{\n  \"theme\": \"dark\",\n  \"palette\": \"tangerine\",\n  \"zoom\": 100,\n  \"editorFontFamily\": \"system\",\n  \"uiBold\": false,\n  \"spellCheck\": true,\n  \"lineNumbers\": false,\n  \"glassiness\": 70,\n  \"editorFontSize\": 14,\n  \"viewMode\": \"edit\",\n  \"version\": 1\n}"
        );
        assert_eq!(Settings::from_json(&text), Some(Settings::default()));
    }

    #[test]
    fn missing_keys_default_and_a_bom_reads() {
        let settings = Settings::from_json("\u{feff}{\"theme\": \"light\"}").unwrap();
        assert_eq!(settings.theme, "light");
        assert_eq!(settings.zoom, 100);
        assert_eq!(settings.version, 1, "a pre-versioning file migrates");
        assert_eq!(Settings::from_json(""), None);
        assert_eq!(Settings::from_json("{ not json"), None);
        assert_eq!(Settings::from_json("{\"zoom\": -5}"), None);
        assert_eq!(Settings::from_json("{\"zoom\": 100.5}"), None);
        assert_eq!(
            Settings::from_json("{\"theme\": \"dark\", \"theme\": \"light\"}"),
            None
        );
        let with_unknown = Settings::from_json("{\"unknown\": [1, 2]}").unwrap();
        assert_eq!(
            with_unknown.extra_keys,
            vec![("unknown".to_string(), "[1,2]".to_string())]
        );
        assert!(with_unknown.to_json().contains("\"unknown\": ["));
        // A newer version loads, keeps its number and its keys.
        let newer = Settings::from_json("{\"version\": 999, \"futureKey\": true}").unwrap();
        assert!(newer.is_from_newer_version());
        assert_eq!(newer.version, 999);
        assert!(newer.to_json().contains("\"version\": 999"));
        assert!(newer.to_json().contains("\"futureKey\": true"));
    }
}

#[cfg(test)]
mod default_palette_tests {
    use super::*;

    #[test]
    fn first_open_default_is_tangerine_and_saved_choice_stays() {
        assert_eq!(Settings::default().palette, "tangerine");
        let saved = Settings::from_json("{\"palette\": \"forest\"}").unwrap();
        assert_eq!(saved.palette, "forest", "a saved choice is untouched");
        let missing = Settings::from_json("{\"theme\": \"light\"}").unwrap();
        assert_eq!(missing.palette, "tangerine");
        let unknown = Settings::from_json("{\"palette\": \"nope\"}").unwrap();
        assert_eq!(unknown.palette, "tangerine");
        assert_eq!(
            Settings::from_json(&Settings::default().to_json()),
            Some(Settings::default())
        );
    }
}
