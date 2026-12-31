//! GitHub auto-update: check-only by default, install only on the
//! user's click. HTTPS uses Windows WinHTTP (the OS TLS stack): no
//! bundled TLS library, no telemetry. The only requests are a GET of
//! the public latest-release JSON and the release asset the user
//! approves. Notes and the data folder are never touched.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub const RELEASES_API: &str = "https://api.github.com/repos/iK4w4/Folio/releases/latest";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Argument the freshly installed copy is spawned with: it waits for
/// this copy to free the single-instance claim before starting.
pub const UPDATED_ARG: &str = "--folio-updated";

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256 from GitHub's asset digest, when present.
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    /// Release page on GitHub, for the View release button. Only a
    /// github.com URL from the API is kept; anything else is empty
    /// and the button falls back to the releases index.
    pub html_url: String,
    /// Installable exe asset, when the release carries one. A
    /// release without it can still be reported (up to date, or
    /// newer with a View release link) instead of erroring the
    /// whole check.
    pub asset: Option<ReleaseAsset>,
}

/// Where View release goes when the API gave no usable page URL.
pub const RELEASES_PAGE: &str = "https://github.com/iK4w4/Folio/releases";

/// Parse "v1.2.3" / "1.2" / "1.2.3-beta" into comparable parts.
/// A pre-release suffix sorts before the plain release.
pub fn parse_version(s: &str) -> Option<(Vec<u64>, bool)> {
    if s.len() > 64 {
        return None;
    }
    let s = s.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    let (core, pre) = match s.split_once('-') {
        Some((c, _)) => (c, true),
        None => (s, false),
    };
    let mut parts = Vec::new();
    for p in core.split('.') {
        if parts.len() >= 8 {
            return None;
        }
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(p.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        return None;
    }
    Some((parts, pre))
}

pub fn version_cmp(a: &str, b: &str) -> Option<Ordering> {
    let (mut pa, prea) = parse_version(a)?;
    let (mut pb, preb) = parse_version(b)?;
    let n = pa.len().max(pb.len());
    pa.resize(n, 0);
    pb.resize(n, 0);
    Some(match pa.cmp(&pb) {
        Ordering::Equal => match (prea, preb) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => Ordering::Equal,
        },
        other => other,
    })
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    version_cmp(candidate, current) == Some(Ordering::Greater)
}

/// Pick the installable asset: the exact Folio.exe only. Any
/// other exe in a release is not this app and is never installed.
/// A .7z-only release cannot self-install standalone (no archiver is
/// bundled or called), so it is reported honestly instead of faked.
pub fn pick_asset(assets: &[ReleaseAsset]) -> Option<ReleaseAsset> {
    assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("Folio.exe"))
        .cloned()
}

/// Hosts an update URL may ever name: GitHub's API, release download
/// and asset CDN hosts. Anything else is rejected before any request,
/// so crafted release data cannot point the installer elsewhere.
pub fn update_url_allowed(url: &str) -> bool {
    if url.len() > 2048 {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    matches!(
        host,
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

/// A redirect target is a new request URL: it must pass the same
/// host allowlist as the first one. Relative targets are refused
/// rather than resolved — GitHub's asset redirect is absolute,
/// and failing closed beats guessing a base.
#[cfg_attr(not(windows), allow(dead_code))]
fn update_redirect_target(location: &str) -> Option<String> {
    update_url_allowed(location).then(|| location.to_string())
}

pub fn parse_release_json(text: &str) -> Result<Release, String> {
    let v = crate::model::json::parse(text).ok_or("release data unreadable")?;
    if v.get("draft").and_then(|d| d.as_bool()) == Some(true) {
        return Err("latest release is a draft".into());
    }
    if v.get("prerelease").and_then(|d| d.as_bool()) == Some(true) {
        return Err("latest release is a prerelease".into());
    }
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .ok_or("release has no version tag")?;
    match parse_version(tag) {
        None => return Err(format!("release tag '{tag}' is not a version")),
        // A beta tag is never installed, even if the release was
        // not flagged prerelease on GitHub.
        Some((_, true)) => return Err("latest release is a prerelease".into()),
        Some((_, false)) => {}
    }
    let notes = v
        .get("body")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(12000)
        .collect::<String>();
    let mut assets = Vec::new();
    if let Some(list) = v.get("assets").and_then(|a| a.as_array()) {
        for a in list {
            let (Some(name), Some(url)) = (
                a.get("name").and_then(|n| n.as_str()),
                a.get("browser_download_url").and_then(|u| u.as_str()),
            ) else {
                continue;
            };
            if !update_url_allowed(url) {
                continue;
            }
            // Only the installable name is ever picked; cloning
            // every asset of a crafted payload (thousands of
            // entries inside the response cap) is waste.
            if !name.eq_ignore_ascii_case("Folio.exe") {
                continue;
            }
            let sha256 = a
                .get("digest")
                .and_then(|d| d.as_str())
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(|d| d.to_ascii_lowercase())
                .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()));
            assets.push(ReleaseAsset {
                name: name.to_string(),
                url: url.to_string(),
                size: a
                    .get("size")
                    .and_then(|s| s.as_i64())
                    .and_then(|s| u64::try_from(s).ok())
                    .unwrap_or(0),
                sha256,
            });
        }
    }
    let asset = pick_asset(&assets);
    let html_url = v
        .get("html_url")
        .and_then(|u| u.as_str())
        .filter(|u| u.len() <= 2048 && u.starts_with("https://github.com/"))
        .unwrap_or(RELEASES_PAGE)
        .to_string();
    Ok(Release {
        version: tag
            .trim()
            .strip_prefix(['v', 'V'])
            .unwrap_or(tag.trim())
            .to_string(),
        notes,
        html_url,
        asset,
    })
}

// --- Release notes: markdown subset -> styled blocks ---
// Release notes are markdown. Dumping them raw put "##" and "**" on
// screen; parsing the small subset GitHub notes actually use
// (headings, bullets, bold, code, links) lets the About card render
// them as styled text. Anything unrecognised degrades to plain text,
// never to visible markup.

#[derive(Clone, Debug, PartialEq)]
pub struct NoteSpan {
    pub text: String,
    pub bold: bool,
    pub code: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NoteBlock {
    /// "# ..." / "## ..." line, e.g. "What's different since 0.2.0".
    Heading(String),
    /// "### ..." line, e.g. Added / Changed / Fixed.
    Section(String),
    Bullet(Vec<NoteSpan>),
    Para(Vec<NoteSpan>),
}

/// Inline markup: **bold**, `code`, [text](url) -> text, *italic*
/// and _italic_ -> plain. Unclosed markers stay literal text.
pub fn parse_note_spans(text: &str) -> Vec<NoteSpan> {
    let mut spans: Vec<NoteSpan> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    // A closer search that runs to the end of the text proves
    // no later opener of that kind can close either. Without
    // remembering that, a line of bare `[` (or backticks, or
    // `**`) re-scanned the whole line per character.
    let (mut dead_bold, mut dead_code, mut dead_link) = (false, false, false);
    let (mut dead_star, mut dead_underscore) = (false, false);
    while !rest.is_empty() {
        let mut consumed = false;
        if !dead_bold && let Some(after) = rest.strip_prefix("**") {
            if after.find("**").is_none() {
                dead_bold = true;
            } else if let Some(end) = after.find("**").filter(|&e| e > 0) {
                if !plain.is_empty() {
                    spans.push(NoteSpan {
                        text: std::mem::take(&mut plain),
                        bold: false,
                        code: false,
                    });
                }
                spans.push(NoteSpan {
                    text: after[..end].to_string(),
                    bold: true,
                    code: false,
                });
                rest = &after[end + 2..];
                consumed = true;
            }
        } else if !dead_code && let Some(after) = rest.strip_prefix('`') {
            if after.find('`').is_none() {
                dead_code = true;
            } else if let Some(end) = after.find('`').filter(|&e| e > 0) {
                if !plain.is_empty() {
                    spans.push(NoteSpan {
                        text: std::mem::take(&mut plain),
                        bold: false,
                        code: false,
                    });
                }
                spans.push(NoteSpan {
                    text: after[..end].to_string(),
                    bold: false,
                    code: true,
                });
                rest = &after[end + 1..];
                consumed = true;
            }
        } else if !dead_link && rest.starts_with('[') {
            match rest.find("](") {
                Some(close) => match rest[close + 2..].find(')') {
                    Some(end) => {
                        plain.push_str(&rest[1..close]);
                        rest = &rest[close + 2 + end + 1..];
                        consumed = true;
                    }
                    None => dead_link = true,
                },
                None => dead_link = true,
            }
        } else if (rest.starts_with('*') && !dead_star)
            || (rest.starts_with('_') && !dead_underscore)
        {
            let mark = rest.chars().next().unwrap();
            let after = &rest[mark.len_utf8()..];
            if !after.starts_with(mark) {
                if after.find(mark).is_none() {
                    if mark == '*' {
                        dead_star = true;
                    } else {
                        dead_underscore = true;
                    }
                } else if let Some(end) = after.find(mark).filter(|&e| e > 0) {
                    let inner = &after[..end];
                    if !inner.contains(char::is_whitespace) {
                        plain.push_str(inner);
                        rest = &after[end + mark.len_utf8()..];
                        consumed = true;
                    }
                }
            }
        }
        if !consumed {
            let ch = rest.chars().next().unwrap();
            plain.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        spans.push(NoteSpan {
            text: plain,
            bold: false,
            code: false,
        });
    }
    spans
}

/// Whole notes -> blocks. Wrapped continuation lines join the bullet
/// or paragraph above them; blank lines, rules and HTML comments are
/// dropped. Heading text is plain (markup stripped).
pub fn parse_notes(notes: &str) -> Vec<NoteBlock> {
    let mut blocks: Vec<NoteBlock> = Vec::new();
    for raw in notes.lines() {
        let line = raw.trim();
        if line.is_empty() || line == "---" || line == "***" || line.starts_with("<!--") {
            continue;
        }
        let plain_of = |t: &str| {
            parse_note_spans(t)
                .into_iter()
                .map(|s| s.text)
                .collect::<String>()
                .trim()
                .to_string()
        };
        if let Some(t) = line.strip_prefix("### ") {
            blocks.push(NoteBlock::Section(plain_of(t)));
        } else if let Some(t) = line.strip_prefix("## ").or_else(|| line.strip_prefix("# ")) {
            blocks.push(NoteBlock::Heading(plain_of(t)));
        } else if let Some(t) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "))
        {
            blocks.push(NoteBlock::Bullet(parse_note_spans(t.trim())));
        } else if let Some(last) = blocks.last_mut() {
            // Continuation of the block above (wrapped bullet/para).
            let extra = parse_note_spans(line);
            match last {
                NoteBlock::Bullet(spans) | NoteBlock::Para(spans) => {
                    spans.push(NoteSpan {
                        text: " ".into(),
                        bold: false,
                        code: false,
                    });
                    spans.extend(extra);
                }
                _ => blocks.push(NoteBlock::Para(extra)),
            }
        } else {
            blocks.push(NoteBlock::Para(parse_note_spans(line)));
        }
    }
    blocks
}

// --- Notification policy ---
// Ask once per version with a banner; after Later, that version only
// keeps the quiet About badge. A newer version banners again. With
// update checks off there is no nag at all, unless the user just
// asked by hand (manual check), which always answers.

pub fn update_banner_visible(
    release_version: Option<&str>,
    dismissed_version: &str,
    checks_enabled: bool,
    found_manually: bool,
) -> bool {
    let Some(version) = release_version else {
        return false;
    };
    if version == dismissed_version {
        return false;
    }
    checks_enabled || found_manually
}

/// The About badge stays while any newer release is waiting,
/// dismissed or not, so the update is findable without nagging.
pub fn update_badge_visible(release_version: Option<&str>) -> bool {
    release_version.is_some()
}

/// Download/install phases the UI reports, in order. Progress is
/// real bytes read over the asset size from the release data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UpdateProgress {
    Downloading { done: u64, total: u64 },
    Verifying,
    Installing,
}

// --- SHA-256 (small, self-contained; verified against known vectors) ---
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// MZ header plus a PE signature at the header's own offset.
pub fn is_pe_exe(bytes: &[u8]) -> bool {
    if bytes.len() < 64 || &bytes[..2] != b"MZ" {
        return false;
    }
    let off = u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]) as usize;
    bytes.get(off..off + 4) == Some(b"PE\0\0".as_slice())
}

pub fn verify_download(bytes: &[u8], asset: &ReleaseAsset) -> Result<(), String> {
    // No digest, no install: size and MZ magic alone never prove the
    // download is the release asset.
    let Some(want) = &asset.sha256 else {
        return Err(
            "release asset has no SHA-256 digest, so the download cannot be verified; not installed"
                .into(),
        );
    };
    if asset.size == 0 || bytes.len() as u64 != asset.size {
        return Err(format!(
            "download size mismatch: got {} bytes, release says {}",
            bytes.len(),
            asset.size
        ));
    }
    if !(100_000..=64 * 1024 * 1024).contains(&bytes.len()) {
        return Err("download size is not plausible for Folio.exe".into());
    }
    if !is_pe_exe(bytes) {
        return Err("download is not a Windows exe".into());
    }
    if sha256_hex(bytes) != *want {
        return Err("download SHA-256 does not match the release digest".into());
    }
    Ok(())
}

/// Read a small marker/pointer file with a hard cap and BOM
/// tolerance: an unbounded read of a planted huge file, or a BOM
/// from a text editor, must not break or hang the update flow.
pub fn read_small_text(path: &Path, cap: usize) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > cap {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(text.trim_start_matches('\u{feff}').to_string())
}

/// Write a marker file without following a pre-planted symlink,
/// and without truncating the marker that is already there: the
/// new text lands in a fresh temp file beside it and is renamed
/// over the marker, so a crash or failure mid-write leaves the
/// previous marker intact instead of an empty, unreadable one.
/// A link at the marker path is replaced itself, never followed.
fn write_marker(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static MARKER_COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && !meta.file_type().is_symlink()
        && !meta.is_file()
    {
        return Err(format!("marker path {} is not a file", path.display()));
    }
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        MARKER_COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
    ));
    let temp = PathBuf::from(temp_name);
    let written = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| format!("could not write marker {}: {e}", path.display()))?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("could not write marker {}: {e}", path.display()))
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "could not write marker {}: {error}",
            path.display()
        ));
    }
    Ok(())
}

pub fn old_exe_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(".old");
    PathBuf::from(s)
}

/// Replace `exe` with `new_exe`: running exe -> .old, new -> exe.
/// On any failure the original is restored. Caller restarts afterwards;
/// the .old file is cleaned on next launch (it is the running image
/// until then, so it cannot be deleted now).
///
/// The rollback guard is written before the swap, not after it:
/// a "staged" pending marker (attempts 0) lands first, so a crash
/// anywhere from the first rename on still leaves a marker that
/// proves the .old file is ours and arms the rollback. A swap
/// that fails and restores the original clears the marker again;
/// a swap that lands rewrites it as "swapped". A crash between
/// the renames still leaves no exe to launch — nothing can run
/// then — but the markers name the .old file as the one to
/// rename back, and that launch clears the staged marker instead
/// of rolling back an update that never landed.
pub fn replace_exe(exe: &Path, new_exe: &Path, version: &str) -> Result<(), String> {
    let old = old_exe_path(exe);
    let marker = old_marker_path(exe);
    let marker_ours =
        read_small_text(&marker, 1024).is_some_and(|text| text.trim() == "folio update");
    // An unmarked .old file is not ours to delete: it may be the
    // user's own copy. Stop before touching anything and name it.
    if old.exists() && !marker_ours {
        return Err(format!(
            "{} already exists and was not left by an update; move or delete it, then retry. Nothing was changed",
            old.display()
        ));
    }
    // Same ownership rule for the marker paths themselves: a file
    // sitting there that is not ours is never overwritten blind.
    if marker.exists() && !marker_ours {
        return Err(format!(
            "{} already exists and was not left by an update; move or delete it, then retry. Nothing was changed",
            marker.display()
        ));
    }
    let pending = pending_marker_path(exe);
    if pending.exists() && read_pending_marker(exe).is_none() {
        return Err(format!(
            "{} already exists and was not left by an update; move or delete it, then retry. Nothing was changed",
            pending.display()
        ));
    }
    // Rollback guard first, before anything moves: if it cannot
    // be written the update stops here with the original exe
    // untouched, never installed-but-unguarded.
    write_staged_pending_marker(exe, version)?;
    // From here, every failure that leaves the original exe in
    // place clears the staged marker again.
    let clear_staged = |exe: &Path| {
        if read_pending_marker(exe).is_some_and(|marker| marker.staged && marker.version == version)
        {
            let _ = std::fs::remove_file(pending_marker_path(exe));
        }
    };
    if old.exists()
        && let Err(e) = std::fs::remove_file(&old)
    {
        clear_staged(exe);
        return Err(format!(
            "could not remove previous update copy {}: {e}",
            old.display()
        ));
    }
    // Ownership marker for the .old file, so a crash after the
    // rename still proves it is ours; a marker failure aborts
    // before the exe moves, never after.
    if let Err(e) = write_marker(&marker, "folio update") {
        clear_staged(exe);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(exe, &old) {
        clear_staged(exe);
        if !marker_ours {
            let _ = std::fs::remove_file(&marker);
        }
        return Err(format!("could not move current exe aside: {e}"));
    }
    match std::fs::rename(new_exe, exe).or_else(|_| {
        std::fs::copy(new_exe, exe)
            .map(|_| ())
            .and_then(|_| {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(exe)
                    .and_then(|file| file.sync_all())
            })
            .and_then(|_| std::fs::remove_file(new_exe).or(Ok(())))
    }) {
        Ok(()) => {
            // The swap landed: record it. If this rewrite fails
            // the staged marker stays, and the next launch still
            // treats it as a pending update (the running version
            // is the marker's version), so the guard holds either
            // way and the install is not reported as failed.
            let _ = write_pending_marker(exe, version);
            Ok(())
        }
        Err(e) => {
            // Restore, and say plainly if the restore itself failed
            // instead of claiming the original is back.
            let _ = std::fs::remove_file(exe);
            match std::fs::rename(&old, exe) {
                Ok(()) => {
                    clear_staged(exe);
                    let _ = std::fs::remove_file(&marker);
                    Err(format!("could not install new exe, original restored: {e}"))
                }
                Err(restore) => Err(format!(
                    "could not install new exe ({e}) and could not restore the original ({restore}); the previous exe is at {} - rename it back to {}",
                    old.display(),
                    exe.display()
                )),
            }
        }
    }
}
fn old_marker_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(".old.marker");
    PathBuf::from(s)
}

/// Delete the previous exe left by an update, only when the update
/// itself left its marker: a user file that happens to share the
/// .old name is never deleted.
pub fn cleanup_old_exe() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_exe_at(&exe);
    }
}

fn cleanup_old_exe_at(exe: &Path) {
    let marker = old_marker_path(exe);
    let ours = read_small_text(&marker, 1024).is_some_and(|text| text.trim() == "folio update");
    if !ours {
        return;
    }
    let old = old_exe_path(exe);
    // The marker goes only when the old exe is actually gone:
    // removing it after a failed delete orphaned the .old file
    // forever, with no proof left that it was ours.
    if !old.exists() || std::fs::remove_file(&old).is_ok() {
        let _ = std::fs::remove_file(marker);
    }
}

// --- Update relaunch: pending marker + rollback ---
// Sequence: old copy downloads, verifies, writes this marker as
// "staged", swaps exe (old -> .old, new -> exe), rewrites the
// marker as "swapped", spawns the new exe with UPDATED_ARG, then
// closes cleanly. The new copy waits for the single-instance
// mutex (platform::already_running), starts, and on its first
// rendered frame clears the marker and deletes .old. If the new
// exe cannot start, the marker survives: each launch bumps its
// attempt count, and after MAX_UPDATE_ATTEMPTS launches that
// never reached a first frame, the launch rolls back to .old and
// spawns that instead. Never an "already open" dead end, never a
// silently broken install.
//
// The staged state covers a crash before or during the swap,
// which the old order (marker after the swap) left unguarded.
// A staged marker seen by a copy whose version is not the
// marker's target never swapped — or the .old file was renamed
// back by hand — so it is cleared, never rolled back. A staged
// marker seen by the target version itself means the swap landed
// and the crash came before the "swapped" rewrite, so it counts
// as a pending update like any other. Markers written by older
// Folio have no state line; they were only ever written after a
// swap, so they read as swapped.

pub const MAX_UPDATE_ATTEMPTS: u32 = 3;

fn pending_marker_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(".update-pending");
    PathBuf::from(s)
}

/// One parsed pending marker. Anything at the marker path that
/// does not parse into this shape is not ours and is never
/// acted on or overwritten.
struct PendingMarker {
    version: String,
    attempts: u32,
    confirmed: bool,
    /// Written before the swap and not yet rewritten after it.
    staged: bool,
}

fn pending_marker_text(version: &str, attempts: u32, staged: bool, confirmed: bool) -> String {
    let state = if staged { "staged" } else { "swapped" };
    let confirmed = if confirmed { "confirmed\n" } else { "" };
    format!("folio update pending\n{version}\n{attempts}\n{state}\n{confirmed}")
}

/// The marker for a swap that has landed, attempts reset.
pub fn write_pending_marker(exe: &Path, version: &str) -> Result<(), String> {
    write_marker(
        &pending_marker_path(exe),
        &pending_marker_text(version, 0, false, false),
    )
}

/// The marker written before the swap starts, attempts 0.
fn write_staged_pending_marker(exe: &Path, version: &str) -> Result<(), String> {
    write_marker(
        &pending_marker_path(exe),
        &pending_marker_text(version, 0, true, false),
    )
}

fn read_pending_marker(exe: &Path) -> Option<PendingMarker> {
    let text = read_small_text(&pending_marker_path(exe), 1024)?;
    let mut lines = text.lines();
    if lines.next()?.trim() != "folio update pending" {
        return None;
    }
    let version = lines.next()?.trim().to_string();
    let attempts = lines.next()?.trim().parse::<u32>().ok()?;
    let mut confirmed = false;
    let mut staged = false;
    for line in lines {
        match line.trim() {
            "confirmed" => confirmed = true,
            "staged" => staged = true,
            _ => {}
        }
    }
    Some(PendingMarker {
        version,
        attempts,
        confirmed,
        staged,
    })
}

/// Called once per launch before the UI starts. Returns true when
/// this launch rolled back to the previous exe (caller spawns the
/// restored exe with UPDATED_ARG and exits without opening a window).
pub fn update_launch_attempt(exe: &Path) -> bool {
    update_launch_attempt_using(exe, write_marker)
}

fn update_launch_attempt_using(
    exe: &Path,
    write_attempt: fn(&Path, &str) -> Result<(), String>,
) -> bool {
    let Some(marker) = read_pending_marker(exe) else {
        return false;
    };
    if marker.confirmed {
        // A previous launch reached its first frame but could not
        // delete the marker: the update works, never roll it back.
        let _ = std::fs::remove_file(pending_marker_path(exe));
        return false;
    }
    // Compared as versions, not strings: a tag spelled `v2.4`
    // installs a copy calling itself `2.4.0`, and string equality
    // would clear the guard on the very launch it exists for.
    if marker.staged && version_cmp(&marker.version, CURRENT_VERSION) != Some(Ordering::Equal) {
        // The swap never landed (crash before it, or the previous
        // exe was renamed back by hand): this copy is the old
        // version, still working. Clear the guard instead of
        // counting launches against an update that never ran —
        // rolling back here would restore an even older .old.
        let _ = std::fs::remove_file(pending_marker_path(exe));
        return false;
    }
    // Saturating: a crafted marker at u32::MAX must roll back or
    // clear, never panic the launch that reads it.
    let attempts = marker.attempts.saturating_add(1);
    if attempts > MAX_UPDATE_ATTEMPTS
        && (!old_exe_path(exe).exists()
            || !read_small_text(&old_marker_path(exe), 1024)
                .is_some_and(|text| text.trim() == "folio update"))
    {
        // Nothing left to roll back to: clear the stale marker
        // instead of bumping it forever.
        let _ = std::fs::remove_file(pending_marker_path(exe));
        return false;
    }
    if attempts <= MAX_UPDATE_ATTEMPTS {
        // A staged marker that reaches here belongs to this
        // version, so the swap did land; record it as swapped.
        // If the count cannot be persisted, this launch is
        // uncounted and a broken exe could restart forever
        // without reaching the rollback threshold: retry briefly
        // (a scanner holding the marker is transient), then fail
        // safe to the marked previous exe. rollback_to_old itself
        // refuses without a marked .old, in which case there is
        // nothing safer than continuing and retrying next launch.
        let text = pending_marker_text(&marker.version, attempts, false, false);
        let mut written = write_attempt(&pending_marker_path(exe), &text);
        for _ in 0..2 {
            if written.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            written = write_attempt(&pending_marker_path(exe), &text);
        }
        if written.is_err() {
            return rollback_to_old(exe);
        }
        return false;
    }
    rollback_to_old(exe)
}

/// Restore .old as the exe. The failed new exe is kept beside it as
/// .failed (never deleted blind), the marker is cleared.
/// Atomically reserve a free .failed name (create_new), so a
/// file created after an existence check is never replaced.
fn reserve_failed_path(exe: &Path) -> Option<PathBuf> {
    for n in 1..1000u32 {
        let mut candidate = exe.as_os_str().to_os_string();
        if n == 1 {
            candidate.push(".failed");
        } else {
            candidate.push(format!(".failed{n}"));
        }
        let path = PathBuf::from(candidate);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                drop(file);
                return Some(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

pub fn rollback_to_old(exe: &Path) -> bool {
    let old = old_exe_path(exe);
    // Ownership first: an unmarked .old is the user's own file and
    // is never moved over the exe, whatever a pending marker says.
    let ours = read_small_text(&old_marker_path(exe), 1024)
        .is_some_and(|text| text.trim() == "folio update");
    if !ours || !old.exists() {
        return false;
    }
    // Keep the failed exe beside the restored one, under a
    // reserved .failed name: renaming replaces only the empty
    // reservation, never a file another process created.
    let Some(failed) = reserve_failed_path(exe) else {
        return false;
    };
    if std::fs::rename(exe, &failed).is_err() {
        return false;
    }
    if std::fs::rename(&old, exe).is_err() {
        // Put the new exe back rather than leave no exe at all.
        let _ = std::fs::rename(&failed, exe);
        return false;
    }
    let _ = std::fs::remove_file(pending_marker_path(exe));
    let _ = std::fs::remove_file(old_marker_path(exe));
    true
}

/// First frame rendered after an update: the new version works, so
/// the pending marker and the previous exe can go.
pub fn confirm_update_started() {
    if let Ok(exe) = std::env::current_exe() {
        confirm_update_started_at(&exe);
    }
    cleanup_old_exe();
}

fn confirm_update_started_at(exe: &Path) {
    // Only our own marker is removed or rewritten: a file that
    // happens to share the name is the user's and stays.
    if read_pending_marker(exe).is_none() {
        return;
    }
    let marker = pending_marker_path(exe);
    if std::fs::remove_file(&marker).is_err() {
        // Marker stuck (locked file): record confirmation inside
        // it, so later launches never roll back a working update
        // just because the marker could not be deleted.
        if let Some(pending) = read_pending_marker(exe) {
            let _ = write_marker(
                &marker,
                &pending_marker_text(&pending.version, pending.attempts, pending.staged, true),
            );
        }
    }
}

/// Spawn the freshly installed exe. UPDATED_ARG tells it to wait for
/// this copy to close and free the single-instance mutex.
pub fn relaunch_updated(exe: &Path) -> Result<(), String> {
    std::process::Command::new(exe)
        .arg(UPDATED_ARG)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not reopen the updated app: {e}"))
}

/// Total budget for one update check. WinHTTP timeouts are
/// per-operation, so a server trickling bytes just under each one
/// could otherwise keep "Checking" busy for hours with no cancel.
const CHECK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

fn within_deadline(start: std::time::Instant, deadline: std::time::Duration) -> bool {
    start.elapsed() < deadline
}

pub fn check_latest() -> Result<Release, String> {
    let start = std::time::Instant::now();
    let body = https_get(RELEASES_API, 2 * 1024 * 1024, 0, &mut |_, _| {
        within_deadline(start, CHECK_DEADLINE)
    })
    .map_err(|error| {
        if error == "cancelled" && !within_deadline(start, CHECK_DEADLINE) {
            "could not reach GitHub (update check timed out; check VPN, proxy or firewall)"
                .to_string()
        } else {
            error
        }
    })?;
    let text = String::from_utf8(body).map_err(|_| "release data is not text".to_string())?;
    parse_release_json(&text)
}

/// True when this copy was installed by winget, which owns the exe
/// folder and its version tracking: in-app install stays off and
/// the user updates with `winget upgrade iK4w4.Folio`.
pub fn winget_managed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(crate::model::paths::is_winget_install))
        .unwrap_or(false)
}

/// Download + verify + install, reporting real phases: bytes downloaded over the asset size,
/// then verifying, then installing. The UI shows these instead of a
/// dead "Downloading..." label with no end in sight.
pub fn download_and_install_progress(
    release: &Release,
    progress: &mut dyn FnMut(UpdateProgress) -> bool,
) -> Result<PathBuf, String> {
    if winget_managed() {
        return Err(
            "Folio was installed with winget; update with: winget upgrade iK4w4.Folio".into(),
        );
    }
    let asset = release.asset.as_ref().ok_or(
        "this release has no Folio.exe asset to install; use View release to download it by hand",
    )?;
    let total = asset.size;
    if !progress(UpdateProgress::Downloading { done: 0, total }) {
        return Err("cancelled".into());
    }
    let bytes = https_get(&asset.url, 64 * 1024 * 1024, total, &mut |done, total| {
        progress(UpdateProgress::Downloading { done, total })
    })?;
    if !progress(UpdateProgress::Verifying) {
        return Err("cancelled".into());
    }
    verify_download(&bytes, asset)?;
    let exe = std::env::current_exe().map_err(|e| format!("own exe path unknown: {e}"))?;
    let dir = exe
        .parent()
        .ok_or("own exe has no folder")?
        .join("Folio-update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("update folder: {e}"))?;
    // Unique staging name, created exclusively: a pre-planted file or
    // junction at a predictable path is never written through.
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);
    let staged = dir.join(format!(
        "Folio-new-{}-{}.exe",
        std::process::id(),
        STAGE_COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
    ));
    let write_staged = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .map_err(|e| format!("write update: {e}"))?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("write update: {e}"))
    })();
    if let Err(e) = write_staged {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    // Re-verify the staged file from disk, not just the bytes in
    // memory, so what gets installed is what was checked.
    let staged_bytes = std::fs::read(&staged).map_err(|e| format!("read staged update: {e}"))?;
    if let Err(e) = verify_download(&staged_bytes, asset) {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    if !progress(UpdateProgress::Installing) {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_dir(&dir);
        return Err("cancelled".into());
    }
    // replace_exe writes the rollback guard before the swap, so
    // a marker failure stops the install with the original exe
    // untouched instead of leaving an installed-but-unguarded
    // update behind.
    if let Err(e) = replace_exe(&exe, &staged, &release.version) {
        // No 3.9 MB staged copy left behind after a failed install.
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_dir(&dir);
        return Err(e);
    }
    // Verify the bytes that actually landed: the staged pathname
    // was writable between its check and the swap. A mismatch is
    // rolled back, never relaunched.
    let installed_ok = std::fs::read(&exe)
        .map_err(|e| format!("read installed update: {e}"))
        .and_then(|bytes| verify_download(&bytes, asset));
    if let Err(e) = installed_ok {
        let restored = rollback_to_old(&exe);
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_dir(&dir);
        return Err(if restored {
            format!("installed update failed verification ({e}); the previous version was restored")
        } else {
            format!("installed update failed verification ({e}); automatic rollback failed")
        });
    }
    let _ = std::fs::remove_dir(&dir);
    Ok(exe)
}

/// Plain-words WinHTTP failure: stage + code, so a screenshot of the
/// failure is enough to diagnose it. Codes are ERROR_WINHTTP_*.
#[cfg_attr(not(windows), allow(dead_code))]
fn winhttp_error(stage: &str, code: u32) -> String {
    let what = match code {
        12002 => "timed out",
        12007 => "name not resolved (DNS)",
        12017 => "operation cancelled",
        12029 => "cannot connect",
        12030 => "connection error",
        12031 => "connection reset",
        12044 => "client certificate needed",
        12152 => "invalid server response",
        12156 => "redirect failed",
        12175 => "secure connection failed (TLS/certificate)",
        _ => "network error",
    };
    format!(
        "could not reach GitHub ({stage} failed, WinHTTP {code}: {what}; check VPN, proxy or firewall)"
    )
}

/// Failures worth one automatic retry: a dropped or timed-out
/// connection on a slow/filtered link often succeeds right after.
#[cfg_attr(not(windows), allow(dead_code))]
fn winhttp_transient(code: u32) -> bool {
    matches!(code, 12002 | 12029 | 12030 | 12031 | 12152)
}

fn https_get(
    url: &str,
    max_bytes: usize,
    expected_total: u64,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<Vec<u8>, String> {
    match https_get_once(url, max_bytes, expected_total, progress, 0) {
        Err((msg, true)) => {
            // One retry for transient network failures only; a
            // cancelled or refused request is never repeated.
            if msg == "cancelled" {
                return Err(msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(1500));
            https_get_once(url, max_bytes, expected_total, progress, 0).map_err(|(m, _)| m)
        }
        other => other.map_err(|(m, _)| m),
    }
}

/// Err is (message, transient): transient marks the one-retry set.
#[cfg(windows)]
fn https_get_once(
    url: &str,
    max_bytes: usize,
    expected_total: u64,
    progress: &mut dyn FnMut(u64, u64) -> bool,
    redirects: u32,
) -> Result<Vec<u8>, (String, bool)> {
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::PCWSTR;
    if !update_url_allowed(url) {
        return Err(("update URL host is not allowed".into(), false));
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or(("only https update URLs are allowed".to_string(), false))?;
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h.to_string(), format!("/{p}")),
        None => (rest.to_string(), "/".to_string()),
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let agent = wide(&format!("Folio/{CURRENT_VERSION}"));
    let host_w = wide(&host);
    let path_w = wide(&path);
    let verb_w = wide("GET");
    let headers_w =
        wide("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n");
    unsafe {
        let last_error = || windows::Win32::Foundation::GetLastError().0;
        // Automatic proxy honors the per-user Windows proxy a VPN
        // or filtering app sets; if that mode will not open, fall
        // back to the WinHTTP registry configuration (the same
        // order the other apps' transports use).
        let mut session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            session = WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if session.is_null() {
            let code = last_error();
            return Err((winhttp_error("open", code), winhttp_transient(code)));
        }
        // Offer TLS 1.2 + 1.3 explicitly (the Windows 11 default)
        // instead of inheriting a machine-wide
        // DefaultSecureProtocols registry value that may pin an
        // older set. Best effort: WinHTTP without TLS 1.3 rejects
        // the flag and keeps its system default.
        let protocols: u32 =
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        let _ = WinHttpSetOption(
            Some(session as *const std::ffi::c_void),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&protocols.to_ne_bytes()),
        );
        // Happy Eyeballs: do not stall on a dead IPv6 route when
        // IPv4 would answer. Best effort on older Windows.
        let fast: u32 = 1;
        let _ = WinHttpSetOption(
            Some(session as *const std::ffi::c_void),
            WINHTTP_OPTION_IPV6_FAST_FALLBACK,
            Some(&fast.to_ne_bytes()),
        );
        // Slow links: generous receive timeout; progress is per
        // chunk, so a 300 kbps download of the exe still reports.
        let _ = WinHttpSetTimeouts(session, 10000, 10000, 15000, 60000);
        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), 443, 0);
        if connect.is_null() {
            let code = last_error();
            let _ = WinHttpCloseHandle(session);
            return Err((winhttp_error("connect", code), winhttp_transient(code)));
        }
        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let code = last_error();
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err((winhttp_error("request", code), winhttp_transient(code)));
        }
        // Never let WinHTTP follow a Location past the host
        // allowlist: redirects are handled below, one validated
        // hop at a time. Failing to disable them fails closed.
        let disable_redirects: u32 = WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(
            Some(request as *const std::ffi::c_void),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_redirects.to_ne_bytes()),
        )
        .is_err()
        {
            let code = last_error();
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err((winhttp_error("request", code), winhttp_transient(code)));
        }
        let sent = WinHttpSendRequest(
            request,
            Some(&headers_w[..headers_w.len() - 1]),
            None,
            0,
            0,
            0,
        );
        enum Response {
            Body(Vec<u8>),
            Redirect(String),
        }
        let result = (|| -> Result<Response, (String, bool)> {
            if sent.is_err() {
                let code = last_error();
                return Err((winhttp_error("send", code), winhttp_transient(code)));
            }
            if WinHttpReceiveResponse(request, std::ptr::null_mut()).is_err() {
                let code = last_error();
                return Err((winhttp_error("receive", code), winhttp_transient(code)));
            }
            let mut status: u32 = 0;
            let mut len = 4u32;
            let _ = WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut std::ffi::c_void),
                &mut len,
                std::ptr::null_mut(),
            );
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if redirects >= 5 {
                    return Err(("too many update redirects".into(), false));
                }
                // Size first (bytes, including the terminator),
                // then the Location text itself.
                let mut location_len = 0u32;
                let _ = WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    None,
                    &mut location_len,
                    std::ptr::null_mut(),
                );
                if !(2..=8192).contains(&location_len) || !location_len.is_multiple_of(2) {
                    return Err((
                        format!("GitHub answered HTTP {status} without a usable redirect"),
                        false,
                    ));
                }
                let mut location_w = vec![0u16; location_len as usize / 2];
                if WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(location_w.as_mut_ptr() as *mut std::ffi::c_void),
                    &mut location_len,
                    std::ptr::null_mut(),
                )
                .is_err()
                {
                    let code = last_error();
                    return Err((winhttp_error("redirect", code), winhttp_transient(code)));
                }
                let end = location_w
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(location_w.len());
                let Ok(location) = String::from_utf16(&location_w[..end]) else {
                    return Err(("update redirect is not valid text".into(), false));
                };
                let Some(target) = update_redirect_target(&location) else {
                    return Err(("update redirect URL host is not allowed".into(), false));
                };
                return Ok(Response::Redirect(target));
            }
            if status == 404 {
                return Err(("no GitHub release found yet".into(), false));
            }
            if !(200..300).contains(&status) {
                // 403/429 from the API is almost always the
                // unauthenticated rate limit (60/hour per IP; a
                // shared VPN exit burns it fast). Never retried
                // immediately: that only extends the limit.
                let msg = match status {
                    403 | 429 => format!(
                        "GitHub rate limit hit (HTTP {status}); wait a while and check again"
                    ),
                    407 => "proxy needs sign-in (HTTP 407)".to_string(),
                    _ => format!("GitHub answered HTTP {status}"),
                };
                return Err((msg, false));
            }
            let mut out = Vec::new();
            let mut buf = [0u8; 16384];
            loop {
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request,
                    buf.as_mut_ptr() as *mut std::ffi::c_void,
                    buf.len() as u32,
                    &mut read,
                )
                .is_err()
                {
                    let code = last_error();
                    return Err((winhttp_error("read", code), winhttp_transient(code)));
                }
                if read == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..read as usize]);
                if out.len() > max_bytes {
                    return Err(("download larger than allowed".into(), false));
                }
                if !progress(out.len() as u64, expected_total) {
                    return Err(("cancelled".into(), false));
                }
            }
            Ok(Response::Body(out))
        })();
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        match result {
            Ok(Response::Body(body)) => Ok(body),
            // Handles are closed first: the next hop is a fresh
            // connection to the validated host.
            Ok(Response::Redirect(target)) => {
                https_get_once(&target, max_bytes, expected_total, progress, redirects + 1)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(not(windows))]
fn https_get_once(
    _url: &str,
    _max_bytes: usize,
    _expected_total: u64,
    _progress: &mut dyn FnMut(u64, u64) -> bool,
    _redirects: u32,
) -> Result<Vec<u8>, (String, bool)> {
    Err(("update check runs on Windows only".into(), false))
}

/// Where the update flow stands, as the UI reports it.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: u64,
    },
    Verifying {
        release: Release,
    },
    Installing {
        release: Release,
    },
    Failed(String),
}

impl UpdateStatus {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            UpdateStatus::Checking
                | UpdateStatus::Downloading { .. }
                | UpdateStatus::Verifying { .. }
                | UpdateStatus::Installing { .. }
        )
    }
    pub fn release(&self) -> Option<&Release> {
        match self {
            UpdateStatus::Available(r)
            | UpdateStatus::Downloading { release: r, .. }
            | UpdateStatus::Verifying { release: r }
            | UpdateStatus::Installing { release: r } => Some(r),
            _ => None,
        }
    }
    /// One plain line for About/Preferences.
    pub fn label(&self) -> String {
        match self {
            UpdateStatus::Idle => format!("Folio {CURRENT_VERSION}"),
            UpdateStatus::Checking => "Checking for updates…".into(),
            UpdateStatus::UpToDate => {
                format!("Folio {CURRENT_VERSION} is up to date")
            }
            UpdateStatus::Available(r) => format!("Folio {} is available", r.version),
            UpdateStatus::Downloading { done, total, .. } => {
                if *total > 0 {
                    format!(
                        "Downloading… {}%",
                        (done.saturating_mul(100) / total).min(100)
                    )
                } else {
                    "Downloading…".into()
                }
            }
            UpdateStatus::Verifying { .. } => "Verifying download…".into(),
            UpdateStatus::Installing { .. } => "Installing…".into(),
            UpdateStatus::Failed(e) => format!("Update failed — {e}"),
        }
    }
}

/// Release notes as plain lines for the About card: headings and
/// bullets kept, markup stripped (see parse_notes).
pub fn notes_plain(notes: &str) -> String {
    let mut out = String::new();
    for block in parse_notes(notes) {
        match block {
            NoteBlock::Heading(t) | NoteBlock::Section(t) => {
                out.push_str(&t);
                out.push('\n');
            }
            NoteBlock::Bullet(spans) => {
                out.push_str("• ");
                for span in spans {
                    out.push_str(&span.text);
                }
                out.push('\n');
            }
            NoteBlock::Para(spans) => {
                for span in spans {
                    out.push_str(&span.text);
                }
                out.push('\n');
            }
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pe_fixture() -> Vec<u8> {
        let mut bytes = vec![0u8; 200_000];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
        bytes[128..132].copy_from_slice(b"PE\0\0");
        bytes
    }

    #[test]
    fn check_deadline_bounds_a_trickling_response() {
        let start = std::time::Instant::now();
        assert!(within_deadline(start, std::time::Duration::from_secs(60)));
        assert!(!within_deadline(start, std::time::Duration::from_millis(0)));
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
        assert!(is_newer("0.1.0", "0.1.0-beta"));
        assert!(!is_newer("junk", "0.1.0"));
    }

    #[test]
    fn asset_pick_prefers_exact_exe() {
        let mk = |name: &str| ReleaseAsset {
            name: name.into(),
            url: "https://example.invalid/x".into(),
            size: 1,
            sha256: None,
        };
        let assets = vec![mk("Folio.7z"), mk("other.exe"), mk("Folio.exe")];
        assert_eq!(pick_asset(&assets).unwrap().name, "Folio.exe");
        assert!(pick_asset(&[mk("Folio.7z")]).is_none());
        assert!(pick_asset(&[mk("other.exe")]).is_none());
    }

    #[test]
    fn release_json_parses_digest() {
        let text = r#"{"tag_name":"v0.2.0","body":"notes","assets":[
          {"name":"Folio.exe","browser_download_url":"https://github.com/iK4w4/Folio/releases/download/v0.2.0/Folio.exe","size":3,"digest":"sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}]}"#;
        let r = parse_release_json(text).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(
            r.asset.unwrap().sha256.as_deref(),
            Some(&"a".repeat(64)[..])
        );
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn download_needs_digest_and_github_host() {
        let bytes = &pe_fixture();
        let no_digest = ReleaseAsset {
            name: "Folio.exe".into(),
            url: "https://github.com/x".into(),
            size: bytes.len() as u64,
            sha256: None,
        };
        assert!(verify_download(bytes, &no_digest).is_err());
        let with_digest = ReleaseAsset {
            sha256: Some(sha256_hex(bytes)),
            ..no_digest.clone()
        };
        assert!(verify_download(bytes, &with_digest).is_ok());
        assert!(update_url_allowed("https://github.com/iK4w4/Folio/x"));
        assert!(update_url_allowed(
            "https://release-assets.githubusercontent.com/x"
        ));
        assert!(!update_url_allowed("https://example.invalid/x"));
        assert!(!update_url_allowed("https://github.com@example.invalid/x"));
        assert!(!update_url_allowed("http://github.com/x"));
    }

    #[test]
    fn every_redirect_target_is_revalidated() {
        let allowed = "https://release-assets.githubusercontent.com/signed-asset";
        assert_eq!(update_redirect_target(allowed).as_deref(), Some(allowed));
        for location in [
            "https://example.invalid/Folio.exe",
            "https://github.com@example.invalid/Folio.exe",
            "http://github.com/iK4w4/Folio/Folio.exe",
            "/iK4w4/Folio/releases/download/Folio.exe",
        ] {
            assert_eq!(update_redirect_target(location), None, "{location}");
        }
    }

    #[test]
    fn notes_render_without_raw_markdown() {
        let notes = "## What's different since 0.2.0\n\n### Added\n\n- **152 settings** — each with a reason,\n  wrapped onto a second line.\n- See [Releases](https://github.com/x) and `code` and *plain*.\n\n### Fixed\n\n- **GPU counted** — in game.\n";
        let blocks = parse_notes(notes);
        assert_eq!(
            blocks[0],
            NoteBlock::Heading("What's different since 0.2.0".into())
        );
        assert_eq!(blocks[1], NoteBlock::Section("Added".into()));
        let NoteBlock::Bullet(spans) = &blocks[2] else {
            panic!("bullet")
        };
        assert_eq!(spans[0].text, "152 settings");
        assert!(spans[0].bold);
        let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert!(joined.contains("wrapped onto a second line"), "{joined}");
        assert!(!joined.contains("**"));
        let NoteBlock::Bullet(spans) = &blocks[3] else {
            panic!("bullet")
        };
        let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "See Releases and code and plain.");
        assert!(spans.iter().any(|s| s.code && s.text == "code"));
        assert_eq!(blocks[4], NoteBlock::Section("Fixed".into()));
        // No block anywhere carries visible markup.
        for block in &blocks {
            let text = format!("{block:?}");
            assert!(!text.contains("##") && !text.contains("**"), "{text}");
        }
    }

    #[test]
    fn prerelease_tag_is_refused_even_unflagged() {
        let text = r#"{"tag_name":"v9.9.9-beta","prerelease":false,"assets":[]}"#;
        assert!(parse_release_json(text).is_err());
        let text = r#"{"tag_name":" v9.9.9 ","assets":[]}"#;
        assert_eq!(parse_release_json(text).unwrap().version, "9.9.9");
    }

    #[test]
    fn banner_asks_once_per_version_badge_stays() {
        // New version, checks on: banner.
        assert!(update_banner_visible(Some("0.3.1"), "", true, false));
        // Dismissed that version: no banner, badge stays.
        assert!(!update_banner_visible(Some("0.3.1"), "0.3.1", true, false));
        assert!(update_badge_visible(Some("0.3.1")));
        // Newer than dismissed: banner again.
        assert!(update_banner_visible(Some("0.3.2"), "0.3.1", true, false));
        // Checks off: no nag; manual find still answers.
        assert!(!update_banner_visible(Some("0.3.1"), "", false, false));
        assert!(update_banner_visible(Some("0.3.1"), "", false, true));
        assert!(!update_banner_visible(None, "", true, true));
        assert!(!update_badge_visible(None));
    }

    #[test]
    fn pending_update_rolls_back_after_failed_starts() {
        let dir = std::env::temp_dir().join(format!("folio-pend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        write_pending_marker(&exe, "0.3.1").unwrap();
        // Launches that never confirm: first MAX attempts pass.
        for _ in 0..MAX_UPDATE_ATTEMPTS {
            assert!(!update_launch_attempt(&exe));
        }
        // Next launch rolls back: old exe restored, new kept aside.
        assert!(update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed")).unwrap(),
            b"MZ-new"
        );
        assert!(!pending_marker_path(&exe).exists());
        // No marker: ordinary launch, nothing touched.
        assert!(!update_launch_attempt(&exe));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_and_rollback() {
        let dir = std::env::temp_dir().join(format!("folio-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        let new = dir.join("new.exe");
        std::fs::write(&exe, b"MZ-old").unwrap();
        std::fs::write(&new, b"MZ-new").unwrap();
        replace_exe(&exe, &new, "0.3.1").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-new");
        assert_eq!(std::fs::read(old_exe_path(&exe)).unwrap(), b"MZ-old");
        // The guard was written before the swap and rewritten as
        // swapped after it, attempts still 0.
        let marker = read_pending_marker(&exe).unwrap();
        assert_eq!(marker.version, "0.3.1");
        assert_eq!(marker.attempts, 0);
        assert!(!marker.staged);
        assert!(!marker.confirmed);
        // Missing staged file: original must come back, and the
        // staged guard for the failed swap must not survive it.
        assert!(replace_exe(&exe, &dir.join("missing.exe"), "0.3.2").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-new");
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_marker_that_never_swapped_is_cleared_not_rolled_back() {
        let dir = std::env::temp_dir().join(format!("folio-staged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        // Crash after the staged marker, before the swap: this
        // copy is still the old version, and a marked .old from
        // an even earlier update is still lying around. The next
        // launch must clear the guard, never roll back to .old.
        std::fs::write(&exe, b"MZ-old").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-older").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        write_staged_pending_marker(&exe, "999.0.0").unwrap();
        assert!(!update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(std::fs::read(old_exe_path(&exe)).unwrap(), b"MZ-older");
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_marker_on_the_target_version_still_rolls_back() {
        let dir = std::env::temp_dir().join(format!("folio-staged-swapped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        // Crash after the swap, before the "swapped" rewrite: the
        // running copy is the marker's target version, so the
        // staged marker is a live guard and failed starts roll
        // back exactly like a swapped one.
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        write_staged_pending_marker(&exe, CURRENT_VERSION).unwrap();
        for _ in 0..MAX_UPDATE_ATTEMPTS {
            assert!(!update_launch_attempt(&exe));
        }
        // The first counted launch recorded the swap as landed.
        assert!(!read_pending_marker(&exe).unwrap().staged);
        assert!(update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_marker_version_spelling_and_huge_attempts() {
        let dir =
            std::env::temp_dir().join(format!("folio-staged-spelling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        // The tag's spelling is not the copy's spelling: this
        // staged marker still belongs to the running version, so
        // the launch counts instead of clearing the guard.
        write_staged_pending_marker(&exe, &format!("v{CURRENT_VERSION}")).unwrap();
        assert!(!update_launch_attempt(&exe));
        let marker = read_pending_marker(&exe).unwrap();
        assert_eq!(marker.attempts, 1);
        assert!(!marker.staged);
        // A crafted attempt count at the ceiling rolls back
        // instead of overflowing the launch.
        std::fs::write(
            pending_marker_path(&exe),
            format!(
                "folio update pending\n{CURRENT_VERSION}\n{}\nswapped\n",
                u32::MAX
            ),
        )
        .unwrap();
        assert!(update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_marker_without_state_reads_as_swapped() {
        let dir = std::env::temp_dir().join(format!("folio-legacy-marker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        // Older Folio wrote the marker only after the swap and
        // with no state line: even though its version is not this
        // copy's, it is a live guard, never a never-swapped one.
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        std::fs::write(
            pending_marker_path(&exe),
            format!("folio update pending\n0.0.1\n{MAX_UPDATE_ATTEMPTS}\n"),
        )
        .unwrap();
        assert!(update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_file_at_a_marker_path_blocks_the_install_untouched() {
        let dir = std::env::temp_dir().join(format!("folio-marker-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        let new = dir.join("new.exe");
        std::fs::write(&exe, b"MZ-old").unwrap();
        std::fs::write(&new, b"MZ-new").unwrap();
        // A file at the pending-marker path that is not ours is
        // never overwritten to arm the guard.
        std::fs::write(pending_marker_path(&exe), b"user text").unwrap();
        assert!(replace_exe(&exe, &new, "0.3.1").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(std::fs::read(&new).unwrap(), b"MZ-new");
        assert_eq!(
            std::fs::read(pending_marker_path(&exe)).unwrap(),
            b"user text"
        );
        // Same for the .old ownership marker path.
        std::fs::remove_file(pending_marker_path(&exe)).unwrap();
        std::fs::write(old_marker_path(&exe), b"user text").unwrap();
        assert!(replace_exe(&exe, &new, "0.3.1").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(std::fs::read(old_marker_path(&exe)).unwrap(), b"user text");
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_without_exe_asset_still_parses() {
        // Up to date (or newer) with no exe attached: the check
        // answers with the version instead of failing outright.
        let text = r#"{"tag_name":"v0.3.1","body":"notes","assets":[]}"#;
        let r = parse_release_json(text).unwrap();
        assert_eq!(r.version, "0.3.1");
        assert!(r.asset.is_none());
        assert!(!is_newer(&r.version, "0.3.1"));
    }

    #[test]
    fn unmarked_old_and_failed_files_are_never_deleted() {
        let dir = std::env::temp_dir().join(format!("folio-unmarked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        let new = dir.join("new.exe");
        std::fs::write(&exe, b"MZ-old").unwrap();
        std::fs::write(&new, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"user copy").unwrap();
        // Unmarked .old blocks the install and survives untouched.
        assert!(replace_exe(&exe, &new, "0.3.1").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(std::fs::read(old_exe_path(&exe)).unwrap(), b"user copy");
        // Unmarked .old is never rolled back over the exe either.
        assert!(!rollback_to_old(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(std::fs::read(old_exe_path(&exe)).unwrap(), b"user copy");
        // Marked .old rolls back, keeping an existing .failed.
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        std::fs::write(dir.join("Folio.exe.failed"), b"user failed").unwrap();
        assert!(rollback_to_old(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"user copy");
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed")).unwrap(),
            b"user failed"
        );
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed2")).unwrap(),
            b"MZ-old"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_attempt_write_rolls_back_to_the_marked_old_exe() {
        let dir = std::env::temp_dir().join(format!("folio-write-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        write_pending_marker(&exe, CURRENT_VERSION).unwrap();
        fn refuse_write(_: &Path, _: &str) -> Result<(), String> {
            Err("disk full".into())
        }
        // An uncounted launch must not repeat forever: the marked
        // previous exe is restored instead.
        assert!(update_launch_attempt_using(&exe, refuse_write));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-old");
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed")).unwrap(),
            b"MZ-new"
        );
        assert!(!pending_marker_path(&exe).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exhausted_failed_names_preserve_every_existing_file() {
        let dir = std::env::temp_dir().join(format!("folio-failed-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        std::fs::write(dir.join("Folio.exe.failed"), b"keep").unwrap();
        for n in 2..=999 {
            std::fs::write(dir.join(format!("Folio.exe.failed{n}")), b"keep").unwrap();
        }
        assert!(!rollback_to_old(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-new");
        assert_eq!(std::fs::read(old_exe_path(&exe)).unwrap(), b"MZ-old");
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed999")).unwrap(),
            b"keep"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirmed_marker_never_rolls_back_and_bom_is_tolerated() {
        let dir = std::env::temp_dir().join(format!("folio-confirmed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(&exe, b"MZ-new").unwrap();
        std::fs::write(old_exe_path(&exe), b"MZ-old").unwrap();
        // BOM + attempts past the limit, but confirmed: no rollback.
        std::fs::write(
            pending_marker_path(&exe),
            "\u{feff}folio update pending\n0.3.1\n9\nconfirmed\n",
        )
        .unwrap();
        assert!(!update_launch_attempt(&exe));
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-new");
        // Cleanup keeps the marker when the old exe cannot go:
        // a directory at the .old path cannot be removed as a file.
        std::fs::remove_file(old_exe_path(&exe)).unwrap();
        std::fs::create_dir(old_exe_path(&exe)).unwrap();
        std::fs::write(old_marker_path(&exe), b"folio update").unwrap();
        cleanup_old_exe_at(&exe);
        assert!(old_marker_path(&exe).exists());
        // A pending-marker name holding user text is never deleted
        // or rewritten by the first-frame confirmation.
        std::fs::write(pending_marker_path(&exe), b"user text").unwrap();
        confirm_update_started_at(&exe);
        assert_eq!(
            std::fs::read(pending_marker_path(&exe)).unwrap(),
            b"user text"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn winhttp_errors_name_stage_and_code() {
        let e = winhttp_error("send", 12029);
        assert!(e.contains("send failed"), "{e}");
        assert!(e.contains("12029"), "{e}");
        assert!(e.contains("cannot connect"), "{e}");
        assert!(winhttp_error("receive", 12002).contains("timed out"));
        assert!(winhttp_error("read", 12175).contains("TLS"));
        assert!(winhttp_error("open", 99999).contains("network error"));
        for code in [12002, 12029, 12030, 12031, 12152] {
            assert!(winhttp_transient(code), "{code}");
        }
        for code in [12007, 12017, 12044, 12175, 0] {
            assert!(!winhttp_transient(code), "{code}");
        }
    }
}

#[cfg(test)]
mod hostile_payload_tests {
    use super::*;

    #[test]
    fn unclosed_markers_stay_literal() {
        for text in ["[".repeat(5_000), "`".repeat(5_000), "**".repeat(2_000)] {
            let spans = parse_note_spans(&text);
            let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(joined, text);
        }
        // A real link after bare brackets still parses.
        let spans = parse_note_spans("[[see [docs](https://example.com)]]");
        let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "[see [docs]]");
    }

    #[test]
    fn malformed_release_payloads_are_refused_or_bounded() {
        for bad in [
            "",
            "null",
            "[]",
            "{}",
            "{\"tag_name\": 3}",
            "{\"tag_name\": \"v1.2.3.4.5.6.7.8.9\"}",
            "{\"tag_name\": \"vv1.2.3\"}",
            "{\"tag_name\": \"v1.2.3-beta\"}",
            "{\"tag_name\": \"v1.2.3\", \"draft\": true}",
            "{\"tag_name\": \"v1.2.3\", \"prerelease\": true}",
        ] {
            assert!(parse_release_json(bad).is_err(), "{bad}");
        }
        // Wrong-typed fields degrade; only Folio.exe on a GitHub
        // host is picked, however many assets precede it.
        let mut assets = String::new();
        for i in 0..5_000 {
            assets.push_str(&format!(
                "{{\"name\":\"x{i}.exe\",\"browser_download_url\":\"https://github.com/a/b\"}},"
            ));
        }
        assets.push_str(
            "{\"name\":\"Folio.exe\",\"browser_download_url\":\"https://github.com/iK4w4/Folio/releases/download/v9.9.9/Folio.exe\",\"size\":\"big\",\"digest\":\"sha256:XYZ\"}",
        );
        let payload = format!(
            "{{\"tag_name\":\"v9.9.9\",\"body\":42,\"html_url\":\"https://evil.example/x\",\"assets\":[{assets}]}}"
        );
        let release = parse_release_json(&payload).unwrap();
        assert_eq!(release.version, "9.9.9");
        assert_eq!(release.notes, "");
        assert_eq!(release.html_url, RELEASES_PAGE);
        let asset = release.asset.unwrap();
        assert_eq!(asset.size, 0);
        assert_eq!(asset.sha256, None);
        // A userinfo-spoofed host is not GitHub.
        assert!(!update_url_allowed(
            "https://github.com@evil.example/Folio.exe"
        ));
        assert!(!update_url_allowed(
            "https://github.com.evil.example/Folio.exe"
        ));
    }

    #[test]
    fn failed_name_reservations_are_exclusive() {
        let dir = std::env::temp_dir().join(format!("folio-failed-reserve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Folio.exe");
        std::fs::write(dir.join("Folio.exe.failed"), b"user").unwrap();
        let a = reserve_failed_path(&exe).unwrap();
        let b = reserve_failed_path(&exe).unwrap();
        assert_ne!(a, b);
        assert_eq!(
            std::fs::read(dir.join("Folio.exe.failed")).unwrap(),
            b"user"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
