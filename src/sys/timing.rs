//! Opt-in startup timing: where the milliseconds before the first
//! frame go, measured instead of guessed.
//!
//! Off unless the person asks. `FOLIO_TIMING=1` writes
//! `folio-timing.log` beside the exe; `FOLIO_TIMING_LOG=<path>` writes
//! there instead (and turns it on). Each [`mark`] appends one line —
//! elapsed milliseconds since the first mark, then the phase name —
//! so a slow start can be read phase by phase. When off, a mark is
//! one atomic load and nothing else: no file, no formatting, no
//! allocation worth naming.
//!
//! Nothing here phones home; the log is a local file the person can
//! read or delete, like `folio.log`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use crate::sys::pure;

struct Timing {
    started: Instant,
    path: Option<PathBuf>,
}

static TIMING: OnceLock<Timing> = OnceLock::new();

fn timing() -> &'static Timing {
    TIMING.get_or_init(|| {
        let path = match std::env::var_os("FOLIO_TIMING_LOG") {
            Some(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ if pure::timing_enabled(std::env::var("FOLIO_TIMING").ok().as_deref()) => {
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|folder| folder.join("folio-timing.log")))
            }
            _ => None,
        };
        // A fresh run starts a fresh log, so one file is one start.
        if let Some(path) = &path {
            let _ = std::fs::write(path, "");
        }
        Timing {
            started: Instant::now(),
            path,
        }
    })
}

/// Whether the timing log is on. Checked once, from the environment.
pub fn enabled() -> bool {
    timing().path.is_some()
}

/// Record that startup reached `phase` ("store open", "notes scanned",
/// "window shown", "first frame", …). The first mark starts the clock
/// and reads as 0 ms, so call it as early as the program can.
pub fn mark(phase: &str) {
    let timing = timing();
    let Some(path) = &timing.path else {
        return;
    };
    let line = pure::timing_line(timing.started.elapsed().as_millis() as u64, phase);
    if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Time a step and mark it when it ends, however it ends. Returns the
/// step's own answer untouched.
pub fn span<T>(phase: &str, step: impl FnOnce() -> T) -> T {
    if !enabled() {
        return step();
    }
    mark(&format!("{phase} …"));
    let answer = step();
    mark(&format!("{phase} done"));
    answer
}
