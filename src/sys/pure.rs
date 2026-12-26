//! Platform decisions with no Windows types in them: names, caps,
//! clamping, classification. Kept apart so the logic can be tested on
//! any machine (this file compiles standalone) and so the Windows
//! wrappers stay thin.

use std::path::Path;

// ---------------------------------------------------------------------
// Single instance: one Folio per data folder
// ---------------------------------------------------------------------

/// The named-mutex name for the Folio whose data lives in `folder`.
/// Two portable copies in different folders get different names and can
/// run side by side; two launches from the same folder share one name.
/// The name is session-local (`Local\`): the same folder opened from
/// another logon session (fast user switching, RDP) is a different
/// desktop and gets its own Folio — documented behaviour, and the temp
/// sweep is protected by the live-pid check in `single_instance`.
pub fn mutex_name(folder: &Path) -> String {
    format!("Local\\FolioSingleInstance-{:016x}", folder_hash(folder))
}

/// A stable hash of a folder path, spelling-insensitive where Windows
/// is: letter case, `/` against `\`, a trailing separator, and the
/// `\\?\` verbatim prefix do not change the folder, so they must not
/// change the hash. (UNC and drive paths keep their shape otherwise.)
pub fn folder_hash(folder: &Path) -> u64 {
    let text = folder.to_string_lossy();
    let mut normal = String::with_capacity(text.len());
    for character in text.chars() {
        normal.push(if character == '/' {
            '\\'
        } else {
            character.to_ascii_lowercase()
        });
    }
    let normal = normal.strip_prefix("\\\\?\\").unwrap_or(&normal);
    let normal = normal.trim_end_matches('\\');
    // A bare drive root ("c:") and its root ("c:\") are one folder.
    let normal = if normal.len() == 2 && normal.ends_with(':') {
        // keep as-is; the trim above already made "c:\" into "c:"
        normal
    } else {
        normal
    };
    // FNV-1a, the same family the model uses for content hashes.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normal.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The process id inside a `.tmp-<pid>-<hex>-<hex>` temp name (the
/// shape `model::atomic::temp_name` makes), or `None` for any other
/// name. The startup sweep uses this to leave a still-running copy's
/// temps alone instead of deleting a write in flight.
pub fn temp_owner_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(".tmp-")?;
    let mut parts = rest.split('-');
    let pid = parts.next()?;
    let (second, third) = (parts.next()?, parts.next()?);
    if parts.next().is_some()
        || pid.is_empty()
        || !pid.bytes().all(|b| b.is_ascii_digit())
        || second.is_empty()
        || !second.bytes().all(|b| b.is_ascii_hexdigit())
        || third.is_empty()
        || !third.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    pid.parse().ok()
}

// ---------------------------------------------------------------------
// Images: caps, scaling, orientation, asset names
// ---------------------------------------------------------------------

/// Largest encoded picture Folio will read into memory at all. A note
/// image or a paste past this is refused before decoding, so a hostile
/// or accidental giant file cannot ask for gigabytes on the UI thread.
pub const MAX_ENCODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// Largest side, in pixels, of a decoded picture.
pub const MAX_IMAGE_SIDE: u32 = 16_384;
/// Largest pixel count of a decoded picture (256 MiB of BGRA at most).
pub const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
/// The longest side a preview thumbnail is decoded to by default.
pub const THUMBNAIL_MAX_DIMENSION: u32 = 1_024;

/// Whether an encoded picture is small enough to read and decode.
pub fn encoded_image_within_cap(bytes: usize) -> bool {
    bytes > 0 && bytes <= MAX_ENCODED_IMAGE_BYTES
}

/// Whether a decoded size is one Folio will hold.
pub fn image_size_within_cap(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_IMAGE_SIDE
        && height <= MAX_IMAGE_SIDE
        && u64::from(width) * u64::from(height) <= MAX_IMAGE_PIXELS
}

/// The size `width`×`height` becomes when its longest side is capped
/// at `max_dimension`, keeping the shape. Never grows a picture, and
/// never shrinks a side to zero.
pub fn scaled_to_fit(width: u32, height: u32, max_dimension: u32) -> (u32, u32) {
    if width == 0 || height == 0 || max_dimension == 0 {
        return (width, height);
    }
    let longest = width.max(height);
    if longest <= max_dimension {
        return (width, height);
    }
    let scale = |side: u32| -> u32 {
        // Round to nearest, at least one pixel.
        let scaled = (u64::from(side) * u64::from(max_dimension) + u64::from(longest) / 2)
            / u64::from(longest);
        u32::try_from(scaled).unwrap_or(u32::MAX).max(1)
    };
    (scale(width), scale(height))
}

/// WIC transform flags (`WICBitmapTransformOptions` values) that make
/// a picture with EXIF `orientation` (1–8) display upright, and
/// whether width and height swap. Unknown values mean "as stored".
///
/// The mapping is the standard one: 2 mirrors left-right, 3 turns
/// 180°, 4 mirrors top-bottom, 5 transposes, 6 turns 90° clockwise
/// (the common phone-photo case), 7 transverse, 8 turns 90° counter-
/// clockwise. WIC applies flips before rotation, so 5 is flip-
/// horizontal then rotate 270°, and 7 is flip-horizontal then 90°.
pub fn orientation_transform(orientation: u16) -> (i32, bool) {
    const ROTATE_90: i32 = 1;
    const ROTATE_180: i32 = 2;
    const ROTATE_270: i32 = 3;
    const FLIP_HORIZONTAL: i32 = 8;
    const FLIP_VERTICAL: i32 = 16;
    match orientation {
        2 => (FLIP_HORIZONTAL, false),
        3 => (ROTATE_180, false),
        4 => (FLIP_VERTICAL, false),
        5 => (FLIP_HORIZONTAL | ROTATE_270, true),
        6 => (ROTATE_90, true),
        7 => (FLIP_HORIZONTAL | ROTATE_90, true),
        8 => (ROTATE_270, true),
        _ => (0, false),
    }
}

/// Whether these bytes start with the PNG signature.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// The civil date and time for a Unix timestamp (UTC), as
/// `(year, month, day, hour, minute, second)`. Used only to name a
/// pasted picture; UTC is fine for a name and needs no timezone table.
pub fn civil_from_unix(seconds: u64) -> (u32, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let within = seconds % 86_400;
    // Howard Hinnant's civil-from-days, shifted to the Unix epoch.
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        u32::try_from(year).unwrap_or(0),
        month as u32,
        day as u32,
        (within / 3_600) as u32,
        (within % 3_600 / 60) as u32,
        (within % 60) as u32,
    )
}

/// The file name for a picture pasted at `unix_seconds`, the
/// `attempt`-th try at that name (0 is the plain name, then `-2`,
/// `-3`, …) so two pastes in one second never overwrite each other.
pub fn pasted_image_name(unix_seconds: u64, attempt: u32) -> String {
    let (year, month, day, hour, minute, second) = civil_from_unix(unix_seconds);
    let stamp = format!("pasted-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}");
    if attempt == 0 {
        format!("{stamp}.png")
    } else {
        format!("{stamp}-{}.png", attempt + 1)
    }
}

/// A dropped file's stem made safe to keep: letters, digits, `-`, `_`
/// and `.` survive, everything else (spaces, brackets, path marks,
/// control characters) becomes `-`, runs of `-` collapse, and the
/// result is capped so the whole name stays well inside path limits.
/// An empty result becomes `image`.
pub fn safe_asset_stem(stem: &str) -> String {
    let mut out = String::new();
    for character in stem.chars() {
        let kept = if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            character
        } else if character.is_alphanumeric() {
            // Non-ASCII letters are fine in a Windows file name and in
            // markdown; keep the person's own words.
            character
        } else {
            '-'
        };
        if kept == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(kept);
        if out.chars().count() >= 80 {
            break;
        }
    }
    let trimmed = out.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "image".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The asset file name for a dropped picture: its own stem, made safe,
/// with its (lower-cased) extension; `attempt` disambiguates as in
/// [`pasted_image_name`].
pub fn dropped_image_name(file_name: &str, attempt: u32) -> String {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "png".to_string());
    let stem = safe_asset_stem(&stem);
    if attempt == 0 {
        format!("{stem}.{extension}")
    } else {
        format!("{stem}-{}.{extension}", attempt + 1)
    }
}

/// The markdown target that reaches `Notes/assets/<name>` from a note
/// sitting `folder_depth` folders below `Notes/` (0 for a note in
/// `Notes/` itself). Forward slashes, as markdown expects.
pub fn asset_markdown_target(name: &str, folder_depth: usize) -> String {
    let mut target = String::new();
    for _ in 0..folder_depth {
        target.push_str("../");
    }
    target.push_str("assets/");
    target.push_str(name);
    target
}

/// A clipboard `CF_DIB`/`CF_DIBV5` (or an icon image) as a whole BMP
/// file: the same bytes with the 14-byte file header a decoder wants
/// in front of them. `None` for anything that is not a DIB shape
/// Folio trusts — a short header, a pixel offset past the end, a
/// compression WIC would not read as a plain picture.
pub fn bmp_from_dib(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let u16_at = |at: usize| -> Option<u16> {
        dib.get(at..at + 2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
    };
    let u32_at = |at: usize| -> Option<u32> {
        dib.get(at..at + 4)
            .map(|quad| u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
    };
    let header_size = u32_at(0)? as usize;
    // BITMAPINFOHEADER is 40; V4 is 108, V5 is 124. Anything smaller
    // (the 12-byte core header) is refused rather than guessed at.
    if !(40..=124).contains(&header_size) || header_size > dib.len() {
        return None;
    }
    let planes = u16_at(12)?;
    let bit_count = u16_at(14)?;
    let compression = u32_at(16)?;
    if planes != 1 || !matches!(bit_count, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    // BI_RGB (0) and BI_BITFIELDS (3) are the plain-picture forms.
    if !matches!(compression, 0 | 3) {
        return None;
    }
    let colors_used = u32_at(32)? as usize;
    let palette_entries = if bit_count <= 8 {
        if colors_used == 0 {
            1usize << bit_count
        } else {
            colors_used.min(256)
        }
    } else {
        colors_used.min(256)
    };
    // With BI_BITFIELDS and a plain 40-byte header, three colour masks
    // sit between the header and the palette; V4/V5 carry them inside.
    let masks = if compression == 3 && header_size == 40 {
        12
    } else {
        0
    };
    let pixel_offset = 14 + header_size + masks + palette_entries * 4;
    if pixel_offset >= 14 + dib.len() {
        return None;
    }
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0, 0, 0, 0]); // reserved
    bmp.extend_from_slice(&(pixel_offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

// ---------------------------------------------------------------------
// Dropped files
// ---------------------------------------------------------------------

/// What a dropped file is to Folio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropKind {
    /// A picture to copy into `Notes/assets/` and link.
    Image,
    /// A note to import (`.md`, `.markdown`, `.txt`).
    Text,
    /// Anything else: refused, with the name said back to the user.
    Other,
}

/// Classify a dropped path by its extension (case-insensitive).
pub fn drop_kind(path: &Path) -> DropKind {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "avif"
        | "heic" | "heif" => DropKind::Image,
        "md" | "markdown" | "txt" => DropKind::Text,
        _ => DropKind::Other,
    }
}

// ---------------------------------------------------------------------
// Window placement
// ---------------------------------------------------------------------

/// A remembered window: its normal (un-maximized) rectangle in screen
/// pixels, whether it was maximized, and the DPI it was saved at so a
/// later launch on a denser or sparser screen can keep its size in
/// points rather than pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    pub dpi: u32,
}

impl Placement {
    /// The placement as the small text file beside the exe holds it.
    /// Plain `key=value` lines: 2.0.4 ignores the file entirely, and a
    /// person can read or delete it.
    pub fn to_text(&self) -> String {
        format!(
            "folio-window=1\nleft={}\ntop={}\nwidth={}\nheight={}\nmaximized={}\ndpi={}\n",
            self.left,
            self.top,
            self.width,
            self.height,
            u8::from(self.maximized),
            self.dpi
        )
    }

    /// Read a placement back. Anything malformed, out of range, or from
    /// another format version is `None` — the window then opens the
    /// usual way instead of somewhere strange.
    pub fn from_text(text: &str) -> Option<Placement> {
        let mut fields: [Option<i64>; 6] = [None; 6];
        let mut version_seen = false;
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            let value: i64 = value.trim().parse().ok()?;
            // A repeated key is a torn or hand-mangled file, not a
            // placement: refuse rather than guess which copy wins.
            let slot = match key.trim() {
                "folio-window" => {
                    if value != 1 || version_seen {
                        return None;
                    }
                    version_seen = true;
                    continue;
                }
                "left" => 0,
                "top" => 1,
                "width" => 2,
                "height" => 3,
                "maximized" => 4,
                "dpi" => 5,
                _ => return None,
            };
            if fields[slot].is_some() {
                return None;
            }
            fields[slot] = Some(value);
        }
        if !version_seen {
            return None;
        }
        let [left, top, width, height, maximized, dpi] = fields;
        let placement = Placement {
            left: i32::try_from(left?).ok()?,
            top: i32::try_from(top?).ok()?,
            width: i32::try_from(width?).ok()?,
            height: i32::try_from(height?).ok()?,
            maximized: match maximized? {
                0 => false,
                1 => true,
                _ => return None,
            },
            dpi: u32::try_from(dpi?).ok()?,
        };
        // A rectangle no screen could show is not a placement.
        if !(200..=32_768).contains(&placement.width)
            || !(150..=32_768).contains(&placement.height)
            || !(-32_768..=32_768).contains(&placement.left)
            || !(-32_768..=32_768).contains(&placement.top)
            || !(48..=960).contains(&placement.dpi)
        {
            return None;
        }
        Some(placement)
    }

    /// This placement made safe for the screens that exist now:
    /// scaled from its saved DPI to `dpi`, at least `min_width` ×
    /// `min_height`, no larger than the chosen work area, and moved
    /// fully inside the work area it overlaps most (or the first work
    /// area when it overlaps none — its monitor is gone). `areas` are
    /// `(left, top, right, bottom)` work areas; empty means no screen
    /// could be asked, and the placement is returned scaled only.
    pub fn clamped(
        &self,
        areas: &[(i32, i32, i32, i32)],
        dpi: u32,
        min_width: i32,
        min_height: i32,
    ) -> Placement {
        let saved_dpi = if self.dpi == 0 { 96 } else { self.dpi };
        let dpi = if dpi == 0 { saved_dpi } else { dpi };
        let scale = |value: i32| -> i32 {
            ((i64::from(value) * i64::from(dpi) + i64::from(saved_dpi) / 2) / i64::from(saved_dpi))
                as i32
        };
        let mut placed = Placement {
            left: self.left,
            top: self.top,
            width: scale(self.width).max(min_width).max(1),
            height: scale(self.height).max(min_height).max(1),
            maximized: self.maximized,
            dpi,
        };
        if areas.is_empty() {
            return placed;
        }
        // The work area the saved rectangle overlaps most; ties and
        // no overlap at all fall to the first (the primary screen).
        let overlap = |area: &(i32, i32, i32, i32)| -> i64 {
            let width = (placed.left + placed.width).min(area.2) - placed.left.max(area.0);
            let height = (placed.top + placed.height).min(area.3) - placed.top.max(area.1);
            if width > 0 && height > 0 {
                i64::from(width) * i64::from(height)
            } else {
                0
            }
        };
        // Strictly-greater wins, so ties (including no overlap at
        // all — its monitor is gone) keep the first area, the
        // primary screen. `max_by_key` would keep the last.
        let mut area = areas[0];
        let mut best = overlap(&area);
        for candidate in &areas[1..] {
            let score = overlap(candidate);
            if score > best {
                best = score;
                area = *candidate;
            }
        }
        placed.width = placed.width.min((area.2 - area.0).max(1));
        placed.height = placed.height.min((area.3 - area.1).max(1));
        placed.left = placed
            .left
            .clamp(area.0, (area.2 - placed.width).max(area.0));
        placed.top = placed
            .top
            .clamp(area.1, (area.3 - placed.height).max(area.1));
        placed
    }
}

// ---------------------------------------------------------------------
// Graphics device loss
// ---------------------------------------------------------------------

/// `DXGI_ERROR_DEVICE_REMOVED`.
pub const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
/// `DXGI_ERROR_DEVICE_RESET`.
pub const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
/// `DXGI_ERROR_DEVICE_HUNG`.
pub const DXGI_ERROR_DEVICE_HUNG: i32 = 0x887A_0006u32 as i32;
/// `DXGI_ERROR_DRIVER_INTERNAL_ERROR`.
pub const DXGI_ERROR_DRIVER_INTERNAL_ERROR: i32 = 0x887A_0020u32 as i32;
/// `D2DERR_RECREATE_TARGET`.
pub const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;

/// Whether a failed draw/present/resize HRESULT means the graphics
/// device is gone and everything device-bound must be rebuilt, as
/// against an ordinary error worth only logging.
pub fn is_device_lost_hresult(code: i32) -> bool {
    matches!(
        code,
        DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR
            | D2DERR_RECREATE_TARGET
    )
}

/// Bounded device-loss recovery: at most [`MAX_RECOVERIES`] rebuilds
/// inside a rolling window, so a driver that keeps dying ends in one
/// clear message instead of a rebuild loop. Times are milliseconds
/// from any monotonic clock the caller keeps.
#[derive(Clone, Debug, Default)]
pub struct RecoveryBudget {
    attempts: Vec<u64>,
}

/// Rebuilds allowed inside [`RECOVERY_WINDOW_MS`].
pub const MAX_RECOVERIES: usize = 3;
/// The rolling window the budget counts over.
pub const RECOVERY_WINDOW_MS: u64 = 60_000;

impl RecoveryBudget {
    pub fn new() -> RecoveryBudget {
        RecoveryBudget::default()
    }

    /// Ask to rebuild at `now_ms`. `true` records the attempt and the
    /// caller rebuilds; `false` means the budget is spent and the
    /// caller should tell the user instead of trying again.
    pub fn try_recover(&mut self, now_ms: u64) -> bool {
        self.attempts
            .retain(|at| now_ms.saturating_sub(*at) < RECOVERY_WINDOW_MS);
        if self.attempts.len() >= MAX_RECOVERIES {
            return false;
        }
        self.attempts.push(now_ms);
        true
    }

    /// A frame presented cleanly: the device is healthy again, so the
    /// budget starts over.
    pub fn recovered(&mut self) {
        self.attempts.clear();
    }
}

// ---------------------------------------------------------------------
// Startup timing
// ---------------------------------------------------------------------

/// One timing-log line: milliseconds since start, then the phase.
/// Kept pure so the format is tested; the writer is `sys::timing`.
pub fn timing_line(elapsed_ms: u64, phase: &str) -> String {
    let phase: String = phase
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(120)
        .collect();
    format!("{elapsed_ms:>8} ms  {phase}\n")
}

/// Whether a `FOLIO_TIMING` value turns the timing log on. Off unless
/// the person asked: unset, empty, `0`, `false`, `off` and `no` are
/// off; anything else is on.
pub fn timing_enabled(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(text) => !matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "off" | "no"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn two_folders_get_two_mutexes_and_one_folder_gets_one() {
        let a = mutex_name(Path::new("C:\\Users\\x\\Folio"));
        let b = mutex_name(Path::new("D:\\USB\\Folio"));
        assert_ne!(a, b, "two portable copies can run side by side");
        assert_eq!(
            a,
            mutex_name(Path::new("c:/users/X/folio/")),
            "case, slashes and a trailing separator are one folder"
        );
        assert_eq!(
            a,
            mutex_name(Path::new("\\\\?\\C:\\Users\\x\\Folio")),
            "the verbatim spelling is the same folder"
        );
        assert!(a.starts_with("Local\\FolioSingleInstance-"));
    }

    #[test]
    fn a_temp_name_gives_up_its_owner_and_nothing_else_does() {
        assert_eq!(temp_owner_pid(".tmp-1234-abc-def"), Some(1234));
        assert_eq!(temp_owner_pid(".tmp-ideas.md"), None);
        assert_eq!(temp_owner_pid(".tmp-12-zz-34"), None);
        assert_eq!(temp_owner_pid("note.md"), None);
        assert_eq!(temp_owner_pid(".tmp-12-ab-cd-ef"), None);
    }

    #[test]
    fn image_caps_and_scaling_hold() {
        assert!(encoded_image_within_cap(1));
        assert!(!encoded_image_within_cap(0));
        assert!(!encoded_image_within_cap(MAX_ENCODED_IMAGE_BYTES + 1));
        assert!(image_size_within_cap(8_000, 8_000));
        assert!(!image_size_within_cap(16_385, 10));
        assert!(!image_size_within_cap(16_384, 16_384), "too many pixels");
        assert_eq!(scaled_to_fit(4_000, 3_000, 1_024), (1_024, 768));
        assert_eq!(scaled_to_fit(800, 600, 1_024), (800, 600), "never grows");
        assert_eq!(scaled_to_fit(10_000, 1, 100), (100, 1), "never to zero");
        assert!(is_png(b"\x89PNG\r\n\x1a\nrest"));
        assert!(!is_png(b"GIF89a"));
    }

    #[test]
    fn every_exif_orientation_maps_to_a_transform() {
        assert_eq!(orientation_transform(1), (0, false));
        assert_eq!(orientation_transform(6), (1, true), "phone portrait");
        assert_eq!(orientation_transform(3), (2, false));
        assert_eq!(orientation_transform(8), (3, true));
        for value in 1..=8u16 {
            let (_, swaps) = orientation_transform(value);
            assert_eq!(swaps, value >= 5, "orientation {value}");
        }
        assert_eq!(orientation_transform(0), (0, false));
        assert_eq!(orientation_transform(99), (0, false));
    }

    #[test]
    fn pasted_names_are_stamped_and_never_collide() {
        assert_eq!(civil_from_unix(0), (1970, 1, 1, 0, 0, 0));
        // 2026-12-21 16:49:38 UTC.
        let at = 1_797_871_778;
        assert_eq!(civil_from_unix(at), (2026, 12, 21, 16, 49, 38));
        assert_eq!(pasted_image_name(at, 0), "pasted-20261221-164938.png");
        assert_eq!(pasted_image_name(at, 1), "pasted-20261221-164938-2.png");
        assert_eq!(
            asset_markdown_target("pasted-x.png", 0),
            "assets/pasted-x.png"
        );
        assert_eq!(
            asset_markdown_target("pasted-x.png", 2),
            "../../assets/pasted-x.png"
        );
    }

    #[test]
    fn dropped_names_keep_the_words_and_lose_the_marks() {
        assert_eq!(
            dropped_image_name("My Screenshot (1).PNG", 0),
            "My-Screenshot-1.png"
        );
        assert_eq!(dropped_image_name("عکس من.jpg", 0), "عکس-من.jpg");
        assert_eq!(dropped_image_name("...png", 0), "image.png");
        assert_eq!(dropped_image_name("photo.jpeg", 2), "photo-3.jpeg");
        assert_eq!(safe_asset_stem("a/b\\c:d"), "a-b-c-d");
    }

    #[test]
    fn a_dib_becomes_a_bmp_file_and_rubbish_does_not() {
        // A 1x1 32-bit DIB: 40-byte header, one pixel.
        let mut dib = vec![0u8; 40 + 4];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        let bmp = bmp_from_dib(&dib).expect("a plain DIB");
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(
            u32::from_le_bytes(bmp[10..14].try_into().unwrap()),
            14 + 40,
            "pixels start after both headers"
        );
        assert_eq!(&bmp[14..], &dib[..]);
        assert_eq!(bmp_from_dib(b"not a dib at all, just words"), None);
        assert_eq!(bmp_from_dib(&[]), None);
        let mut compressed = dib.clone();
        compressed[16..20].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
        assert_eq!(bmp_from_dib(&compressed), None);
    }

    #[test]
    fn dropped_files_classify_by_extension() {
        assert_eq!(drop_kind(Path::new("C:\\x\\PIC.JPG")), DropKind::Image);
        assert_eq!(drop_kind(Path::new("note.Md")), DropKind::Text);
        assert_eq!(drop_kind(Path::new("notes.txt")), DropKind::Text);
        assert_eq!(drop_kind(Path::new("setup.exe")), DropKind::Other);
        assert_eq!(drop_kind(Path::new("no-extension")), DropKind::Other);
    }

    #[test]
    fn a_placement_round_trips_and_rubbish_is_refused() {
        let placed = Placement {
            left: -1_200,
            top: 40,
            width: 1_100,
            height: 700,
            maximized: true,
            dpi: 144,
        };
        assert_eq!(Placement::from_text(&placed.to_text()), Some(placed));
        assert_eq!(Placement::from_text(""), None);
        assert_eq!(Placement::from_text("folio-window=2\nleft=0\n"), None);
        assert_eq!(
            Placement::from_text(&placed.to_text().replace("width=1100", "width=5")),
            None,
            "too small to be a window"
        );
        assert_eq!(
            Placement::from_text(&format!("{}extra=1\n", placed.to_text())),
            None,
            "an unknown key is another format"
        );
    }

    #[test]
    fn a_placement_is_clamped_onto_a_live_screen_and_rescaled() {
        let placed = Placement {
            left: 5_000,
            top: 5_000,
            width: 960,
            height: 640,
            maximized: false,
            dpi: 96,
        };
        // Its monitor is gone; only a 1920x1040 work area remains.
        let clamped = placed.clamped(&[(0, 0, 1_920, 1_040)], 96, 640, 440);
        assert_eq!(
            (clamped.left, clamped.top, clamped.width, clamped.height),
            (960, 400, 960, 640),
            "fully inside the remaining screen"
        );
        // Saved at 96 dpi, restored at 192: size in points is kept.
        let dense = placed.clamped(&[(0, 0, 3_840, 2_160)], 192, 1_280, 880);
        assert_eq!((dense.width, dense.height), (1_920, 1_280));
        // The overlapped monitor wins over the primary. (The top
        // must be on that screen too: `placed` sits at top 5_000,
        // off every screen, which overlaps neither and so lands
        // on the primary by the gone-monitor rule.)
        let second = Placement {
            left: 2_000,
            top: 100,
            ..placed
        };
        let on_second = second.clamped(
            &[(0, 0, 1_920, 1_040), (1_920, 0, 3_840, 1_040)],
            96,
            640,
            440,
        );
        assert_eq!(on_second.left, 2_000, "stays on its own screen");
        let _ = PathBuf::new(); // PathBuf is part of the public shape tests use
    }

    #[test]
    fn every_close_state_round_trips_to_its_reopen_state() {
        let areas = [(0, 0, 2_560, 1_392)];
        // Closed maximized: the normal rectangle is remembered
        // beside the flag, and clamping keeps both — reopening
        // shows maximized and un-maximizing returns to that rect.
        let maximized = Placement {
            left: 300,
            top: 200,
            width: 960,
            height: 640,
            maximized: true,
            dpi: 96,
        };
        let back = Placement::from_text(&maximized.to_text()).unwrap();
        assert_eq!(back.clamped(&areas, 96, 640, 440), maximized);
        // Closed normal, and closed snapped to half the screen:
        // the rectangle itself is the reopen state, flag clear.
        for rect in [(300, 200, 960, 640), (0, 0, 1_280, 1_392)] {
            let normal = Placement {
                left: rect.0,
                top: rect.1,
                width: rect.2,
                height: rect.3,
                maximized: false,
                dpi: 96,
            };
            let back = Placement::from_text(&normal.to_text()).unwrap();
            assert_eq!(back.clamped(&areas, 96, 640, 440), normal);
        }
        // Closed maximized on a denser screen than it reopens on:
        // the flag survives and the restore size keeps its points.
        let dense = Placement {
            width: 1_920,
            height: 1_280,
            dpi: 192,
            ..maximized
        };
        let back = dense.clamped(&areas, 96, 640, 440);
        assert!(back.maximized);
        assert_eq!((back.width, back.height), (960, 640));
    }

    #[test]
    fn a_torn_or_partial_placement_is_refused_whole() {
        let placed = Placement {
            left: 10,
            top: 10,
            width: 960,
            height: 640,
            maximized: false,
            dpi: 96,
        };
        let text = placed.to_text();
        // Power cut mid-write, hand edits, another format's keys:
        // every one opens the usual way instead of somewhere odd.
        for torn in [
            text.replace("dpi=96\n", ""),               // missing field
            text.replace("maximized=0", "maximized=2"), // flag not 0/1
            text.replace("width=960", "width=-960"),    // negative size
            text.replace("dpi=96", "dpi=0"),            // no such screen
            format!("{text}width=800\n"),               // repeated key
            format!("{text}\n"),                        // blank line
            text.replace("left=10", "left=99999999999999999999"),
        ] {
            assert_eq!(Placement::from_text(&torn), None, "{torn:?}");
        }
    }

    #[test]
    fn a_gone_monitor_lands_on_the_first_screen_not_the_last() {
        let placed = Placement {
            left: 9_000,
            top: 9_000,
            width: 960,
            height: 640,
            maximized: true,
            dpi: 96,
        };
        let clamped = placed.clamped(
            &[(0, 0, 1_920, 1_040), (1_920, 0, 3_840, 1_040)],
            96,
            640,
            440,
        );
        assert_eq!(
            (clamped.left, clamped.top),
            (960, 400),
            "fully inside the first (primary) screen"
        );
        assert!(clamped.maximized, "the flag survives the move");
        // A screen smaller than the minimum: the window fits the
        // screen rather than starting partly off it.
        let tiny = placed.clamped(&[(0, 0, 800, 500)], 96, 640, 440);
        assert_eq!(
            (tiny.left, tiny.top, tiny.width, tiny.height),
            (0, 0, 800, 500)
        );
    }

    #[test]
    fn device_loss_is_told_from_an_ordinary_error() {
        assert!(is_device_lost_hresult(DXGI_ERROR_DEVICE_REMOVED));
        assert!(is_device_lost_hresult(DXGI_ERROR_DEVICE_RESET));
        assert!(is_device_lost_hresult(D2DERR_RECREATE_TARGET));
        assert!(!is_device_lost_hresult(0));
        assert!(!is_device_lost_hresult(0x8000_4005u32 as i32), "E_FAIL");
    }

    #[test]
    fn recovery_is_bounded_and_a_good_frame_resets_it() {
        let mut budget = RecoveryBudget::new();
        assert!(budget.try_recover(0));
        assert!(budget.try_recover(1_000));
        assert!(budget.try_recover(2_000));
        assert!(!budget.try_recover(3_000), "the budget is spent");
        assert!(budget.try_recover(61_000), "the window rolled past");
        budget.recovered();
        assert!(budget.try_recover(61_500));
    }

    #[test]
    fn timing_is_off_unless_asked_for() {
        assert!(!timing_enabled(None));
        assert!(!timing_enabled(Some("0")));
        assert!(!timing_enabled(Some(" off ")));
        assert!(timing_enabled(Some("1")));
        assert!(timing_enabled(Some("yes")));
        assert_eq!(
            timing_line(42, "window shown"),
            "      42 ms  window shown\n"
        );
        assert_eq!(timing_line(1, "a\nb"), "       1 ms  a b\n");
    }
}
