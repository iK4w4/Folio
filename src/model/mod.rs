//! The files next to the program and what they mean: pure logic with no
//! window, so every test runs on it.

pub mod atomic;
pub mod backup;
pub mod caret;
pub mod continue_markup;
pub mod decode;
pub mod display;
pub mod fnv;
pub mod format;
pub mod highlight;
pub mod history;
pub mod json;
pub mod log;
pub mod markdown;
pub mod names;
pub mod notes;
pub mod paths;
pub mod registries;
pub mod search;
pub mod settings;
pub mod stats;
pub mod theme;
pub mod time;
pub mod update;

/// A throwaway folder for one test. Nothing here touches a real Folio
/// folder: each test gets its own, under the system's temp folder, and it
/// goes away when the test is done with it.
#[cfg(test)]
pub(crate) mod scratch {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNT: AtomicU64 = AtomicU64::new(0);

    pub(crate) struct Scratch {
        path: PathBuf,
    }

    impl Scratch {
        /// A new, empty folder for the test called `test`.
        pub(crate) fn new(test: &str) -> Scratch {
            let unique = format!(
                "{}-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed),
                crate::model::time::Moment::now().0
            );
            let path = std::env::temp_dir()
                .join("folio-tests")
                .join(unique)
                .join(test.replace("::", "-"));
            let _ = std::fs::create_dir_all(&path);
            Scratch { path }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }

        /// Write a file whose name plain Windows paths refuse
        /// (`CON.md`): through the extended-length form, the way
        /// such a file can exist on disk at all.
        pub(crate) fn write_unsafe(path: &Path, bytes: &str) {
            std::fs::write(crate::model::paths::verbatim(path), bytes).unwrap();
        }

        /// Make a folder whose name plain Windows paths mangle
        /// (a trailing dot): through the extended-length form.
        pub(crate) fn create_dir_unsafe(path: &Path) {
            std::fs::create_dir_all(crate::model::paths::verbatim(path)).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Best effort: a file a test made unreadable stays behind.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}
