//! Watching the notes folder: one thread, `ReadDirectoryChangesW`,
//! recursive. It reports the relative paths that changed; whether
//! a change was Folio's own write is the app's to work out from
//! content hashes, debounced there, so an autosave burst need not
//! rescan the whole library. A report can also mean "the watch
//! itself stumbled" (buffer overflow, folder replaced): that is
//! reported as unnamed, and the app rescans, which is the safe
//! answer to both.
//!
//! The wake callback runs on the watcher thread. It must only signal —
//! post a message, set a flag — never touch app state.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::PCWSTR;

use crate::error::{Error, Result};

/// A running watch. Dropping it stops the thread and waits for it.
pub struct Watcher {
    stop: HANDLE,
    thread: Option<JoinHandle<()>>,
}

// The stop event may be signalled from any thread; the join handle is
// only taken on drop, by whoever owns the watcher.
unsafe impl Send for Watcher {}

impl Watcher {
    /// Watch `dir` and everything under it. Fails at once when the
    /// folder cannot be opened, so the app knows watching never began;
    /// later trouble (the folder vanishing, being replaced) is reported
    /// through `wake` while the watch reopens it.
    pub fn start(
        dir: &Path,
        wake: impl Fn(Vec<PathBuf>, bool) + Send + 'static,
    ) -> Result<Watcher> {
        let handle = open_dir(dir).ok_or_else(|| {
            Error::at(
                crate::error::Kind::Io,
                "cannot watch the notes folder for changes",
                dir,
            )
        })?;
        // SAFETY: plain call; the event is manual-reset so the stop
        // signal cannot be missed between waits.
        let stop =
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(Error::from)?;
        // Handles may cross threads; the wrapper says so for the move.
        struct SendHandle(HANDLE);
        unsafe impl Send for SendHandle {}
        let thread_stop = SendHandle(stop);
        let thread_handle = SendHandle(handle);
        let dir = dir.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("folio-watcher".to_string())
            .spawn(move || {
                let (SendHandle(handle), SendHandle(stop)) = (thread_handle, thread_stop);
                run(dir, handle, stop, wake)
            });
        match thread {
            Ok(thread) => Ok(Watcher {
                stop,
                thread: Some(thread),
            }),
            Err(error) => {
                // SAFETY: both handles are ours and unused now.
                unsafe {
                    let _ = CloseHandle(stop);
                    let _ = CloseHandle(handle);
                }
                Err(Error::from(error))
            }
        }
    }

    /// Stop watching and wait for the thread to leave.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Signal the thread to stop and leave without joining it.
    /// For process exit, where the join's unbounded kernel drain
    /// must not be able to keep a closed program alive. The stop
    /// event handle is deliberately leaked (one handle, reclaimed
    /// by the OS at exit) rather than closed under a thread that
    /// may still be waiting on it.
    pub fn detach(mut self) {
        // SAFETY: the event is ours; setting it is the whole protocol.
        unsafe {
            let _ = SetEvent(self.stop);
        }
        // Forget the join handle: dropping it would not join, but
        // being explicit keeps a future Drop change from doing so.
        if let Some(thread) = self.thread.take() {
            std::mem::forget(thread);
        }
        self.stop = HANDLE::default();
    }

    fn shutdown(&mut self) {
        // SAFETY: the event is ours; setting it is the whole protocol.
        unsafe {
            let _ = SetEvent(self.stop);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: the thread is gone; the event is closed once. On a
        // second shutdown the handle is already null and this is skipped
        // by the is_null check a dropped watcher never reaches twice —
        // shutdown runs from stop() or Drop, never both, because stop()
        // consumes and Drop then sees thread None but would still run;
        // so guard on the handle itself.
        if !self.stop.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.stop);
            }
            self.stop = HANDLE::default();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn open_dir(dir: &Path) -> Option<HANDLE> {
    let units: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: plain call. BACKUP_SEMANTICS is what lets a directory be
    // opened at all; OVERLAPPED is what makes the read asynchronous, so
    // the thread can wait on the stop event beside it.
    unsafe {
        CreateFileW(
            PCWSTR(units.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
        .ok()
    }
}

fn run(dir: PathBuf, first: HANDLE, stop: HANDLE, wake: impl Fn(Vec<PathBuf>, bool)) {
    let mut handle = Some(first);
    let mut outage_reported = false;
    let mut failures: u32 = 0;
    // DWORD-aligned by type, as the API asks; 64 KiB holds a burst of
    // renames without overflowing into a bare "something changed".
    let mut buffer = vec![0u32; 16_384];
    'reopen: loop {
        let Some(current) = handle.take().or_else(|| open_dir(&dir)) else {
            // The folder is gone. Say so once per outage, then wait to
            // be stopped or for it to come back.
            if !outage_reported {
                wake(Vec::new(), true);
                outage_reported = true;
            }
            // SAFETY: waiting on our own stop event with a timeout.
            if unsafe { WaitForSingleObject(stop, 1000) } == WAIT_OBJECT_0 {
                return;
            }
            continue 'reopen;
        };
        outage_reported = false;
        // SAFETY: the event is manual-reset and reset by hand before
        // each read; it lives as long as this loop iteration's reads.
        let io = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(io) => io,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(current);
                }
                return;
            }
        };
        // Changes before this handle's first read have no
        // notification: once it is armed, ask for a rescan.
        let mut announce_coverage = true;
        loop {
            let mut overlapped = OVERLAPPED {
                hEvent: io,
                ..Default::default()
            };
            // SAFETY: buffer and overlapped outlive the pending read —
            // every path below either collects it or cancels and drains
            // it before they go out of scope.
            let issued = unsafe {
                ReadDirectoryChangesW(
                    current,
                    buffer.as_mut_ptr() as *mut core::ffi::c_void,
                    (buffer.len() * 4) as u32,
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE
                        | FILE_NOTIFY_CHANGE_CREATION,
                    None,
                    Some(&mut overlapped),
                    None,
                )
            };
            if issued.is_err() {
                if failures == 0 {
                    wake(Vec::new(), true);
                }
                failures = failures.saturating_add(1);
                break;
            }
            if announce_coverage {
                wake(Vec::new(), true);
                announce_coverage = false;
            }
            // SAFETY: both events are ours and alive.
            let waited = unsafe { WaitForMultipleObjects(&[stop, io], false, INFINITE) };
            if waited == WAIT_OBJECT_0 {
                // Stopping: cancel the pending read and drain it, so
                // the kernel is done with buffer and overlapped before
                // either is dropped.
                unsafe {
                    let _ = CancelIoEx(current, Some(&overlapped));
                    let mut moved = 0u32;
                    let _ = GetOverlappedResult(current, &overlapped, &mut moved, true);
                    let _ = CloseHandle(io);
                    let _ = CloseHandle(current);
                }
                return;
            }
            // The read finished (or failed): collect it either way.
            let mut moved = 0u32;
            // SAFETY: the io event said this read is done.
            let collected = unsafe { GetOverlappedResult(current, &overlapped, &mut moved, false) };
            // Something changed, or the buffer overflowed, or the folder
            // was replaced. `moved == 0` on a success is the overflow
            // case: the paths are unnamed and the app rescans. Named
            // paths go up for the own-write filter; a buffer that
            // does not parse whole is unnamed too, never guessed at.
            if collected.is_ok() {
                failures = 0;
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr() as *const u8,
                        (moved as usize).min(buffer.len() * 4),
                    )
                };
                match parse_notify_records(bytes) {
                    Some(paths) if !paths.is_empty() => wake(paths, false),
                    _ => wake(Vec::new(), true),
                }
            } else if failures == 0 {
                wake(Vec::new(), true);
            }
            if collected.is_err() {
                failures = failures.saturating_add(1);
            }
            // SAFETY: manual-reset event, cleared before the next read.
            unsafe {
                let _ = windows::Win32::System::Threading::ResetEvent(io);
            }
            if collected.is_err() {
                break;
            }
        }
        // SAFETY: no read is pending here — the loop above only breaks
        // after collecting or failing to issue.
        unsafe {
            let _ = CloseHandle(io);
            let _ = CloseHandle(current);
        }
        // Brief pause before reopening, so a folder being replaced does
        // not spin; stop still answers at once.
        // SAFETY: waiting on our own stop event with a timeout.
        let pause = (250u32 << failures.min(5)).min(5000);
        if unsafe { WaitForSingleObject(stop, pause) } == WAIT_OBJECT_0 {
            return;
        }
    }
}

/// The relative paths in one `ReadDirectoryChangesW` buffer:
/// `FILE_NOTIFY_INFORMATION` records chained by offset, each a
/// UTF-16 name relative to the watched folder. `None` when the
/// buffer does not parse whole — a truncated or malformed record
/// must become an unnamed rescan, never a partial path list the
/// own-write filter might vouch for.
fn parse_notify_records(bytes: &[u8]) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut offset = 0usize;
    loop {
        // NextEntryOffset, Action, FileNameLength: three u32s.
        let header = bytes.get(offset..offset + 12)?;
        let next = u32::from_ne_bytes(header[0..4].try_into().ok()?) as usize;
        let name_len = u32::from_ne_bytes(header[8..12].try_into().ok()?) as usize;
        if !name_len.is_multiple_of(2) {
            return None;
        }
        let name_bytes = bytes.get(offset + 12..offset + 12 + name_len)?;
        let units: Vec<u16> = name_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_ne_bytes(*pair))
            .collect();
        // Preserve UTF-16 code units exactly (unpaired surrogates
        // included) so the path still names the changed file.
        paths.push(PathBuf::from(std::ffi::OsString::from_wide(&units)));
        if next == 0 {
            return Some(paths);
        }
        // Records are DWORD-aligned; a next offset that does
        // not move forward, or lands outside the buffer, is
        // malformed.
        if next < 12 + name_len || offset + next >= bytes.len() {
            return None;
        }
        offset += next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn a_change_wakes_and_drop_stops() {
        let dir = std::env::temp_dir().join(format!(
            "folio-watch-test-{}-{}",
            std::process::id(),
            crate::model::time::Moment::now().0
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        let watcher = Watcher::start(&dir, move |_paths, _unnamed| {
            counter.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        // The first read is issued on the watcher thread, so a write
        // that lands before it can be missed; keep writing until the
        // watch answers or the deadline passes.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut round = 0;
        while wakes.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            round += 1;
            let _ = std::fs::write(dir.join("sub").join("note.md"), format!("hello {round}"));
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > 0,
            "the nested write was seen"
        );
        watcher.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notify_records_parse_whole_or_not_at_all() {
        let record = |next: u32, name: &str| -> Vec<u8> {
            let units: Vec<u16> = name.encode_utf16().collect();
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&next.to_ne_bytes());
            bytes.extend_from_slice(&1u32.to_ne_bytes());
            bytes.extend_from_slice(&((units.len() * 2) as u32).to_ne_bytes());
            for unit in units {
                bytes.extend_from_slice(&unit.to_ne_bytes());
            }
            bytes
        };
        let first = record(0, "Notes\\a.md");
        let mut both = record(first.len() as u32 + 4, "Notes\\a.md");
        while both.len() % 4 != 0 {
            both.push(0);
        }
        // Fix the offset to the padded length, then append.
        let offset = both.len() as u32;
        both[0..4].copy_from_slice(&offset.to_ne_bytes());
        both.extend_from_slice(&record(0, "Trash\\b.md"));
        assert_eq!(
            parse_notify_records(&both),
            Some(vec![
                PathBuf::from("Notes\\a.md"),
                PathBuf::from("Trash\\b.md")
            ])
        );
        assert_eq!(
            parse_notify_records(&first),
            Some(vec![PathBuf::from("Notes\\a.md")])
        );
        // Truncated and empty buffers never parse as a path list.
        assert_eq!(parse_notify_records(&first[..first.len() - 2]), None);
        assert_eq!(parse_notify_records(&[]), None);
    }

    #[test]
    fn a_missing_folder_fails_at_once() {
        let dir = std::env::temp_dir().join("folio-watch-no-such-folder-xyz");
        assert!(Watcher::start(&dir, |_, _| {}).is_err());
    }
}
