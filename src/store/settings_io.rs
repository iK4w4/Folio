//! Settings export, import and reset. Import and reset go
//! through the normal save, so the previous generation is
//! always kept as the undo for a bad import.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{Error, Kind, Result};
use crate::model::notes::is_symlink_path;
use crate::model::settings::Settings;
use crate::store::Store;

/// Largest settings file accepted for import.
const MAX_SETTINGS_IMPORT_BYTES: u64 = 1024 * 1024;

/// What an imported settings file held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsImportReport {
    pub settings: Settings,
    /// Keys this build does not know; preserved verbatim.
    pub unknown_keys: Vec<String>,
    /// The file's format version (kept, never downgraded).
    pub version: i32,
    pub from_newer_version: bool,
}

impl Store {
    /// Export the current settings as a settings file into a
    /// folder (Downloads, say), or `Exports/` when none is
    /// given, under a free name. Corrupt settings are an error,
    /// never exported as silent defaults.
    pub fn export_settings(&self, dest_dir: Option<&Path>) -> Result<PathBuf> {
        let (settings, _) = self.load_settings()?;
        let dir = match dest_dir {
            Some(dir) => {
                if is_symlink_path(dir) {
                    return Err(Error::new(
                        Kind::InvalidName,
                        "The export folder is a link. Choose the real folder instead.",
                    )
                    .with_path(dir));
                }
                if !dir.exists() {
                    fs::create_dir_all(dir).map_err(|cause| {
                        Error::caused(Kind::Io, "cannot create the export folder", cause)
                            .with_path(dir)
                    })?;
                }
                dir.to_path_buf()
            }
            None => {
                self.check_top_dirs()?;
                self.exports_dir()
            }
        };
        let content = settings.to_json();
        let mut dest = dir.join("settings.json");
        let mut n = 2u32;
        loop {
            // create_new reserves the name atomically: a file
            // appearing after a free-name check is never clobbered.
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    file.write_all(content.as_bytes())
                        .and_then(|()| file.sync_all())
                        .map_err(|cause| {
                            Error::caused(Kind::Io, "cannot write the settings export", cause)
                                .with_path(&dest)
                        })?;
                    return Ok(dest);
                }
                Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Reuse only an exact copy, judged bounded:
                    // a different size cannot match, and the
                    // read is capped at the content length, so
                    // a huge file at the export name is never
                    // loaded whole.
                    let identical = fs::File::open(&dest).is_ok_and(|file| {
                        if file
                            .metadata()
                            .map(|meta| meta.len() != content.len() as u64)
                            .unwrap_or(true)
                        {
                            return false;
                        }
                        let mut existing = Vec::new();
                        file.take(content.len() as u64 + 1)
                            .read_to_end(&mut existing)
                            .is_ok()
                            && existing == content.as_bytes()
                    });
                    if identical {
                        return Ok(dest);
                    }
                    dest = dir.join(format!("settings ({n}).json"));
                    n += 1;
                }
                Err(cause) => {
                    return Err(Error::caused(
                        Kind::Io,
                        "cannot create the settings export",
                        cause,
                    )
                    .with_path(&dest));
                }
            }
        }
    }

    /// Import a settings file: bounded read, parsed and
    /// sanitised, unknown keys preserved, then saved through
    /// the rotation so the previous settings remain the undo.
    /// A file that is not a settings object is refused whole.
    pub fn import_settings(&self, path: &Path) -> Result<SettingsImportReport> {
        if is_symlink_path(path) {
            return Err(Error::new(
                Kind::InvalidName,
                "The settings file is a link. Choose the real file instead.",
            )
            .with_path(path));
        }
        let mut file = fs::File::open(path).map_err(|cause| {
            Error::caused(Kind::Io, "cannot read the settings file", cause).with_path(path)
        })?;
        if file
            .metadata()
            .map(|meta| meta.len() > MAX_SETTINGS_IMPORT_BYTES)
            .unwrap_or(true)
        {
            return Err(
                Error::new(Kind::TooLarge, "That settings file is too large to import.")
                    .with_path(path),
            );
        }
        let mut bytes = Vec::new();
        file.by_ref()
            .take(MAX_SETTINGS_IMPORT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|cause| {
                Error::caused(Kind::Io, "cannot read the settings file", cause).with_path(path)
            })?;
        if bytes.len() as u64 > MAX_SETTINGS_IMPORT_BYTES {
            return Err(
                Error::new(Kind::TooLarge, "That settings file is too large to import.")
                    .with_path(path),
            );
        }
        let text = String::from_utf8_lossy(&bytes);
        let settings = Settings::from_json(&text).ok_or_else(|| {
            Error::new(
                Kind::Corrupt,
                "That file is not a Folio settings file, so nothing was changed.",
            )
            .with_path(path)
        })?;
        let report = SettingsImportReport {
            unknown_keys: settings
                .extra_keys
                .iter()
                .map(|(key, _)| key.clone())
                .collect(),
            version: settings.version,
            from_newer_version: settings.is_from_newer_version(),
            settings: settings.clone(),
        };
        self.save_settings(&settings)?;
        Ok(report)
    }

    /// Reset to the default settings through the rotation: the
    /// previous generation keeps what was there.
    pub fn reset_settings(&self) -> Result<Settings> {
        let settings = Settings::default();
        self.save_settings(&settings)?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn settings_export_import_reset_round_trip_with_undo() {
        let scratch = Scratch::new("settings-io");
        let store = Store::for_test(scratch.path());
        let light = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        store.save_settings(&light).unwrap();
        let exported = store.export_settings(None).unwrap();
        assert_eq!(
            Settings::from_json(&fs::read_to_string(&exported).unwrap())
                .unwrap()
                .theme,
            "light"
        );
        // Import a hostile-but-valid file: unknown keys and a
        // newer version are preserved, values sanitised.
        let incoming = scratch.path().join("incoming-settings.json");
        fs::write(
            &incoming,
            "{\"theme\":\"dark\",\"zoom\":9999,\"version\":999,\"futureKey\":{\"x\":1}}",
        )
        .unwrap();
        let report = store.import_settings(&incoming).unwrap();
        assert_eq!(report.unknown_keys, ["futureKey"]);
        assert!(report.from_newer_version);
        assert_eq!(report.settings.zoom, 150, "sanitised");
        let (loaded, _) = store.load_settings().unwrap();
        assert_eq!(loaded.version, 999);
        assert_eq!(loaded.extra_keys.len(), 1);
        // The previous generation is the undo: the light theme.
        let previous = Settings::from_json(
            &fs::read_to_string(scratch.path().join("settings.previous.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(previous.theme, "light");
        // Garbage is refused whole; settings stay.
        fs::write(&incoming, "{ not settings").unwrap();
        assert!(store.import_settings(&incoming).is_err());
        assert_eq!(store.load_settings().unwrap().0.version, 999);
        // Reset keeps the imported file as previous.
        let reset = store.reset_settings().unwrap();
        assert_eq!(reset, Settings::default());
        assert_eq!(store.load_settings().unwrap().0, Settings::default());
        let previous = Settings::from_json(
            &fs::read_to_string(scratch.path().join("settings.previous.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(previous.version, 999);
    }

    #[test]
    fn settings_export_reuse_check_is_bounded_and_exact() {
        let scratch = Scratch::new("settings-export-bounded");
        let store = Store::for_test(scratch.path());
        let dir = scratch.path().join("out");
        fs::create_dir_all(&dir).unwrap();
        // A huge file at the export name: never loaded whole
        // for the reuse check, never clobbered; the export
        // takes the next free name.
        let huge = fs::File::create(dir.join("settings.json")).unwrap();
        huge.set_len(16 * 1024 * 1024).unwrap();
        drop(huge);
        let exported = store.export_settings(Some(&dir)).unwrap();
        assert_eq!(exported, dir.join("settings (2).json"));
        assert_eq!(
            fs::metadata(dir.join("settings.json")).unwrap().len(),
            16 * 1024 * 1024,
            "the huge file is untouched"
        );
        // An exact copy is reused, not duplicated.
        let again = store.export_settings(Some(&dir)).unwrap();
        assert_eq!(again, exported);
        assert!(!dir.join("settings (3).json").exists());
    }
}
