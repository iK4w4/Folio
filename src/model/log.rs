//! `folio.log`: one line per event, newest last, each with its time.
//! Best effort: a log that cannot be written never fails the thing it
//! wanted to say.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::model::time::Moment;

/// When the log grows to this it becomes `folio.log.old` and a new one
/// starts, so a program that runs for months, or fails in a loop, never
/// fills its folder.
const ROTATE_AT: u64 = 1024 * 1024;

/// The program's log. Cheap to clone and to share between threads.
#[derive(Clone)]
pub struct Log(Arc<Kept>);

struct Kept {
    path: PathBuf,
    old: PathBuf,
    turn: Mutex<()>,
}

impl Log {
    /// The log in a Folio folder. Nothing is written until there is
    /// something to say.
    pub fn open(folder: &Path) -> Log {
        Log(Arc::new(Kept {
            path: folder.join("folio.log"),
            old: folder.join("folio.log.old"),
            turn: Mutex::new(()),
        }))
    }

    /// Say something, with the time now.
    pub fn write(&self, message: &str) {
        let _turn = self
            .0
            .turn
            .lock()
            .unwrap_or_else(|taken| taken.into_inner());
        // Rotate before writing, inside the turn, best effort: a rotation
        // that fails must not stop the line from being written.
        if fs::metadata(&self.0.path).is_ok_and(|info| info.len() >= ROTATE_AT) {
            let _ = fs::remove_file(&self.0.old);
            let _ = fs::rename(&self.0.path, &self.0.old);
        }
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0.path)
        {
            // One event, one line: a message carrying a newline
            // (a path can) must not forge a second log line.
            let message: String = message
                .chars()
                .map(|c| {
                    if c.is_control()
                        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
                    {
                        ' '
                    } else {
                        c
                    }
                })
                .take(2000)
                .collect();
            let _ = writeln!(file, "[{}] {}", Moment::now().rfc3339(), message);
        }
    }

    /// Say what failed.
    pub fn error(&self, error: &crate::error::Error) {
        self.write(&error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn nothing_is_written_until_there_is_something_to_say() {
        let scratch = Scratch::new("log-quiet");
        let _log = Log::open(scratch.path());
        assert!(!scratch.path().join("folio.log").exists());
    }

    #[test]
    fn a_line_is_the_time_in_brackets_then_the_message() {
        let scratch = Scratch::new("log-line");
        let log = Log::open(scratch.path());
        log.write("Folio started");
        let text = std::fs::read_to_string(scratch.path().join("folio.log")).unwrap();
        let (stamp, message) = text.strip_prefix('[').unwrap().split_once("] ").unwrap();
        Moment::parse_rfc3339(stamp).unwrap_or_else(|| panic!("{stamp} is a stamp"));
        assert_eq!(message, "Folio started\n");
        assert!(!scratch.path().join("folio.log.old").exists());
    }

    #[test]
    fn a_failure_is_written_with_its_file_and_reason() {
        let scratch = Scratch::new("log-error");
        let log = Log::open(scratch.path());
        log.write("first");
        log.error(&crate::error::Error::at(
            crate::error::Kind::NotFound,
            "no such note",
            "Notes/a.md",
        ));
        let text = std::fs::read_to_string(scratch.path().join("folio.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[1].ends_with("no such note — Notes/a.md"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_log_past_a_megabyte_is_kept_as_the_old_one_and_starts_over() {
        let scratch = Scratch::new("log-rotate");
        let log = Log::open(scratch.path());
        let filler = "x".repeat(1_000);
        for _ in 0..1_100 {
            log.write(&filler);
        }
        let (path, old) = (
            scratch.path().join("folio.log"),
            scratch.path().join("folio.log.old"),
        );
        let (size, old_size) = (
            fs::metadata(&path).unwrap().len(),
            fs::metadata(&old).unwrap().len(),
        );
        assert!(size < ROTATE_AT, "the new log is small again: {size}");
        assert!(
            old_size >= ROTATE_AT,
            "the old log is the one that grew: {old_size}"
        );
        log.write("after the turn");
        let last = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .to_string();
        assert!(last.ends_with("after the turn"));
        // A second turn replaces the first old log: one generation is kept,
        // and it is the newer one.
        for _ in 0..1_100 {
            log.write(&filler);
        }
        let kept = std::fs::read_to_string(&old).unwrap();
        assert!(
            kept.contains("after the turn"),
            "the old log is the one that was just rotated"
        );
        assert!(
            fs::metadata(&old).unwrap().len() < 2 * ROTATE_AT,
            "the first old log is gone, not stacked"
        );
        let mut files: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        assert_eq!(files, ["folio.log", "folio.log.old"], "no third file");
    }

    #[test]
    fn threads_take_turns_and_no_line_is_lost() {
        let scratch = Scratch::new("log-threads");
        let log = Log::open(scratch.path());
        let handles: Vec<_> = (0..8)
            .map(|thread| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for n in 0..200 {
                        log.write(&format!("thread {thread} line {n}"));
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let text = std::fs::read_to_string(scratch.path().join("folio.log")).unwrap();
        assert_eq!(text.lines().count(), 8 * 200);
        for thread in 0..8 {
            for n in 0..200 {
                assert!(
                    text.contains(&format!("thread {thread} line {n}\n")),
                    "every line is whole"
                );
            }
        }
    }

    #[test]
    fn a_message_cannot_forge_a_second_line() {
        let scratch = Scratch::new("log-forge");
        let log = Log::open(scratch.path());
        log.write("first\n[2099-01-01] forged");
        let text = fs::read_to_string(scratch.path().join("folio.log")).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("forged"));
    }
}
