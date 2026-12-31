//! Writing a file so a power cut never leaves it torn: the new
//! content goes to a `.tmp-` file beside the target, is flushed to
//! disk and closed, then renamed over the old name. The replaced
//! file's creation time is copied onto the new file first,
//! so editing a note does not re-date it.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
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
        match fs::rename(
            crate::model::paths::verbatim(src),
            crate::model::paths::verbatim(dst),
        ) {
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

/// A staged write is committed by publishing the temp over the
/// target. Windows will not rename onto an existing file, so the
/// commit removes the target first — inside the retry loop, where
/// a transient hold (another program's open handle) gets the same
/// retry treatment as the rename itself.
pub(crate) fn publish_over(temp: &Path, target: &Path, budget_ms: u64) -> std::io::Result<()> {
    let mut delay = Duration::from_millis(10);
    let mut waited = Duration::ZERO;
    loop {
        match remove_then_rename(temp, target) {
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

/// What a failed `ReplaceFileW` leaves to do, judged by the names
/// on disk rather than the error code: code 2 alone cannot say
/// which file vanished, and the documented 1176/1177 failures
/// leave the target name gone with the replacement still beside
/// it, where a plain rename recovers the publish.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum ReplaceFailure {
    /// Temp present, target gone: rename the temp into place.
    RenameTemp,
    /// Anything else: keep both names exactly as they are and
    /// report (or retry) the error. In particular a missing temp
    /// must never fall through to deleting the target.
    KeepBoth,
}

#[cfg(any(windows, test))]
fn replace_failure(temp_exists: bool, target_exists: bool) -> ReplaceFailure {
    if temp_exists && !target_exists {
        ReplaceFailure::RenameTemp
    } else {
        ReplaceFailure::KeepBoth
    }
}

fn remove_then_rename(temp: &Path, target: &Path) -> std::io::Result<()> {
    // Extended form: the target may carry a name plain Win32 paths
    // refuse (CON.md, a trailing dot), and it still has to go.
    let temp = crate::model::paths::verbatim(temp);
    let target = crate::model::paths::verbatim(target);
    // A temp that is already gone (an antivirus sweep, a cleaner)
    // must not cost the target: removing the target first and
    // then failing the rename would leave no file at all.
    if temp.symlink_metadata().is_err() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    }
    // On Unix, rename atomically replaces the destination (a
    // link at the target is replaced itself, never followed).
    // Removing it first would open a crash window with neither
    // generation at the target name.
    #[cfg(not(windows))]
    return fs::rename(&temp, &target);

    #[cfg(windows)]
    if target.exists()
        && !target
            .symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        // ReplaceFileW swaps atomically: the target is never
        // deleted before the new content lands. The staged temp
        // handle is already closed (stage writes and closes
        // before returning), which ReplaceFileW requires. A link
        // at the target is skipped: ReplaceFileW opens through
        // it, while the plain path below replaces the link
        // itself and never touches what it points at. Merge
        // errors are ignored, as the plain rename preserved no
        // ACLs either: a merge the caller may not perform must
        // not block a save the rename would have landed.
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
        use windows::core::PCWSTR;
        let wide =
            |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
        let target_w = wide(&target);
        let temp_w = wide(&temp);
        let replaced = unsafe {
            ReplaceFileW(
                PCWSTR(target_w.as_ptr()),
                PCWSTR(temp_w.as_ptr()),
                PCWSTR::null(),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                None,
                None,
            )
        };
        match replaced {
            Ok(()) => return Ok(()),
            Err(error) => {
                // Sharing/access holds retry in the caller. Only
                // a target that vanished mid-publish (or the
                // documented failures that leave its name gone)
                // falls through to the plain rename below, and
                // only while the temp is still there to rename.
                if replace_failure(temp.symlink_metadata().is_ok(), target.exists())
                    == ReplaceFailure::KeepBoth
                {
                    let code = error.code().0 as u32 & 0xffff;
                    return Err(std::io::Error::from_raw_os_error(code as i32));
                }
            }
        }
    }
    // Windows only (Unix returned above): a link at the target,
    // or a target that vanished under ReplaceFileW. Removing
    // then renaming is the only way onto the name there.
    #[cfg(windows)]
    {
        if target.exists() {
            match fs::remove_file(&target) {
                Ok(()) => fs::rename(&temp, &target),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::rename(&temp, &target)
                }
                Err(cause) => Err(cause),
            }
        } else {
            fs::rename(&temp, &target)
        }
    }
}

/// One no-replace move attempt: the destination name must still
/// be free when the filesystem performs the move, so a file
/// planted in the gap between the caller's free-name check and
/// this call wins the name and is never replaced. A taken name
/// reports `AlreadyExists`; the source is left exactly where it
/// was either way.
#[cfg(windows)]
fn rename_new_once(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::PCWSTR;
    let src = crate::model::paths::verbatim(src);
    let dst = crate::model::paths::verbatim(dst);
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let src_w = wide(&src);
    let dst_w = wide(&dst);
    // No MOVEFILE_REPLACE_EXISTING: a taken destination fails
    // instead of being replaced. Works for files and folders.
    // SAFETY: both buffers are NUL-terminated and outlive the call.
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    };
    match moved {
        Ok(()) => Ok(()),
        Err(error) => Err(std::io::Error::from_raw_os_error(
            (error.code().0 as u32 & 0xffff) as i32,
        )),
    }
}

/// Linux: `renameat2(RENAME_NOREPLACE)` is the atomic
/// no-replace rename, for files, folders and links alike. A
/// kernel or filesystem without it falls back to hard link +
/// unlink for a regular file (the link refuses a taken name
/// atomically); anything else fails rather than risk replacing
/// a planted file with a plain rename.
#[cfg(target_os = "linux")]
fn rename_new_once(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    #[cfg(target_arch = "x86_64")]
    const SYS_RENAMEAT2: i64 = 316;
    #[cfg(target_arch = "aarch64")]
    const SYS_RENAMEAT2: i64 = 276;
    #[cfg(target_arch = "riscv64")]
    const SYS_RENAMEAT2: i64 = 276;
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64"
    )))]
    const SYS_RENAMEAT2: i64 = -1;

    if SYS_RENAMEAT2 >= 0 {
        let src_c = CString::new(src.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        let dst_c = CString::new(dst.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        unsafe extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }
        const AT_FDCWD: i32 = -100;
        const RENAME_NOREPLACE: u32 = 1;
        // SAFETY: both C strings outlive the call; AT_FDCWD
        // resolves relative paths against the working folder,
        // exactly like fs::rename.
        let ret = unsafe {
            syscall(
                SYS_RENAMEAT2,
                AT_FDCWD,
                src_c.as_ptr(),
                AT_FDCWD,
                dst_c.as_ptr(),
                RENAME_NOREPLACE,
            )
        };
        if ret == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        // ENOSYS / EINVAL / EOPNOTSUPP: this kernel or
        // filesystem cannot do a no-replace rename. Fall
        // through to the link path below; every other error
        // (a taken name above all) is the real answer.
        if !matches!(error.raw_os_error(), Some(22 | 38 | 95)) {
            return Err(error);
        }
    }
    rename_new_by_link(src, dst)
}

/// Other Unix: hard link + unlink for a regular file; folders
/// and links have no portable no-replace rename, so they fail
/// rather than clobber. (Folio ships on Windows; this path is
/// the test host's.)
#[cfg(all(unix, not(target_os = "linux")))]
fn rename_new_once(src: &Path, dst: &Path) -> std::io::Result<()> {
    rename_new_by_link(src, dst)
}

/// Publish `src` onto the free name `dst` by hard link, then
/// drop the source name. The link itself is the atomic
/// existence check. If dropping the source name then fails,
/// both names hold the file and the error is reported: a
/// duplicate the user can see beats a deleted note.
#[cfg(unix)]
fn rename_new_by_link(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = src.symlink_metadata()?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
    }
    fs::hard_link(src, dst)?;
    fs::remove_file(src)
}

/// Rename onto a name the caller chose because it was free,
/// without ever replacing whatever sits there now: a file
/// planted in the check-then-rename gap survives and the
/// caller gets `AlreadyExists` to report as the collision it
/// is. Transient holds retry like [`rename_with_retry_budget`];
/// a taken name never retries.
pub(crate) fn rename_new_with_retry_budget(
    src: &Path,
    dst: &Path,
    budget_ms: u64,
) -> std::io::Result<()> {
    let mut delay = Duration::from_millis(10);
    let mut waited = Duration::ZERO;
    loop {
        match rename_new_once(src, dst) {
            Ok(()) => return Ok(()),
            Err(error) => {
                if is_already_exists(&error)
                    || !is_transient_rename_error(&error)
                    || waited >= Duration::from_millis(budget_ms)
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

pub(crate) fn rename_new_with_retry_locked(src: &Path, dst: &Path) -> std::io::Result<()> {
    rename_new_with_retry_budget(src, dst, RENAME_BUDGET_LOCKED_MS)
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

    /// Commit only onto a free name: a file that appeared at the
    /// target since the caller checked (planted, synced in, or
    /// written by another program in the gap) is never replaced.
    /// The publish is a hard link of the staged temp onto the
    /// target name, which the filesystem refuses atomically when
    /// the name is taken, then the temp name is dropped. A
    /// filesystem without hard links (a FAT USB stick) uses an
    /// atomic no-replace move on Windows. Any other link failure
    /// (permission, I/O, a vanished temp) is reported as itself,
    /// never misread as "no hard links here" and retried as a
    /// rename that could replace a planted file.
    pub(crate) fn commit_new(mut self) -> Result<()> {
        let linked = fs::hard_link(
            crate::model::paths::verbatim(&self.temp),
            crate::model::paths::verbatim(&self.target),
        );
        match linked {
            Ok(()) => {
                self.committed = true;
                let _ = fs::remove_file(&self.temp);
                sync_parent_dir(&self.target);
                Ok(())
            }
            Err(cause) if is_already_exists(&cause) => Err(Error::new(
                Kind::NameExists,
                "A file with that name already exists.",
            )
            .with_path(&self.target)),
            Err(cause) if hard_links_unsupported(&cause) => {
                #[cfg(windows)]
                {
                    self.commit_new_by_move()
                }
                #[cfg(not(windows))]
                {
                    Err(
                        Error::caused(Kind::Io, "cannot finish saving the file", cause)
                            .with_path(&self.target),
                    )
                }
            }
            Err(cause) => Err(
                Error::caused(Kind::Io, "cannot finish saving the file", cause)
                    .with_path(&self.target),
            ),
        }
    }

    /// Publish without hard-link support: the flushed temp is
    /// moved onto the target with no-replace semantics, so the
    /// final name never holds a partial copy and a planted file
    /// is never overwritten. Elsewhere the create fails rather
    /// than streaming into the final name.
    #[cfg(windows)]
    fn commit_new_by_move(&mut self) -> Result<()> {
        match rename_new_once(&self.temp, &self.target) {
            Ok(()) => {
                self.committed = true;
                sync_parent_dir(&self.target);
                Ok(())
            }
            Err(cause) => {
                if is_already_exists(&cause) {
                    Err(
                        Error::new(Kind::NameExists, "A file with that name already exists.")
                            .with_path(&self.target),
                    )
                } else {
                    Err(
                        Error::caused(Kind::Io, "cannot finish saving the file", cause)
                            .with_path(&self.target),
                    )
                }
            }
        }
    }

    /// Commit and, when the target already exists, keep its exact
    /// bytes at `keep` before the target is touched: the verified
    /// copy lands at `keep` first, then the target is renamed over
    /// it, then the staged file over the target. There is never a
    /// moment with neither the old content (at `keep`, then at the
    /// target) nor the new one. The keep copy is best effort: a
    /// failed copy leaves the target exactly as it was and the
    /// commit still proceeds over it.
    pub(crate) fn commit_rotating(mut self, keep: &Path) -> Result<()> {
        refuse_read_only_target(&self.target)?;
        if self.target.is_file() {
            // Copy the old generation to a side name, move the
            // verified copy into `keep`, then clear the target so
            // the staged publish lands on a free name. A failed
            // copy leaves the target exactly as it was; the keep
            // copy is best effort and never fails the save.
            let aside = keep.with_extension("rot");
            if copy_atomic(&self.target, &aside, self.budget_ms).is_ok()
                && rename_with_retry_budget(&aside, keep, self.budget_ms).is_ok()
            {
                // The target stays until publish_over replaces it:
                // deleting it here left a window with no main file.
            } else {
                let _ = fs::remove_file(&aside);
            }
        }
        if let Err(cause) = publish_over(&self.temp, &self.target, self.budget_ms) {
            // A failed publish can happen after the old name was
            // removed (the Windows link path), and the keep copy
            // is only best effort. Retain the staged temp for
            // recovery: letting Drop delete it could destroy the
            // only complete copy of the new content.
            self.committed = true;
            return Err(
                Error::caused(Kind::Io, "cannot finish saving the file", cause)
                    .with_path(&self.target),
            );
        }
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
/// A read-only target is never silently replaced: rename-over
/// would succeed and hand back a writable file, destroying the
/// protection the user set. Refuse in plain words instead; the
/// caller parks a draft / reports, and the file stays as set.
fn refuse_read_only_target(path: &Path) -> Result<()> {
    if let Ok(meta) = fs::metadata(path)
        && meta.is_file()
        && meta.permissions().readonly()
    {
        return Err(Error::new(
            Kind::Io,
            "The file is read-only, so it was not overwritten. Clear its read-only setting to save.",
        )
        .with_path(path));
    }
    Ok(())
}

pub(crate) fn stage(path: &Path, bytes: &[u8], budget_ms: u64) -> Result<Staged> {
    refuse_read_only_target(path)?;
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

/// Whether a hard-link failure explicitly means links are not
/// implemented on this filesystem. Permission, I/O and
/// missing-file errors must not enter the copy fallback: they
/// say nothing about link support, and falling back on them is
/// how a planted file could be replaced.
fn hard_links_unsupported(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(windows)]
    {
        // ERROR_INVALID_FUNCTION is what FAT/exFAT commonly
        // return for CreateHardLink; ERROR_NOT_SUPPORTED covers
        // other filesystems without links.
        matches!(error.raw_os_error(), Some(1 | 50))
    }
    #[cfg(not(windows))]
    {
        // Unix ENOSYS/EOPNOTSUPP map to ErrorKind::Unsupported.
        // EPERM is not treated as unsupported here: it is also
        // what a protected-hardlinks refusal looks like, and
        // reporting the create as failed beats replacing a file.
        false
    }
}

/// Whether a link/rename failure means the name was taken.
/// Windows reports a taken hard-link name as ERROR_FILE_EXISTS
/// (80) or ERROR_ALREADY_EXISTS (183); both map to the same kind
/// on current Rust, and the raw codes are checked too so a
/// mapping change cannot turn a planted file into a fallback
/// rename over it.
pub(crate) fn is_already_exists(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::AlreadyExists
        || matches!(error.raw_os_error(), Some(80 | 183))
}

/// Publish an already-staged temp file onto a free name only.
/// The temp is consumed either way: on success it is renamed or
/// linked away, on a taken name it is removed and the file that
/// won the name is left exactly as it was.
pub(crate) fn publish_new(temp: &Path, target: &Path, budget_ms: u64) -> Result<()> {
    let staged = Staged {
        temp: temp.to_path_buf(),
        target: target.to_path_buf(),
        budget_ms,
        committed: false,
    };
    staged.commit_new()
}

/// Write `bytes` only when `path` is still a free name: the
/// no-overwrite publish for create, import and restore, where
/// the caller chose the name because nothing sat there and a
/// file appearing in the gap must win, never be replaced.
pub(crate) fn write_new_with_budget(path: &Path, bytes: &[u8], budget_ms: u64) -> Result<()> {
    if path.symlink_metadata().is_ok() {
        return Err(
            Error::new(Kind::NameExists, "A file with that name already exists.").with_path(path),
        );
    }
    stage(path, bytes, budget_ms)?.commit_new()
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

/// Copy a file atomically, streaming: the bytes never sit whole
/// in memory, so an over-cap note or a large backup copies
/// safely. Same temp-flush-rename discipline as [`write`], and
/// the same read-only refusal for the destination.
pub(crate) fn copy_atomic(src: &Path, dst: &Path, budget_ms: u64) -> Result<()> {
    refuse_read_only_target(dst)?;
    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|cause| {
            Error::caused(Kind::Io, "cannot create the folder", cause).with_path(parent)
        })?;
    }
    let mut input = File::open(crate::model::paths::verbatim(src))
        .map_err(|cause| Error::caused(Kind::Io, "cannot read the file", cause).with_path(src))?;
    let mut last_error = None;
    for _ in 0..16 {
        let mut temp = dst.to_path_buf();
        temp.set_file_name(temp_name());
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(mut file) => {
                let copied = (|| -> Result<()> {
                    preserve_creation_time(dst, &file);
                    let mut buffer = [0u8; 64 * 1024];
                    loop {
                        let read = input.read(&mut buffer).map_err(|cause| {
                            Error::caused(Kind::Io, "cannot read the file", cause).with_path(src)
                        })?;
                        if read == 0 {
                            break;
                        }
                        file.write_all(&buffer[..read]).map_err(|cause| {
                            Error::caused(Kind::Io, "cannot write the file", cause).with_path(dst)
                        })?;
                    }
                    file.sync_all().map_err(|cause| {
                        Error::caused(Kind::Io, "cannot write the file", cause).with_path(dst)
                    })?;
                    Ok(())
                })();
                drop(file);
                if let Err(cause) = copied {
                    let _ = fs::remove_file(&temp);
                    return Err(cause);
                }
                let staged = Staged {
                    temp,
                    target: dst.to_path_buf(),
                    budget_ms,
                    committed: false,
                };
                return staged.commit();
            }
            Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => {
                last_error = Some(cause);
            }
            Err(cause) => {
                return Err(Error::caused(Kind::Io, "cannot write the file", cause).with_path(dst));
            }
        }
    }
    Err(Error::caused(
        Kind::Io,
        "cannot write the file",
        last_error.unwrap_or_else(|| std::io::Error::from(std::io::ErrorKind::AlreadyExists)),
    )
    .with_path(dst))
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
    fn a_missing_temp_never_costs_the_target() {
        // The failure state decides, not the error code: only a
        // present temp beside a vanished target may rename.
        assert_eq!(replace_failure(true, false), ReplaceFailure::RenameTemp);
        assert_eq!(replace_failure(false, true), ReplaceFailure::KeepBoth);
        assert_eq!(replace_failure(true, true), ReplaceFailure::KeepBoth);
        assert_eq!(replace_failure(false, false), ReplaceFailure::KeepBoth);

        let scratch = Scratch::new("atomic-missing-temp");
        let target = scratch.path().join("settings.json");
        write(&target, b"old").unwrap();
        let temp = scratch.path().join(".tmp-gone");
        assert!(publish_over(&temp, &target, 0).is_err());
        assert_eq!(
            fs::read(&target).unwrap(),
            b"old",
            "the target survives a publish whose temp vanished"
        );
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

    #[test]
    fn a_no_replace_write_never_clobbers_a_planted_file() {
        let scratch = Scratch::new("atomic-write-new");
        let path = scratch.path().join("note.md");
        write_new_with_budget(&path, b"first", RENAME_BUDGET_FULL_MS).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        // The planted-file race: the name was free when the
        // caller checked, then something landed there. The
        // second write must refuse and leave those bytes alone.
        let err = write_new_with_budget(&path, b"second", RENAME_BUDGET_FULL_MS).unwrap_err();
        assert_eq!(err.kind, Kind::NameExists);
        assert_eq!(fs::read(&path).unwrap(), b"first");
        // A staged publish onto a name taken after staging too.
        let other = scratch.path().join("other.md");
        let staged = stage(&other, b"staged", RENAME_BUDGET_FULL_MS).unwrap();
        fs::write(&other, b"planted").unwrap();
        let err = staged.commit_new().unwrap_err();
        assert_eq!(err.kind, Kind::NameExists);
        assert_eq!(fs::read(&other).unwrap(), b"planted");
        let names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "no temp file is left behind: {names:?}");
    }

    #[test]
    fn a_failed_rotating_publish_retains_the_staged_copy() {
        // A file cannot be renamed over a directory. The failed
        // publish must leave the destination alone and must not
        // let Staged::drop remove the complete staged content:
        // on the Windows link path the old name may already be
        // gone, making the temp the only complete copy.
        let scratch = Scratch::new("atomic-retain-staged");
        let target = scratch.path().join("note.md");
        fs::create_dir(&target).unwrap();
        let keep = scratch.path().join("note.keep");
        let staged = stage(&target, b"new", 0).unwrap();
        let temp = staged.temp.clone();

        let error = staged.commit_rotating(&keep).unwrap_err();

        assert!(!error.message.is_empty());
        assert!(target.is_dir());
        assert_eq!(fs::read(temp).unwrap(), b"new");
    }

    #[cfg(windows)]
    #[test]
    fn the_no_hard_link_move_fallback_is_also_no_replace() {
        let scratch = Scratch::new("atomic-copy-fallback");
        let path = scratch.path().join("note.md");
        let mut staged = stage(&path, b"new", RENAME_BUDGET_FULL_MS).unwrap();
        // Plant the destination after staging: create_new must
        // refuse it rather than reproducing the old
        // check-then-rename race.
        fs::write(&path, b"planted").unwrap();
        let error = staged.commit_new_by_move().unwrap_err();
        assert_eq!(error.kind, Kind::NameExists);
        assert_eq!(fs::read(&path).unwrap(), b"planted");
        drop(staged);

        let created = scratch.path().join("created.md");
        let mut staged = stage(&created, b"created", RENAME_BUDGET_FULL_MS).unwrap();
        staged.commit_new_by_move().unwrap();
        assert_eq!(fs::read(&created).unwrap(), b"created");

        assert!(hard_links_unsupported(&std::io::Error::from(
            std::io::ErrorKind::Unsupported
        )));
        assert!(
            !hard_links_unsupported(&std::io::Error::from_raw_os_error(13)),
            "permission failures are propagated, not treated as no-link support"
        );
        let names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "no temp file is left behind: {names:?}");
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

    #[test]
    fn a_no_replace_rename_never_clobbers_a_planted_file_or_folder() {
        let scratch = Scratch::new("atomic-rename-new");
        // Free name: the move lands, source name gone.
        let src = scratch.path().join("note.md");
        let dst = scratch.path().join("moved.md");
        fs::write(&src, b"note text").unwrap();
        rename_new_with_retry_locked(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"note text");
        // Planted in the gap: both files survive, collision reported.
        let src = scratch.path().join("second.md");
        fs::write(&src, b"incoming").unwrap();
        fs::write(&dst, b"planted").unwrap();
        let err = rename_new_with_retry_locked(&src, &dst).unwrap_err();
        assert!(is_already_exists(&err), "{err}");
        assert_eq!(fs::read(&src).unwrap(), b"incoming", "source kept");
        assert_eq!(fs::read(&dst).unwrap(), b"planted", "planted file kept");
        // Folders move the same way, and a planted folder wins.
        let folder = scratch.path().join("Work");
        fs::create_dir_all(folder.join("inner")).unwrap();
        fs::write(folder.join("inner").join("a.md"), b"a").unwrap();
        let renamed = scratch.path().join("Renamed");
        rename_new_with_retry_locked(&folder, &renamed).unwrap();
        assert_eq!(fs::read(renamed.join("inner").join("a.md")).unwrap(), b"a");
        let other = scratch.path().join("Other");
        fs::create_dir_all(&other).unwrap();
        let err = rename_new_with_retry_locked(&other, &renamed).unwrap_err();
        assert!(is_already_exists(&err), "{err}");
        assert!(other.is_dir(), "source folder kept");
        assert_eq!(
            fs::read(renamed.join("inner").join("a.md")).unwrap(),
            b"a",
            "planted folder kept"
        );
    }
}
