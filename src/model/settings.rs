//! The settings file: thirteen keys in a fixed order, defaults for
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
    /// Check GitHub for a newer Folio on start (check only; install
    /// is always the user's click). Older Folio keeps this key
    /// verbatim as an unknown key, so toggling never breaks it.
    pub update_check: bool,
    /// Update version the banner was dismissed for ("" = none).
    pub update_dismissed: String,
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
            update_check: true,
            update_dismissed: String::new(),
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

    /// The file content: thirteen keys in 1.1.0's order, pretty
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
            ("updateCheck".into(), Value::Bool(self.update_check)),
            (
                "updateDismissed".into(),
                Value::String(self.update_dismissed.clone()),
            ),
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
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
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
                    | "updateCheck"
                    | "updateDismissed"
            );
            if seen.contains(&key.as_str()) {
                return None;
            }
            seen.insert(key.as_str());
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
                "updateCheck" => settings.update_check = item.as_bool()?,
                "updateDismissed" => {
                    settings.update_dismissed = item.as_str()?.chars().take(32).collect()
                }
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

/// One appearance preset: a named bundle of existing settings.
/// Applying one changes only these fields; every other setting
/// (spell check, view mode, unknown keys) is left exactly as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub theme: &'static str,
    pub palette: &'static str,
    pub zoom: i32,
    pub glassiness: i32,
    pub editor_font_family: &'static str,
    pub editor_font_size: i32,
    pub line_numbers: bool,
    pub ui_bold: bool,
}

impl Preset {
    /// Write this bundle into `settings`, nothing else.
    pub fn apply(&self, settings: &mut Settings) {
        settings.theme = self.theme.to_string();
        settings.palette = self.palette.to_string();
        settings.zoom = self.zoom;
        settings.glassiness = self.glassiness;
        settings.editor_font_family = self.editor_font_family.to_string();
        settings.editor_font_size = self.editor_font_size;
        settings.line_numbers = self.line_numbers;
        settings.ui_bold = self.ui_bold;
    }

    /// Every bundled field in `settings` already equals this preset.
    pub fn matches(&self, settings: &Settings) -> bool {
        settings.theme == self.theme
            && settings.palette == self.palette
            && settings.zoom == self.zoom
            && settings.glassiness == self.glassiness
            && settings.editor_font_family == self.editor_font_family
            && settings.editor_font_size == self.editor_font_size
            && settings.line_numbers == self.line_numbers
            && settings.ui_bold == self.ui_bold
    }
}

/// The twelve presets, in Preferences order. Defaults is the factory
/// bundle, field for field.
pub const PRESETS: [Preset; 12] = [
    Preset {
        id: "focus",
        name: "Focus",
        description: "True-black, low glare for long writing",
        theme: "dark",
        palette: "graphite",
        zoom: 100,
        glassiness: 25,
        editor_font_family: "system",
        editor_font_size: 15,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "emerald",
        name: "Emerald",
        description: "True-black with a green glow",
        theme: "dark",
        palette: "emerald",
        zoom: 100,
        glassiness: 85,
        editor_font_family: "system",
        editor_font_size: 15,
        line_numbers: false,
        ui_bold: true,
    },
    Preset {
        id: "reading",
        name: "Reading",
        description: "Light paper, serif, larger text",
        theme: "light",
        palette: "mist",
        zoom: 110,
        glassiness: 40,
        editor_font_family: "serif",
        editor_font_size: 17,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "present",
        name: "Present",
        description: "Big text for sharing your screen",
        theme: "dark",
        palette: "royal",
        zoom: 140,
        glassiness: 70,
        editor_font_family: "system",
        editor_font_size: 20,
        line_numbers: false,
        ui_bold: true,
    },
    Preset {
        id: "code",
        name: "Code",
        description: "Mono font, line numbers for code notes",
        theme: "dark",
        palette: "lagoon",
        zoom: 100,
        glassiness: 50,
        editor_font_family: "mono",
        editor_font_size: 13,
        line_numbers: true,
        ui_bold: false,
    },
    Preset {
        id: "terminal",
        name: "Terminal",
        description: "Mono green on black, solid panels",
        theme: "dark",
        palette: "emerald",
        zoom: 100,
        glassiness: 0,
        editor_font_family: "mono",
        editor_font_size: 13,
        line_numbers: true,
        ui_bold: false,
    },
    Preset {
        id: "compact",
        name: "Compact",
        description: "Smallest text, most notes on a small screen",
        theme: "dark",
        palette: "tangerine",
        zoom: 90,
        glassiness: 70,
        editor_font_family: "system",
        editor_font_size: 12,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "large-print",
        name: "Large print",
        description: "Big light text for low vision or tired eyes",
        theme: "light",
        palette: "royal",
        zoom: 150,
        glassiness: 30,
        editor_font_family: "system",
        editor_font_size: 22,
        line_numbers: false,
        ui_bold: true,
    },
    Preset {
        id: "sunset",
        name: "Sunset",
        description: "Warm amber evening, serif text",
        theme: "dark",
        palette: "ember",
        zoom: 105,
        glassiness: 80,
        editor_font_family: "serif",
        editor_font_size: 16,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "ocean",
        name: "Ocean",
        description: "Calm light blue for daytime",
        theme: "light",
        palette: "lagoon",
        zoom: 105,
        glassiness: 60,
        editor_font_family: "system",
        editor_font_size: 15,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "paper",
        name: "Paper",
        description: "Warm paper, serif, low glass",
        theme: "light",
        palette: "bronze",
        zoom: 110,
        glassiness: 20,
        editor_font_family: "serif",
        editor_font_size: 16,
        line_numbers: false,
        ui_bold: false,
    },
    Preset {
        id: "defaults",
        name: "Defaults",
        description: "Back to the factory look",
        theme: "dark",
        palette: "tangerine",
        zoom: 100,
        glassiness: 70,
        editor_font_family: "system",
        editor_font_size: 14,
        line_numbers: false,
        ui_bold: false,
    },
];

/// The preset the current settings exactly match, if any. No match
/// means the look is custom: a preset was tweaked, or never applied.
pub fn active_preset(settings: &Settings) -> Option<&'static Preset> {
    PRESETS.iter().find(|preset| preset.matches(settings))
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
    fn the_file_holds_thirteen_keys_in_order() {
        let text = Settings::default().to_json();
        assert_eq!(
            text,
            "{\n  \"theme\": \"dark\",\n  \"palette\": \"tangerine\",\n  \"zoom\": 100,\n  \"editorFontFamily\": \"system\",\n  \"uiBold\": false,\n  \"spellCheck\": true,\n  \"lineNumbers\": false,\n  \"glassiness\": 70,\n  \"editorFontSize\": 14,\n  \"viewMode\": \"edit\",\n  \"version\": 1,\n  \"updateCheck\": true,\n  \"updateDismissed\": \"\"\n}"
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

#[cfg(test)]
mod preset_tests {
    use super::*;

    #[test]
    fn every_preset_applies_and_then_matches() {
        for preset in PRESETS {
            let mut settings = Settings::default();
            preset.apply(&mut settings);
            assert_eq!(active_preset(&settings).map(|p| p.id), Some(preset.id));
            let mut check = settings.clone();
            check.sanitize();
            assert_eq!(check, settings, "{} stays inside allowed ranges", preset.id);
        }
    }

    #[test]
    fn defaults_preset_is_the_factory_bundle() {
        let mut settings = Settings {
            theme: "light".into(),
            palette: "forest".into(),
            zoom: 140,
            glassiness: 5,
            editor_font_family: "mono".into(),
            editor_font_size: 24,
            line_numbers: true,
            ui_bold: true,
            ..Settings::default()
        };
        PRESETS
            .iter()
            .find(|p| p.id == "defaults")
            .unwrap()
            .apply(&mut settings);
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn tweaking_after_applying_reads_as_custom() {
        let mut settings = Settings::default();
        PRESETS[0].apply(&mut settings);
        settings.zoom += 5;
        assert_eq!(active_preset(&settings), None);
    }

    #[test]
    fn applying_preserves_unrelated_settings() {
        let mut settings = Settings {
            spell_check: false,
            view_mode: "split".into(),
            version: 999,
            extra_keys: vec![("futureKey".into(), "true".into())],
            ..Settings::default()
        };
        for preset in PRESETS {
            preset.apply(&mut settings);
            assert!(!settings.spell_check);
            assert_eq!(settings.view_mode, "split");
            assert_eq!(settings.version, 999);
            assert_eq!(settings.extra_keys.len(), 1);
        }
    }
}

#[cfg(test)]
mod hostile_settings_tests {
    use super::*;

    #[test]
    fn wrong_types_and_huge_numbers_refuse_the_file() {
        for bad in [
            "{\"zoom\": \"100\"}",
            "{\"zoom\": 1e999}",
            "{\"zoom\": 99999999999999999999}",
            "{\"theme\": 3}",
            "{\"uiBold\": \"yes\"}",
            "{\"version\": -1}",
            "{\"version\": 1.5}",
            "[]",
            "null",
            "{\"a\":1,\"a\":2}",
        ] {
            assert_eq!(Settings::from_json(bad), None, "{bad}");
        }
        let deep = format!("{{\"future\":{}}}", "[".repeat(500) + &"]".repeat(500));
        assert_eq!(Settings::from_json(&deep), None);
    }
}
