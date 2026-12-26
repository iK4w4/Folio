//! Pictures that arrive from outside a note — pasted, or dropped on
//! the window — kept as plain files in `Notes/assets/` beside the
//! notes, so the markdown link is relative and the whole library
//! still copies as one folder.
//!
//! This module only writes the file and names it. Inserting the
//! markdown at the caret, and deciding which note it belongs to, is
//! the app's work; [`Saved::markdown`] gives it the target to insert
//! for a note at a given folder depth.

use std::path::{Path, PathBuf};

use crate::sys::pure;

/// A picture file written into `Notes/assets/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// Where the file is, on disk.
    pub path: PathBuf,
    /// Its file name inside `assets/`.
    pub name: String,
}

impl Saved {
    /// The markdown target reaching this picture from a note sitting
    /// `folder_depth` folders below `Notes/` (0 = in `Notes/` itself):
    /// `assets/pasted-….png`, `../assets/…`, and so on. Insert as
    /// `![](<target>)`.
    pub fn markdown_target(&self, folder_depth: usize) -> String {
        pure::asset_markdown_target(&self.name, folder_depth)
    }
}

/// The `assets` folder inside a notes folder. Not created here.
pub fn assets_dir(notes_dir: &Path) -> PathBuf {
    notes_dir.join("assets")
}

/// Write pasted PNG bytes into `Notes/assets/` under a stamped name
/// (`pasted-20261221-164938.png`, `-2`, `-3`, … on collision). The
/// bytes must be a PNG within the encoded-size cap — the clipboard
/// reader already guarantees both; they are checked again here so no
/// caller can write an arbitrary blob into the library by mistake.
pub fn save_pasted_png(notes_dir: &Path, png: &[u8]) -> std::io::Result<Saved> {
    if !pure::is_png(png) || !pure::encoded_image_within_cap(png.len()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the pasted picture is not a PNG Folio will keep",
        ));
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    save_named(notes_dir, png, |attempt| {
        pure::pasted_image_name(seconds, attempt)
    })
}

/// Copy a dropped picture file into `Notes/assets/`, keeping its own
/// (made-safe) name. The source is read whole, so the encoded-size
/// cap applies before anything is written; a file past the cap is
/// refused with its size said. Only picture extensions are copied —
/// classification is [`pure::drop_kind`], checked again here.
pub fn copy_dropped_image(notes_dir: &Path, source: &Path) -> std::io::Result<Saved> {
    if pure::drop_kind(source) != pure::DropKind::Image {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("not a picture Folio can keep: {}", source.display()),
        ));
    }
    if source
        .symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("links are not followed: {}", source.display()),
        ));
    }
    let size = std::fs::metadata(source)?.len();
    if size > pure::MAX_ENCODED_IMAGE_BYTES as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "the picture is {} MB, past Folio's {} MB limit: {}",
                size / (1024 * 1024),
                pure::MAX_ENCODED_IMAGE_BYTES / (1024 * 1024),
                source.display()
            ),
        ));
    }
    let bytes = std::fs::read(source)?;
    if !pure::encoded_image_within_cap(bytes.len()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the picture could not be read whole: {}", source.display()),
        ));
    }
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image.png".to_string());
    save_named(notes_dir, &bytes, |attempt| {
        pure::dropped_image_name(&file_name, attempt)
    })
}

/// Write `bytes` under the first free name `name(attempt)` offers.
/// `create_new` is the collision test, so two saves racing for one
/// name can never overwrite each other; a name taken between the
/// check and the write simply moves to the next attempt.
fn save_named(
    notes_dir: &Path,
    bytes: &[u8],
    name: impl Fn(u32) -> String,
) -> std::io::Result<Saved> {
    let folder = assets_dir(notes_dir);
    if folder
        .symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the assets folder is a link, so pictures are not written through it",
        ));
    }
    std::fs::create_dir_all(&folder)?;
    for attempt in 0..1_000u32 {
        let file_name = name(attempt);
        let path = folder.join(&file_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(Saved {
                    path,
                    name: file_name,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "a thousand pictures already share this name in Notes/assets",
    ))
}
