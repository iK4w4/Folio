//! Writing a file so a power cut never leaves it torn: the new
//! content goes to a `.tmp-` file beside the target, is flushed to
//! disk and closed, then renamed over the old name. The replaced
//! file's creation time is copied onto the new file first,
//! so editing a note does not re-date it.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::error::{Error, Kind, Result};

/// Full rename retry budget: for renames that can race another
/// program holding the destination and do not hold the store lock.
pub(crate) const RENAME_BUDGET_FULL_MS: u64 = 2000;
/// Short rename retry budget for callers holding the store lock, so
/// a stalled rename cannot park every other change behind it.
pub(crate) const RENAME_BUDGET_LOCKED_MS: u64 = 250;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh random-looking value, seeded by the system hasher (which
/// the operating system seeds per process), the clock and a counter.
/// Used for temp names and generated note names; nothing here needs
/// to be unpredictable to an attacker, only unlikely to collide.
pub(crate) fn random_u64() -> u64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(nanos);
    hasher.write_u64(count);
    hasher.write_u32(std::process::id());
    hasher.finish()
}

pub(crate) fn random_u32() -> u32 {
    random_u64() as u32
}

/// The temp file name shape 1.1.0 used and the startup sweep knows:
/// `.tmp-<pid>-<hex>-<hex>`.
pub fn temp_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(".tmp-{}-{:x}-{:x}", std::process::id(), nanos, random_u64())
}

/// True for exactly the temp shape `temp_name` makes. Anything else
/// that merely starts with `.tmp-` is a user file and is never swept.
pub fn is_temp_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(".tmp-") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    parts.len() == 3
        && !parts[0].is_empty()
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && !parts[1].is_empty()
        && parts[1].bytes().all(|b| b.is_ascii_hexdigit())
        && !parts[2].is_empty()
        && parts[2].bytes().all(|b| b.is_ascii_hexdigit())
}

/// True for the rename failures worth retrying: on Windows a rename
/// over a file another program holds open fails with a sharing or
/// access error even though nothing is wrong, and the hold usually
/// clears in milliseconds. Anything else is a real error.
pub(crate) fn is_transient_rename_error(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    matches!(
        error.raw_os_error(),
        // Windows: access denied (5), sharing violation (32), lock
        // violation (33), busy (170). Unix: EPERM (1), EACCES (13),
        // EBUSY (16).
        Some(1 | 5 | 13 | 16 | 32 | 33 | 170)
    )
}

/// Rename with retries on transient errors: backoff doubling from
/// 10 ms to 100 ms steps, up to `budget_ms` in total.
pub(crate) fn rename_with_retry_budget(
    src: &Path,
    dst: &Path,
    budget_ms: u64,
) -> std::io::Result<()> {
    let mut delay = Duration::from_millis(10);
    let mut waited = Duration::ZERO;
    loop {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !is_transient_rename_error(&error) || waited >= Duration::from_millis(budget_ms)
                {
                    return Err(error);
                }
                std::thread::sleep(delay);
                waited += delay;
                delay = (delay * 2).min(Duration::from_millis(100));
            }
        }
    }
}

pub(crate) fn rename_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
    rename_with_retry_budget(src, dst, RENAME_BUDGET_FULL_MS)
}

pub(crate) fn rename_with_retry_locked(src: &Path, dst: &Path) -> std::io::Result<()> {
    rename_with_retry_budget(src, dst, RENAME_BUDGET_LOCKED_MS)
}

/// Best-effort flush of the containing folder so a crash right after
/// the rename cannot lose the directory entry on filesystems that
/// need it. A no-op on Windows, where opening a folder this way
/// fails and durability rests on the filesystem journal.
fn sync_parent_dir(path: &Path) {
    #[cfg(not(windows))]
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    #[cfg(windows)]
    let _ = path;
}

/// Copy the creation time of `existing` onto the open temp file, so
/// the rename that replaces it keeps the original date.
/// Best effort: a filesystem that will not say or will not set it
/// must not fail the save.
#[cfg(windows)]
fn preserve_creation_time(existing: &Path, temp: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{FILETIME, HANDLE};
    use windows::Win32::Storage::FileSystem::{GetFileTime, SetFileTime};

    let Ok(old) = File::open(existing) else {
        return;
    };
    let mut created = FILETIME::default();
    let old_handle = HANDLE(old.as_raw_handle());
    if unsafe { GetFileTime(old_handle, Some(&mut created), None, None) }.is_err() {
        return;
    }
    if created.dwLowDateTime == 0 && created.dwHighDateTime == 0 {
        return;
    }
    let temp_handle = HANDLE(temp.as_raw_handle());
    let _ = unsafe { SetFileTime(temp_handle, Some(&created), None, None) };
}

#[cfg(not(windows))]
fn preserve_creation_time(_existing: &Path, _temp: &File) {}

/// A new file content written and flushed to its temp name, not yet
/// renamed over the target. The backup and settings writers stage
/// first, then rotate the old file away, then commit with one
/// rename, so there is never a moment with no file at all.
/// Dropping a staged write that was never committed removes the
/// temp file.
pub(crate) struct Staged {
    temp: PathBuf,
    target: PathBuf,
    budget_ms: u64,
    committed: bool,
}

impl Staged {
    /// Rename the staged content over the target.
    pub(crate) fn commit(mut self) -> Result<()> {
        rename_with_retry_budget(&self.temp, &self.target, self.budget_ms).map_err(|cause| {
            Error::caused(Kind::Io, "cannot finish saving the file", cause).with_path(&self.target)
        })?;
        sync_parent_dir(&self.target);
        self.committed = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

/// Write `bytes` to a temp file beside `path`, flush and close it,
/// and hand back the staged write. The parent folder is created
/// when it is missing.
pub(crate) fn stage(path: &Path, bytes: &[u8], budget_ms: u64) -> Result<Staged> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|cause| {
            Error::caused(Kind::Io, "cannot create the folder", cause).with_path(parent)
        })?;
    }
    // create_new, never following or truncating a planted link; a
    // name collision just tries a fresh name.
    let mut last_error = None;
    for _ in 0..16 {
        let mut temp = path.to_path_buf();
        temp.set_file_name(temp_name());
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => {
                // Write, flush and close inside the helper, and
                // only then build the staged write: its drop
                // removes the temp file, and on Windows that
                // removal fails while any handle to the temp is
                // still open — the same handle rule the publish
                // rename itself obeys.
                if let Err(cause) = write_and_close(path, file, bytes) {
                    let _ = fs::remove_file(&temp);
                    return Err(cause);
                }
                return Ok(Staged {
                    temp,
                    target: path.to_path_buf(),
                    budget_ms,
                    committed: false,
                });
            }
            Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => {
                last_error = Some(cause);
            }
            Err(cause) => {
                return Err(Error::caused(Kind::Io, "cannot write the file", cause).with_path(path));
            }
        }
    }
    Err(Error::caused(
        Kind::Io,
        "cannot write the file",
        last_error.unwrap_or_else(|| std::io::Error::from(std::io::ErrorKind::AlreadyExists)),
    )
    .with_path(path))
}

/// Write `bytes` to the open temp file, flush it to disk and
/// close it. The handle is gone when this returns, either way.
fn write_and_close(path: &Path, mut file: File, bytes: &[u8]) -> Result<()> {
    preserve_creation_time(path, &file);
    file.write_all(bytes)
        .map_err(|cause| Error::caused(Kind::Io, "cannot write the file", cause).with_path(path))?;
    file.sync_all()
        .map_err(|cause| Error::caused(Kind::Io, "cannot write the file", cause).with_path(path))?;
    drop(file);
    Ok(())
}

/// Replace `path` with `bytes` in one rename, after flushing.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_with_budget(path, bytes, RENAME_BUDGET_FULL_MS)
}

pub(crate) fn write_with_budget(path: &Path, bytes: &[u8], budget_ms: u64) -> Result<()> {
    stage(path, bytes, budget_ms)?.commit()
}

/// Write only when the content on disk differs: a
/// registry that already holds exactly these bytes is left alone,
/// temp file, flush, rename and all. Returns whether it wrote.
pub fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<bool> {
    write_if_changed_with_budget(path, bytes, RENAME_BUDGET_FULL_MS)
}

pub(crate) fn write_if_changed_with_budget(
    path: &Path,
    bytes: &[u8],
    budget_ms: u64,
) -> Result<bool> {
    // Size first: a file of a different size cannot match, and
    // reading a huge one whole just to learn that is waste.
    if fs::metadata(path).is_ok_and(|meta| meta.len() == bytes.len() as u64)
        && let Ok(existing) = fs::read(path)
        && existing == bytes
    {
        return Ok(false);
    }
    write_with_budget(path, bytes, budget_ms)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn rename_error_classification() {
        // Unix permission-denied classifies as transient by kind.
        let perm = std::io::Error::from_raw_os_error(13);
        assert!(is_transient_rename_error(&perm));
        // A Windows sharing violation (32) is transient by raw code.
        let sharing = std::io::Error::from_raw_os_error(32);
        assert!(is_transient_rename_error(&sharing));
        // Not-found is a real error: never retried.
        let missing = std::io::Error::from_raw_os_error(2);
        assert!(!is_transient_rename_error(&missing));
    }

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temp() {
        let scratch = Scratch::new("atomic-write");
        let path = scratch.path().join("sub").join("note.md");
        write(&path, b"first").unwrap();
        write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["note.md"], "no temp file is left behind");
        assert!(is_temp_name(&temp_name()));
        assert!(!is_temp_name(".tmp-ideas.md"));
    }

    #[test]
    fn writing_the_same_bytes_again_is_skipped() {
        let scratch = Scratch::new("atomic-unchanged");
        let path = scratch.path().join("pins.json");
        assert!(write_if_changed(&path, b"{}").unwrap());
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(!write_if_changed(&path, b"{}").unwrap());
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
        assert!(write_if_changed(&path, b"[]").unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"[]");
    }

    #[test]
    fn a_dropped_staged_write_removes_its_temp() {
        let scratch = Scratch::new("atomic-staged");
        let path = scratch.path().join("All Notes.txt");
        write(&path, b"old").unwrap();
        {
            let _staged = stage(&path, b"new", RENAME_BUDGET_FULL_MS).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"old", "not yet committed");
        }
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["All Notes.txt"]);
    }

    #[test]
    fn a_write_that_cannot_land_fails_and_leaves_no_temp() {
        // The Linux-feasible stand-in for a locked destination:
        // the target path is a folder, so the rename cannot land.
        // The write must fail plainly, the folder must survive,
        // and no temp file may be left behind.
        let scratch = Scratch::new("atomic-blocked");
        let target = scratch.path().join("note.md");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        let err = write(&target, b"new text").unwrap_err();
        assert!(!err.message.is_empty());
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
        let names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["note.md"], "no temp file is left behind");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_temp_write_closes_before_any_cleanup() {
        // /dev/full fails every write: the helper must report it
        // with the handle already closed, so the caller's temp
        // removal can land (on Windows it could not, with the
        // handle open).
        let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
        let err = write_and_close(Path::new("note.md"), full, b"new text").unwrap_err();
        assert!(!err.message.is_empty());
    }
}
