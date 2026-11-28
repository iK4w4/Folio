use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use chrono::{Local, TimeZone};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

mod error;
use error::FolioError;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Note {
    #[serde(rename = "fileName")]
    file_name: String,
    folder: String,
    content: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "modifiedAt")]
    modified_at: String,
    #[serde(default)]
    pinned: bool,
    /// On-disk size of the .md file in bytes.
    #[serde(rename = "sizeBytes", default)]
    size_bytes: u64,
    /// Stable hash of the on-disk content (see content_hash). The
    /// frontend hands it back to save_note as `expectedHash` so a save
    /// can detect that the file changed underneath the editor.
    #[serde(rename = "contentHash", default)]
    content_hash: String,
    /// Why the content could not be read, when it could not:
    /// "unreadable" | "too_large" | "duplicate_name". None when the
    /// note read cleanly. A note with a load error is shown read-only
    /// and is never written into the backup as an empty body.
    #[serde(rename = "loadError", default)]
    load_error: Option<String>,
    /// False when the bare file name fails is_safe_bare_md_name or is a
    /// duplicate of another note's name (repair_note_name fixes it).
    #[serde(rename = "nameValid", default = "default_true")]
    name_valid: bool,
    /// True when the file was not clean UTF-8 (UTF-16 or a legacy
    /// single-byte encoding) and saving will rewrite it as UTF-8.
    #[serde(rename = "needsTranscode", default)]
    needs_transcode: bool,
    /// When the note was moved to Trash (RFC3339), from the trash
    /// registry. Only get_trash populates it — the frontend restores
    /// "most recently trashed" by this, not by content mtime. Empty
    /// everywhere else and omitted from the payload when empty.
    #[serde(rename = "trashedAt", default, skip_serializing_if = "String::is_empty")]
    trashed_at: String,
}

fn default_true() -> bool {
    true
}

/// FNV-1a (64-bit) over the content bytes, as fixed-width hex.
///
/// Deliberately NOT std's DefaultHasher: that is keyed per process, so
/// hashes would differ between runs and the frontend's stored baseline
/// (and the watcher's own-write table) would never match. FNV-1a is
/// stable across runs and more than collision-resistant enough for
/// change detection on a single user's notes.
fn content_hash(content: &str) -> String {
    fnv1a_hex(content.as_bytes())
}

/// FNV-1a (64-bit) over raw bytes, as 16 lowercase hex chars. Shared by
/// content_hash, the backup integrity trailer (C7) and the draft body
/// file names (R20) — one implementation so every side agrees.
fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// NFC-normalize a name for identity comparisons: the same note name
/// can arrive NFC- or NFD-encoded depending on which OS/tool created
/// the file, and byte-wise comparison would treat them as two names.
fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// The identity key for a bare note name: NFC + lowercase (NTFS is
/// case-insensitive, so case variants are the same note).
fn name_identity(file_name: &str) -> String {
    nfc(file_name).to_lowercase()
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FolderInfo {
    name: String,
    count: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    #[serde(default = "default_theme")]
    theme: String,
    /// Folio palette id (see src/lib/themes.ts). The liquid-glass
    /// intensity (0-100, default 70) drives the frosted look.
    #[serde(default = "default_palette")]
    palette: String,
    #[serde(default = "default_zoom")]
    zoom: u32,
    /// Editor font family — 'system' | 'serif' | 'mono'.
    #[serde(rename = "editorFontFamily", default = "default_editor_font_family")]
    editor_font_family: String,
    /// Bold interface text. The note text itself is never bolded by this.
    #[serde(rename = "uiBold", default)]
    ui_bold: bool,
    #[serde(rename = "spellCheck", default = "default_spell_check")]
    spell_check: bool,
    #[serde(rename = "lineNumbers", default)]
    line_numbers: bool,
    /// Liquid-glass intensity (0-100). Settings files without this field
    /// still parse, using the default.
    #[serde(default = "default_glassiness")]
    glassiness: u32,
    /// Editor text size in px (12-26). Settings files without this field
    /// parse with 14.
    #[serde(rename = "editorFontSize", default = "default_editor_font_size")]
    editor_font_size: u32,
    /// Editor layout: 'edit' | 'split' | 'preview'. Settings files
    /// without this field parse with 'edit'.
    #[serde(rename = "viewMode", default = "default_view_mode")]
    view_mode: String,
    /// Settings schema version. Written on every save; migrate_settings
    /// upgrades older files on load.
    #[serde(default = "default_settings_version")]
    version: u32,
}

fn default_view_mode() -> String {
    "edit".to_string()
}

fn default_settings_version() -> u32 {
    1
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_palette() -> String {
    "forest".to_string()
}

fn default_zoom() -> u32 {
    100
}

fn default_spell_check() -> bool {
    true
}

fn default_glassiness() -> u32 {
    70
}

fn default_editor_font_size() -> u32 {
    14
}

fn default_editor_font_family() -> String {
    "system".to_string()
}

/// The factory defaults, in one place.
///
/// The per-field `#[serde(default = "...")]` helpers above and this impl
/// must agree, otherwise a settings.json written by the app and a missing
/// settings.json would produce two different "default" states. A single
/// `Default` also means a new field can never break a struct literal.
impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            theme: default_theme(),
            palette: default_palette(),
            zoom: default_zoom(),
            editor_font_family: default_editor_font_family(),
            ui_bold: false,
            spell_check: default_spell_check(),
            line_numbers: false,
            glassiness: default_glassiness(),
            editor_font_size: default_editor_font_size(),
            view_mode: default_view_mode(),
            version: default_settings_version(),
        }
    }
}

/// Upgrade a loaded settings value to the current schema version.
///
/// v1 is the first versioned schema and needs no transformation — the
/// chain exists so a future field rename/remap lands as a `0 => …` /
/// `1 => …` step here instead of silently reinterpreting old files.
fn migrate_settings(mut s: AppSettings) -> AppSettings {
    match s.version {
        0 => {
            // Pre-versioning files (the field was absent): they are v1
            // by definition — every field they can carry exists in v1.
            s.version = 1;
        }
        _ => {}
    }
    s
}

/// Cap on note content accepted over IPC (album-of-text sanity bound).
/// 4MB is far beyond any real note yet stops a runaway render loop from
/// filling disk via All Notes.txt rewrites.
const MAX_CONTENT_BYTES: usize = 4 * 1024 * 1024;

/// Folio palette ids (kept in sync with PALETTE_IDS in src/lib/storage.ts).
const PALETTE_IDS: &[&str] = &[
    "forest", "ember", "sage", "lagoon", "ultraviolet", "indigo", "graphite",
    "violet", "bronze", "teal", "mist", "lavender", "royal", "tangerine",
    "amethyst", "rose",
];

/// Hardened settings validation — reject out-of-range / unknown values that
/// a hand-edited or corrupted settings.json could carry. Clamps instead of
/// trusting the raw numbers so a bad file can never push the UI off-screen.
/// The palette is allowlisted (matching the frontend); an unknown id falls
/// back to Forest instead of passing through and silently breaking theme
/// derivation.
fn sanitize_settings(mut s: AppSettings) -> AppSettings {
    if s.theme != "dark" && s.theme != "light" {
        s.theme = "dark".to_string();
    }
    if !PALETTE_IDS.contains(&s.palette.as_str()) {
        s.palette = "forest".to_string();
    }
    s.zoom = s.zoom.clamp(90, 150);
    s.glassiness = s.glassiness.min(100);
    s.editor_font_size = s.editor_font_size.clamp(12, 26);
    // The font family is allowlisted; an unknown value falls back to 'system'.
    if s.editor_font_family != "system"
        && s.editor_font_family != "serif"
        && s.editor_font_family != "mono"
    {
        s.editor_font_family = "system".to_string();
    }
    // The view mode is allowlisted the same way.
    if s.view_mode != "edit" && s.view_mode != "split" && s.view_mode != "preview" {
        s.view_mode = "edit".to_string();
    }
    s
}

// ---------------------------------------------------------------------------
// Process-wide locks: registry read-modify-writes and backup rewrites are
// serialized so concurrent Tauri commands cannot interleave and lose each
// other's updates, nor corrupt a shared temp file.
// ---------------------------------------------------------------------------

static REGISTRY_LOCK: Mutex<()> = Mutex::new(());
static BACKUP_LOCK: Mutex<()> = Mutex::new(());

fn lock_registry() -> std::sync::MutexGuard<'static, ()> {
    REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_backup() -> std::sync::MutexGuard<'static, ()> {
    BACKUP_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Logging (C6): one append-only folio.log in the app dir. Best-effort —
// a failed log write must never fail the operation being logged. The
// frontend reaches this through the append_log command; Rust-side
// failures (backup thread, watcher, panic hook) call it directly.
// ---------------------------------------------------------------------------

static LOG_LOCK: Mutex<()> = Mutex::new(());

/// folio.log rotation bound (~1 MB): when the log passes this size it
/// is renamed to folio.log.old (replacing any previous .old) and a
/// fresh log starts, so a long-running install — or a failure loop —
/// can never grow the file without bound. One previous generation is
/// kept, mirroring the backup/settings rotation shape.
const LOG_ROTATE_BYTES: u64 = 1024 * 1024;

fn log_line(message: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = get_app_dir().join("folio.log");
    // Rotate BEFORE appending, inside the lock, best-effort: a failed
    // rotation must never fail the logging itself.
    if let Ok(metadata) = fs::metadata(&path) {
        if metadata.len() >= LOG_ROTATE_BYTES {
            let old_path = get_app_dir().join("folio.log.old");
            let _ = fs::remove_file(&old_path);
            let _ = fs::rename(&path, &old_path);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "[{}] {}", Local::now().to_rfc3339(), message);
    }
}

/// Launch arguments waiting for the frontend (R10): seeded from
/// std::env::args() in setup, replaced by the single-instance callback
/// on a second launch, and taken (read + cleared) by the frontend on
/// mount via take_launch_args — so an argv .md path is never lost when
/// the single-instance event fires before the listener is attached.
pub struct LaunchArgs(Mutex<Option<Vec<String>>>);

// ---------------------------------------------------------------------------
// Backup debounce state: mutations no longer rewrite All Notes.txt
// synchronously. They mark the backup dirty; a background thread (and
// the flush_backup command) performs the rewrite once things settle.
// (dirty, instant of the last mutation)
// ---------------------------------------------------------------------------

/// Backup state (R9): a monotonic generation counter instead of an
/// Instant comparison. Every mutation increments `generation`; a flush
/// snapshots the generation it rewrote and only marks that generation
/// flushed, so a mutation landing mid-rewrite (which bumps the counter)
/// can never be mistaken for flushed — the old Instant-equality clear
/// could lose exactly that race when two mutations shared an Instant.
///
/// The count fields back the degraded-scan guard (SPEC4 R-1):
/// `last_written_count` is how many notes the last successful rewrite
/// put in the backup (re-seeded from the existing backup's header on
/// every flush), and `deletions_since_write` is how many notes have
/// legitimately LEFT the library since then (trash, permanent delete,
/// empty trash, delete-folder, restore-into-trash skips — see
/// mark_backup_dirty_with_deletions). A flush whose scan holds fewer
/// notes than `last_written_count - deletions_since_write` cannot be
/// explained by the user's own deletions, so it is treated as a
/// degraded scan and refused.
#[derive(Default)]
struct BackupState {
    generation: u64,
    flushed_generation: u64,
    last_change: Option<Instant>,
    last_written_count: Option<usize>,
    deletions_since_write: usize,
    /// Self-heal tracking for the count guard (SPEC5 R-4): the scan
    /// count of the current streak of consecutive count refusals, and
    /// how many refusals the streak holds. A degraded scan that never
    /// heals produces a DIFFERENT count as the dir flickers; a stable
    /// count across repeated refusals means the smaller library is
    /// real (the tally lost a deletion somewhere) and the guard must
    /// eventually accept it as the new baseline instead of freezing
    /// the backup forever.
    refusal_streak_count: Option<usize>,
    refusal_streak: u32,
    /// Whether the current load-error refusal streak has already been
    /// logged (SPEC5 R-8): the first refusal of a streak logs, repeats
    /// stay silent, and a successful write re-arms the log.
    load_error_refusal_logged: bool,
}

static BACKUP_STATE: Mutex<BackupState> = Mutex::new(BackupState {
    generation: 0,
    flushed_generation: 0,
    last_change: None,
    last_written_count: None,
    deletions_since_write: 0,
    refusal_streak_count: None,
    refusal_streak: 0,
    load_error_refusal_logged: false,
});

fn mark_backup_dirty() {
    let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.generation += 1;
    state.last_change = Some(Instant::now());
}

/// mark_backup_dirty for the paths where notes legitimately LEAVE the
/// library (SPEC4 R-1): `deleted` is how many notes this mutation
/// removed from the Notes/ tree. The count lets the next flush tell a
/// scan that shrank because the user deleted notes apart from a scan
/// that shrank because the data dir is half-mounted or a sync tool is
/// mid-delete — only the second is refused.
fn mark_backup_dirty_with_deletions(deleted: usize) {
    let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.generation += 1;
    state.last_change = Some(Instant::now());
    state.deletions_since_write = state.deletions_since_write.saturating_add(deleted);
}

/// The deletion tally as a flush's scan starts (SPEC5 R-1). The
/// flush passes this snapshot to note_backup_written, which subtracts
/// ONLY the snapshot: deletions tallied before the scan are reflected
/// in the scan, but a deletion that lands BETWEEN the scan and the
/// completed write is not — the old unconditional reset erased exactly
/// those, after which the count guard read every later scan as an
/// unexplained shrink and refused forever.
fn backup_tally_snapshot() -> usize {
    let state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.deletions_since_write
}

/// Record a successful backup rewrite of `count` notes (SPEC4 R-1):
/// the count becomes the new baseline. The deletion tally drops by
/// the flush's scan-start snapshot only (SPEC5 R-1), so deletions
/// that landed mid-flush stay tallied for the next flush's floor. A
/// successful write also ends any refusal streak (SPEC5 R-4) and
/// re-arms the refusal logging (SPEC5 R-8).
fn note_backup_written(count: usize, tally_at_scan: usize) {
    let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.last_written_count = Some(count);
    state.deletions_since_write = state
        .deletions_since_write
        .saturating_sub(tally_at_scan);
    state.refusal_streak_count = None;
    state.refusal_streak = 0;
    state.load_error_refusal_logged = false;
}

/// The count floor for the next rewrite (SPEC4 R-1): how many notes
/// the scan must hold, at minimum, for the rewrite not to be a
/// degraded scan. None until a baseline exists (no successful write
/// this session and no readable backup header to seed from).
fn backup_count_floor() -> Option<usize> {
    let state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state
        .last_written_count
        .map(|count| count.saturating_sub(state.deletions_since_write))
}

/// Rewrite the backup NOW if it is dirty. Returns Ok(true) when a
/// rewrite happened. Only the generation that was actually rewritten is
/// marked flushed; a newer generation stays dirty for the next flush.
fn flush_backup_state() -> Result<bool, String> {
    let snapshot = {
        let state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation == state.flushed_generation {
            return Ok(false);
        }
        state.generation
    };
    rewrite_backup_now()?;
    let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if state.flushed_generation < snapshot {
        state.flushed_generation = snapshot;
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// Watcher own-write table: path -> content hash of what Folio itself
// last wrote there. The Notes/ watcher compares event paths against
// this table so the app does not report its own saves as external
// changes.
// ---------------------------------------------------------------------------

static LAST_WRITTEN: std::sync::LazyLock<Mutex<HashMap<PathBuf, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn note_written(path: &Path, content: &str) {
    LAST_WRITTEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), content_hash(content));
}

fn note_removed(path: &Path) {
    LAST_WRITTEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(path);
}

// ---------------------------------------------------------------------------
// Pins — persisted next to the exe in pins.json, so the Rust side is the
// source of truth for the pinned flag.
// ---------------------------------------------------------------------------

fn pins_path() -> PathBuf {
    get_app_dir().join("pins.json")
}

/// pins.json on disk: the v2 envelope `{"version":2,"pins":[...]}`.
/// v2 entries are COMPOSITE keys "folder\nfileName" (C4) so two notes
/// that share a bare name in different folders pin independently.
/// Readers still accept v1 entries (bare names — a bare name pins
/// every note carrying it, the legacy behavior) and the v0 bare array;
/// the next write upgrades the file to v2.
#[derive(Debug, Serialize, Deserialize)]
struct PinsFile {
    version: u32,
    pins: Vec<String>,
}

/// The composite pin key for one note: "folder\nfileName" (the folder
/// is "" for root notes, so a root key starts with the newline).
fn pin_key(folder: &str, file_name: &str) -> String {
    format!("{folder}\n{file_name}")
}

/// Is this stored pin entry usable? Either a v1 bare name or a v2
/// composite whose name part is a safe bare name and whose folder part
/// is a clean folder name (or empty for root).
fn is_valid_pin_entry(entry: &str) -> bool {
    match entry.split_once('\n') {
        Some((folder, file_name)) => {
            is_safe_bare_md_name(file_name)
                && (folder.is_empty()
                    || clean_folder_name(folder).as_deref() == Some(folder))
        }
        None => is_safe_bare_md_name(entry),
    }
}

/// Does the pin set pin THIS note? A composite key pins exactly one
/// (folder, name); a legacy bare name pins every note with that name.
fn pin_matches(pins: &HashSet<String>, folder: &str, file_name: &str) -> bool {
    pins.contains(&pin_key(folder, file_name)) || pins.contains(file_name)
}

fn read_pins() -> HashSet<String> {
    let path = pins_path();
    if let Some(data) = read_registry_file(&path) {
        // v1/v2 envelope first.
        if let Ok(file) = serde_json::from_str::<PinsFile>(&data) {
            return file
                .pins
                .into_iter()
                .filter(|n| is_valid_pin_entry(n))
                .collect();
        }
        // v0: a bare array of names.
        if let Ok(names) = serde_json::from_str::<Vec<String>>(&data) {
            return names.into_iter().filter(|n| is_valid_pin_entry(n)).collect();
        }
        // Salvage: one bad entry must not wipe every pin — keep the
        // entries that still parse instead of returning empty (the next
        // pin write would then overwrite the file and lose them all).
        // Handles both the v0 array shape and a damaged envelope.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) {
            let entries: Vec<serde_json::Value> = if value.is_array() {
                value.as_array().cloned().unwrap_or_default()
            } else {
                value
                    .get("pins")
                    .and_then(|p| p.as_array().cloned())
                    .unwrap_or_default()
            };
            return entries
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .filter(|n| is_valid_pin_entry(n))
                .collect();
        }
    }
    HashSet::new()
}

fn write_pins(pins: &HashSet<String>) -> Result<(), FolioError> {
    let mut names: Vec<String> = pins.iter().cloned().collect();
    names.sort();
    let file = PinsFile {
        version: 2,
        pins: names,
    };
    // Serialization failure is an internal error, not io (R21).
    let json = serde_json::to_string_pretty(&file)?;
    atomic_write_file_with_budget(&pins_path(), &json, RENAME_BUDGET_LOCKED_MS)
        .map_err(FolioError::io)
}

/// When a note is renamed by a collision suffix (move_notes, or the
/// keep-notes path of delete_folder) or moved between folders, its pin
/// must follow it: a composite pin left on the old (folder, name) would
/// silently attach to a different note that still carries that name in
/// that folder. A legacy bare-name pin follows a NAME change the same
/// way it always did; on a folder-only move it simply stays (it pins
/// every copy of the name).
fn transfer_pin(old_folder: &str, old_name: &str, new_folder: &str, new_name: &str) {
    if old_folder == new_folder && old_name == new_name {
        return;
    }
    let mut pins = read_pins();
    let mut changed = false;
    if pins.remove(&pin_key(old_folder, old_name)) {
        pins.insert(pin_key(new_folder, new_name));
        changed = true;
    }
    if old_name != new_name && pins.remove(old_name) {
        pins.insert(new_name.to_string());
        changed = true;
    }
    if changed {
        let _ = write_pins(&pins);
    }
}

/// Rewrite every composite pin of a renamed folder (SPEC4 R-3):
/// "old\n<name>" becomes "new\n<name>", so the folder's notes keep
/// their pins across the rename instead of silently unpinning (the
/// old keys could never match again). Legacy bare-name pins pin by
/// name alone and are unaffected. The caller holds REGISTRY_LOCK.
fn rename_pins_folder(old_folder: &str, new_folder: &str) {
    if old_folder == new_folder {
        return;
    }
    let mut pins = read_pins();
    let mut rewritten: Vec<String> = Vec::new();
    for entry in pins.iter() {
        if let Some((folder, file_name)) = entry.split_once('\n') {
            if folder == old_folder {
                rewritten.push(pin_key(new_folder, file_name));
            }
        }
    }
    if rewritten.is_empty() {
        return;
    }
    pins.retain(|entry| {
        entry
            .split_once('\n')
            .map(|(folder, _)| folder != old_folder)
            .unwrap_or(true)
    });
    pins.extend(rewritten);
    let _ = write_pins(&pins);
}

/// Trashed notes remember their original folder in trash.json. A folder
/// rename must rewrite those records too, or restoring a note resurrects
/// the old folder name instead of landing in the renamed one.
fn rename_trash_folder(old_name: &str, new_name: &str) {
    let mut reg = read_trash_registry();
    let mut changed = false;
    for entry in reg.iter_mut() {
        if entry.1 == old_name {
            entry.1 = new_name.to_string();
            changed = true;
        }
    }
    if changed {
        let _ = write_trash_registry(&reg);
    }
}

/// Is-notes-universe check: a bare .md name may only be pinned if it exists
/// on disk (Notes/ or Trash/), preventing an unbounded pins.json.
fn note_exists_anywhere(file_name: &str) -> bool {
    if !is_safe_bare_md_name(file_name) {
        return false;
    }
    find_note_path(file_name).is_some() || trash_dir().join(file_name).is_file()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RestoreResult {
    #[serde(rename = "restoredCount")]
    restored_count: usize,
    message: String,
}

// The portable data paths, resolved ONCE at startup (see
// init_app_paths in the setup hook) instead of being recomputed — and
// the directories re-created — on every command. Tests never run the
// setup hook, so the getters fall back to the legacy computation when
// the OnceLock is unset.
#[derive(Clone)]
struct AppPaths {
    app_dir: PathBuf,
    notes_dir: PathBuf,
    trash_dir: PathBuf,
}

static APP_PATHS: OnceLock<AppPaths> = OnceLock::new();

fn init_app_paths() {
    let app_dir = compute_app_dir();
    let notes_dir = app_dir.join("Notes");
    let trash_dir = app_dir.join("Trash");
    let _ = fs::create_dir_all(&notes_dir);
    let _ = fs::create_dir_all(&trash_dir);
    let _ = APP_PATHS.set(AppPaths {
        app_dir,
        notes_dir,
        trash_dir,
    });
}

// The root directory where the exe is located. Tests (and only tests)
// may override it via FOLIO_APP_DIR so the suite never touches real user
// data. The override is honored in debug builds only: a release exe must
// never be redirected by a stray environment variable, or a user's notes
// would appear to vanish.
fn compute_app_dir() -> PathBuf {
    if cfg!(debug_assertions) && std::env::var_os("FOLIO_APP_DIR").is_some() {
        if let Ok(dir) = std::env::var("FOLIO_APP_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir);
            }
        }
    }
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn get_app_dir() -> PathBuf {
    if let Some(paths) = APP_PATHS.get() {
        return paths.app_dir.clone();
    }
    compute_app_dir()
}

// The Notes/ folder path.
fn get_notes_dir() -> PathBuf {
    if let Some(paths) = APP_PATHS.get() {
        return paths.notes_dir.clone();
    }
    let dir = get_app_dir().join("Notes");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

/// Best-effort fsync of the containing directory so a crash right after the
/// rename cannot lose the directory entry on filesystems that need it.
/// This is a no-op on Windows: opening a directory with File::open fails
/// there, so nothing is synced — durability on Windows rests on NTFS
/// journaling plus the rename itself.
fn sync_parent_dir(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
}

// Read a small JSON registry file (pins.json, folders.json, trash.json)
// lossily: one invalid byte must not discard the whole file. A strict
// read would fail on that byte and return the empty default, and the next
// write of that registry would then overwrite the file and lose every
// entry it held.
fn read_registry_file(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// True for the rename failures that are worth retrying: on Windows a
/// rename over a file that another process (an editor, an indexer, an
/// AV scanner) holds open fails with a sharing/access error even though
/// nothing is actually wrong, and the lock is usually gone in
/// milliseconds. Retrying anything else (not found, invalid name) would
/// just delay a real error.
fn is_transient_rename_error(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    matches!(
        error.raw_os_error(),
        // Windows: ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32),
        // ERROR_LOCK_VIOLATION (33), ERROR_BUSY (170).
        // Unix: EPERM (1), EACCES (13), EBUSY (16).
        Some(1 | 5 | 13 | 16 | 32 | 33 | 170)
    )
}

/// Full rename retry budget (~2 s): for renames that can race another
/// process holding the destination and do NOT hold REGISTRY_LOCK.
const RENAME_BUDGET_FULL_MS: u64 = 2000;
/// Short rename retry budget (~250 ms) for callers holding
/// REGISTRY_LOCK (R8): a stalled rename must not park every other
/// mutation behind the lock for the full 2 s.
const RENAME_BUDGET_LOCKED_MS: u64 = 250;

/// fs::rename with retries on transient lock/sharing errors: backoff
/// doubling from 10 ms up to 100 ms steps, up to `budget_ms` total.
/// Used by every rename that can race another process holding the
/// destination (atomic writes, trash/restore/move, folder renames).
fn rename_with_retry_budget(
    src: &Path,
    dst: &Path,
    budget_ms: u64,
) -> Result<(), std::io::Error> {
    let mut delay = Duration::from_millis(10);
    let mut waited = Duration::ZERO;
    loop {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !is_transient_rename_error(&error)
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

fn rename_with_retry(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    rename_with_retry_budget(src, dst, RENAME_BUDGET_FULL_MS)
}

/// rename_with_retry with the short budget, for callers that already
/// hold REGISTRY_LOCK (R8).
fn rename_with_retry_locked(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    rename_with_retry_budget(src, dst, RENAME_BUDGET_LOCKED_MS)
}

// Atomic file write (temp file + rename) that guarantees the parent
// directory exists first. A plain fs::write fails outright when the parent
// dir is missing; this creates it and reports the full path in the error, so
// a failure can actually be diagnosed from the UI.
//
// The temp name carries random hex so it is unpredictable, the file is
// created with create_new (never following/truncating a planted symlink),
// fsynced before rename, and unlinked on any error path so a failed write
// never litters .tmp-* files in Notes/.
fn atomic_write_file(path: &Path, content: &str) -> Result<(), String> {
    atomic_write_bytes(path, content.as_bytes())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_bytes_with_budget(path, bytes, RENAME_BUDGET_FULL_MS)
}

/// atomic_write_file with an explicit rename retry budget — the
/// REGISTRY_LOCK-holding writers (registries, settings, drafts,
/// save_note) pass the short budget so a locked destination cannot
/// stall the lock (R8).
fn atomic_write_file_with_budget(
    path: &Path,
    content: &str,
    budget_ms: u64,
) -> Result<(), String> {
    atomic_write_bytes_with_budget(path, content.as_bytes(), budget_ms)
}

fn atomic_write_bytes_with_budget(
    path: &Path,
    bytes: &[u8],
    budget_ms: u64,
) -> Result<(), String> {
    // An empty parent means "the current directory". create_dir_all("")
    // fails with a confusing ENOENT, so it is skipped.
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create folder {}: {}", parent.display(), e))?;
        }
    }
    let mut rng = rand::rng();
    let tmp_name = format!(
        ".tmp-{}-{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        rng.random::<u64>()
    );
    let mut tmp = path.to_path_buf();
    tmp.set_file_name(tmp_name);
    // Drop guard: remove the temp file unless the write committed.
    struct TempCleanup(PathBuf, bool);
    impl Drop for TempCleanup {
        fn drop(&mut self) {
            if !self.1 {
                let _ = fs::remove_file(&self.0);
            }
        }
    }
    let mut guard = TempCleanup(tmp.clone(), false);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
        f.write_all(bytes)
            .map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
        f.sync_all()
            .map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
    }
    rename_with_retry_budget(&tmp, path, budget_ms)
        .map_err(|e| format!("cannot move {} to {}: {}", tmp.display(), path.display(), e))?;
    sync_parent_dir(path);
    guard.1 = true;
    Ok(())
}

// Windows reserved device names: checked with or without any extension.
// The superscript forms COM¹/²/³ and LPT¹/²/³ are reserved too — Windows
// accepts ¹ (U+00B9), ² (U+00B2) and ³ (U+00B3) as digits in device
// names, so "COM¹.md" names a device, not a file.
fn is_reserved_device_name(base: &str) -> bool {
    matches!(
        base.to_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7"
            | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5"
            | "LPT6" | "LPT7" | "LPT8" | "LPT9"
            | "COM\u{00B9}" | "COM\u{00B2}" | "COM\u{00B3}"
            | "LPT\u{00B9}" | "LPT\u{00B2}" | "LPT\u{00B3}"
    )
}

// Validate + clean a folder name (Windows-safe).
// Returns None when the name is unusable — including a whitespace-only
// name (" "), which has no forbidden characters but Windows refuses to make
// a spaces-only directory.
fn clean_folder_name(raw: &str) -> Option<String> {
    // Strip forbidden Windows chars, then trim whitespace.
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        return None;
    }
    // Path components can never contain dots once separators are stripped,
    // but a bare ".." or "." must never survive as a folder name.
    if cleaned == "." || cleaned == ".." {
        return None;
    }
    // Reject control chars (Rust allows them; Windows does not).
    if cleaned.chars().any(|c| c.is_control()) {
        return None;
    }
    // Windows forbids names ending in a dot. (A trailing space is already
    // gone: the name was trimmed above.)
    if cleaned.ends_with('.') {
        return None;
    }
    // Windows reserved device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9),
    // with or without an extension.
    let base = cleaned.split('.').next().unwrap_or("");
    if is_reserved_device_name(base) {
        return None;
    }
    // Bound the name so absurd IPC payloads cannot create pathologically
    // long paths (NTFS component limit is 255 UTF-16 code units).
    if cleaned.chars().count() > 100 {
        return None;
    }
    Some(cleaned)
}

/// Resolve a folder argument to a directory guaranteed to be a direct
/// child of Notes/. Every command that takes a folder routes through here —
/// never join a raw IPC string onto Notes/. Empty means root.
/// Errors on invalid input instead of silently cleaning it away.
fn resolve_folder_dir(folder: &str) -> Result<PathBuf, String> {
    // Identity comparisons are NFC-normalized (see nfc()): a folder
    // created by another tool may carry the NFD spelling of the name.
    let folder_owned = nfc(folder);
    let folder = folder_owned.as_str();
    let notes_dir = get_notes_dir();
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        return Ok(notes_dir);
    }
    // "Root" is the backup-file label for the empty folder; reject it as a
    // real name so a crafted backup cannot shadow it. clean_folder_name
    // alone would accept it, so the check has to live here.
    if trimmed.eq_ignore_ascii_case("root") {
        return Err("Invalid folder name".to_string());
    }
    let clean = clean_folder_name(folder)
        .ok_or_else(|| "Invalid folder name".to_string())?;
    let mut dir = notes_dir.join(&clean);
    // Identity fallback (R17): the folder may exist on disk under a
    // different Unicode normalization or case spelling of the name
    // (created by another OS or tool). Before concluding it does not
    // exist, scan the subdirectories for an identity match and use the
    // on-disk spelling — mirroring find_note_path's two-pass shape.
    if !dir.exists() {
        if let Ok(entries) = fs::read_dir(&notes_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !is_symlink_path(&path) {
                    let on_disk = entry.file_name().to_string_lossy().to_string();
                    if name_identity(&on_disk) == name_identity(&clean) {
                        dir = path;
                        break;
                    }
                }
            }
        }
    }
    // A symlinked folder must never be written through: the collectors
    // refuse to follow symlinks, so a note created here would be invisible
    // to get_notes yet live outside Notes/.
    if dir.exists() && is_symlink_path(&dir) {
        return Err("Invalid folder name".to_string());
    }
    // Defense in depth: canonicalize both sides so the Windows `\\\\?\\`
    // prefix canonicalize() adds cannot make a legitimate child fail the
    // containment check. If the child does not exist yet, build its
    // canonical path from the (canonicalized) Notes/ dir + the validated
    // name instead of falling back to a non-prefixed path.
    let notes_canon = notes_dir
        .canonicalize()
        .unwrap_or_else(|_| notes_dir.clone());
    let dir_canon = if dir.exists() {
        dir.canonicalize().unwrap_or_else(|_| dir.clone())
    } else {
        notes_canon.join(&clean)
    };
    if !dir_canon.starts_with(&notes_canon) {
        return Err("Invalid folder name".to_string());
    }
    Ok(dir)
}

/// True when the path is a symlink or junction (Windows junctions report
/// as symlinks through symlink_metadata).
fn is_symlink_path(path: &Path) -> bool {
    path.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false)
}

/// Case-insensitive ".md" check: NTFS is case-insensitive, so NOTE.MD must
/// be visible to the same code paths as note.md.
fn has_md_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("md"))
        .unwrap_or(false)
}

// Folder registry: a `folders.json` file next to the exe (same mechanism as
// `settings.json`). This is the source of truth for which folders exist.
//
// Registering a folder is a plain file write next to the exe, so the folder
// appears in the UI and persists even when directory creation fails; the
// directory is created opportunistically.
fn folders_registry_path() -> PathBuf {
    get_app_dir().join("folders.json")
}

/// folders.json on disk: the v1 envelope `{"version":1,"folders":[...]}`.
/// Readers still accept the legacy bare array; the next write upgrades
/// the file (R14).
#[derive(Debug, Serialize, Deserialize)]
struct FoldersFile {
    version: u32,
    folders: Vec<String>,
}

fn read_folders_registry() -> Vec<String> {
    let path = folders_registry_path();
    if let Some(data) = read_registry_file(&path) {
        // v1 envelope first.
        if let Ok(file) = serde_json::from_str::<FoldersFile>(&data) {
            return file.folders;
        }
        // Legacy: a bare array of names.
        if let Ok(names) = serde_json::from_str::<Vec<String>>(&data) {
            return names;
        }
        // Salvage: one bad entry must not wipe every folder — keep the
        // entries that still parse (the next registry write would
        // otherwise overwrite the file and lose them all). Handles both
        // the bare array shape and a damaged envelope.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) {
            let entries: Vec<serde_json::Value> = if value.is_array() {
                value.as_array().cloned().unwrap_or_default()
            } else {
                value
                    .get("folders")
                    .and_then(|f| f.as_array().cloned())
                    .unwrap_or_default()
            };
            return entries
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
        }
    }
    Vec::new()
}

fn write_folders_registry(names: &[String]) -> Result<(), FolioError> {
    let path = folders_registry_path();
    let file = FoldersFile {
        version: 1,
        folders: names.to_vec(),
    };
    // Serialization failure is an internal error, not io (R21 pattern).
    let json = serde_json::to_string_pretty(&file)?;
    atomic_write_file_with_budget(&path, &json, RENAME_BUDGET_LOCKED_MS)
        .map_err(FolioError::io)
}

/// Validate a bare *.md file name: reject slashes, subpaths and non-md
/// names. Also rejects NTFS ADS colons, Windows device names, control
/// chars, trailing dots/spaces, and over-long names. The frontend's
/// generateNoteFileName enforces these as well; the backend enforces them
/// independently.
///
/// A ".." *inside* the name is allowed. The name is used as ONE path
/// component (Notes/<name>), so it cannot traverse anywhere; the real
/// traversal vectors are the separators, the NTFS ADS colon and a bare
/// "." / ".." component — and the stem checks below reject a stem that is
/// only dots ("..md" -> stem "." is rejected). The generator
/// (generate_safe_file_name) never emits a dot in the slug, so new notes
/// never contain one at all.
fn is_safe_bare_md_name(name: &str) -> bool {
    if name.is_empty() || !name.to_ascii_lowercase().ends_with(".md") {
        return false;
    }
    if name.len() > 200 {
        return false;
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || c.is_control())
    {
        return false;
    }
    // No leading/trailing dot or space, and no bare ".md".
    let stem = &name[..name.len() - 3];
    if stem.is_empty() || stem.starts_with('.') || stem.ends_with('.') || stem.ends_with(' ') {
        return false;
    }
    if stem == ".." {
        return false;
    }
    // Windows reserves CON, PRN, AUX, NUL, COM1-9, LPT1-9 with or without
    // an extension — "CON.foo.md" is reserved just like "CON.md".
    if is_reserved_device_name(stem.split('.').next().unwrap_or("")) {
        return false;
    }
    true
}

/// The file name without its ".md" extension, matched CASE-INSENSITIVELY.
///
/// NTFS is case-insensitive, so "NOTE.MD" is the same file as "note.md",
/// while `str::strip_suffix(".md")` is case-sensitive. Every name-building
/// site goes through this helper.
///
/// The slice is safe: the last three bytes are the ASCII ".md", so
/// `len() - 3` is always a character boundary.
fn md_stem(file_name: &str) -> &str {
    if let Some(stem) = file_name.strip_suffix(".md") {
        return stem;
    }
    let bytes = file_name.as_bytes();
    if bytes.len() >= 3
        && bytes[bytes.len() - 3].eq_ignore_ascii_case(&b'.')
        && bytes[bytes.len() - 2].eq_ignore_ascii_case(&b'm')
        && bytes[bytes.len() - 1].eq_ignore_ascii_case(&b'd')
    {
        return &file_name[..file_name.len() - 3];
    }
    file_name
}

/// Longest char-boundary prefix of `stem` such that `prefix + suffix` is
/// at most 200 bytes — the cap is_safe_bare_md_name() enforces. A suffixed
/// rename (move / trash / dedupe) of a near-limit hand-placed name must
/// never produce a name save_note() refuses, stranding the note read-only
/// (or, for trash, unrestorable).
fn stem_fitting(stem: &str, suffix: &str) -> String {
    let mut out = String::new();
    for c in stem.chars() {
        if out.len() + c.len_utf8() + suffix.len() > 200 {
            break;
        }
        out.push(c);
    }
    out
}

// Scan Notes/ (root + 1-level subfolders) WITHOUT touching the backup.
// The backup is rewritten only by mutations (via the debounced
// mark_backup_dirty()), never on reads.
//
// Note reads are DECODING reads (see decode_note_bytes): a .md file in
// UTF-16 or a legacy encoding must show its real text, and a file that
// cannot be read at all must come back FLAGGED (load_error), never as
// a silently-empty note — an empty body shown in the UI invites a save
// that would destroy the original bytes, and an empty body written
// into the backup would destroy the last good copy there too.

/// Decode raw note bytes into text. Returns (content, needs_transcode).
///
/// - A UTF-16LE/BE BOM decodes through encoding_rs (a common
///   editor's UTF-16 save format) and is flagged needs_transcode:
///   saving rewrites the file as UTF-8.
/// - A UTF-8 BOM is stripped and the rest decoded as UTF-8.
/// - Clean UTF-8 passes through untouched.
/// - Anything else is a legacy single-byte file: windows-1256 first
///   (Persian/Arabic notes), falling back to windows-1252 when the
///   1256 decode hits undefined bytes. Also flagged needs_transcode.
fn decode_note_bytes(bytes: &[u8]) -> (String, bool) {
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
            let (text, _, _) = encoding.decode(bytes);
            return (text.into_owned(), true);
        }
        // UTF-8 BOM: strip it; decode the rest as UTF-8 (lossily — a
        // BOM'd file with one stray bad byte must still show its text).
        let body = &bytes[bom_len..];
        return (String::from_utf8_lossy(body).into_owned(), false);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), false);
    }
    let (text, _, had_errors) = encoding_rs::WINDOWS_1256.decode(bytes);
    if !had_errors {
        return (text.into_owned(), true);
    }
    let (text, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
    (text.into_owned(), true)
}

/// The result of reading one note file: the decoded content plus the
/// flags the Note payload carries (see the Note struct).
struct NoteRead {
    content: String,
    load_error: Option<String>,
    needs_transcode: bool,
    size_bytes: u64,
}

/// Read one note file with a size guard and decoding.
///
/// The file is stat'ed BEFORE it is read: anything over
/// MAX_CONTENT_BYTES comes back as load_error "too_large" with no body
/// read at all, so one stray huge file cannot stall every scan. A read
/// failure comes back as load_error "unreadable" with an empty body —
/// flagged, so no layer mistakes it for an empty note.
fn read_note_file(path: &Path) -> NoteRead {
    let size_bytes = match fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(_) => {
            return NoteRead {
                content: String::new(),
                load_error: Some("unreadable".to_string()),
                needs_transcode: false,
                size_bytes: 0,
            };
        }
    };
    if size_bytes > MAX_CONTENT_BYTES as u64 {
        return NoteRead {
            content: String::new(),
            load_error: Some("too_large".to_string()),
            needs_transcode: false,
            size_bytes,
        };
    }
    match fs::read(path) {
        Ok(bytes) => {
            let (content, needs_transcode) = decode_note_bytes(&bytes);
            NoteRead {
                content,
                load_error: None,
                needs_transcode,
                size_bytes,
            }
        }
        Err(_) => NoteRead {
            content: String::new(),
            load_error: Some("unreadable".to_string()),
            needs_transcode: false,
            size_bytes,
        },
    }
}

/// Just the decoded content of a file, with NO size guard ("" when
/// unreadable). For the non-note text files: settings.json, the
/// All Notes.txt backup (which is every note concatenated and can
/// legitimately exceed the per-note cap), and export comparisons.
fn read_note_content(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => decode_note_bytes(&bytes).0,
        Err(_) => String::new(),
    }
}

/// The date + time encoded in a generated note file name:
/// "YYYY-MM-DD_HH-MM-SS_slug_hex.md" → (year, month, day, hour, minute, second).
///
/// The file's own creation time is NOT a reliable "created at" —
/// every save replaces the file (atomic temp-file + rename), and on Windows
/// the replacement inherits the *temp* file's creation time. An edited note
/// would be re-dated and jump to the top of the default "Created" sort, so
/// the name prefix is the source of truth; the filesystem creation time is
/// only a fallback for names without a prefix.
fn parse_name_timestamp(file_name: &str) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let prefix = file_name.get(..19)?; // "YYYY-MM-DD_HH-MM-SS"
    let (date_part, time_part) = prefix.split_once('_')?;
    let mut d = date_part.split('-');
    let year: i32 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if d.next().is_some() {
        return None;
    }
    let mut t = time_part.split('-');
    let hour: u32 = t.next()?.parse().ok()?;
    let minute: u32 = t.next()?.parse().ok()?;
    let second: u32 = t.next()?.parse().ok()?;
    if t.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

/// The creation time encoded in a generated note file name, as RFC3339.
fn created_at_from_name(file_name: &str) -> Option<String> {
    let (year, month, day, hour, minute, second) = parse_name_timestamp(file_name)?;
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)?;
    let local = chrono::Local.from_local_datetime(&naive).earliest()?;
    Some(local.to_rfc3339())
}

// Build one Note from a .md file on disk. The caller has already checked
// the path is a real (non-symlink) file with a .md extension.
fn note_from_path(
    path: &Path,
    file_name: &str,
    folder: String,
    metadata: Option<fs::Metadata>,
    pins: &HashSet<String>,
) -> Note {
    let read = read_note_file(path);
    // The name prefix is the stable creation time (see
    // created_at_from_name); the filesystem timestamp is only a fallback
    // for files renamed by hand.
    let created = created_at_from_name(file_name)
        .or_else(|| {
            metadata.as_ref().and_then(|m| {
                // Birth time when the filesystem has one; otherwise
                // the file's MODIFIED time (SPEC4 R-16) — never
                // scan-time "now", which would re-date the note to
                // today on every scan and pin it to the top of the
                // Created sort forever.
                m.created()
                    .ok()
                    .or_else(|| m.modified().ok())
                    .map(|t| chrono::DateTime::<Local>::from(t).to_rfc3339())
            })
        })
        .unwrap_or_else(|| Local::now().to_rfc3339());
    let modified = metadata
        .as_ref()
        .and_then(|m| m.modified().ok())
        .map(|t| chrono::DateTime::<Local>::from(t).to_rfc3339())
        .unwrap_or_else(|| Local::now().to_rfc3339());
    Note {
        file_name: file_name.to_string(),
        pinned: pin_matches(pins, &folder, file_name),
        folder,
        content_hash: content_hash(&read.content),
        content: read.content,
        created_at: created,
        modified_at: modified,
        size_bytes: read.size_bytes,
        load_error: read.load_error,
        name_valid: is_safe_bare_md_name(file_name),
        needs_transcode: read.needs_transcode,
        trashed_at: String::new(),
    }
}

/// The subfolders of Notes/ in the ONE canonical scan order (R18):
/// sorted by lowercase name, then exact name. collect_notes scans in
/// this order and find_note_path resolves in this order, so the copy
/// of a duplicate name that stays canonical is always the copy the
/// commands act on. Symlinked folders are never followed.
fn sorted_subfolders(notes_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink_path(&path) {
                folders.push((entry.file_name().to_string_lossy().to_string(), path));
            }
        }
    }
    folders.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    folders
}

// Symlinks are never followed: a symlinked .md or folder is skipped, so a
// planted link can neither be read nor deleted through.
//
// A scan that cannot read the Notes/ root (or one of its folders) is a
// FAILURE, not an empty library (R6): returning Ok(vec![]) for an
// unreadable data dir made the app present a fake empty library — and a
// backup rewrite from that scan would have destroyed the last good
// backup. The error surfaces as a data error instead. The one
// exception (SPEC4 R-9): a subfolder that VANISHES mid-scan
// (ErrorKind::NotFound — deleted by another tool between listing and
// reading) is skipped; its notes are gone, not unreadable.
fn collect_notes() -> Result<Vec<Note>, FolioError> {
    let notes_dir = get_notes_dir();
    let pins = read_pins();
    let mut notes = Vec::new();

    // Scan in the canonical order find_note_path resolves names by:
    // root files first, then subfolders in sorted order. The duplicate
    // flagging below keeps the FIRST copy of a bare name canonical and
    // flags every later copy, so the first copy in scan order must be
    // the one commands (save/delete/move) actually resolve to. Raw
    // read_dir order made that a coin flip — the flagged copy could be
    // the live one, leaving the note the user edits marked unusable.
    let mut root_files: Vec<(PathBuf, String, Option<fs::Metadata>)> = Vec::new();
    let root_entries = fs::read_dir(&notes_dir).map_err(|e| {
        FolioError::io(format!(
            "Could not read the Notes folder ({}): {}",
            notes_dir.display(),
            e
        ))
    })?;
    for entry in root_entries.flatten() {
        let path = entry.path();
        if is_symlink_path(&path) {
            continue;
        }
        if path.is_file() && has_md_extension(&path) {
            let owned_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string());
            if let Some(file_name) = owned_name {
                root_files.push((path, file_name, entry.metadata().ok()));
            }
        }
    }
    let folders = sorted_subfolders(&notes_dir);

    for (path, file_name, metadata) in root_files {
        notes.push(note_from_path(
            &path,
            &file_name,
            String::new(),
            metadata,
            &pins,
        ));
    }
    for (folder_name, dir_path) in folders {
        let sub_entries = match fs::read_dir(&dir_path) {
            Ok(entries) => entries,
            // The folder vanished mid-scan (SPEC4 R-9): skip it. Any
            // other failure keeps failing the scan (R6).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(FolioError::io(format!(
                    "Could not read the folder {} ({}): {}",
                    folder_name,
                    dir_path.display(),
                    e
                )));
            }
        };
        // A hand-placed "Root" directory holds ROOT notes (SPEC4 R-9):
        // "Root" is the backup label for the empty folder, get_folders
        // never lists it as a folder, and restore writes its entries
        // to the root — so the scan labels its notes "" too, instead
        // of inventing a folder the rest of the app cannot address.
        let folder_label = folder_label_for(&folder_name);
        for sub in sub_entries.flatten() {
            let sub_path = sub.path();
            if is_symlink_path(&sub_path) {
                continue;
            }
            if sub_path.is_file() && has_md_extension(&sub_path) {
                if let Some(file_name) = sub_path.file_name().and_then(|n| n.to_str()) {
                    let metadata = sub.metadata().ok();
                    notes.push(note_from_path(
                        &sub_path,
                        file_name,
                        folder_label.clone(),
                        metadata,
                        &pins,
                    ));
                }
            }
        }
    }

    // Duplicate bare names: notes are identified by bare name across
    // the whole tree, so a second file with the same name (only
    // possible when placed by hand or by another tool — Folio itself
    // never creates one) is ambiguous. The first copy keeps the name;
    // every later copy is flagged so the UI can offer repair_note_name
    // instead of letting edits land on the wrong file.
    let mut seen: HashSet<String> = HashSet::new();
    for note in notes.iter_mut() {
        if !seen.insert(name_identity(&note.file_name)) {
            note.name_valid = false;
            if note.load_error.is_none() {
                note.load_error = Some("duplicate_name".to_string());
            }
        }
    }

    // Deterministic order (newest-created first) instead of raw readdir
    // order, so the default selected note and any list assumptions are stable.
    // Each timestamp is parsed once here, not once per comparison: parsing
    // inside the comparator re-parsed every timestamp O(log n) times, and
    // the old fallback (a fresh Local::now() per comparison) could return
    // a different instant for the same note on each call, so the ordering
    // was not even consistent within one sort. One fallback instant is
    // computed up front and shared instead.
    let fallback = Local::now();
    let mut keyed: Vec<(chrono::DateTime<Local>, Note)> = notes
        .into_iter()
        .map(|n| {
            let key = chrono::DateTime::parse_from_rfc3339(&n.created_at)
                .map(|d| d.with_timezone(&Local))
                .unwrap_or(fallback);
            (key, n)
        })
        .collect();
    // Ties (same-second creation) break by file name (SPEC5 R-17):
    // root files arrive in raw read_dir order, so without a tiebreak
    // same-timestamp notes could swap positions between launches.
    keyed.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.file_name.cmp(&b.1.file_name))
    });
    Ok(keyed.into_iter().map(|(_, n)| n).collect())
}

/// The bare names of every .md file in Notes/ (root + 1 level of
/// sub-folders), WITHOUT reading their contents.
///
/// Used by restore_backup() to answer "does this name already exist?"
/// without re-scanning the tree for every single backup entry. The names
/// are lower-cased: the filesystem is case-insensitive on Windows, so
/// "NOTE.MD" and "note.md" are the same note.
fn list_note_names() -> HashSet<String> {
    let mut names = HashSet::new();
    let notes_dir = get_notes_dir();
    if let Ok(entries) = fs::read_dir(&notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(n) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(n.to_lowercase());
                }
            } else if path.is_dir() {
                if let Ok(subs) = fs::read_dir(&path) {
                    for sub in subs.flatten() {
                        let sub_path = sub.path();
                        if is_symlink_path(&sub_path) {
                            continue;
                        }
                        if sub_path.is_file() && has_md_extension(&sub_path) {
                            if let Some(n) = sub_path.file_name().and_then(|n| n.to_str()) {
                                names.insert(n.to_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }
    names
}

/// The bare names of every .md file in Trash/ (lower-cased).
///
/// A restore must never resurrect a note the user deliberately trashed.
fn list_trash_names() -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(trash_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(n) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(n.to_lowercase());
                }
            }
        }
    }
    names
}

/// Lower-cased bare names of every .md note living anywhere in Notes/
/// EXCEPT inside `except_dir`, which must be a direct child of Notes/
/// (root + every other subfolder).
///
/// Deleting a folder with "keep the notes" moves its notes to the root,
/// and notes are identified by bare name across the whole tree: a name
/// that is free in the root can still be taken by a note in another
/// folder, and moving onto it would leave two notes the UI cannot tell
/// apart. A check of the destination directory alone cannot see that;
/// this set can.
fn note_names_except(except_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let notes_dir = get_notes_dir();
    // The folder itself, matched by name case-insensitively: the
    // filesystem is case-insensitive on Windows, so "Work" and "work"
    // are the same directory and its own notes must not count as taken.
    let except_name = except_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase());
    if let Ok(entries) = fs::read_dir(&notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(n) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(n.to_lowercase());
                }
            } else if path.is_dir() {
                let dir_name = entry.file_name().to_string_lossy().to_lowercase();
                if Some(dir_name.as_str()) == except_name.as_deref() {
                    continue;
                }
                if let Ok(subs) = fs::read_dir(&path) {
                    for sub in subs.flatten() {
                        let sub_path = sub.path();
                        if is_symlink_path(&sub_path) {
                            continue;
                        }
                        if sub_path.is_file() && has_md_extension(&sub_path) {
                            if let Some(n) = sub_path.file_name().and_then(|n| n.to_str()) {
                                names.insert(n.to_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }
    names
}

// Rewrite the backup from a freshly collected scan (single scan + write).
// Serialized by BACKUP_LOCK so overlapping mutations cannot interleave
// temp-file/rename steps on the same backup. Callers go through
// mark_backup_dirty() / flush_backup_state(); this is the worker.
fn rewrite_backup_now() -> Result<(), String> {
    let _guard = lock_backup();
    // Snapshot the deletion tally as the scan starts (SPEC5 R-1): a
    // deletion landing mid-flush is tallied after this point and must
    // survive the write's tally accounting.
    let tally_at_scan = backup_tally_snapshot();
    let notes = collect_notes().map_err(|e| e.to_string())?;
    rewrite_backup_atomic(&notes, tally_at_scan)
}

/// The "# Total Notes: N" count a backup header declares, if present.
fn backup_total_notes(text: &str) -> Option<usize> {
    for line in text.lines().take(6) {
        if let Some(rest) = line.strip_prefix("# Total Notes:") {
            return rest.trim().parse::<usize>().ok();
        }
    }
    None
}

/// Byte offset where a backup's entries section starts: right after
/// the "# Format:" header line and its trailing blank line. The C7
/// trailer hashes exactly these bytes (up to the trailer line).
fn backup_section_start(text: &str) -> Option<usize> {
    let fmt = text.find("# Format:")?;
    let line_end = text[fmt..].find('\n').map(|i| fmt + i + 1)?;
    // The blank line after the header may be CRLF when an external
    // editor re-saved the file (SPEC5 R-15): skip "\r\n" as one blank
    // line, or the hashed section starts two bytes early and an
    // intact backup verifies as corrupt.
    let rest = &text[line_end..];
    if rest.starts_with("\r\n") {
        Some(line_end + 2)
    } else if rest.starts_with('\n') {
        Some(line_end + 1)
    } else {
        Some(line_end)
    }
}

/// The C7 integrity trailer of a backup: (byte start of the trailer
/// line, expected FNV-1a hex), when the final line is a well-formed
/// "# Entries-FNV1a: <16-hex>" line.
fn backup_trailer(text: &str) -> Option<(usize, String)> {
    let trimmed = text.trim_end_matches(['\n', '\r']);
    let line_start = trimmed.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &trimmed[line_start..];
    let hex = line.strip_prefix("# Entries-FNV1a:")?.trim();
    if hex.len() == 16 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some((line_start, hex.to_lowercase()))
    } else {
        None
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BackupIntegrity {
    /// No trailer (a pre-C7 backup): nothing to verify.
    NoTrailer,
    /// Trailer present and both the hash and the entry count check out.
    Valid,
    /// Trailer present but the hash or the entry count disagrees.
    Invalid,
}

/// Verify a backup's C7 trailer: FNV-1a over the exact bytes of the
/// entries section, plus the parsed entry count against the header's
/// "# Total Notes" when both are present.
fn check_backup_integrity(text: &str) -> BackupIntegrity {
    let Some((trailer_start, expected_hex)) = backup_trailer(text) else {
        return BackupIntegrity::NoTrailer;
    };
    let Some(section_start) = backup_section_start(text) else {
        return BackupIntegrity::Invalid;
    };
    if section_start > trailer_start {
        return BackupIntegrity::Invalid;
    }
    let section = &text[section_start..trailer_start];
    if fnv1a_hex(section.as_bytes()) != expected_hex {
        return BackupIntegrity::Invalid;
    }
    if let Some(total) = backup_total_notes(text) {
        if parse_backup_entries(section).len() != total {
            return BackupIntegrity::Invalid;
        }
    }
    BackupIntegrity::Valid
}

/// Lossy text read for the big non-note files (the backup, settings):
/// String::from_utf8_lossy, NOT the note decoder (R5) — one bad byte
/// must not mojibake the whole file the way a windows-1256 guess would.
fn read_text_lossy(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => String::new(),
    }
}

// Atomic write for All Notes.txt, serialized by BACKUP_LOCK (see
// rewrite_backup_now). The bytes are built here and written through the
// shared atomic writer (temp file + fsync + rename + parent-dir fsync),
// so the backup has exactly one temp-file implementation to keep correct.
fn rewrite_backup_atomic(notes: &[Note], tally_at_scan: usize) -> Result<(), String> {
    let backup_path = get_app_dir().join("All Notes.txt");
    let prev_path = get_app_dir().join("All Notes.previous.txt");

    // Degraded-scan guard, load-error half (R3): a scan that could not
    // read every note must NEVER overwrite the last good backup — the
    // skipped bodies would be lost from the backup even though the
    // notes still exist on disk. This is the ONLY unconditional
    // refusal (SPEC4 R-1): a note the user deleted is simply absent,
    // but a note that failed to READ means the scan itself cannot be
    // trusted.
    if notes.iter().any(|n| n.load_error.is_some()) {
        // A load-error refusal breaks any count-refusal streak: the
        // self-heal (R-4) must never carry a streak across a scan
        // that could not even be read.
        let log_this_refusal = {
            let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
            state.refusal_streak_count = None;
            state.refusal_streak = 0;
            // Log only the first refusal of a streak (SPEC5 R-8): a
            // permanently degraded scan retries on the backoff ladder
            // and must not write a log line per retry.
            if state.load_error_refusal_logged {
                false
            } else {
                state.load_error_refusal_logged = true;
                true
            }
        };
        if log_this_refusal {
            log_line(
                "backup rewrite refused: the note scan is degraded (a note could not be read)",
            );
        }
        return Err(
            "Backup rewrite refused: a note could not be read, so the scan is incomplete."
                .to_string(),
        );
    }
    // Notes whose content could not be read are SKIPPED: writing their
    // empty placeholder body into the backup would destroy the last
    // good copy of that note's text. Oversize bodies are skipped for
    // the same reason (they carry the "too_large" load error anyway).
    // (After the guard above, the load-error half of this filter is
    // belt-and-braces for direct callers with hand-built note lists.)
    let writable: Vec<&Note> = notes
        .iter()
        .filter(|n| n.load_error.is_none() && n.content.len() <= MAX_CONTENT_BYTES)
        .collect();
    // Degraded-scan guard, count half (SPEC4 R-1): a scan that sees
    // fewer notes than the last good backup MINUS the deletions the
    // user made since then cannot be explained by the user's own
    // actions — it is a half-mounted data dir or a sync tool
    // mid-delete: refuse, stay dirty, and let a later healthy scan do
    // the rewrite. A shrink fully explained by deletions is a normal
    // rewrite (the old header-count guard froze the backup forever
    // after the first legitimate deletion).
    //
    // The baseline of record is the header of the backup ON DISK: it
    // is the last successful write, whether this session made it or an
    // earlier run did, so the guard is armed from the very first
    // flush. When no backup file exists there is nothing to protect —
    // the baseline clears and this write recreates it.
    {
        let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
        if backup_path.exists() {
            if let Some(count) = backup_total_notes(&read_text_lossy(&backup_path)) {
                state.last_written_count = Some(count);
            }
        } else {
            state.last_written_count = None;
            // The deletion tally is NOT reset here (SPEC5 R-1): this
            // write only reflects deletions tallied before its scan
            // started, and note_backup_written subtracts exactly that
            // snapshot — zeroing here would erase deletions that
            // landed mid-flush just the same.
        }
    }
    if let Some(floor) = backup_count_floor() {
        if writable.len() < floor {
            // Self-heal (SPEC5 R-4): a refusal streak at a STABLE
            // scan count means the smaller library is real — the
            // tally lost a deletion somewhere (a path that forgot to
            // tally, a hand-replaced backup) — and refusing forever
            // would freeze the backup at a library that no longer
            // exists. On the 3rd consecutive refusal with the same
            // count, accept the scan as the new baseline and write.
            // A flickering degraded dir produces varying counts and
            // never builds the streak; load-error refusals reset it
            // above and never heal.
            let (streak, heal) = {
                let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if state.refusal_streak_count == Some(writable.len()) {
                    state.refusal_streak = state.refusal_streak.saturating_add(1);
                } else {
                    state.refusal_streak_count = Some(writable.len());
                    state.refusal_streak = 1;
                }
                (state.refusal_streak, state.refusal_streak >= 3)
            };
            if heal {
                log_line(&format!(
                    "backup rewrite: the scan has held at {} notes across repeated attempts ({} expected after known deletions); accepting it as the new baseline",
                    writable.len(),
                    floor
                ));
            } else {
                // Log only the first refusal of a streak (SPEC5 R-8).
                if streak == 1 {
                    log_line(&format!(
                        "backup rewrite refused: scan found {} notes, but {} were expected after known deletions",
                        writable.len(),
                        floor
                    ));
                }
                return Err(format!(
                    "Backup rewrite refused: the scan found {} notes but {} were expected.",
                    writable.len(),
                    floor
                ));
            }
        }
    }

    let divider = "=".repeat(80);
    let mut entries_text = String::new();
    for note in &writable {
        let folder_label = if note.folder.is_empty() { "Root" } else { &note.folder };
        // The body section (the blank line after the divider, the
        // content, the trailing blank line) is framed with a LINES:
        // count directly under the FILE: header: the parser reads
        // exactly that many lines as the body and never scans inside
        // it, so a divider + FILE: + divider triplet in a note's own
        // text can no longer split it into phantom entries on restore.
        // Backups written before LINES: existed carry no count and are
        // still parsed by the triplet scan (see parse_backup_entries).
        let section = format!("\n{}\n\n", note.content);
        let body_lines = section.matches('\n').count();
        entries_text.push_str(&format!("{}\n", divider));
        entries_text.push_str(&format!(
            "FILE: {} | FOLDER: {} | CREATED: {} | MODIFIED: {}\n",
            note.file_name, folder_label, note.created_at, note.modified_at
        ));
        entries_text.push_str(&format!("LINES: {}\n", body_lines));
        entries_text.push_str(&format!("{}\n", divider));
        entries_text.push_str(&section);
    }

    let mut output = String::new();
    output.push_str("# FOLIO BACKUP - ATOMIC ALL NOTES\n");
    output.push_str(&format!("# Total Notes: {}\n", writable.len()));
    output.push_str(&format!("# Exported At: {}\n", Local::now().to_rfc3339()));
    output.push_str("# Format: Plain Markdown with dividers\n\n");
    output.push_str(&entries_text);
    // Integrity trailer (C7): FNV-1a over the exact bytes of the
    // entries section, so a torn or edited backup is detectable at
    // restore time instead of silently restoring partial data.
    output.push_str(&format!(
        "# Entries-FNV1a: {}\n",
        fnv1a_hex(entries_text.as_bytes())
    ));

    // Keep one previous generation: if the newest backup is ever lost,
    // corrupted, or deleted by accident, the restore can fall back to
    // `All Notes.previous.txt` instead of having no backup at all.
    // Best-effort only — a failed rotation must never fail the backup.
    // The rotation is a rename (R3), not a read+copy: the old main file
    // becomes the previous generation byte-for-byte, with no torn-copy
    // window.
    if backup_path.exists() {
        let _ = rename_with_retry(&backup_path, &prev_path);
    }

    atomic_write_file(&backup_path, &output)?;

    // The rewrite landed: this count is the new degraded-scan
    // baseline. Only the deletions tallied before this flush's scan
    // started are reflected in it — the tally drops by that snapshot
    // and keeps any deletion that landed mid-flush (SPEC5 R-1).
    note_backup_written(writable.len(), tally_at_scan);

    // R22: keep the Documents export copy in step with the live backup,
    // so the out-of-folder copy the user relies on is never staler than
    // the backup itself. Best-effort — failures only log.
    let export_dest = backup_export_dir().join("All Notes.txt");
    if let Err(e) = atomic_write_file(&export_dest, &output) {
        log_line(&format!(
            "could not update the Documents backup copy ({}): {}",
            export_dest.display(),
            e
        ));
    }
    Ok(())
}

/// Parse a backup into (header line, raw body) entries.
///
/// Current backups frame each entry as `divider + FILE: header + LINES: n
/// + divider`, and the body is the n lines that follow — read by count,
/// never scanned, so a divider + FILE: + divider triplet inside a note's
/// own text stays body text instead of splitting the note into phantom
/// entries on restore.
///
/// Backups written before the LINES: framing have no count line; those
/// fall back to the original triplet scan — a divider immediately
/// followed by a FILE: header line and another divider starts an entry,
/// and the body runs until the next entry. A bare divider line inside a
/// body is just body text under both schemes.
fn parse_backup_entries(content: &str) -> Vec<(&str, &str)> {
    // (line text without terminator, byte start, byte end incl. \n)
    let mut lines: Vec<(&str, usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    for line in content.split_inclusive('\n') {
        let start = cursor;
        let end = cursor + line.len();
        let text = line.trim_end_matches(['\r', '\n']);
        lines.push((text, start, end));
        cursor = end;
    }
    let is_divider = |text: &str| text.len() >= 40 && text.bytes().all(|b| b == b'=');
    let is_header = |text: &str| {
        text.trim_start()
            .get(..5)
            .map(|p| p.eq_ignore_ascii_case("file:"))
            .unwrap_or(false)
    };
    // The LINES: count line the writer puts directly under the FILE:
    // header. Anything else on that line means this is not the count
    // (e.g. a legacy backup whose body happens to start similarly).
    let lines_count = |text: &str| -> Option<usize> {
        let rest = text.trim_start().strip_prefix("LINES:")?;
        let rest = rest.trim();
        // Digits only, matching the TS mirror's grammar (SPEC5 R-15):
        // Rust's usize parser also accepts a leading '+', which would
        // frame the same hand-edited backup differently per side.
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        rest.parse::<usize>().ok()
    };

    // (header, body_start, body_end); a legacy entry's body_end is only
    // known once the NEXT entry starts, so it is patched in when found
    // (pending_legacy indexes into `entries`).
    let mut entries: Vec<(&str, usize, usize)> = Vec::new();
    let mut pending_legacy: Option<usize> = None;
    let mut i = 0usize;
    while i < lines.len() {
        let (text, start, _) = lines[i];
        let header = lines.get(i + 1).map(|&(t, _, _)| t);
        if is_divider(text) && header.map(is_header).unwrap_or(false) {
            // Framed entry: divider / FILE: / LINES: n / divider, then
            // exactly n body lines. The body is consumed by count, so
            // nothing inside it can be mistaken for an entry start.
            if let (Some(n), Some(true)) = (
                lines.get(i + 2).and_then(|&(t, _, _)| lines_count(t)),
                lines.get(i + 3).map(|&(t, _, _)| is_divider(t)),
            ) {
                if let Some(p) = pending_legacy.take() {
                    entries[p].2 = start;
                }
                let body_start = lines[i + 3].2;
                let body_end = if n == 0 {
                    body_start
                } else if n <= lines.len() && i + 4 + n <= lines.len() {
                    lines[i + 4 + n - 1].2
                } else {
                    // Truncated backup (or a bogus count): take the rest.
                    content.len()
                };
                entries.push((header.unwrap_or(""), body_start, body_end));
                i = (i + 4).saturating_add(n);
                continue;
            }
            // Legacy entry: divider / FILE: / divider; the body runs
            // until the next entry (patched in above) or end of file.
            if lines.get(i + 2).map(|&(t, _, _)| is_divider(t)).unwrap_or(false) {
                if let Some(p) = pending_legacy.take() {
                    entries[p].2 = start;
                }
                let body_start = lines[i + 2].2;
                entries.push((header.unwrap_or(""), body_start, content.len()));
                pending_legacy = Some(entries.len() - 1);
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    entries
        .into_iter()
        .map(|(header, body_start, body_end)| (header, &content[body_start..body_end]))
        .collect()
}

/// Strip exactly the framing the backup writer puts around each note body:
/// ONE leading newline (the blank line that follows the divider) and TWO
/// trailing newlines (the one that terminates the content's last line plus
/// the blank line that separates the note from the next divider).
///
/// The writer emits `divider\n\n{content}\n\n`, so the section that lands
/// between two dividers is exactly `\n{content}\n\n`.
///
/// The framing is removed by count and not by trimming, so the
/// leading/trailing blank lines that belong to the NOTE itself survive.
fn strip_backup_framing(section: &str) -> &str {
    // Leading: exactly one newline ("\n" or "\r\n").
    let mut out = section;
    if let Some(rest) = out.strip_prefix("\r\n") {
        out = rest;
    } else if let Some(rest) = out.strip_prefix('\n') {
        out = rest;
    }
    // Trailing: exactly two newlines.
    for _ in 0..2 {
        if let Some(rest) = out.strip_suffix("\r\n") {
            out = rest;
        } else if let Some(rest) = out.strip_suffix('\n') {
            out = rest;
        } else {
            break;
        }
    }
    out
}

/// The folder label a Notes/ subdirectory name maps to in note
/// records: a hand-placed "Root" directory holds root notes (SPEC4
/// R-9), so its label is "" — the same mapping collect_notes applies.
/// Every path that derives a folder from a directory name must go
/// through here; find_note_path returning the raw "Root" made
/// save_note clear the draft under ("Root", name) while the draft
/// was parked under ("", name), so the just-saved text came back as
/// a recovery draft on the next launch (SPEC5 R-6).
fn folder_label_for(dir_name: &str) -> String {
    if dir_name.eq_ignore_ascii_case("root") {
        String::new()
    } else {
        dir_name.to_string()
    }
}

// Find an existing note path across Notes/ root and subfolders.
// Root wins deterministically (read_dir order is unspecified).
// Symlinked folders/files are never followed.
fn find_note_path(file_name: &str) -> Option<(PathBuf, String)> {
    if !is_safe_bare_md_name(file_name) {
        return None;
    }
    let notes_dir = get_notes_dir();

    // Check root
    let root_path = notes_dir.join(file_name);
    if root_path.is_file() && !is_symlink_path(&root_path) {
        return Some((root_path, String::new()));
    }

    // Check subfolders, in the canonical sorted order collect_notes
    // scans in (R18) — raw read_dir order here made resolution a coin
    // flip against the duplicate flagging there.
    for (folder_name, dir_path) in sorted_subfolders(&notes_dir) {
        let candidate = dir_path.join(file_name);
        if candidate.is_file() && !is_symlink_path(&candidate) {
            return Some((candidate, folder_label_for(&folder_name)));
        }
    }

    // Identity fallback: the file may be on disk under a different
    // Unicode normalization (NFD) or case spelling of the same name —
    // created by another OS or tool. On NTFS the joins above already
    // match case-insensitively, but normalization differences are byte
    // differences on every filesystem, so scan and compare identity
    // keys. Root first, then subfolders, like the exact pass.
    let wanted = name_identity(file_name);
    let matches = |path: &Path| -> bool {
        path.is_file()
            && !is_symlink_path(path)
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| name_identity(n) == wanted)
                .unwrap_or(false)
    };
    if let Ok(entries) = fs::read_dir(&notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) && matches(&path) {
                return Some((path, String::new()));
            }
        }
    }
    for (folder_name, dir_path) in sorted_subfolders(&notes_dir) {
        if let Ok(subs) = fs::read_dir(&dir_path) {
            for sub in subs.flatten() {
                let sub_path = sub.path();
                if has_md_extension(&sub_path) && matches(&sub_path) {
                    return Some((sub_path, folder_label_for(&folder_name)));
                }
            }
        }
    }
    None
}

/// Lowest free bare name near `base`: base itself, then base_2, base_3, ...
/// Scans root + subfolders so a name already used anywhere is never reused
/// for a different note.
fn unique_bare_name(base: &str) -> String {
    if find_note_path(base).is_none() {
        return base.to_string();
    }
    let stem = md_stem(base);
    let mut n = 2u32;
    loop {
        let suffix = format!("_{}.md", n);
        let candidate = format!("{}{}", stem_fitting(stem, &suffix), suffix);
        if find_note_path(&candidate).is_none() {
            return candidate;
        }
        if n == u32::MAX {
            // Never spin forever if the counter ever wrapped: fall back
            // to a random suffix instead of handing back a taken name.
            let mut rng = rand::rng();
            let suffix = format!("_{}_{}.md", n, rng.random::<u64>());
            return format!("{}{}", stem_fitting(stem, &suffix), suffix);
        }
        n += 1;
    }
}

// Generate a unique Persian/Arabic/Unicode safe file name.
// The random suffix is u32 (4 billion values); create_note enforces
// global uniqueness via unique_bare_name(), so even an (astronomically
// unlikely) same-second collision suffixes instead of overwriting.
//
// The slug is built by slug_from_content(): forbidden Windows characters
// become spaces and DOTS become word separators, so a name never contains
// a ".." that the name validator would reject.
fn generate_safe_file_name(content: &str) -> String {
    let now = Local::now();
    let date_prefix = now.format("%Y-%m-%d_%H-%M-%S").to_string();
    let truncated_slug = slug_from_content(content);

    let mut rng = rand::rng();
    let hex: u32 = rng.random();

    let candidate = if truncated_slug.is_empty() {
        format!("{}_note_{:08x}.md", date_prefix, hex)
    } else {
        format!("{}_{}_{:08x}.md", date_prefix, truncated_slug, hex)
    };

    // SAFETY NET: the name must pass the very validator save_note() uses.
    // A note whose name the backend refuses to save is listed in the UI but
    // can never be written to disk again — the text is silently lost on
    // every edit. The generator therefore PROVES the name is saveable
    // instead of trusting the slug rules to have thought of everything. The
    // fallback keeps the timestamp and the random suffix, so it is just as
    // unique.
    if is_safe_bare_md_name(&candidate) {
        candidate
    } else {
        format!("{}_note_{:08x}.md", date_prefix, hex)
    }
}

/// The file-name slug for a note: the first non-empty line, with the
/// characters Windows forbids in a path (<>:"/\|?*) AND the control
/// characters replaced by a space, dots turned into word separators, words
/// joined by '-', truncated to 36 characters.
///
/// The forbidden characters are REPLACED (not removed) so the words stay
/// separate and the Rust generator agrees with the TypeScript one
/// (utils.ts). A control character is not whitespace, so it must be
/// replaced too — is_safe_bare_md_name() rejects control characters, and a
/// name carrying one could never be saved.
fn slug_from_content(content: &str) -> String {
    let first_line = content.lines().map(|s| s.trim()).find(|s| !s.is_empty()).unwrap_or("");

    let clean: String = first_line
        .chars()
        .map(|c| {
            // U+FEFF (a BOM that survived into the text, e.g. pasted
            // content) is a word separator like the other replacements —
            // it must never land in a generated file name.
            if c == '.'
                || c == '\u{FEFF}'
                || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || c.is_control()
            {
                ' '
            } else {
                c
            }
        })
        .collect();

    let words: Vec<&str> = clean.split_whitespace().collect();
    let slug = words.join("-");
    // Truncate on char boundaries (already) — chars() avoids splitting
    // surrogate pairs / grapheme clusters in UTF-16 terms.
    slug.chars().take(36).collect()
}

// ============================================================================
// TAURI COMMANDS
// ============================================================================

fn get_notes() -> Result<Vec<Note>, FolioError> {
    // Pure read. The backup is rewritten only by mutations (via the
    // debounced mark_backup_dirty()), never on reads. A failed scan is
    // an error (R6), never a fake empty library.
    collect_notes()
}

fn create_note(content: String, folder: String) -> Result<Note, FolioError> {
    if content.len() > MAX_CONTENT_BYTES {
        return Err(FolioError::too_large("Note is too large to save."));
    }
    // Serialize with the other mutations (save/delete/move/restore all
    // hold this lock): two concurrent creates could otherwise interleave
    // their writes so the backup's next scan raced a half-created note.
    let _guard = lock_registry();
    // The folder goes through the validated resolver — a traversal string
    // can never escape Notes/.
    let target_dir = resolve_folder_dir(&folder).map_err(FolioError::invalid_name)?;
    // Canonical folder label echoed back so the UI agrees with disk.
    let canonical_folder = if target_dir == get_notes_dir() {
        String::new()
    } else {
        target_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    if !target_dir.exists() {
        fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    }

    // Never overwrite an existing note — suffix until globally unique.
    let file_name = unique_bare_name(&generate_safe_file_name(&content));
    let file_path = target_dir.join(&file_name);
    // atomic write (creates the parent dir if needed), short rename
    // budget — the registry lock is held (R8).
    atomic_write_file_with_budget(&file_path, &content, RENAME_BUDGET_LOCKED_MS)?;
    note_written(&file_path, &content);

    // The creation time is the one encoded in the generated name, so the
    // note this call returns already agrees with what get_notes() reports
    // for it (which derives created_at from the name, second precision).
    let now = created_at_from_name(&file_name).unwrap_or_else(|| Local::now().to_rfc3339());
    let note = Note {
        size_bytes: content.len() as u64,
        content_hash: content_hash(&content),
        file_name,
        folder: canonical_folder,
        content,
        created_at: now.clone(),
        modified_at: now,
        pinned: false,
        load_error: None,
        name_valid: true,
        needs_transcode: false,
        trashed_at: String::new(),
    };

    mark_backup_dirty();

    Ok(note)
}

fn save_note(
    file_name: String,
    content: String,
    expected_hash: Option<String>,
) -> Result<String, FolioError> {
    // Reject paths and non-md names, and ONLY update an existing note.
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    if content.len() > MAX_CONTENT_BYTES {
        return Err(FolioError::too_large("Note is too large to save."));
    }

    // Hold the registry lock for the whole save. Sharing the lock with
    // delete_note() makes the two mutually exclusive, so a late autosave
    // cannot resurrect a note that was just deleted.
    let _guard = lock_registry();

    // If the file is not where find_note_path expects it, it is NOT saved.
    // Writing it to the root instead would resurrect a note that had just
    // been deleted (a late autosave racing the delete) — real data
    // corruption. Return a `not_found` Err so the frontend takes its
    // failure path, which parks the typed text in a draft instead of
    // dropping it.
    let (path, folder) = match find_note_path(&file_name) {
        Some((p, f)) => (p, f),
        None => return Err(FolioError::not_found("Note not found on disk.")),
    };

    // Read the current on-disk content once: it backs BOTH the conflict
    // check and the revision snapshot below.
    let current = read_note_file(&path);
    if let Some(error) = &current.load_error {
        // Never save over a file whose bytes we could not read — the
        // write would replace content nobody has seen. An oversize file
        // reports with the `too_large` kind, not generic io, so the
        // frontend can show the size-specific message.
        if error == "too_large" {
            return Err(FolioError::too_large("This note is too large to save."));
        }
        return Err(FolioError::io(format!(
            "Could not read the current note ({error}); save cancelled."
        )));
    }

    // First save of a legacy-encoding note (R16b): preserve the RAW
    // on-disk bytes as a .bin revision before the decoded text replaces
    // them — the decoded content is not the original bytes.
    if current.needs_transcode {
        if let Ok(raw_bytes) = fs::read(&path) {
            snapshot_raw_bytes(&file_name, &raw_bytes);
        }
    }

    // Conflict check: when the caller supplies the hash of the content
    // it loaded, the file must still hold exactly that content. A
    // mismatch means another editor (or a sync tool) changed the note
    // underneath us — refuse and let the user choose, never overwrite
    // blindly. None skips the check (explicit Overwrite, web fallback).
    if let Some(expected) = &expected_hash {
        if content_hash(&current.content) != *expected {
            return Err(FolioError::conflict(
                "This note changed on disk since it was loaded.",
            ));
        }
    }

    // Revision snapshot of the PREVIOUS content before it is replaced.
    // A note with no history yet forces the snapshot past the merge
    // window (R16c): its pre-edit original must always survive.
    if current.content != content {
        let force = !history_has_entries(&file_name);
        snapshot_revision_inner(&file_name, &current.content, force);
    }

    // Atomic write (creates the parent dir if needed) with a detailed error
    // carrying the full path, so a failure shows exactly where and why it
    // failed instead of a bare OS error. The rename runs on the short
    // budget: the registry lock is held (R8).
    atomic_write_file_with_budget(&path, &content, RENAME_BUDGET_LOCKED_MS)?;
    note_written(&path, &content);

    // The save landed, so any parked draft for this note is stale by
    // definition (C3): clear it here, under the same lock, instead of
    // trusting the frontend to call clear_draft afterwards — a crash
    // between the save and that call used to resurrect the draft on
    // the next launch and offer it as if the save had failed.
    clear_draft_entry(&folder, &file_name);

    mark_backup_dirty();

    // The frontend's new baseline for the next conflict check.
    Ok(content_hash(&content))
}

fn delete_note(file_name: String) -> Result<bool, FolioError> {
    // Deleting is a SOFT delete — the file moves to a Trash/ folder next to
    // the exe (with its original folder recorded in trash.json) instead of
    // being destroyed. Restore brings it back; "Delete forever"
    // (delete_note_permanent) is the only destroy.
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    let _guard = lock_registry();
    if let Some((path, folder)) = find_note_path(&file_name) {
        trash_one(&path, &file_name, &folder)?;
        note_removed(&path);
        // The note left the library: the next backup flush may
        // legitimately shrink by one (SPEC4 R-1).
        mark_backup_dirty_with_deletions(1);
        return Ok(true);
    }
    Ok(false)
}

// ===========================================================================
// TRASH — soft delete with restore . Trashed .md files live in a
// top-level Trash/ folder next to the exe (NOT inside Notes/, so
// get_notes() never lists them). trash.json records each file's original
// folder + when it was trashed, so Restore puts it back where it was.
// ===========================================================================

fn trash_dir() -> PathBuf {
    if let Some(paths) = APP_PATHS.get() {
        return paths.trash_dir.clone();
    }
    let dir = get_app_dir().join("Trash");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

fn history_dir() -> PathBuf {
    get_app_dir().join("History")
}

fn drafts_dir() -> PathBuf {
    get_app_dir().join("Drafts")
}

fn trash_registry_path() -> PathBuf {
    get_app_dir().join("trash.json")
}

/// One trash.json entry in the v1 on-disk format: named fields, so the
/// format can grow without breaking readers.
#[derive(Debug, Serialize, Deserialize)]
struct TrashEntry {
    #[serde(rename = "fileName")]
    file_name: String,
    folder: String,
    #[serde(rename = "trashedAt")]
    trashed_at: String,
}

/// trash.json on disk: the v1 envelope `{"version":1,"entries":[...]}`.
/// Readers still accept the v0 bare array of (file_name, folder,
/// trashed_at) tuples; the next write upgrades the file.
#[derive(Debug, Serialize, Deserialize)]
struct TrashRegistryFile {
    version: u32,
    entries: Vec<TrashEntry>,
}

fn trash_entry_tuple(entry: &serde_json::Value) -> Option<(String, String, String)> {
    // v1 object shape.
    if let Some(obj) = entry.as_object() {
        return Some((
            obj.get("fileName")?.as_str()?.to_string(),
            obj.get("folder")?.as_str()?.to_string(),
            obj.get("trashedAt")?.as_str()?.to_string(),
        ));
    }
    // v0 tuple shape.
    let arr = entry.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    Some((
        arr[0].as_str()?.to_string(),
        arr[1].as_str()?.to_string(),
        arr[2].as_str()?.to_string(),
    ))
}

/// (file_name, original_folder, trashed_at_iso)
fn read_trash_registry() -> Vec<(String, String, String)> {
    let path = trash_registry_path();
    if let Some(data) = read_registry_file(&path) {
        // v1 envelope first.
        if let Ok(file) = serde_json::from_str::<TrashRegistryFile>(&data) {
            return file
                .entries
                .into_iter()
                .map(|e| (e.file_name, e.folder, e.trashed_at))
                .collect();
        }
        // v0: a bare array of tuples.
        if let Ok(v) = serde_json::from_str::<Vec<(String, String, String)>>(&data) {
            return v;
        }
        // Salvage: one bad entry must not wipe every trashed note's folder
        // attribution — keep the entries that still parse (the next
        // registry write would otherwise overwrite the file and lose them).
        // Handles a damaged v1 envelope as well as the v0 array.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) {
            let entries: Vec<serde_json::Value> = if value.is_array() {
                value.as_array().cloned().unwrap_or_default()
            } else {
                value
                    .get("entries")
                    .and_then(|e| e.as_array().cloned())
                    .unwrap_or_default()
            };
            return entries.iter().filter_map(trash_entry_tuple).collect();
        }
    }
    Vec::new()
}

fn write_trash_registry(entries: &[(String, String, String)]) -> Result<(), FolioError> {
    let file = TrashRegistryFile {
        version: 1,
        entries: entries
            .iter()
            .map(|(file_name, folder, trashed_at)| TrashEntry {
                file_name: file_name.clone(),
                folder: folder.clone(),
                trashed_at: trashed_at.clone(),
            })
            .collect(),
    };
    // Serialization failure is an internal error, not io (R21).
    let json = serde_json::to_string_pretty(&file)?;
    atomic_write_file_with_budget(&trash_registry_path(), &json, RENAME_BUDGET_LOCKED_MS)
        .map_err(FolioError::io)
}

fn trash_one(path: &PathBuf, file_name: &str, folder: &str) -> Result<(), String> {
    // The registry write is atomic and the caller holds REGISTRY_LOCK, so
    // the read-modify-write cannot race another trash/restore.
    let dest = trash_dir().join(file_name);
    // Whether a trashed file already holds this bare name, captured
    // BEFORE the rename below moves the new file into Trash/. The
    // registry cleanup after the rename decides from this flag: after
    // the rename, Trash/<name> exists in BOTH cases (in the no-collision
    // case it is the file just moved in), so testing existence there
    // cannot tell a live same-name entry from a stale one.
    let had_collision = dest.exists();
    // Never overwrite a trashed file with the same name: suffix it with a
    // random hex so two deletes in the same second can never collide.
    let dest = if had_collision {
        // The name arrived via the case-insensitive check; keep the original
        // stem but build the suffix from it with the shared helper, so
        // "NOTE.MD" becomes "NOTE_12-00-00_abcd1234.md" (not "NOTE.MD_...").
        let stem = md_stem(file_name);
        let stamp = Local::now().format("%H-%M-%S").to_string();
        let mut rng = rand::rng();
        let hex: u32 = rng.random();
        let mut suffix = format!("_{}_{:08x}.md", stamp, hex);
        let mut candidate =
            trash_dir().join(format!("{}{}", stem_fitting(stem, &suffix), suffix));
        // Final guard: keep suffixing until the name is free.
        let mut n = 0u32;
        while candidate.exists() {
            n += 1;
            suffix = format!("_{}_{:08x}_{}.md", stamp, hex, n);
            candidate = trash_dir()
                .join(format!("{}{}", stem_fitting(stem, &suffix), suffix));
        }
        candidate
    } else {
        dest
    };
    rename_with_retry_locked(path, &dest).map_err(|e| e.to_string())?;
    let mut reg = read_trash_registry();
    // Drop only a STALE entry for this bare name (one whose file is gone):
    // when the destination was suffixed because a trashed file with this
    // name already exists, that file's entry must survive — it still maps
    // the live trashed file to its original folder. Dropping every entry
    // for the name would leave the first trashed note with no folder to
    // restore to. When there was no collision the destination holds this
    // name, so any prior entry for it can only be stale (its file is
    // gone), and dropping it is what keeps the registry from going stale.
    reg.retain(|(f, _, _)| f != file_name || had_collision);
    reg.push((
        dest.file_name().unwrap_or_default().to_string_lossy().to_string(),
        folder.to_string(),
        Local::now().to_rfc3339(),
    ));
    if let Err(e) = write_trash_registry(&reg) {
        // Roll back the rename so the note is not orphaned without a
        // registry entry.
        let _ = rename_with_retry_locked(&dest, path);
        return Err(e.to_string());
    }
    Ok(())
}

fn get_trash() -> Result<Vec<Note>, FolioError> {
    let dir = trash_dir();
    let pins = read_pins();
    let mut notes = Vec::new();
    // Read the registry ONCE, not per entry.
    let reg = read_trash_registry();
    let mut earliest: HashMap<&str, (&str, &str)> = HashMap::new();
    for (f, folder, trashed_at) in &reg {
        earliest
            .entry(f.as_str())
            .or_insert((folder.as_str(), trashed_at.as_str()));
    }
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                    let read = read_note_file(&path);
                    let metadata = entry.metadata().ok();
                    let modified = metadata
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .map(|t| chrono::DateTime::<Local>::from(t).to_rfc3339())
                        .unwrap_or_else(|| Local::now().to_rfc3339());
                    let (folder, trashed_at) =
                        earliest.get(file_name).copied().unwrap_or_default();
                    let pinned = pin_matches(&pins, folder, file_name);
                    notes.push(Note {
                        file_name: file_name.to_string(),
                        folder: folder.to_string(),
                        content_hash: content_hash(&read.content),
                        content: read.content,
                        created_at: modified.clone(),
                        modified_at: modified,
                        pinned,
                        size_bytes: read.size_bytes,
                        load_error: read.load_error,
                        name_valid: is_safe_bare_md_name(file_name),
                        needs_transcode: read.needs_transcode,
                        trashed_at: trashed_at.to_string(),
                    });
                }
            }
        }
    }
    notes.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    Ok(notes)
}

fn restore_note(file_name: String) -> Result<bool, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    let _guard = lock_registry();
    let src = trash_dir().join(&file_name);
    if !src.is_file() || is_symlink_path(&src) {
        return Ok(false);
    }
    // Read once and reuse below: the lock is held throughout, so nothing
    // else can change the registry in between.
    let mut reg = read_trash_registry();
    let folder = reg
        .iter()
        .find(|(f, _, _)| f == &file_name)
        .map(|(_, folder, _)| folder.clone())
        .unwrap_or_default();
    // The recorded folder is hand-editable JSON — re-validate it. An
    // invalid folder name must not make the note unrestorable, so it lands
    // in the root folder instead: a note in the wrong place beats a note
    // that is lost.
    let dest_dir = resolve_folder_dir(&folder).unwrap_or_else(|_| get_notes_dir());
    if !dest_dir.exists() {
        fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    }
    // The check is global (root + every subfolder), not just the
    // destination folder: notes are identified by bare name, so restoring
    // a second "x.md" into another folder would leave two notes the UI
    // cannot tell apart — save/delete would hit the wrong one. On Windows
    // fs::rename overwrites, so the check also keeps a live note from
    // being destroyed by a restore.
    if find_note_path(&file_name).is_some() {
        return Err(FolioError::name_exists(
            "A note with that name already exists.",
        ));
    }
    let dest = dest_dir.join(&file_name);
    rename_with_retry_locked(&src, &dest).map_err(|e| e.to_string())?;
    note_written(&dest, &read_note_file(&dest).content);
    reg.retain(|(f, _, _)| f != &file_name);
    // The note IS restored at this point. A failed registry write must not
    // turn a successful restore into a reported failure (the UI would claim
    // "Restore Failed" for a note that is actually back). The stale entry
    // is harmless — get_trash lists the files on disk — and is cleaned by
    // the next successful registry write.
    if let Err(e) = write_trash_registry(&reg) {
        log_line(&format!("restore_note: could not update trash.json: {e}"));
    }
    mark_backup_dirty();
    Ok(true)
}

/// Drop every pin entry for a bare name: the legacy bare entry AND any
/// composite "folder\nname" entries (C4) — the note is gone, so no copy
/// of the name anywhere may stay pinned through it.
///
/// A note that no longer exists must not keep an entry in pins.json: the
/// file would grow without bound, and a new note reusing the name would
/// come up pinned for no reason.
///
/// The caller must hold REGISTRY_LOCK: every caller is a command that
/// already does.
fn unpin(file_name: &str) {
    let mut pins = read_pins();
    let before = pins.len();
    pins.retain(|entry| {
        entry != file_name
            && entry
                .split_once('\n')
                .map(|(_, name)| name != file_name)
                .unwrap_or(true)
    });
    if pins.len() != before {
        let _ = write_pins(&pins);
    }
}

/// Drop several pin entries with a single registry read + write. Deleting
/// a folder full of notes (or emptying the trash) unpins every note it
/// destroys; doing that one atomic registry rewrite per note is one
/// temp-file + fsync + rename cycle each, for no benefit.
///
/// Like unpin, the caller must hold REGISTRY_LOCK.
fn unpin_many(file_names: &[String]) {
    if file_names.is_empty() {
        return;
    }
    let names: HashSet<&str> = file_names.iter().map(|n| n.as_str()).collect();
    let mut pins = read_pins();
    let before = pins.len();
    pins.retain(|entry| {
        !names.contains(entry.as_str())
            && entry
                .split_once('\n')
                .map(|(_, name)| !names.contains(name))
                .unwrap_or(true)
    });
    if pins.len() != before {
        let _ = write_pins(&pins);
    }
}

fn delete_note_permanent(file_name: String) -> Result<bool, FolioError> {
    // The only destroy: removes the file from Trash/ for good.
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    let _guard = lock_registry();
    let path = trash_dir().join(&file_name);
    if path.is_file() && !is_symlink_path(&path) {
        fs::remove_file(&path).map_err(|e| e.to_string())?;
        let mut reg = read_trash_registry();
        reg.retain(|(f, _, _)| f != &file_name);
        let _ = write_trash_registry(&reg);
        // Pins, history and drafts are keyed by BARE name: when a
        // LIVE note still carries this name, they belong to the live
        // note too and must survive the trashed copy's destruction
        // (SPEC4 R-6).
        if find_note_path(&file_name).is_none() {
            // The note is gone for good — drop its pin as well.
            unpin(&file_name);
            // ...and its revision history and any parked draft (R15):
            // both would otherwise outlive the note forever.
            remove_history_and_drafts(&file_name);
        }
        // The note left for good: the next backup flush may
        // legitimately shrink by one (SPEC4 R-1).
        mark_backup_dirty_with_deletions(1);
        return Ok(true);
    }
    Ok(false)
}

fn empty_trash() -> Result<bool, FolioError> {
    // Every .md file in Trash/ is destroyed (the folder is the app's own
    // trash — the registry in trash.json only remembers which folder a
    // note came from). Files that are not .md are left alone.
    let _guard = lock_registry();
    let dir = trash_dir();
    let mut emptied: Vec<String> = Vec::new();
    let mut failures = 0usize;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if fs::remove_file(&path).is_ok() {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        emptied.push(name.to_string());
                    }
                } else {
                    // Count the misses: a silent skip would report success
                    // even when files survive on disk.
                    failures += 1;
                }
            }
        }
    }
    // The registry file is dropped only when NO .md file remains in
    // Trash/ at all (SPEC4 R-13): whenever any remain — counted
    // failures or not (e.g. a symlink the loop skipped) — the
    // survivors branch runs, keeping the folder attribution of the
    // notes that are still there. Dropping the whole registry would
    // leave them listed with no home to restore to. Entries whose
    // file is gone (the ones just emptied, or already stale) are
    // dropped by the survivors filter.
    let any_md_remains = fs::read_dir(&dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let path = entry.path();
                path.is_file() && has_md_extension(&path)
            })
        })
        .unwrap_or(false);
    if !any_md_remains {
        let _ = fs::remove_file(trash_registry_path());
    } else {
        let survivors: Vec<(String, String, String)> = read_trash_registry()
            .into_iter()
            .filter(|(f, _, _)| trash_dir().join(f).is_file())
            .collect();
        let _ = write_trash_registry(&survivors);
    }
    // Pins, histories and drafts are keyed by BARE name: for a name a
    // LIVE note still carries, they belong to the live note too and
    // must survive (SPEC4 R-6). Only the names with no live copy lose
    // them.
    let orphaned: Vec<String> = emptied
        .iter()
        .filter(|name| find_note_path(name).is_none())
        .cloned()
        .collect();
    unpin_many(&orphaned);
    // Their revision histories and parked drafts go too (R15).
    for name in &orphaned {
        remove_history_and_drafts(name);
    }
    // The emptied notes left for good: the next backup flush may
    // legitimately shrink by that many (SPEC4 R-1).
    if !emptied.is_empty() {
        mark_backup_dirty_with_deletions(emptied.len());
    }
    if failures > 0 {
        return Err(FolioError::partial(format!(
            "{} note(s) in Trash could not be permanently deleted (the destination may be locked or read-only).",
            failures
        )));
    }
    Ok(true)
}

// ===========================================================================
// EXPORT — write .md copies into an Exports/ folder next to the exe .
// No save dialog plugin needed; the folder is right next to the app.
// ===========================================================================

/// Where an exported backup copy goes: a `Folio` folder inside the
/// user's Documents, so the copy survives the app folder being moved
/// or deleted. Documents is resolved through the Windows known-folders
/// API (via `dirs`), so cloud-synced folder redirection is respected.
/// Falls back to the app-folder Exports/ only when the real Documents
/// folder cannot be resolved or created.
fn backup_export_dir() -> PathBuf {
    if let Some(docs) = dirs::document_dir() {
        let dir = docs.join("Folio");
        if fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    exports_dir()
}

fn exports_dir() -> PathBuf {
    let dir = get_app_dir().join("Exports");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

/// The export path for a note inside `dir`.
///
/// Two notes in different folders can share a bare file name (the app
/// identifies notes by their bare name). Exporting both to
/// `Exports/<name>.md` would let the second overwrite the first and
/// silently lose a note.
///
/// The rule here: reuse `dir/<name>.md` when it is free or already holds
/// EXACTLY this content (a refresh of the same note); otherwise take the
/// first free "stem_N.md" slot — or one that already holds this content,
/// so exporting twice does not pile up a new file every time.
fn export_path_for(dir: &Path, file_name: &str, content: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    if read_note_content(&candidate) == content {
        return candidate;
    }
    let stem = md_stem(file_name);
    let mut n = 1u32;
    loop {
        let candidate = dir.join(format!("{}_{}.md", stem, n));
        if !candidate.exists() {
            return candidate;
        }
        if read_note_content(&candidate) == content {
            return candidate;
        }
        if n == u32::MAX {
            let mut rng = rand::rng();
            return dir.join(format!("{}_{}_{}.md", stem, n, rng.random::<u64>()));
        }
        n += 1;
    }
}

fn export_note(file_name: String) -> Result<String, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    // Serialize the pick-a-free-export-path + write pair: two concurrent
    // exports of same-named notes could otherwise both pick the same free
    // slot and the second overwrite the first.
    let _guard = lock_registry();
    let (path, _) =
        find_note_path(&file_name).ok_or_else(|| FolioError::not_found("Note not found."))?;
    // Decoding read: an export must never lose readable text just
    // because the note is in a legacy encoding. A note that cannot be
    // read at all (or is oversize) fails loudly instead of exporting
    // an empty file.
    let read = read_note_file(&path);
    if read.load_error.as_deref() == Some("too_large") {
        return Err(FolioError::too_large("Note is too large to export."));
    }
    if let Some(error) = &read.load_error {
        return Err(FolioError::io(format!(
            "Could not read the note ({error}); export cancelled."
        )));
    }
    let content = read.content;
    let dest = export_path_for(&exports_dir(), &file_name, &content);
    atomic_write_file(&dest, &content)?;
    Ok(dest.display().to_string())
}

fn export_all_notes() -> Result<String, FolioError> {
    // Collect FIRST (SPEC5 R-16): the scan reads every note's full
    // content, and holding REGISTRY_LOCK across it would park every
    // other mutation (saves included) behind the whole scan on a
    // large library. The lock is taken only around the write loop,
    // where the serialization actually matters — same as export_note,
    // the per-note pick-a-free-slot + write pairs must not interleave
    // with each other or with a concurrent export.
    let notes = get_notes()?;
    let _guard = lock_registry();
    let dir = exports_dir();
    let mut count = 0;
    let mut failures = 0usize;
    for note in &notes {
        if note.load_error.is_some() || note.content.len() > MAX_CONTENT_BYTES {
            failures += 1;
            continue;
        }
        // Never overwrite another note's export (see export_path_for).
        let dest = export_path_for(&dir, &note.file_name, &note.content);
        if atomic_write_file(&dest, &note.content).is_ok() {
            count += 1;
        } else {
            failures += 1;
        }
    }
    let suffix = if failures > 0 { format!(" ({} failed)", failures) } else { String::new() };
    Ok(format!("{} note{} exported to {}{}", count, if count == 1 { "" } else { "s" }, dir.display(), suffix))
}

fn move_notes(file_names: Vec<String>, target_folder: String) -> Result<bool, FolioError> {
    if file_names.len() > 500 {
        return Err(FolioError::internal("Too many notes in one batch."));
    }
    let _guard = lock_registry();
    // The validated resolver — traversal can never escape Notes/.
    let dest_dir = resolve_folder_dir(&target_folder).map_err(FolioError::invalid_name)?;
    if !dest_dir.exists() {
        fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    }

    let mut failures = 0usize;
    // How many of the requested names actually matched a note (moved,
    // or already at the destination). The web fallback reports
    // moved=false when nothing matched; SPEC4 R-14 makes the desktop
    // side agree instead of claiming success for an all-miss batch.
    let mut matched = 0usize;
    // The canonical label of the destination folder, for pin transfers.
    let dest_folder_label = if dest_dir == get_notes_dir() {
        String::new()
    } else {
        dest_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    for name in &file_names {
        if is_safe_bare_md_name(name) {
            if let Some((old_path, old_folder)) = find_note_path(name) {
                matched += 1;
                let new_path = dest_dir.join(name);
                if old_path == new_path {
                    continue;
                }
                // The same file reached through a case-variant spelling of
                // its folder ("Work" vs "work" is one directory on NTFS):
                // the destination "exists" but it IS the note being moved,
                // so this is a no-op, not a collision to suffix. Without
                // this check the note would be renamed to *_moved.md for
                // moving into the folder it already lives in.
                if new_path.exists() {
                    if let (Ok(a), Ok(b)) =
                        (old_path.canonicalize(), new_path.canonicalize())
                    {
                        if a == b {
                            continue;
                        }
                    }
                }
                // fs::rename silently overwrites a same-name
                // destination on Windows. Keep both files: if the target
                // already holds a different note, suffix the incoming one.
                if new_path.exists() {
                    let stem = md_stem(name);
                    let mut suffix = "_moved.md".to_string();
                    let mut candidate_name = format!("{}{}", stem_fitting(stem, &suffix), suffix);
                    let mut candidate = dest_dir.join(&candidate_name);
                    let mut n = 0u32;
                    while candidate.exists() {
                        n += 1;
                        suffix = format!("_moved_{}.md", n);
                        candidate_name = format!("{}{}", stem_fitting(stem, &suffix), suffix);
                        candidate = dest_dir.join(&candidate_name);
                    }
                    if rename_with_retry_locked(&old_path, &candidate).is_err() {
                        failures += 1;
                    } else {
                        transfer_pin(&old_folder, name, &dest_folder_label, &candidate_name);
                        retag_draft(&old_folder, name, &dest_folder_label, &candidate_name);
                        // The revision history follows the new name
                        // too (SPEC5 R-5) — it is keyed by bare name.
                        rename_history_dir(name, &candidate_name);
                        note_removed(&old_path);
                        note_written(&candidate, &read_note_file(&candidate).content);
                    }
                } else if rename_with_retry_locked(&old_path, &new_path).is_err() {
                    failures += 1;
                } else {
                    transfer_pin(&old_folder, name, &dest_folder_label, name);
                    retag_draft(&old_folder, name, &dest_folder_label, name);
                    note_removed(&old_path);
                    note_written(&new_path, &read_note_file(&new_path).content);
                }
            }
        }
    }

    mark_backup_dirty();

    // Report partial failure instead of claiming a clean move — the UI then
    // refreshes and the user sees what actually happened on disk.
    if failures > 0 {
        return Err(FolioError::partial(format!(
            "{} note(s) could not be moved (the destination may be locked or read-only).",
            failures
        )));
    }
    // Nothing matched (every name invalid or not found): report
    // moved=false like the web fallback does (SPEC4 R-14).
    if matched == 0 {
        return Ok(false);
    }
    Ok(true)
}

fn get_folders() -> Result<Vec<FolderInfo>, FolioError> {
    let notes_dir = get_notes_dir();
    // Start from the registry (source of truth), then add any directory on
    // disk that is not registered yet (e.g. created by hand). A folder shows
    // even if its directory could not be created.
    //
    // The registry is hand-editable JSON: drop entries that could never be
    // a real folder — a crafted ".." or absolute path would make the count
    // loop below read_dir() an arbitrary directory — and dedupe
    // case-insensitively (NTFS), so one folder never shows on two rows.
    // "Root" is the backup-file label for the empty folder, never a real
    // folder name, so a registry entry for it is dropped like any other
    // unusable name.
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for n in read_folders_registry() {
        if n.eq_ignore_ascii_case("root") {
            continue;
        }
        if clean_folder_name(&n).as_deref() == Some(n.as_str()) && seen.insert(n.to_lowercase()) {
            names.push(n);
        }
    }
    if let Ok(entries) = fs::read_dir(&notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink_path(&path) {
                let name = entry.file_name().to_string_lossy().to_string();
                // Same "Root" exclusion the registry pass above applies:
                // "Root" is the backup label for the empty folder, never
                // a real folder, so a Notes/Root directory on disk is
                // not listed either (its notes are collected under the
                // "Root" label like root notes, not as a folder).
                if name.eq_ignore_ascii_case("root") {
                    continue;
                }
                if seen.insert(name.to_lowercase()) {
                    names.push(name);
                }
            }
        }
    }

    let mut folders = Vec::new();
    for name in names {
        let mut count = 0;
        let dir = notes_dir.join(&name);
        if dir.is_dir() && !is_symlink_path(&dir) {
            if let Ok(subs) = fs::read_dir(&dir) {
                for sub in subs.flatten() {
                    let sp = sub.path();
                    if sp.is_file() && !is_symlink_path(&sp) && has_md_extension(&sp) {
                        count += 1;
                    }
                }
            }
        }
        folders.push(FolderInfo { name, count });
    }

    folders.sort_by_key(|a| a.name.to_lowercase());
    Ok(folders)
}

fn create_folder(folder_name: String) -> Result<bool, FolioError> {
    let clean_name = match clean_folder_name(&folder_name) {
        Some(n) => n,
        None => return Err(FolioError::invalid_name("Invalid folder name")),
    };
    // "Root" is the backup-file label for the empty folder: a real folder
    // with that name would be written to the backup as FOLDER: Root and
    // restored into the root instead.
    if clean_name.eq_ignore_ascii_case("root") {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }

    // A symlinked directory with this name must never be registered as a
    // folder: note operations refuse to write through symlinked folders,
    // so the folder would appear in the UI and accept nothing. Checked
    // before the registry write, so a rejected name leaves no entry behind.
    let path = get_notes_dir().join(&clean_name);
    if path.exists() && is_symlink_path(&path) {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }

    // Register first: the registry write is a plain file write next to the
    // exe, so the folder is guaranteed to exist in the UI even if directory
    // creation fails on this machine. If the registry write fails, still
    // try the directory — a folder that exists on disk is listed by
    // get_folders too, so the folder appears either way. Only fail if both
    // are impossible.
    let _reg_guard = lock_registry();
    let mut names = read_folders_registry();
    // A case-only variant of an existing folder is the same directory on
    // NTFS — registering both shows one folder on two rows (the same
    // phantom split rename_folder rejects for renames).
    if names.iter().any(|n| n.eq_ignore_ascii_case(&clean_name)) {
        return Err(FolioError::name_exists(
            "A folder with that name already exists.",
        ));
    }
    let mut registry_ok = true;
    let mut registry_err = String::new();
    if !names.contains(&clean_name) {
        names.push(clean_name.clone());
        if let Err(e) = write_folders_registry(&names) {
            registry_ok = false;
            registry_err = e.to_string();
        }
    }

    // Create the directory opportunistically. If this fails, the folder
    // still exists (registry) and the directory is created later when the
    // first note is moved into it — do NOT fail the whole command over it.
    let mut dir_ok = path.exists();
    if !dir_ok {
        dir_ok = fs::create_dir_all(&path).is_ok();
    }
    if registry_ok || dir_ok {
        return Ok(true);
    }
    Err(FolioError::io(format!(
        "Could not create folder '{}' (registry: {}; path: {})",
        clean_name, registry_err, path.display()
    )))
}

fn rename_folder(old_name: String, new_name: String) -> Result<bool, FolioError> {
    let clean_new = match clean_folder_name(&new_name) {
        Some(n) => n,
        None => return Err(FolioError::invalid_name("Invalid new folder name")),
    };
    // "Root" is the backup-file label for the empty folder (see
    // resolve_folder_dir): a real folder with that name breaks the
    // backup round-trip.
    if clean_new.eq_ignore_ascii_case("root") {
        return Err(FolioError::invalid_name("Invalid new folder name"));
    }

    let notes_dir = get_notes_dir();
    // The OLD name is untrusted IPC too — validate before joining.
    let clean_old = match clean_folder_name(&old_name) {
        Some(n) => n,
        None => return Err(FolioError::invalid_name("Invalid folder name")),
    };
    // A case-only rename is a no-op for the directory on Windows but would
    // create a phantom registry case split — reject it up front.
    if clean_old.eq_ignore_ascii_case(&clean_new) && clean_old != clean_new {
        return Err(FolioError::invalid_name(
            "Case-only folder renames are not supported.",
        ));
    }
    let old_path = notes_dir.join(&clean_old);
    let new_path = notes_dir.join(&clean_new);
    // Never rename over an existing folder (fs::rename existing-dir
    // semantics vary by OS; overwriting/merge would lose notes).
    if new_path.exists() && old_path.exists() {
        return Err(FolioError::name_exists(
            "A folder with that name already exists.",
        ));
    }
    // Neither end of the rename may be a symlink: renaming a symlinked
    // folder would only move the link, and the result would be a registered
    // folder note operations refuse to write through.
    if (new_path.exists() && is_symlink_path(&new_path))
        || (old_path.exists() && is_symlink_path(&old_path))
    {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }

    let _reg_guard = lock_registry();
    // A folder that exists only in the registry (its directory is gone) has
    // no path to collide with — but renaming it onto a name that is ALREADY
    // registered would put that name in the registry twice, and the folder
    // panel would show the same folder on two rows. Reject it. Checked
    // inside the lock so a concurrent create_folder cannot slip the same
    // name in between the check and the registry write below. The registry
    // is read once here and reused below: the lock is held throughout, so
    // nothing else can change it in between.
    let mut names = read_folders_registry();
    // Case-insensitive like create_folder (SPEC5 R-12): renaming onto
    // a case-variant of a registry-only folder would double-register
    // the same NTFS directory under two spellings.
    if names.iter().any(|n| n.eq_ignore_ascii_case(&clean_new)) {
        return Err(FolioError::name_exists(
            "A folder with that name already exists.",
        ));
    }
    // Rename the directory if it exists; a failure surfaces as an error.
    //
    // The rename is the FIRST mutation and the registry writes follow:
    // if a registry write fails, the directory rename is rolled back
    // (the trash_one pattern) so disk and registry never diverge — a
    // failed rename leaves the folder exactly as it was.
    let mut dir_renamed = false;
    if old_path.exists() {
        if let Err(e) = rename_with_retry_locked(&old_path, &new_path) {
            return Err(FolioError::io(format!(
                "Could not rename folder directory: {}",
                e
            )));
        }
        dir_renamed = true;
    }
    let mut changed = false;
    for n in names.iter_mut() {
        if *n == clean_old {
            *n = clean_new.clone();
            changed = true;
        }
    }
    if changed {
        if let Err(e) = write_folders_registry(&names) {
            if dir_renamed {
                let _ = rename_with_retry_locked(&new_path, &old_path);
            }
            return Err(e);
        }
        // Trashed notes remember their original folder by name; rewrite
        // those records too, or a restore resurrects the old folder.
        rename_trash_folder(&clean_old, &clean_new);
        // Pins and parked drafts are keyed by the folder name too:
        // both follow the rename (SPEC4 R-3/R-4).
        rename_pins_folder(&clean_old, &clean_new);
        retag_folder_drafts(&clean_old, &clean_new);
        if dir_renamed {
            retag_folder_writes(&old_path, &new_path);
        }
        // The backup records each note's folder, so it must be rewritten
        // after a rename — otherwise a restore puts the notes back in the
        // old folder.
        mark_backup_dirty();
        return Ok(true);
    }
    // Not in the registry: it was a disk-only folder. Register the new name
    // if the directory now exists under it.
    if new_path.exists() {
        rename_trash_folder(&clean_old, &clean_new);
        // Pins and parked drafts follow the rename here too (R-3/R-4).
        rename_pins_folder(&clean_old, &clean_new);
        retag_folder_drafts(&clean_old, &clean_new);
        if dir_renamed {
            retag_folder_writes(&old_path, &new_path);
        }
        if !names.contains(&clean_new) {
            names.push(clean_new);
            if let Err(e) = write_folders_registry(&names) {
                if dir_renamed {
                    let _ = rename_with_retry_locked(&new_path, &old_path);
                }
                return Err(e);
            }
        }
        // The backup records each note's folder, so it must be rewritten
        // after a rename — otherwise a restore puts the notes back in the
        // old folder. This branch marks it dirty for the same reason.
        mark_backup_dirty();
        return Ok(true);
    }
    Ok(false)
}

/// Retag every parked draft of a renamed folder (SPEC4 R-4): the
/// draft metas carry the folder by name, so each meta filed under the
/// old name is retagged to the new one (which also renames its hashed
/// body). Driven from the metas themselves, not a directory scan, so
/// drafts of notes whose files are momentarily missing still follow.
fn retag_folder_drafts(old_folder: &str, new_folder: &str) {
    if old_folder == new_folder {
        return;
    }
    let names: Vec<String> = read_draft_metas()
        .into_iter()
        .filter(|m| m.folder == old_folder)
        .map(|m| m.file_name)
        .collect();
    for name in names {
        retag_draft(old_folder, &name, new_folder, &name);
    }
}

/// After a folder directory rename, retag the watcher's own-write
/// table for every moved note (R12): the entries still point at the
/// old paths, so the watcher would report the app's own folder rename
/// as an external change on every note in the folder.
fn retag_folder_writes(old_dir: &Path, new_dir: &Path) {
    if let Ok(entries) = fs::read_dir(new_dir) {
        for entry in entries.flatten() {
            let new_path = entry.path();
            if new_path.is_file() && !is_symlink_path(&new_path) && has_md_extension(&new_path) {
                if let Some(name) = new_path.file_name() {
                    let old_path = old_dir.join(name);
                    let content = read_note_file(&new_path).content;
                    note_removed(&old_path);
                    note_written(&new_path, &content);
                }
            }
        }
    }
}

fn delete_folder(folder_name: String, delete_contained_notes: bool) -> Result<bool, FolioError> {
    let notes_dir = get_notes_dir();
    // Validate BEFORE joining — a traversal string can never reach
    // remove_dir_all / renames.
    let clean = match clean_folder_name(&folder_name) {
        Some(n) => n,
        None => return Err(FolioError::invalid_name("Invalid folder name")),
    };
    let _reg_guard = lock_registry();
    let folder_path = notes_dir.join(&clean);
    // A symlink/junction folder is never deleted through — only dropped
    // from the registry.
    let existed_on_disk = folder_path.exists() && folder_path.is_dir() && !is_symlink_path(&folder_path);

    // Notes destroyed by the delete-contained path, for the backup
    // guard's deletion tally (SPEC4 R-1).
    let mut destroyed_count = 0usize;
    if delete_contained_notes {
        if existed_on_disk {
            // Delete ONLY the collected .md files (SPEC4 R-5): the
            // old remove_dir_all also destroyed images, subfolders
            // and anything else the user had placed in the folder,
            // although the option promises only the notes die.
            let mut candidates: Vec<String> = Vec::new();
            if let Ok(entries) = fs::read_dir(&folder_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file() && !is_symlink_path(&path) && has_md_extension(&path) {
                        if let Some(n) = path.file_name().and_then(|f| f.to_str()) {
                            candidates.push(n.to_string());
                        }
                    }
                }
            }
            let mut gone: Vec<String> = Vec::new();
            let mut failures = 0usize;
            for name in &candidates {
                if fs::remove_file(folder_path.join(name)).is_ok() {
                    gone.push(name.clone());
                } else {
                    failures += 1;
                }
            }
            // Destroying the notes must drop their pins too, or
            // pins.json keeps a stale entry (and a later note reusing
            // the name comes up pinned for no reason). The
            // permanent-delete and empty-trash paths unpin the same
            // way. Only notes that are actually gone are unpinned.
            unpin_many(&gone);
            // Their revision histories and parked drafts go too, like
            // every other destroy path (R15) — the old remove_dir_all
            // path left both behind forever.
            for name in &gone {
                remove_history_and_drafts(name);
            }
            destroyed_count = gone.len();
            // A failed destroy must not claim success: the folder and
            // its surviving notes are still on disk, so the registry
            // entry stays too and the user can retry.
            if failures > 0 {
                // The notes in `gone` ARE deleted even though the
                // command failed partway: tally them before returning
                // (SPEC5 R-2), or the backup guard reads the shrink
                // as unexplained and refuses every later flush.
                mark_backup_dirty_with_deletions(gone.len());
                return Err(FolioError::partial(format!(
                    "{} note(s) in folder '{}' could not be deleted (the destination may be locked or read-only).",
                    failures, clean
                )));
            }
            // Remove ONLY the directory itself, and only when it is
            // empty now — the same contract as the keep-notes path.
            // Non-note leftovers keep the folder (and its registry
            // entry) and are reported, never deleted.
            match fs::remove_dir(&folder_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    // Same tally-before-return as the partial path
                    // above (SPEC5 R-2): the notes are gone even
                    // though the folder itself stays.
                    mark_backup_dirty_with_deletions(gone.len());
                    return Err(FolioError::io(format!(
                        "Folder still contains items that are not notes ({}). Move or delete them first.",
                        e
                    )));
                }
            }
        }
    } else {
        // Move notes inside to root — collision-checked, never overwriting a
        // same-named note anywhere in the tree.
        if existed_on_disk {
            // Names taken anywhere outside this folder, collected once:
            // the check is global (root + every other subfolder), not just
            // the root directory, because notes are identified by bare
            // name. Each chosen name is added as it is used, so two notes
            // from this folder can never land on the same name either.
            let mut taken = note_names_except(&folder_path);
            let mut move_failures = 0usize;
            if let Ok(entries) = fs::read_dir(&folder_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if is_symlink_path(&path) {
                        continue;
                    }
                    if path.is_file() && has_md_extension(&path) {
                        if let Some(file_name) = path.file_name().and_then(|f| f.to_str()) {
                            let stem = md_stem(file_name);
                            let mut candidate = file_name.to_string();
                            let mut n = 1u32;
                            while taken.contains(&candidate.to_lowercase())
                                || notes_dir.join(&candidate).exists()
                            {
                                let suffix = format!("_{}.md", n);
                                candidate =
                                    format!("{}{}", stem_fitting(stem, &suffix), suffix);
                                if n == u32::MAX {
                                    let mut rng = rand::rng();
                                    let suffix =
                                        format!("_{}_{}.md", n, rng.random::<u64>());
                                    candidate = format!(
                                        "{}{}",
                                        stem_fitting(stem, &suffix),
                                        suffix
                                    );
                                    break;
                                }
                                n += 1;
                            }
                            taken.insert(candidate.to_lowercase());
                            let new_dest = notes_dir.join(&candidate);
                            if rename_with_retry_locked(&path, &new_dest).is_err() {
                                move_failures += 1;
                            } else {
                                note_removed(&path);
                                note_written(&new_dest, &read_note_file(&new_dest).content);
                                // The folder changes even when the name
                                // does not — the composite pin must
                                // follow either way (C4).
                                transfer_pin(&clean, file_name, "", &candidate);
                                // The parked draft follows too (R-4).
                                retag_draft(&clean, file_name, "", &candidate);
                                // And the revision history, when the
                                // name was suffixed (SPEC5 R-5).
                                rename_history_dir(file_name, &candidate);
                            }
                        }
                    }
                }
            }
            // A note that could not be moved is still in the folder: say
            // so instead of deleting the folder around it and claiming
            // success.
            if move_failures > 0 {
                // Some notes already moved to root: their folder
                // labels in the backup are stale even though the
                // command failed, so mark the backup dirty before
                // returning (SPEC5 R-2).
                mark_backup_dirty();
                return Err(FolioError::partial(format!(
                    "{} note(s) could not be moved to the root folder (the destination may be locked or read-only).",
                    move_failures
                )));
            }
            // Remove ONLY the directory itself, and only when it is empty
            // now. remove_dir_all() here would delete non-note files the
            // user may have placed in the folder (images, sub-folders) —
            // the delete_contained_notes=false contract is "keep everything
            // except the folder itself". If leftovers remain, say so
            // instead of deleting them: the folder stays, the registry keeps
            // it, and the user sees why.
            match fs::remove_dir(&folder_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    // The notes moved even though the folder stays:
                    // same dirty-marking as the partial path (SPEC5 R-2).
                    mark_backup_dirty();
                    return Err(FolioError::io(format!(
                        "Folder still contains items that are not notes ({}). Move or delete them first.",
                        e
                    )));
                }
            }
        }
    }

    // Always drop it from the registry, so the folder disappears from the
    // UI even if the directory was already gone. Case-insensitive
    // (SPEC5 R-12): a case-variant registry entry is the same folder
    // on NTFS and must not linger as a 0-count row.
    let mut names = read_folders_registry();
    let before = names.len();
    names.retain(|n| !n.eq_ignore_ascii_case(&clean));
    if names.len() != before {
        write_folders_registry(&names)?;
        mark_backup_dirty_with_deletions(destroyed_count);
        return Ok(true);
    }

    if existed_on_disk {
        mark_backup_dirty_with_deletions(destroyed_count);
        return Ok(true);
    }
    Ok(false)
}

fn settings_path() -> PathBuf {
    get_app_dir().join("settings.json")
}

fn previous_settings_path() -> PathBuf {
    get_app_dir().join("settings.previous.json")
}

/// Parse a settings file's text, if it holds a valid settings value.
fn parse_settings(text: &str) -> Option<AppSettings> {
    if text.trim().is_empty() {
        return None;
    }
    serde_json::from_str::<AppSettings>(text)
        .ok()
        .map(|s| sanitize_settings(migrate_settings(s)))
}

fn get_settings() -> Result<AppSettings, FolioError> {
    let path = settings_path();
    let main_exists = path.exists();
    if main_exists {
        // Lossy read (R5): a single odd byte must not silently reset the
        // user's theme/zoom to the defaults.
        let data = read_text_lossy(&path);
        if let Some(settings) = parse_settings(&data) {
            return Ok(settings);
        }
    }
    // The main file is missing or unusable (unparseable — including
    // empty/whitespace-only, which parse_settings rejects): fall back
    // to the previous generation save_settings rotated aside (C2).
    // The MISSING case matters as much as the corrupt one (SPEC4 R-7):
    // save_settings rotates main → previous BEFORE writing the new
    // main, so a failed write (or a crash between the two) leaves no
    // main at all — the good settings sit in the previous file and
    // must be recovered, not silently reset to factory defaults.
    let prev_path = previous_settings_path();
    if prev_path.exists() {
        let prev_data = read_text_lossy(&prev_path);
        if let Some(settings) = parse_settings(&prev_data) {
            log_line(if main_exists {
                "settings.json was corrupt; recovered settings from settings.previous.json"
            } else {
                "settings.json was missing; recovered settings from settings.previous.json"
            });
            return Ok(settings);
        }
    }
    if !main_exists {
        // No main file and no readable previous generation: the
        // normal first run → factory defaults.
        return Ok(AppSettings::default());
    }
    // Both generations are unreadable: say so with the dedicated kind
    // instead of silently resetting the user's settings — the frontend
    // falls back to its localStorage mirror and tells the user.
    Err(FolioError::corrupt(
        "Settings file is corrupt and no readable previous settings were found.",
    ))
}

fn save_settings(settings: AppSettings) -> Result<bool, FolioError> {
    let mut settings = sanitize_settings(settings);
    // The schema version is written on every save (see migrate_settings).
    if settings.version == 0 {
        settings.version = 1;
    }
    // Serialized with the other registry writers (C2/R7): two
    // concurrent saves could otherwise interleave their rotation +
    // write and leave the previous generation newer than the main file.
    let _guard = lock_registry();
    let path = settings_path();
    // Rotate the current file to the previous generation first (C2),
    // so a corrupt main file always has a readable fallback. Best
    // effort: a failed rotation must not block the save itself.
    if path.exists() {
        if let Err(e) = rename_with_retry_locked(&path, &previous_settings_path()) {
            log_line(&format!("could not rotate settings.json: {e}"));
        }
    }
    // Atomic write: a crash halfway through must not leave a truncated
    // settings.json that then fails to parse (and resets the user's theme).
    let json = serde_json::to_string_pretty(&settings)?;
    atomic_write_file_with_budget(&path, &json, RENAME_BUDGET_LOCKED_MS)
        .map_err(FolioError::io)?;
    Ok(true)
}

fn toggle_pin(file_name: String, folder: String, pinned: bool) -> Result<bool, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    // The folder is part of the composite pin key (C4): it must be the
    // canonical folder label ("" for root, else a clean folder name).
    if !folder.is_empty() && clean_folder_name(&folder).as_deref() != Some(folder.as_str()) {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }
    let _guard = lock_registry();
    // Checked inside the lock: a note deleted between this check and the
    // write would otherwise leave a pin for a note that no longer exists,
    // and a later note reusing the name would come up pinned for no reason.
    if !note_exists_anywhere(&file_name) {
        return Err(FolioError::not_found("Note not found."));
    }
    let mut pins = read_pins();
    if pinned {
        pins.insert(pin_key(&folder, &file_name));
    } else {
        // Unpinning removes the composite key AND any legacy bare entry:
        // a bare entry pins every copy of the name, so leaving it would
        // keep this note pinned no matter what the composite says.
        pins.remove(&pin_key(&folder, &file_name));
        pins.remove(&file_name);
    }
    write_pins(&pins)?;
    Ok(true)
}

fn restore_backup() -> Result<RestoreResult, FolioError> {
    let _guard = lock_registry();
    // BACKUP_LOCK is held for the restore's writes (SPEC4 R-15): a
    // backup flush must not rewrite All Notes.txt from a half-restored
    // scan while the restore is still landing notes.
    let _backup_guard = lock_backup();
    let main_path = get_app_dir().join("All Notes.txt");
    let prev_path = get_app_dir().join("All Notes.previous.txt");
    if !main_path.exists() && !prev_path.exists() {
        return Ok(RestoreResult {
            restored_count: 0,
            message: "No backup file 'All Notes.txt' found next to the executable.".to_string(),
        });
    }

    // Align with the writer (80 '=' dividers, line-anchored FILE:/FOLDER:
    // parsing that keeps spaces), validate the restored folder through
    // resolve_folder_dir, cap restored content, write atomically, and
    // refresh the backup at the end.
    //
    // The backups are read lossily (R5): String::from_utf8_lossy, NOT
    // the note decoder — one invalid byte anywhere in All Notes.txt
    // must not make the ENTIRE restore fail or mojibake every note in
    // it, even though every other note is perfectly readable.
    //
    // Integrity first (C7): a main backup whose trailer does not
    // verify is corrupt — fall back to the previous generation and say
    // so. Without a trailer (older backups), fall back whenever the
    // newest backup yields ZERO entries — missing, empty, or corrupted
    // past recognition. One lost file must not mean no backup at all.
    let main_content = if main_path.exists() {
        read_text_lossy(&main_path)
    } else {
        String::new()
    };
    let prev_content = if prev_path.exists() {
        read_text_lossy(&prev_path)
    } else {
        String::new()
    };
    let mut used_previous_for_corruption = false;
    let mut entries: Vec<(&str, &str)> = Vec::new();
    if main_path.exists() && check_backup_integrity(&main_content) == BackupIntegrity::Invalid {
        log_line("All Notes.txt failed its integrity check; falling back to All Notes.previous.txt");
        if check_backup_integrity(&prev_content) != BackupIntegrity::Invalid {
            let prev_entries = parse_backup_entries(&prev_content);
            if !prev_entries.is_empty() {
                entries = prev_entries;
                used_previous_for_corruption = true;
            }
        }
    } else {
        entries = parse_backup_entries(&main_content);
        if entries.is_empty() {
            let prev_entries = parse_backup_entries(&prev_content);
            if !prev_entries.is_empty() {
                entries = prev_entries;
                // The restore is running on the previous generation:
                // say so in the result message instead of crediting
                // All Notes.txt (SPEC5 R-17). Only when a main file
                // actually exists — with no main file the previous
                // generation is simply the only backup there is.
                if main_path.exists() {
                    used_previous_for_corruption = true;
                }
            }
        }
    }
    if entries.is_empty() && main_content.trim().is_empty() && prev_content.trim().is_empty() {
        return Ok(RestoreResult {
            restored_count: 0,
            message: "The backup file 'All Notes.txt' is empty.".to_string(),
        });
    }
    // Entries come from parse_backup_entries (complete
    // divider + FILE: + divider triplets), so a divider line inside a note
    // body cannot split or truncate the note.

    // The names that already exist on disk, collected ONCE. Calling
    // find_note_path() for every backup entry would re-scan the whole
    // Notes/ tree each time — a 1000-note backup would mean 1000 full
    // directory scans (O(n²)).
    //
    // The names are lower-cased because the filesystem is case-insensitive
    // on Windows: a backup entry "NOTE.MD" must be recognised as the live
    // note "note.md" and must NOT overwrite it.
    let mut existing_names = list_note_names();
    let trashed_names = list_trash_names();

    let mut restored_count = 0;
    let mut failures = 0usize;
    // Backup entries skipped because their note sits in Trash: they
    // are counted as known departures for the backup guard (R-1).
    let mut skipped_trashed = 0usize;
    // Entries skipped for exceeding the size cap: the same known
    // departure (SPEC5 R-3).
    let mut skipped_oversize = 0usize;
    let entries_empty = entries.is_empty();

    for (header_line, body) in entries {
        let note_content = strip_backup_framing(body);

        let parts: Vec<&str> = header_line.split('|').collect();
        // The value of a `KEY: value` header part, matched on the key
        // case-insensitively without allocating a lower-cased copy of
        // every part of every entry.
        let header_value = |key: &str| -> String {
            parts
                .iter()
                .find(|p| {
                    p.trim_start()
                        .get(..key.len())
                        .map(|prefix| prefix.eq_ignore_ascii_case(key))
                        .unwrap_or(false)
                })
                .map(|s| s.split_once(':').map(|(_, v)| v.trim().to_string()).unwrap_or_default())
                .unwrap_or_default()
        };
        let file_name = header_value("file:");
        let folder_name = header_value("folder:");
        let folder_clean = if folder_name.eq_ignore_ascii_case("Root") { String::new() } else { folder_name };

        if !is_safe_bare_md_name(&file_name) {
            continue;
        }
        // Never overwrite a live note, never resurrect a deliberately
        // trashed one.
        let key = file_name.to_lowercase();
        if existing_names.contains(&key) {
            continue;
        }
        if trashed_names.contains(&key) {
            // Deliberately not resurrected. The backup still counts
            // this note but the library scan never will, so the skip
            // is tallied as a known departure — otherwise the flush
            // after this restore would be refused as a degraded scan
            // for exactly this explained shrink (SPEC4 R-1).
            skipped_trashed += 1;
            continue;
        }
        if note_content.len() > MAX_CONTENT_BYTES {
            skipped_oversize += 1;
            continue;
        }
        // The folder comes from the backup file, which is hand-editable: an
        // invalid name must not make the note unrestorable — it lands in
        // the root folder instead of being skipped.
        let target_dir = resolve_folder_dir(&folder_clean).unwrap_or_else(|_| get_notes_dir());
        if !target_dir.exists() {
            let _ = fs::create_dir_all(&target_dir);
        }
        let file_path = target_dir.join(&file_name);
        // The locked (short) rename budget: REGISTRY_LOCK is held for
        // the whole restore (SPEC4 R-15).
        if atomic_write_file_with_budget(&file_path, note_content, RENAME_BUDGET_LOCKED_MS).is_ok() {
            restored_count += 1;
            note_written(&file_path, note_content);
            // A duplicate header later in the same backup must not create a
            // second file for the same note.
            existing_names.insert(key);
        } else {
            failures += 1;
        }
    }

    // Tally EVERY entry that was in the backup but did not land as a
    // live note (SPEC5 R-3): trash skips, oversize skips and write
    // failures alike. The backup on disk still counts all of them, so
    // any untallied skip reads as an unexplained shrink at the next
    // flush and freezes it.
    let not_landed = skipped_trashed + skipped_oversize + failures;
    if restored_count > 0 || not_landed > 0 {
        mark_backup_dirty_with_deletions(not_landed);
    }

    let message = if used_previous_for_corruption && restored_count > 0 {
        let suffix = if failures > 0 {
            format!(" ({} note(s) could not be restored — the destination may be locked or read-only).", failures)
        } else {
            String::new()
        };
        format!("The newest backup failed its integrity check, so the previous backup was used. Successfully restored {} missing note(s) without overwriting existing files.{}", restored_count, suffix)
    } else if used_previous_for_corruption {
        "The newest backup failed its integrity check, and the previous backup had no missing notes to restore.".to_string()
    } else if main_path.exists()
        && check_backup_integrity(&main_content) == BackupIntegrity::Invalid
        && entries_empty
    {
        "The backup file 'All Notes.txt' failed its integrity check, and no usable previous backup was found.".to_string()
    } else if restored_count > 0 {
        let suffix = if failures > 0 {
            format!(" ({} note(s) could not be restored — the destination may be locked or read-only).", failures)
        } else {
            String::new()
        };
        format!("Successfully restored {} missing note(s) from All Notes.txt without overwriting existing files.{}", restored_count, suffix)
    } else if failures > 0 {
        format!("{} note(s) in the backup could not be restored (the destination may be locked or read-only). No files were overwritten.", failures)
    } else {
        "All notes in backup are already present. No missing notes to restore.".to_string()
    };

    Ok(RestoreResult {
        restored_count,
        message,
    })
}

// Where the portable data lives (Notes/, settings.json, All Notes.txt).
// Exposed so Settings can offer "Open data folder" without hardcoding a path.
#[tauri::command]
fn get_app_dir_path() -> Result<String, FolioError> {
    Ok(get_app_dir().display().to_string())
}

// Open the portable data folder (Notes/, settings.json, All Notes.txt) in
// the file manager.
//
// This is a Rust-side opener call (OpenerExt::open_path), not a webview
// invoke: it opens exactly the computed data directory and nothing else,
// and it is not subject to the opener plugin's webview path scope or its
// `allow-open-path` permission, which gate only JavaScript-invoked
// `plugin:opener|open_path` calls. No capability entry for it is needed.
#[tauri::command]
fn open_data_dir(app: tauri::AppHandle) -> Result<(), FolioError> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(
            get_app_dir().to_string_lossy().to_string(),
            None::<String>,
        )
        .map_err(|e| FolioError::io(format!("Could not open the data folder: {e}")))
}

// Copy the live All Notes.txt backup into Documents/Folio so "Export All
// Notes.txt" works in the desktop app and the copy lives outside the app
// folder. The backup is regenerated first if it is somehow missing.
fn export_backup() -> Result<String, FolioError> {
    let src = get_app_dir().join("All Notes.txt");
    // BACKUP_LOCK is held across the whole exists-check + read
    // (SPEC4 R-8): the backup rewriter ROTATES All Notes.txt to the
    // previous generation mid-rewrite, and an unlocked read in that
    // window would see the file missing (or catch it half-rotated)
    // and export an empty or stale copy over the good Documents one.
    let _guard = lock_backup();
    if !src.is_file() {
        // Regenerate first if the backup is somehow missing — under
        // the same lock, so the regen cannot interleave with a
        // mutation's rewrite either.
        let tally_at_scan = backup_tally_snapshot();
        let notes = collect_notes()?;
        if let Err(e) = rewrite_backup_atomic(&notes, tally_at_scan) {
            // The regen was refused (a degraded scan): fall back to
            // the previous generation rather than exporting nothing
            // (SPEC5 R-10) — the same fallback restore_backup makes.
            let prev = get_app_dir().join("All Notes.previous.txt");
            if !prev.is_file() {
                return Err(e.into());
            }
            log_line(
                "export_backup: regeneration was refused; exporting the previous backup generation instead",
            );
            let content = read_text_lossy(&prev);
            let dest = backup_export_dir().join("All Notes.txt");
            atomic_write_file(&dest, &content)?;
            return Ok(dest.display().to_string());
        }
    }
    // Lossy read (R5): String::from_utf8_lossy, NOT the note decoder —
    // one invalid byte anywhere in the backup must not mojibake the
    // whole export the way a windows-1256 guess would.
    let content = read_text_lossy(&src);
    let dest = backup_export_dir().join("All Notes.txt");
    atomic_write_file(&dest, &content)?;
    Ok(dest.display().to_string())
}

// Native WebView zoom (the standard, robust way to scale the UI).
// CSS `zoom` on <html> is non-standard and breaks the app: at high zoom the
// layout overflows the overflow-hidden window and buttons — including the
// Settings zoom control itself — get pushed off-screen with no way back.
// The WebView's own zoom factor (WebView2 SetZoomFactor on Windows) scales
// the whole page the way a browser zoom does: layout reflows, nothing gets
// stuck, and fixed/portal coordinates stay correct.
#[tauri::command]
fn set_window_zoom(window: tauri::WebviewWindow, zoom: u32) -> Result<bool, FolioError> {
    let clamped = zoom.clamp(90, 150);
    window
        .set_zoom(clamped as f64 / 100.0)
        .map_err(|e| FolioError::io(e.to_string()))?;
    Ok(true)
}

// ===========================================================================
// REVISIONS — every save snapshots the PREVIOUS content of the note into
// History/<fileName>/<yyyyMMdd-HHmmss>.md, so an edit (or a bad paste)
// never destroys the last version. Snapshots merge bursts within a
// 20 s window per note (R16d; a note with no history always gets its
// pre-edit original, R16c) and are pruned (newest 50 per note).
// ===========================================================================

#[derive(Debug, Serialize)]
pub struct RevisionEntry {
    id: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: u64,
}

/// Does History/<fileName>/ hold any snapshot at all (.md or .bin)?
/// save_note forces an unthrottled snapshot when it does not (R16c):
/// the pre-edit original of a note with no history must never be lost
/// to the merge window.
fn history_has_entries(file_name: &str) -> bool {
    let dir = history_dir().join(file_name);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && !is_symlink_path(&path) {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if has_md_extension(&path) || name.to_lowercase().ends_with(".bin") {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Snapshot the RAW on-disk bytes of a note that is about to be
/// transcoded (R16b): the decoded text the editor holds is not the
/// original bytes, so the first save of a legacy-encoding note keeps a
/// byte-exact History/<fileName>/<timestamp>.bin for manual recovery.
/// Only the first one is kept — later saves are UTF-8 already.
fn snapshot_raw_bytes(file_name: &str, bytes: &[u8]) {
    let dir = history_dir().join(file_name);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .ends_with(".bin")
            {
                return;
            }
        }
    }
    let id = format!("{}.bin", Local::now().format("%Y%m%d-%H%M%S"));
    let _ = atomic_write_bytes(&dir.join(id), bytes);
}

/// Snapshot `previous_content` as a revision of `file_name`, unless the
/// merge window or the size cap says no (`force` bypasses the window).
/// Best-effort: a failed snapshot must never fail the save it precedes.
fn snapshot_revision_inner(file_name: &str, previous_content: &str, force: bool) {
    // The cap is the note cap itself (R16a): a note Folio can edit
    // (up to MAX_CONTENT_BYTES) must always be snapshot-able.
    if previous_content.is_empty() || previous_content.len() > MAX_CONTENT_BYTES {
        return;
    }
    let dir = history_dir().join(file_name);
    let mut snapshots: Vec<PathBuf> = Vec::new();
    let mut newest_mtime: Option<std::time::SystemTime> = None;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && !is_symlink_path(&path) && has_md_extension(&path) {
                if let Ok(metadata) = entry.metadata() {
                    if let Ok(modified) = metadata.modified() {
                        newest_mtime = Some(match newest_mtime {
                            Some(current) => current.max(modified),
                            None => modified,
                        });
                    }
                }
                snapshots.push(path);
            }
        }
    }
    // Merge window (R16d): a snapshot younger than 20 s means this
    // burst of edits is already covered. `force` bypasses the window —
    // save_note uses it for a note with no history yet (R16c).
    if !force {
        if let Some(newest) = newest_mtime {
            if newest
                .elapsed()
                .map(|age| age < Duration::from_secs(20))
                .unwrap_or(false)
            {
                return;
            }
        }
    }
    let id = format!("{}.md", Local::now().format("%Y%m%d-%H%M%S"));
    let dest = dir.join(&id);
    if dest.exists() {
        return;
    }
    if atomic_write_file(&dest, previous_content).is_err() {
        return;
    }
    snapshots.push(dest);
    // Prune to the newest 50 (file names sort chronologically).
    snapshots.sort();
    if snapshots.len() > 50 {
        let excess = snapshots.len() - 50;
        for old in &snapshots[..excess] {
            let _ = fs::remove_file(old);
        }
    }
}

fn get_note_revisions(file_name: String) -> Result<Vec<RevisionEntry>, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    let dir = history_dir().join(&file_name);
    let mut revisions = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            // .md snapshots plus the raw-bytes .bin snapshots (R16b):
            // a .bin entry's id ends in ".bin", which is how the UI
            // (and get_revision_content) knows it is not readable text.
            let is_bin = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_lowercase().ends_with(".bin"))
                .unwrap_or(false);
            if path.is_file() && !is_symlink_path(&path) && (has_md_extension(&path) || is_bin) {
                if let Some(id) = path.file_name().and_then(|n| n.to_str()) {
                    let metadata = entry.metadata().ok();
                    let size_bytes = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                    let created_at = metadata
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .map(|t| chrono::DateTime::<Local>::from(t).to_rfc3339())
                        .unwrap_or_default();
                    revisions.push(RevisionEntry {
                        id: id.to_string(),
                        created_at,
                        size_bytes,
                    });
                }
            }
        }
    }
    // Newest first: ids are timestamps, so id order is time order.
    revisions.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(revisions)
}

fn get_revision_content(file_name: String, id: String) -> Result<String, FolioError> {
    // Raw-bytes snapshots (R16b) exist on disk for manual recovery
    // only — they are not text and are never served as content.
    if id.to_lowercase().ends_with(".bin") {
        return Err(FolioError::io("binary snapshot"));
    }
    // BOTH names are validated as bare .md names: the joined path is
    // then two single components under History/ and cannot traverse.
    if !is_safe_bare_md_name(&file_name) || !is_safe_bare_md_name(&id) {
        return Err(FolioError::invalid_name("Invalid revision name"));
    }
    let path = history_dir().join(&file_name).join(&id);
    if !path.is_file() || is_symlink_path(&path) {
        return Err(FolioError::not_found("Revision not found."));
    }
    let read = read_note_file(&path);
    if let Some(error) = &read.load_error {
        // Same kind mapping as save_note: oversize is `too_large`, not io.
        if error == "too_large" {
            return Err(FolioError::too_large(
                "This revision is too large to read.",
            ));
        }
        return Err(FolioError::io(format!(
            "Could not read the revision ({error})."
        )));
    }
    Ok(read.content)
}

// ===========================================================================
// DRAFTS — text parked by the frontend when a save cannot land (the
// note vanished, the disk refused). The draft body lives in
// Drafts/<fnv1a("folder\nfileName")>.draft (R20; legacy bodies under
// Drafts/<fileName>.draft are adopted); drafts.json records folder +
// when + the hash of the on-disk content the draft diverged from +
// the draft's own content hash, so the UI can offer recovery on the
// next launch.
// ===========================================================================

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DraftEntry {
    #[serde(rename = "fileName")]
    file_name: String,
    folder: String,
    content: String,
    #[serde(rename = "savedAt")]
    saved_at: String,
    #[serde(rename = "baseHash")]
    base_hash: String,
    /// FNV-1a hash of the draft's own content, computed by Rust in
    /// save_draft (C3). clear_draft's guard compares against it.
    #[serde(rename = "contentHash", default)]
    content_hash: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct DraftMeta {
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(default)]
    folder: String,
    #[serde(rename = "savedAt")]
    saved_at: String,
    #[serde(rename = "baseHash", default)]
    base_hash: String,
    /// FNV-1a hash of the draft body, computed by Rust in save_draft
    /// (C3) — clear_draft deletes the draft only when the caller's
    /// hash matches this, so a late clear for an older parked text can
    /// never delete a newer draft.
    #[serde(rename = "contentHash", default)]
    content_hash: String,
}

/// drafts.json on disk: `{"version":1,"entries":[DraftMeta]}`.
#[derive(Debug, Serialize, Deserialize)]
struct DraftsFile {
    version: u32,
    entries: Vec<DraftMeta>,
}

fn drafts_registry_path() -> PathBuf {
    get_app_dir().join("drafts.json")
}

/// The legacy (pre-R20) draft body path: Drafts/<fileName>.draft.
/// Still read for adoption by list_drafts and removed on clear, so a
/// draft parked by an older build is never stranded.
fn draft_file_path(file_name: &str) -> PathBuf {
    drafts_dir().join(format!("{file_name}.draft"))
}

/// The draft body path (R20): Drafts/<fnv1a("folder\nfileName")>.draft.
/// Drafts are keyed by the composite (folder, fileName) like pins —
/// two same-named notes in different folders park independent drafts —
/// and the body file is named by the key's hash (path-hash keying),
/// so the file name itself can never collide or traverse.
fn draft_file_path_for(folder: &str, file_name: &str) -> PathBuf {
    let key = format!("{folder}\n{file_name}");
    drafts_dir().join(format!("{}.draft", fnv1a_hex(key.as_bytes())))
}

/// True for a Drafts/ body file name in the hashed shape (16 lowercase
/// hex chars + ".draft") — an orphaned hashed body cannot be
/// attributed to a note without its meta, so list_drafts skips it.
fn is_hashed_draft_name(raw_name: &str) -> bool {
    match raw_name.strip_suffix(".draft") {
        Some(stem) => {
            stem.len() == 16 && stem.chars().all(|c| c.is_ascii_hexdigit())
        }
        None => false,
    }
}

fn read_draft_metas() -> Vec<DraftMeta> {
    let path = drafts_registry_path();
    if let Some(data) = read_registry_file(&path) {
        if let Ok(file) = serde_json::from_str::<DraftsFile>(&data) {
            return file.entries;
        }
        // Salvage the entries array of a damaged envelope.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) {
            if let Some(entries) = value.get("entries").and_then(|e| e.as_array()) {
                return entries
                    .iter()
                    .filter_map(|e| serde_json::from_value::<DraftMeta>(e.clone()).ok())
                    .collect();
            }
        }
    }
    Vec::new()
}

fn write_draft_metas(metas: &[DraftMeta]) -> Result<(), FolioError> {
    let file = DraftsFile {
        version: 1,
        entries: metas.to_vec(),
    };
    // Serialization failure is an internal error, not io (R21).
    let json = serde_json::to_string_pretty(&file)?;
    atomic_write_file_with_budget(&drafts_registry_path(), &json, RENAME_BUDGET_LOCKED_MS)
        .map_err(FolioError::io)
}

/// Remove one note's draft (body + meta) with NO hash guard. The
/// caller holds REGISTRY_LOCK. Used by save_note (C3: the save that
/// just landed supersedes any parked draft) and by the guarded
/// clear_draft below once its guard passes.
fn clear_draft_entry(folder: &str, file_name: &str) {
    let _ = fs::remove_file(draft_file_path_for(folder, file_name));
    let mut metas = read_draft_metas();
    let before = metas.len();
    metas.retain(|m| !(m.file_name == file_name && m.folder == folder));
    if metas.len() != before {
        let _ = write_draft_metas(&metas);
    }
    // The legacy name-keyed body is SHARED by every folder's copy of
    // this bare name (list_drafts adopts it for any meta whose hashed
    // body is missing): remove it only when no remaining meta for the
    // bare name exists (SPEC4 R-10) — clearing one folder's draft must
    // not destroy the body another folder's recovery relies on.
    if !metas.iter().any(|m| m.file_name == file_name) {
        let _ = fs::remove_file(draft_file_path(file_name));
    }
}

/// Move one note's parked draft to a new (folder, name) identity
/// (SPEC4 R-4): the meta's folder/file_name are rewritten and the
/// hashed body file renamed to the new key's hash, so the draft
/// follows its note across moves, folder renames and name repairs
/// instead of stranding under the old identity — where list_drafts
/// would offer it for a note that no longer lives there and every
/// clear keyed by the new identity would miss it. Best-effort
/// throughout: a failed retag must never fail the move that triggered
/// it. The caller holds REGISTRY_LOCK.
fn retag_draft(old_folder: &str, old_name: &str, new_folder: &str, new_name: &str) {
    if old_folder == new_folder && old_name == new_name {
        return;
    }
    let mut metas = read_draft_metas();
    let mut changed = false;
    for meta in metas.iter_mut() {
        if meta.file_name == old_name && meta.folder == old_folder {
            meta.file_name = new_name.to_string();
            meta.folder = new_folder.to_string();
            changed = true;
        }
    }
    if !changed {
        return;
    }
    let old_body = draft_file_path_for(old_folder, old_name);
    let new_body = draft_file_path_for(new_folder, new_name);
    if old_body != new_body && old_body.is_file() {
        let _ = rename_with_retry_locked(&old_body, &new_body);
    }
    let _ = write_draft_metas(&metas);
}

/// Move a note's revision history to a new bare name (best-effort).
/// History/ is keyed by bare name, so a rename that leaves the
/// directory behind strands the note's Previous Versions under the
/// old name — and a different note that later carries the old name
/// would have them deleted by ITS destroy paths (the same cross-note
/// hazard the trash paths guard against). Only moves when the target
/// directory does not exist yet, so two notes' histories can never
/// merge. The caller holds REGISTRY_LOCK.
fn rename_history_dir(old_name: &str, new_name: &str) {
    if old_name == new_name {
        return;
    }
    let old_history = history_dir().join(old_name);
    let new_history = history_dir().join(new_name);
    if old_history.is_dir() && !new_history.exists() {
        if let Err(e) = rename_with_retry_locked(&old_history, &new_history) {
            log_line(&format!(
                "could not move history for {old_name} to {new_name}: {e}"
            ));
        }
    }
}

/// Remove EVERY draft parked under a bare name (any folder) plus the
/// note's revision history (R15). The caller holds REGISTRY_LOCK. Used
/// when a note is permanently destroyed — its drafts and history must
/// not outlive it.
fn remove_history_and_drafts(file_name: &str) {
    let _ = fs::remove_dir_all(history_dir().join(file_name));
    let mut metas = read_draft_metas();
    let doomed: Vec<DraftMeta> = metas
        .iter()
        .filter(|m| m.file_name == file_name)
        .cloned()
        .collect();
    if !doomed.is_empty() {
        metas.retain(|m| m.file_name != file_name);
        let _ = write_draft_metas(&metas);
        for meta in &doomed {
            let _ = fs::remove_file(draft_file_path_for(&meta.folder, file_name));
        }
    }
    let _ = fs::remove_file(draft_file_path(file_name));
}

fn save_draft(
    file_name: String,
    folder: String,
    content: String,
    base_hash: String,
) -> Result<bool, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    // The folder is half of the draft's composite key: validate it
    // like toggle_pin validates its folder argument (SPEC4 R-12), so
    // a crafted IPC call cannot park metas under garbage folder labels.
    if !folder.is_empty() && clean_folder_name(&folder).as_deref() != Some(folder.as_str()) {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }
    if content.len() > MAX_CONTENT_BYTES {
        return Err(FolioError::too_large("Draft is too large to save."));
    }
    let _guard = lock_registry();
    // Body first, registry second: a registry entry without its body is
    // skipped by list_drafts, while a body without an entry is still
    // recovered by list_drafts' orphan scan.
    let content_hash = content_hash(&content);
    atomic_write_file_with_budget(
        &draft_file_path_for(&folder, &file_name),
        &content,
        RENAME_BUDGET_LOCKED_MS,
    )?;
    let mut metas = read_draft_metas();
    metas.retain(|m| !(m.file_name == file_name && m.folder == folder));
    metas.push(DraftMeta {
        file_name,
        folder,
        saved_at: Local::now().to_rfc3339(),
        base_hash,
        content_hash,
    });
    write_draft_metas(&metas)?;
    Ok(true)
}

/// Clear a note's draft, guarded by content hash (C3): the draft is
/// deleted only when its stored content hash equals the hash the
/// caller passes — the hash of the content that just landed on disk.
/// A mismatch means a NEWER draft was parked after the caller's save
/// started, and deleting it would destroy the newest text. An empty
/// `content_hash` argument means the caller has no hash to guard with
/// and clears unconditionally (legacy behavior). Returns false when
/// the guard kept the draft.
fn clear_draft(
    file_name: String,
    folder: String,
    content_hash: String,
) -> Result<bool, FolioError> {
    if !is_safe_bare_md_name(&file_name) {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    // Same folder validation as save_draft (SPEC4 R-12).
    if !folder.is_empty() && clean_folder_name(&folder).as_deref() != Some(folder.as_str()) {
        return Err(FolioError::invalid_name("Invalid folder name"));
    }
    let _guard = lock_registry();
    if !content_hash.is_empty() {
        // The stored hash: the meta's contentHash when present, else
        // the hash of the body on disk (metas written before C3).
        let metas = read_draft_metas();
        let stored = metas
            .iter()
            .find(|m| m.file_name == file_name && m.folder == folder)
            .map(|m| m.content_hash.clone())
            .filter(|h| !h.is_empty())
            .or_else(|| {
                let hashed = draft_file_path_for(&folder, &file_name);
                let legacy = draft_file_path(&file_name);
                let path = if hashed.is_file() { hashed } else { legacy };
                if path.is_file() {
                    Some(fnv1a_hex(read_note_file(&path).content.as_bytes()))
                } else {
                    None
                }
            });
        if let Some(stored_hash) = stored {
            if stored_hash != content_hash {
                return Ok(false);
            }
        }
    }
    clear_draft_entry(&folder, &file_name);
    Ok(true)
}

fn list_drafts() -> Result<Vec<DraftEntry>, FolioError> {
    let _guard = lock_registry();
    let metas = read_draft_metas();
    let mut drafts: Vec<DraftEntry> = Vec::new();
    // Body paths already claimed by a meta, so the orphan scan does not
    // list the same body twice.
    let mut claimed_paths: HashSet<PathBuf> = HashSet::new();
    for meta in &metas {
        // drafts.json is hand-editable: a meta whose file_name is not a
        // bare .md name (e.g. "../something") must never aim the joined
        // path outside Drafts/. The orphan scan below applies the same
        // check to body files.
        if !is_safe_bare_md_name(&meta.file_name) {
            continue;
        }
        // The composite body first; when the hashed name misses, adopt
        // the legacy name-keyed body for this meta (R20) — drafts
        // parked by older builds live under the bare name. Only the
        // FIRST meta may adopt it (SPEC5 R-13): the legacy body is
        // shared by every folder's copy of the bare name, so a second
        // adoption would offer the same text as two different notes'
        // drafts.
        let hashed = draft_file_path_for(&meta.folder, &meta.file_name);
        let legacy = draft_file_path(&meta.file_name);
        let path = if hashed.is_file() {
            hashed
        } else if legacy.is_file() && !claimed_paths.contains(&legacy) {
            legacy
        } else {
            continue;
        };
        if is_symlink_path(&path) {
            continue;
        }
        claimed_paths.insert(path.clone());
        let read = read_note_file(&path);
        // A body that cannot be read is SKIPPED, never offered with
        // empty content (R19): adopting an empty "draft" would
        // overwrite the note with nothing.
        if read.load_error.is_some() {
            log_line(&format!(
                "list_drafts: skipped unreadable draft body {}",
                path.display()
            ));
            continue;
        }
        let content_hash = if meta.content_hash.is_empty() {
            content_hash(&read.content)
        } else {
            meta.content_hash.clone()
        };
        drafts.push(DraftEntry {
            file_name: meta.file_name.clone(),
            folder: meta.folder.clone(),
            content: read.content,
            saved_at: meta.saved_at.clone(),
            base_hash: meta.base_hash.clone(),
            content_hash,
        });
    }
    // Orphan bodies (a crash between the body write and the registry
    // write in save_draft) are recovered too: the text is the point.
    // Only legacy name-keyed bodies can be attributed without a meta;
    // a hashed orphan has no recoverable (folder, name) and is skipped.
    if let Ok(entries) = fs::read_dir(drafts_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || is_symlink_path(&path) || claimed_paths.contains(&path) {
                continue;
            }
            if let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) {
                if is_hashed_draft_name(raw_name) {
                    continue;
                }
                if let Some(file_name) = raw_name.strip_suffix(".draft") {
                    if is_safe_bare_md_name(file_name) {
                        let read = read_note_file(&path);
                        if read.load_error.is_some() {
                            log_line(&format!(
                                "list_drafts: skipped unreadable orphan draft body {}",
                                path.display()
                            ));
                            continue;
                        }
                        let saved_at = entry
                            .metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .map(|t| chrono::DateTime::<Local>::from(t).to_rfc3339())
                            .unwrap_or_default();
                        let content_hash = content_hash(&read.content);
                        drafts.push(DraftEntry {
                            file_name: file_name.to_string(),
                            folder: String::new(),
                            content: read.content,
                            saved_at,
                            base_hash: String::new(),
                            content_hash,
                        });
                    }
                }
            }
        }
    }
    drafts.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    Ok(drafts)
}

// ===========================================================================
// REPAIR — a note whose bare name is unsafe (placed by hand or another
// tool) or duplicated can be listed but not saved. repair_note_name
// renames the exact file (the folder argument disambiguates duplicates)
// to a sanitized, globally unique bare name.
// ===========================================================================

/// Build a safe bare .md name from an unsafe one: forbidden characters
/// become '-', leading/trailing dots and spaces are trimmed, reserved
/// device names are prefixed, and the result is length-capped.
fn sanitize_bare_md_name(name: &str) -> String {
    let stem = md_stem(name);
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || c.is_control()
                || c == '\u{FEFF}'
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut cleaned = cleaned
        .trim_matches(|c| c == '.' || c == ' ')
        .to_string();
    if cleaned.is_empty() {
        cleaned = "note".to_string();
    }
    if is_reserved_device_name(cleaned.split('.').next().unwrap_or("")) {
        cleaned = format!("note-{cleaned}");
    }
    let candidate = format!("{}{}", stem_fitting(&cleaned, ".md"), ".md");
    if is_safe_bare_md_name(&candidate) {
        candidate
    } else {
        "note.md".to_string()
    }
}

fn repair_note_name(file_name: String, folder: String) -> Result<String, FolioError> {
    // The name is EXPECTED to be unsafe here — that is the point of the
    // command — but it must still be a single path component.
    if file_name.is_empty()
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name == "."
        || file_name == ".."
        || !has_md_extension(Path::new(&file_name))
    {
        return Err(FolioError::invalid_name("Invalid note file name"));
    }
    let dir = resolve_folder_dir(&folder).map_err(FolioError::invalid_name)?;
    let _guard = lock_registry();
    let path = dir.join(&file_name);
    if !path.is_file() || is_symlink_path(&path) {
        return Err(FolioError::not_found("Note not found."));
    }
    // Already safe AND the copy find_note_path resolves to: nothing to
    // repair. (A safe DUPLICATE still repairs: find_note_path resolves
    // to the other copy, so this one falls through and gets suffixed.)
    if is_safe_bare_md_name(&file_name) {
        if let Some((found, _)) = find_note_path(&file_name) {
            if found == path {
                return Ok(file_name);
            }
        }
    }
    let target_name = unique_bare_name(&sanitize_bare_md_name(&file_name));
    let dest = dir.join(&target_name);
    rename_with_retry_locked(&path, &dest).map_err(|e| e.to_string())?;
    // The canonical folder label of the note's directory, for the pin
    // transfer ("" at the root).
    let folder_label = if dir == get_notes_dir() {
        String::new()
    } else {
        dir.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    transfer_pin(&folder_label, &file_name, &folder_label, &target_name);
    // The parked draft follows the note to its new name too (R-4).
    retag_draft(&folder_label, &file_name, &folder_label, &target_name);
    // The revision history follows the note to its new name (R15) —
    // best-effort: a failed history rename must not fail the repair.
    rename_history_dir(&file_name, &target_name);
    note_removed(&path);
    note_written(&dest, &read_note_file(&dest).content);
    mark_backup_dirty();
    Ok(target_name)
}

// ===========================================================================
// HEALTH + BACKUP FLUSH
// ===========================================================================

#[derive(Debug, Serialize)]
pub struct DataHealth {
    ok: bool,
    #[serde(rename = "appDir")]
    app_dir: String,
    problems: Vec<String>,
}

fn check_data_health() -> Result<DataHealth, FolioError> {
    let app_dir = get_app_dir();
    let mut problems: Vec<String> = Vec::new();
    // Writable probe: create + delete a scratch file in the data dir.
    let probe = app_dir.join(".folio-health-probe");
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
        }
        Err(e) => {
            problems.push(format!(
                "The data folder is not writable ({}): {}",
                app_dir.display(),
                e
            ));
        }
    }
    // Notes/ and Trash/ must be directories, not files or links.
    for (label, path) in [
        ("Notes", app_dir.join("Notes")),
        ("Trash", app_dir.join("Trash")),
    ] {
        if path.exists() && (!path.is_dir() || is_symlink_path(&path)) {
            problems.push(format!(
                "{} exists but is not a usable folder: {}",
                label,
                path.display()
            ));
        }
    }
    Ok(DataHealth {
        ok: problems.is_empty(),
        app_dir: app_dir.display().to_string(),
        problems,
    })
}

fn flush_backup() -> Result<bool, FolioError> {
    flush_backup_state().map_err(FolioError::io)
}

// ============================================================================
// APPLICATION ENTRY POINT
// ============================================================================

// ===========================================================================
// ASYNC COMMAND WRAPPERS — Tauri runs sync commands on the main thread,
// so every disk-touching command above is a plain sync implementation
// (called directly by the tests) and the registered command is a thin
// async wrapper that runs it on the blocking pool. set_window_zoom,
// open_data_dir and get_app_dir_path touch no note data and stay sync.
// ===========================================================================

async fn run_blocking<T, F>(f: F) -> Result<T, FolioError>
where
    F: FnOnce() -> Result<T, FolioError> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| FolioError::internal(format!("background task failed: {e}")))?
}

macro_rules! blocking_command {
    ($name:ident ( $( $arg:ident : $ty:ty ),* $(,)? ) -> $ret:ty) => {
        #[tauri::command]
        pub async fn $name( $( $arg: $ty ),* ) -> Result<$ret, FolioError> {
            super::run_blocking(move || super::$name( $( $arg ),* )).await
        }
    };
}

mod commands {
    use super::{AppSettings, DataHealth, DraftEntry, FolioError, FolderInfo, Note, RestoreResult, RevisionEntry};

    blocking_command!(get_notes() -> Vec<Note>);
    blocking_command!(create_note(content: String, folder: String) -> Note);
    blocking_command!(save_note(file_name: String, content: String, expected_hash: Option<String>) -> String);
    blocking_command!(delete_note(file_name: String) -> bool);
    blocking_command!(move_notes(file_names: Vec<String>, target_folder: String) -> bool);
    blocking_command!(get_trash() -> Vec<Note>);
    blocking_command!(restore_note(file_name: String) -> bool);
    blocking_command!(delete_note_permanent(file_name: String) -> bool);
    blocking_command!(empty_trash() -> bool);
    blocking_command!(export_note(file_name: String) -> String);
    blocking_command!(export_all_notes() -> String);
    blocking_command!(get_folders() -> Vec<FolderInfo>);
    blocking_command!(create_folder(folder_name: String) -> bool);
    blocking_command!(rename_folder(old_name: String, new_name: String) -> bool);
    blocking_command!(delete_folder(folder_name: String, delete_contained_notes: bool) -> bool);
    blocking_command!(get_settings() -> AppSettings);
    blocking_command!(save_settings(settings: AppSettings) -> bool);
    blocking_command!(toggle_pin(file_name: String, folder: String, pinned: bool) -> bool);
    blocking_command!(restore_backup() -> RestoreResult);
    blocking_command!(export_backup() -> String);
    blocking_command!(save_draft(file_name: String, folder: String, content: String, base_hash: String) -> bool);
    blocking_command!(clear_draft(file_name: String, folder: String, content_hash: String) -> bool);
    blocking_command!(list_drafts() -> Vec<DraftEntry>);
    blocking_command!(get_note_revisions(file_name: String) -> Vec<RevisionEntry>);
    blocking_command!(get_revision_content(file_name: String, id: String) -> String);
    blocking_command!(repair_note_name(file_name: String, folder: String) -> String);
    blocking_command!(check_data_health() -> DataHealth);
    blocking_command!(flush_backup() -> bool);
}

// ===========================================================================
// STARTUP + WATCHER
// ===========================================================================

#[derive(Clone, Serialize)]
struct NotesChangedPayload {
    paths: Vec<String>,
}

#[derive(Clone, Serialize)]
struct SingleInstancePayload {
    args: Vec<String>,
    cwd: String,
}

/// True for exactly the temp shape atomic_write_bytes creates:
/// ".tmp-<pid>-<nanos hex>-<random hex>" — three dash-separated parts
/// after the prefix, the pid all digits, the other two non-empty hex.
/// Anything else that merely starts with ".tmp-" is a user file (a
/// real note can legitimately be named '.tmp-ideas.md') and is never
/// swept (R13).
fn is_atomic_temp_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(".tmp-") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    !parts[0].is_empty()
        && parts[0].chars().all(|c| c.is_ascii_digit())
        && !parts[1].is_empty()
        && parts[1].chars().all(|c| c.is_ascii_hexdigit())
        && !parts[2].is_empty()
        && parts[2].chars().all(|c| c.is_ascii_hexdigit())
}

/// Delete leftover atomic-write temp files from the data directories.
/// atomic_write_file unlinks its temp on every handled failure, but a
/// crash or power loss mid-write leaves one behind; the app dir, Notes/
/// (root + its folder subdirectories, where note temps land), Trash/,
/// Drafts/, Exports/, History/ (root + per-note subdirectories, where
/// revision temps land) and the Documents backup mirror dir (where the
/// mirror's temps land, SPEC5 R-11) are swept once at startup, before
/// anything can be writing (R13). The same startup pass removes
/// orphaned hashed draft bodies (SPEC4 R-11, see
/// sweep_orphan_draft_bodies).
fn sweep_temp_files() {
    let mut dirs = vec![
        get_app_dir(),
        get_notes_dir(),
        trash_dir(),
        drafts_dir(),
        exports_dir(),
        history_dir(),
        backup_export_dir(),
    ];
    if let Ok(entries) = fs::read_dir(get_notes_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink_path(&path) {
                dirs.push(path);
            }
        }
    }
    if let Ok(entries) = fs::read_dir(history_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink_path(&path) {
                dirs.push(path);
            }
        }
    }
    for dir in dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if is_atomic_temp_name(&name) && entry.path().is_file() {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
    sweep_orphan_draft_bodies();
}

/// Delete hashed draft bodies in Drafts/ that no draft meta claims
/// (SPEC4 R-11): a save_draft whose body write landed but whose
/// registry write failed leaves a `<hash>.draft` file that
/// list_drafts can never attribute (the key cannot be reversed),
/// never lists and never clears — permanent litter, one per failed
/// park. Legacy bare-name bodies are NOT swept: list_drafts recovers
/// those by name even without a meta.
fn sweep_orphan_draft_bodies() {
    // The claimed set: every meta's hashed body path, plus every
    // meta's legacy body path (claimed by name).
    let mut claimed: HashSet<PathBuf> = HashSet::new();
    for meta in read_draft_metas() {
        claimed.insert(draft_file_path_for(&meta.folder, &meta.file_name));
        claimed.insert(draft_file_path(&meta.file_name));
    }
    // Trashed note names, read lazily on the first hashed-looking
    // body (SPEC5 R-14 below).
    let mut trashed_names: Option<HashSet<String>> = None;
    if let Ok(entries) = fs::read_dir(drafts_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || is_symlink_path(&path) || claimed.contains(&path) {
                continue;
            }
            if let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) {
                if is_hashed_draft_name(raw_name) {
                    // A legacy body is named "<fileName>.draft", so a
                    // note whose name is exactly 16 hex chars produces
                    // a body that LOOKS hashed (SPEC5 R-14). If such a
                    // note exists — live or trashed — this body is its
                    // legacy draft (its meta may be the very thing that
                    // was lost), not an orphan: keep it for list_drafts
                    // to recover.
                    let stem = raw_name.strip_suffix(".draft").unwrap_or(raw_name);
                    let note_name = format!("{stem}.md");
                    let trashed =
                        trashed_names.get_or_insert_with(list_trash_names);
                    if find_note_path(&note_name).is_some()
                        || trashed.contains(&note_name.to_lowercase())
                    {
                        continue;
                    }
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

/// The backup debounce worker: every second, rewrite All Notes.txt
/// when a mutation is at least 2 s old. A failed rewrite stays dirty
/// and is retried with backoff (SPEC4 R-2): consecutive failures wait
/// 3 s, then 30 s, then 300 s (capped), so a persistently failing
/// backup (a locked file, a degraded scan that never heals) cannot
/// spin. Only the FIRST failure of a streak is logged, and the
/// recovery is logged when a flush succeeds again — a permanent
/// failure costs two log lines, not one per retry.
fn start_backup_thread() {
    std::thread::spawn(|| {
        // Consecutive failed flushes in the current streak, and when
        // the next retry becomes due. Thread-local: this loop is the
        // only retry driver (the flush_backup command reports its own
        // result to its caller instead).
        let mut failures: u32 = 0;
        let mut next_retry: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let due = {
                let state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
                state.generation != state.flushed_generation
                    && state
                        .last_change
                        .map(|t| t.elapsed() >= Duration::from_secs(2))
                        .unwrap_or(false)
            };
            if !due {
                continue;
            }
            if let Some(when) = next_retry {
                if Instant::now() < when {
                    continue;
                }
            }
            match flush_backup_state() {
                Ok(_) => {
                    if failures > 0 {
                        log_line("All Notes.txt rewrite recovered");
                    }
                    failures = 0;
                    next_retry = None;
                }
                Err(e) => {
                    failures = failures.saturating_add(1);
                    if failures == 1 {
                        log_line(&format!("could not rewrite All Notes.txt: {e}"));
                    }
                    let backoff = match failures {
                        1 => Duration::from_secs(3),
                        2 => Duration::from_secs(30),
                        _ => Duration::from_secs(300),
                    };
                    next_retry = Some(Instant::now() + backoff);
                    // Re-arm the debounce timer so the retry is paced
                    // by the backoff above, not by the 2 s settle.
                    let mut state = BACKUP_STATE.lock().unwrap_or_else(|e| e.into_inner());
                    if state.generation != state.flushed_generation {
                        state.last_change = Some(Instant::now());
                    }
                }
            }
        }
    });
}

/// Drop the event paths that are Folio's own writes: a path whose
/// current on-disk content still hashes to what the app last wrote
/// there is not an external change. Anything else — including paths
/// the app never wrote, and baselined paths whose file has vanished
/// (the app's own deletes drop their baselines, so a vanished file
/// with a baseline still standing was removed externally, SPEC5
/// R-7) — is external.
fn filter_external_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    // Snapshot the own-write table and read the files UNLOCKED
    // (SPEC4 R-17): holding LAST_WRITTEN across disk reads stalls
    // every save's note_written behind a slow event batch (e.g. a
    // large external sync). The baselines the snapshot saw are
    // dropped afterwards, under the lock, only if they are still the
    // current ones — a save that landed during the unlocked reads
    // wrote a newer baseline that must survive.
    let snapshot = {
        let table = LAST_WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        table.clone()
    };
    let mut external = Vec::new();
    let mut drop_from_table: Vec<PathBuf> = Vec::new();
    for path in paths {
        // Atomic-write temp files are never external changes.
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.starts_with(".tmp-"))
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(expected) = snapshot.get(&path) {
            if !path.is_file() {
                // The file is gone. Folio's own deletes and moves
                // drop the baseline themselves (note_removed), so a
                // baseline still present here means something ELSE
                // removed the file — a sync tool, another editor, the
                // user in a file manager: report it as external so
                // the UI refreshes instead of showing a note that no
                // longer exists until the 180 s reconciliation
                // (SPEC5 R-7). The baseline is dropped either way.
                drop_from_table.push(path.clone());
                external.push(path);
                continue;
            }
            if content_hash(&read_note_file(&path).content) == *expected {
                continue;
            }
            // Changed since our write: external. Drop the stale
            // baseline so later events judge the file on its own.
            drop_from_table.push(path.clone());
        }
        external.push(path);
    }
    if !drop_from_table.is_empty() {
        let mut table = LAST_WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        for path in &drop_from_table {
            if let Some(expected) = snapshot.get(path) {
                if table.get(path) == Some(expected) {
                    table.remove(path);
                }
            }
        }
    }
    external
}

/// Watch Notes/ (recursive) with a 500 ms debouncer and tell the
/// frontend about EXTERNAL changes via the `notes-changed` event
/// (payload { paths: string[] } of absolute paths). A watcher error
/// emits an empty path list, which the frontend treats as "refresh
/// everything" (its handler ignores the payload and always refreshes).
///
/// Resilience (R11): the watcher runs on a supervisor thread. A
/// debouncer error event signals the supervisor, which drops and
/// re-creates the watcher (bounded retries with backoff); creation
/// failures retry the same way. Independently, a reconciliation
/// thread emits an empty "notes-changed" every 180 s, so even a
/// silently dead watcher can only hide external changes for a few
/// minutes, never forever.
fn start_notes_watcher(app: tauri::AppHandle) {
    use notify_debouncer_full::DebounceEventResult;
    use tauri::Emitter;

    // Periodic reconciliation.
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(180));
            let _ = app.emit("notes-changed", NotesChangedPayload { paths: Vec::new() });
        });
    }

    std::thread::spawn(move || {
        let notes_dir = get_notes_dir();
        let mut failures = 0u32;
        loop {
            // Failure signal for THIS watcher generation: the callback
            // sends on it when the debouncer reports errors.
            let (fail_tx, fail_rx) = std::sync::mpsc::channel::<()>();
            let app_for_events = app.clone();
            let created = notify_debouncer_full::new_debouncer(
                Duration::from_millis(500),
                None,
                move |result: DebounceEventResult| match result {
                    Ok(events) => {
                        let mut paths: Vec<PathBuf> = Vec::new();
                        for event in &events {
                            for path in &event.paths {
                                if !paths.contains(path) {
                                    paths.push(path.clone());
                                }
                            }
                        }
                        let external = filter_external_paths(paths);
                        if !external.is_empty() {
                            let payload = NotesChangedPayload {
                                paths: external
                                    .iter()
                                    .map(|p| p.display().to_string())
                                    .collect(),
                            };
                            let _ = app_for_events.emit("notes-changed", payload);
                        }
                    }
                    Err(errors) => {
                        log_line(&format!(
                            "Notes watcher reported errors: {errors:?}; restarting it"
                        ));
                        let _ = app_for_events.emit(
                            "notes-changed",
                            NotesChangedPayload { paths: Vec::new() },
                        );
                        let _ = fail_tx.send(());
                    }
                },
            );
            // When this watcher generation started (SPEC5 R-9): the
            // failure streak resets only when a generation SURVIVED a
            // meaningful interval. Resetting on every successful start
            // (the old shape) meant a watcher that starts fine and
            // immediately errors looped forever — start (streak → 0),
            // error (streak → 1), restart — and the give-up bound
            // could never trip.
            let mut running_since: Option<Instant> = None;
            match created {
                Ok(mut debouncer) => {
                    match debouncer.watch(&notes_dir, notify::RecursiveMode::Recursive) {
                        Ok(()) => {
                            running_since = Some(Instant::now());
                            // Block until the callback signals failure
                            // (or every sender is gone). The debouncer
                            // lives in this scope and is dropped on
                            // re-creation.
                            let _ = fail_rx.recv();
                        }
                        Err(e) => {
                            log_line(&format!(
                                "could not watch {}: {e}",
                                notes_dir.display()
                            ));
                        }
                    }
                }
                Err(e) => {
                    log_line(&format!("could not start the Notes watcher: {e}"));
                }
            }
            // A generation that lived > 60 s proves the setup is
            // healthy: its eventual failure starts a fresh streak.
            if let Some(since) = running_since {
                if since.elapsed() > Duration::from_secs(60) {
                    failures = 0;
                }
            }
            // Both outcomes count toward the bound: a watcher that
            // ran and then errored must not spin either — a flapping
            // watcher would re-create itself forever.
            failures += 1;
            if failures > 10 {
                log_line(
                    "Notes watcher: giving up after repeated failures; periodic reconciliation stays active",
                );
                return;
            }
            let backoff = Duration::from_secs((1u64 << failures.min(5)).min(30));
            std::thread::sleep(backoff);
        }
    });
}

/// Frontend logging endpoint (C6): the app's global error handlers
/// forward uncaught errors here so they land in folio.log next to the
/// Rust-side entries.
#[tauri::command]
fn append_log(message: String) {
    log_line(&message);
}

/// Take the stored launch arguments (R10): returns them once and
/// clears the slot. Seeded from std::env::args() at startup and
/// replaced by the single-instance callback on a second launch.
#[tauri::command]
fn take_launch_args(state: tauri::State<'_, LaunchArgs>) -> Vec<String> {
    state
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_default()
}

pub fn run() {
    // Panic hook (R1): with panic = "unwind" a panic in a command or
    // the backup thread no longer aborts the process silently — it is
    // logged to folio.log with its payload and location first.
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic".to_string()
        };
        log_line(&format!("panic at {location}: {payload}"));
    }));

    let result = tauri::Builder::default()
        // Single instance, registered first: a portable exe is easy to
        // double-launch, and two copies would autosave over each other
        // (every registry lock in this file is process-local). A second
        // launch just focuses the running window — and its argv/cwd are
        // forwarded to the frontend (a .md path in argv opens that note).
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            use tauri::Manager;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            // Store the args for take_launch_args too (R10): the event
            // below is missed when the frontend has not attached its
            // listener yet.
            if let Some(state) = app.try_state::<LaunchArgs>() {
                *state.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(args.clone());
            }
            use tauri::Emitter;
            let _ = app.emit("single-instance", SingleInstancePayload { args, cwd });
        }))
        .plugin(tauri_plugin_opener::init())
        // The window starts hidden ("visible": false) so the first paint
        // is the finished UI, never an empty transparent frame. The
        // FRONTEND owns the reveal (C5): once its init has resolved and
        // the theme + zoom are applied, it calls window.show() itself
        // (the capabilities grant it). The setup failsafe below is only
        // a backstop so a frontend failure can never leave the app
        // invisible forever.
        .setup(|app| {
            use tauri::Manager;
            app.manage(LaunchArgs(Mutex::new(Some(
                std::env::args().collect::<Vec<String>>(),
            ))));
            init_app_paths();
            sweep_temp_files();
            start_backup_thread();
            start_notes_watcher(app.handle().clone());
            // Reveal backstop (C5): if the frontend's reveal somehow
            // never runs, show the window anyway after 5 s. Only fires
            // while the window is still hidden, so it never steals
            // focus from a window already on screen.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                if let Some(w) = handle.get_webview_window("main") {
                    if !w.is_visible().unwrap_or(false) {
                        let _ = w.show();
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_notes,
            commands::create_note,
            commands::save_note,
            commands::delete_note,
            commands::move_notes,
            commands::get_trash,
            commands::restore_note,
            commands::delete_note_permanent,
            commands::empty_trash,
            commands::export_note,
            commands::export_all_notes,
            commands::get_folders,
            commands::create_folder,
            commands::rename_folder,
            commands::delete_folder,
            commands::get_settings,
            commands::save_settings,
            commands::toggle_pin,
            commands::restore_backup,
            commands::export_backup,
            commands::save_draft,
            commands::clear_draft,
            commands::list_drafts,
            commands::get_note_revisions,
            commands::get_revision_content,
            commands::repair_note_name,
            commands::check_data_health,
            commands::flush_backup,
            get_app_dir_path,
            open_data_dir,
            set_window_zoom,
            append_log,
            take_launch_args
        ])
        .run(tauri::generate_context!());

    // A startup failure must be diagnosable on a machine with no
    // console (R1): log it and leave a plain-text error file beside
    // the exe instead of dying in an .expect() panic.
    if let Err(e) = result {
        let message = format!("error while running Folio application: {e}");
        log_line(&message);
        let _ = fs::write(
            get_app_dir().join("folio-startup-error.txt"),
            format!("{message}\n"),
        );
    }
}

// ============================================================================
// TESTS — folder commands
// ============================================================================
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize the folder tests: they share one folders.json registry file,
    // and its read-modify-write would race if the tests ran in parallel.
    static FOLDER_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn unique_name(prefix: &str) -> String {
        format!(
            "{}_{}_{}",
            prefix,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    fn cleanup(name: &str) {
        let _ = fs::remove_dir_all(get_notes_dir().join(name));
        // Also drop it from the registry so a failed test does not leak a
        // folder into the next run.
        let mut names = read_folders_registry();
        let before = names.len();
        names.retain(|n| n != name);
        if names.len() != before {
            let _ = write_folders_registry(&names);
        }
    }

    #[test]
    fn create_folder_appears_in_get_folders() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("testfolder");
        let ok = create_folder(name.clone()).expect("create_folder should succeed");
        assert!(ok, "create_folder should return true");
        assert!(
            get_notes_dir().join(&name).is_dir(),
            "folder dir should exist on disk after create_folder"
        );
        let folders = get_folders().expect("get_folders should succeed");
        assert!(
            folders.iter().any(|f| f.name == name),
            "new folder should appear in get_folders; got: {:?}",
            folders.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        cleanup(&name);
    }

    #[test]
    fn create_folder_rejects_empty_name() {
        let res = create_folder(" ".to_string());
        assert!(res.is_err(), "whitespace-only folder name must be rejected");
        let res = create_folder("".to_string());
        assert!(res.is_err(), "empty folder name must be rejected");
    }

    #[test]
    fn create_folder_rejects_invalid_windows_names() {
        // Reserved device names + trailing dot — all invalid on Windows.
        // (A trailing space is trimmed, not rejected — see the trim test.)
        for bad in ["CON", "con", "PRN", "AUX", "NUL", "COM1", "LPT9", "COM1.txt", "My Folder."] {
            let res = create_folder(bad.to_string());
            assert!(res.is_err(), "name {:?} must be rejected", bad);
        }
    }

    #[test]
    fn get_folders_ignores_root_in_registry() {
        // "Root" is the backup-file label for the empty folder, never a
        // real folder name: a registry entry for it must not show up as
        // a folder row, just like create_folder refuses to create it.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let mut names = read_folders_registry();
        names.push("Root".to_string());
        write_folders_registry(&names).unwrap();
        let folders = get_folders().expect("get_folders should succeed");
        assert!(
            !folders.iter().any(|f| f.name.eq_ignore_ascii_case("root")),
            "\"Root\" must not appear in get_folders; got {:?}",
            folders.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        let mut names = read_folders_registry();
        names.retain(|n| !n.eq_ignore_ascii_case("root"));
        let _ = write_folders_registry(&names);
    }

    #[test]
    fn get_folders_ignores_root_directory_on_disk() {
        // The same exclusion for a Notes/Root directory that exists only
        // on disk (created by hand): it must not show up as a folder row
        // either — "Root" is the backup label for the empty folder.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let dir = get_notes_dir().join("Root");
        fs::create_dir_all(&dir).unwrap();
        let folders = get_folders().expect("get_folders should succeed");
        assert!(
            !folders.iter().any(|f| f.name.eq_ignore_ascii_case("root")),
            "\"Root\" directory must not appear in get_folders; got {:?}",
            folders.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn create_folder_trims_and_keeps_good_names() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("trimmed");
        let spaced = format!(" {} ", name);
        assert!(create_folder(spaced).unwrap());
        assert!(
            get_notes_dir().join(&name).is_dir(),
            "name should be trimmed before creating the dir"
        );
        cleanup(&name);
    }

    #[test]
    fn create_folder_rejects_symlinked_directory() {
        // A symlinked directory with the folder's name must never be
        // registered: note operations refuse to write through symlinked
        // folders, so the folder would appear in the UI and accept nothing.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("symlinkfolder");
        let target = get_notes_dir().join(unique_name("symlinktarget"));
        let _ = fs::create_dir_all(&target);
        let linked = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&target, get_notes_dir().join(&name)).is_ok()
            }
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_dir(&target, get_notes_dir().join(&name)).is_ok()
            }
            #[cfg(not(any(unix, windows)))]
            {
                false
            }
        };
        if !linked {
            // No privilege to create a symlink here; nothing to test.
            let _ = fs::remove_dir_all(&target);
            return;
        }
        let res = create_folder(name.clone());
        assert!(res.is_err(), "a symlinked folder name must be rejected");
        assert!(
            !read_folders_registry().iter().any(|n| n == &name),
            "the symlinked name must not be registered"
        );
        let _ = fs::remove_file(get_notes_dir().join(&name));
        let _ = fs::remove_dir_all(&target);
        cleanup(&name);
    }

    #[test]
    fn rename_folder_moves_dir_and_notes() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let old = unique_name("oldfolder");
        let new = unique_name("newfolder");
        assert!(create_folder(old.clone()).unwrap());
        // put a note in it so rename must carry the contents
        let note = generate_safe_file_name("rename test note");
        let note_path = get_notes_dir().join(&old).join(&note);
        fs::write(&note_path, "hello").unwrap();
        assert!(rename_folder(old.clone(), new.clone()).unwrap());
        assert!(!get_notes_dir().join(&old).exists(), "old dir should be gone");
        assert!(get_notes_dir().join(&new).is_dir(), "new dir should exist");
        assert!(
            get_notes_dir().join(&new).join(&note).exists(),
            "note should have moved with the folder"
        );
        cleanup(&new);
    }

    #[test]
    fn delete_folder_removes_dir() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("delfolder");
        assert!(create_folder(name.clone()).unwrap());
        assert!(delete_folder(name.clone(), true).unwrap());
        assert!(!get_notes_dir().join(&name).exists(), "dir should be gone");
    }

    #[test]
    fn delete_folder_keeps_notes_when_asked() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("keepfolder");
        assert!(create_folder(name.clone()).unwrap());
        let note = generate_safe_file_name("keep me");
        let note_path = get_notes_dir().join(&name).join(&note);
        fs::write(&note_path, "keep").unwrap();
        assert!(delete_folder(name.clone(), false).unwrap());
        assert!(!get_notes_dir().join(&name).exists(), "dir should be gone");
        assert!(
            get_notes_dir().join(&note).exists(),
            "note should have moved to root when delete_contained_notes=false"
        );
        let _ = fs::remove_file(get_notes_dir().join(&note));
    }

    #[test]
    fn delete_folder_keeps_notes_without_duplicate_names() {
        // Folder A and folder B both hold a note with the same bare name
        // (placed by hand). Deleting A with "keep the notes" must move
        // A's note to the root under a suffixed name — never onto B's
        // note, and never as a second note with the same bare name.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let folder_a = unique_name("dupA");
        let folder_b = unique_name("dupB");
        assert!(create_folder(folder_a.clone()).unwrap());
        assert!(create_folder(folder_b.clone()).unwrap());
        let name = format!("{}.md", unique_name("dupname"));
        fs::write(get_notes_dir().join(&folder_a).join(&name), "FROM A").unwrap();
        fs::write(get_notes_dir().join(&folder_b).join(&name), "FROM B").unwrap();
        assert!(delete_folder(folder_a.clone(), false).unwrap());
        assert!(
            get_notes_dir().join(&folder_b).join(&name).exists(),
            "B's note must be untouched"
        );
        let notes = get_notes().expect("get_notes should succeed");
        let from_a: Vec<_> = notes.iter().filter(|n| n.content == "FROM A").collect();
        assert_eq!(from_a.len(), 1, "exactly one FROM A note must exist");
        assert_ne!(from_a[0].file_name, name, "A's moved note must be suffixed");
        assert_eq!(from_a[0].folder, "", "A's note must have moved to the root");
        // Cleanup.
        let _ = fs::remove_file(get_notes_dir().join(&from_a[0].file_name));
        let _ = fs::remove_file(get_notes_dir().join(&folder_b).join(&name));
        cleanup(&folder_a);
        cleanup(&folder_b);
    }

    #[test]
    fn registry_folder_survives_without_directory() {
        // The registry is the source of truth: the folder exists in the
        // UI even when its directory is gone.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = unique_name("regfolder");
        assert!(create_folder(name.clone()).unwrap());
        // Remove the directory by hand: the folder must STILL be listed,
        // because the registry is the source of truth.
        let _ = fs::remove_dir_all(get_notes_dir().join(&name));
        assert!(!get_notes_dir().join(&name).exists());
        let folders = get_folders().expect("get_folders should succeed");
        assert!(
            folders.iter().any(|f| f.name == name),
            "registry folder must appear in get_folders even without a directory"
        );
        // And deleting it removes it from the registry too.
        assert!(delete_folder(name.clone(), true).unwrap());
        let folders = get_folders().expect("get_folders should succeed");
        assert!(
            !folders.iter().any(|f| f.name == name),
            "deleted folder must disappear from get_folders"
        );
        cleanup(&name);
    }

    #[test]
    fn save_note_round_trips_and_rejects_missing_note() {
        // A missing file must be refused with an Err (never silently
        // re-created in the root Notes dir — re-creating it would
        // resurrect a note a late autosave raced with a delete). The Err
        // also routes the frontend through its failure path, which parks
        // the typed text in the localStorage mirror instead of dropping it.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("hello world".to_string(), "".to_string())
            .expect("create_note should succeed");
        save_note(note.file_name.clone(), "hello world EDITED".to_string(), None)
            .expect("save_note should succeed");
        let notes = get_notes().expect("get_notes should succeed");
        let back = notes.iter().find(|n| n.file_name == note.file_name).expect("note should exist");
        assert_eq!(back.content, "hello world EDITED");
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));

        // Missing file: must be refused. Writing it here would resurrect a
        // note the user had just deleted (a late autosave racing the delete).
        let ghost = unique_name("ghost");
        let ghost = format!("{}.md", ghost);
        assert!(save_note(ghost.clone(), "ghost content".to_string(), None).is_err());
        let p = get_notes_dir().join(&ghost);
        assert!(!p.is_file(), "ghost file must NOT be created");
    }

    #[test]
    fn trash_one_generates_unique_names_on_rapid_calls() {
        // two deletes of same-named notes in the same second must
        // both survive (name has nanos + random hex suffix).
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let base = unique_name("trashuniq");
        let file_name = format!("{}.md", base);
        let dir = trash_dir();
        // Seed a trashed file with the collision target name.
        let seed = dir.join(&file_name);
        fs::write(&seed, "first").unwrap();
        // Add a registry entry for the seed.
        let mut reg = read_trash_registry();
        reg.push((file_name.clone(), "".to_string(), Local::now().to_rfc3339()));
        write_trash_registry(&reg).unwrap();
        // Now trash a note that also has the same name: incoming source
        // lives in Notes/ root (different path, same bare name).
        let src = get_notes_dir().join(&file_name);
        fs::write(&src, "second").unwrap();
        trash_one(&src, &file_name, "").unwrap();
        // Both must exist as distinct trash entries.
        assert!(dir.join(&file_name).exists(), "seed must survive");
        assert_eq!(
            fs::read_to_string(dir.join(&file_name)).unwrap(),
            "first".to_string(),
            "seed content must not be overwritten"
        );
        let trashed = get_trash().expect("get_trash should succeed");
        let matches: Vec<_> = trashed
            .iter()
            .filter(|n| n.content == "second" || n.content == "first")
            .collect();
        assert!(
            matches.len() >= 2,
            "both contents must be in trash; got {:?}",
            trashed.iter().map(|n| (&n.file_name, &n.content)).collect::<Vec<_>>()
        );
        // Cleanup: delete forever both, incl. the "second" (suffixed) copy.
        for n in &trashed {
            if n.content == "first" || n.content == "second" {
                let _ = delete_note_permanent(n.file_name.clone());
            }
        }
        let _ = fs::remove_file(&seed);
        let mut reg = read_trash_registry();
        reg.retain(|(f, _, _)| !f.starts_with(&base));
        let _ = write_trash_registry(&reg);
        assert!(!src.exists(), "source must be gone after trash_one");
    }

    #[test]
    fn trash_one_keeps_first_trashed_notes_folder() {
        // Trashing a second note with the same bare name must not drop
        // the first trashed note's registry entry: its file is still in
        // Trash/ and still needs its original folder to restore to.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let folder = unique_name("trashfolder");
        assert!(create_folder(folder.clone()).unwrap());
        let base = unique_name("trashkeep");
        let file_name = format!("{}.md", base);
        let dir = trash_dir();
        let seed = dir.join(&file_name);
        fs::write(&seed, "first").unwrap();
        let mut reg = read_trash_registry();
        reg.push((file_name.clone(), folder.clone(), Local::now().to_rfc3339()));
        write_trash_registry(&reg).unwrap();
        let src = get_notes_dir().join(&file_name);
        fs::write(&src, "second").unwrap();
        trash_one(&src, &file_name, "").unwrap();
        let reg = read_trash_registry();
        assert!(
            reg.iter().any(|(f, fo, _)| f == &file_name && fo == &folder),
            "the first trashed note's folder entry must survive; got {reg:?}"
        );
        // Cleanup: delete forever both copies.
        for (f, _, _) in reg {
            if f == file_name || f.starts_with(&base) {
                let _ = delete_note_permanent(f);
            }
        }
        let _ = fs::remove_file(&seed);
        cleanup(&folder);
    }

    #[test]
    fn move_notes_keeps_both_files_on_name_collision() {
        // Moving a note onto a same-named destination must not overwrite it
        // on Windows — both files are kept, the incoming one gets a _moved
        // suffix.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let folder = unique_name("movetest");
        assert!(create_folder(folder.clone()).unwrap());
        let name = format!("{}.md", unique_name("movecollide"));
        // Existing note inside the folder, incoming note in root.
        let in_folder = get_notes_dir().join(&folder).join(&name);
        fs::write(&in_folder, "IN FOLDER").unwrap();
        let in_root = get_notes_dir().join(&name);
        fs::write(&in_root, "IN ROOT").unwrap();
        assert!(move_notes(vec![name.clone()], folder.clone()).unwrap());
        // Both contents must still exist somewhere under Notes/.
        let notes = get_notes().expect("get_notes should succeed");
        let all_contents: Vec<String> = notes.iter().map(|n| n.content.clone()).collect();
        assert!(all_contents.contains(&"IN FOLDER".to_string()), "folder note must survive; got {:?}", all_contents);
        assert!(all_contents.contains(&"IN ROOT".to_string()), "moved note must survive; got {:?}", all_contents);
        // The moved-in note must have a distinct (suffixed) file name.
        let moved_names: Vec<String> = notes
            .iter()
            .filter(|n| n.content == "IN ROOT")
            .map(|n| n.file_name.clone())
            .collect();
        assert_eq!(moved_names.len(), 1, "exactly one IN ROOT note; got {:?}", moved_names);
        assert_ne!(moved_names[0], name, "moved note must be suffixed, not overwrite");
        // Cleanup.
        for n in &notes {
            if n.content == "IN FOLDER" || n.content == "IN ROOT" {
                let _ = fs::remove_file(get_notes_dir().join(&folder).join(&n.file_name));
                let _ = fs::remove_file(get_notes_dir().join(&n.file_name));
            }
        }
        cleanup(&folder);
    }

    #[test]
    fn toggle_pin_persists_in_get_notes() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("pin me".to_string(), "".to_string())
            .expect("create_note should succeed");
        assert!(toggle_pin(note.file_name.clone(), String::new(), true).unwrap());
        let notes = get_notes().expect("get_notes should succeed");
        let back = notes.iter().find(|n| n.file_name == note.file_name).expect("note should exist");
        assert!(back.pinned, "pinned note must report pinned=true from get_notes");
        let pins = read_pins();
        assert!(
            pins.contains(&pin_key("", &note.file_name)),
            "pins.json should list the note under its composite key"
        );
        assert!(toggle_pin(note.file_name.clone(), String::new(), false).unwrap());
        let notes = get_notes().expect("get_notes should succeed");
        let back = notes.iter().find(|n| n.file_name == note.file_name).expect("note should exist");
        assert!(!back.pinned, "unpinned note must report pinned=false");
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));
    }

    #[test]
    fn toggle_pin_rejects_unknown_note() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let ghost = format!("{}.md", unique_name("pin-ghost"));
        assert!(toggle_pin(ghost, String::new(), true).is_err(), "pinning a non-existent note must fail");
        assert!(toggle_pin("not-a-note.txt".to_string(), String::new(), true).is_err(), "non-.md name must fail");
    }

    #[test]
    fn sanitize_settings_clamps_zoom_and_glassiness() {
        let s = sanitize_settings(AppSettings {
            theme: "light".to_string(),
            palette: "forest".to_string(),
            zoom: 999,
            spell_check: true,
            line_numbers: false,
            glassiness: 500,
            editor_font_size: 999,
            ..AppSettings::default()
        });
        assert_eq!(s.zoom, 150);
        assert_eq!(s.glassiness, 100);
        assert_eq!(s.editor_font_size, 26);
        let s = sanitize_settings(AppSettings {
            theme: "weird".to_string(),
            palette: "".to_string(),
            zoom: 1,
            spell_check: true,
            line_numbers: false,
            glassiness: 0,
            editor_font_size: 1,
            ..AppSettings::default()
        });
        assert_eq!(s.theme, "dark");
        assert_eq!(s.palette, "forest");
        assert_eq!(s.zoom, 90);
        assert_eq!(s.editor_font_size, 12);
    }

    #[test]
    fn save_note_rejects_oversized_content() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let big = "x".repeat(MAX_CONTENT_BYTES + 1);
        let ghost = format!("{}.md", unique_name("big"));
        assert!(save_note(ghost, big, None).is_err(), "oversized content must be rejected");
    }

    #[test]
    fn read_note_content_keeps_invalid_utf8_lossy() {
        // A .md file with invalid UTF-8 must not read as an empty string:
        // the note would show blank and a save would destroy the original
        // bytes. Lossy decode keeps the readable text.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let dir = get_notes_dir();
        let name = format!("{}.md", unique_name("badutf8"));
        let path = dir.join(&name);
        // Valid prefix + invalid bytes + valid suffix.
        let mut bytes = b"hello ".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE, 0x80]);
        bytes.extend_from_slice(b" world");
        fs::write(&path, &bytes).unwrap();
        let content = read_note_content(&path);
        assert!(content.starts_with("hello "), "readable prefix must survive: {content:?}");
        assert!(content.ends_with(" world"), "readable suffix must survive: {content:?}");
        assert!(!content.is_empty(), "invalid UTF-8 must not blank the note");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn pins_survive_invalid_utf8_in_pins_json() {
        // pins.json is read lossily, like every other read: an invalid
        // byte inside one entry must not wipe every pin (the next pin
        // write would then overwrite the file and lose them all).
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let original = fs::read(pins_path()).ok();
        let mut bytes = b"[\"keepme.md\", \"ba".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b"d.md\"]");
        fs::write(pins_path(), &bytes).unwrap();
        let pins = read_pins();
        assert!(
            pins.contains("keepme.md"),
            "the valid pin must survive invalid UTF-8 elsewhere in pins.json; got {pins:?}"
        );
        // Restore the registry exactly as it was.
        match original {
            Some(b) => {
                let _ = fs::write(pins_path(), b);
            }
            None => {
                let _ = fs::remove_file(pins_path());
            }
        }
    }

    // ---------------------------------------------------------

    #[test]
    fn generated_name_never_contains_double_dots() {
        // "Wait... what" would otherwise produce a file name containing
        // "..", which the name validator rejects — the note would be
        // listed but every save refused.
        let name = generate_safe_file_name("Wait... what?!");
        assert!(!name.contains(".."), "name must not contain '..': {name}");
        assert!(is_safe_bare_md_name(&name), "generated name must be valid: {name}");
    }

    #[test]
    fn dotted_names_are_accepted_and_savable() {
        // A ".." INSIDE a name is a single path component, not a
        // traversal — it must be accepted so notes that already carry one
        // stay editable.
        assert!(is_safe_bare_md_name("2026-01-01_00-00-00_a..b_abcd1234.md"));
        assert!(!is_safe_bare_md_name("../evil.md"));
        assert!(!is_safe_bare_md_name("..md"));
        assert!(!is_safe_bare_md_name("a/b.md"));
        assert!(!is_safe_bare_md_name("a\\b.md"));
    }

    #[test]
    fn rename_folder_rejects_a_name_already_in_the_registry() {
        // Renaming a registry-only folder (its directory is gone) onto
        // an already-registered name would put that name in the registry
        // twice, and the folder panel would show one folder on two rows.
        // It must be refused.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let src = unique_name("renamesrc");
        let dst = unique_name("renamedst");
        assert!(create_folder(src.clone()).unwrap());
        assert!(create_folder(dst.clone()).unwrap());
        // Remove the directory so only the registry keeps the source folder.
        let _ = fs::remove_dir_all(get_notes_dir().join(&src));
        assert!(
            rename_folder(src.clone(), dst.clone()).is_err(),
            "renaming onto an existing folder name must be refused"
        );
        let names = read_folders_registry();
        assert_eq!(
            names.iter().filter(|n| *n == &dst).count(),
            1,
            "the folder name must not be registered twice: {names:?}"
        );
        cleanup(&src);
        cleanup(&dst);
    }

    #[test]
    fn save_note_round_trips_a_dotted_file_name() {
        // A note whose name carries ".." must still be writable.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let file_name = format!("{}.md", unique_name("dotted..name"));
        assert!(is_safe_bare_md_name(&file_name));
        let path = get_notes_dir().join(&file_name);
        fs::write(&path, "first").unwrap();
        save_note(file_name.clone(), "second".to_string(), None).expect("save_note should succeed");
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn created_at_is_taken_from_the_file_name_and_survives_a_save() {
        // Saving replaces the file (atomic rename), which gives it a new
        // filesystem creation time — the name prefix is the stable
        // creation time, so the "Created" sort does not jump the edited
        // note to the top.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("stable creation time".to_string(), "".to_string())
            .expect("create_note should succeed");
        let before = get_notes()
            .expect("get_notes should succeed")
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .expect("note should exist")
            .created_at;
        save_note(note.file_name.clone(), "edited".to_string(), None).expect("save_note should succeed");
        let after = get_notes()
            .expect("get_notes should succeed")
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .expect("note should exist")
            .created_at;
        assert_eq!(
            before, after,
            "created_at must not change when the note is edited"
        );
        assert!(!before.is_empty());
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));
    }

    #[test]
    fn create_note_created_at_matches_get_notes() {
        // The note create_note() returns must already carry the same
        // created_at get_notes() reports for it (derived from the name,
        // second precision), not a sub-second "now" that changes on the
        // next read.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("created at agrees".to_string(), "".to_string())
            .expect("create_note should succeed");
        let listed = get_notes()
            .expect("get_notes should succeed")
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .expect("note should exist");
        assert_eq!(note.created_at, listed.created_at);
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));
    }

    #[test]
    fn created_at_from_name_parses_the_timestamp_prefix() {
        assert_eq!(
            parse_name_timestamp("2026-11-12_09-05-03_hello_ab12cd34.md"),
            Some((2026, 11, 12, 9, 5, 3))
        );
        assert_eq!(parse_name_timestamp("no-timestamp-here.md"), None);
        assert_eq!(parse_name_timestamp("2026-13-45_99-99-99_bad_ab12cd34.md"), None);
        assert_eq!(
            parse_name_timestamp("2026-11-12_09-05-03.md"),
            Some((2026, 11, 12, 9, 5, 3))
        );
    }

    #[test]
    fn slug_turns_dots_into_word_separators() {
        // The slug must never contain a dot: a first line like "Wait... what"
        // would otherwise produce an unsaveable file name.
        assert_eq!(slug_from_content("Wait... what"), "Wait-what");
        assert_eq!(slug_from_content(" release"), "release");
        assert_eq!(slug_from_content(" \n spaced out "), "spaced-out");
        assert_eq!(slug_from_content(""), "");
        // The forbidden path characters are REPLACED by a space (not
        // removed), so the words stay separate and the Rust generator
        // agrees with the TypeScript one in utils.ts.
        assert_eq!(slug_from_content("a/b:c*d?e"), "a-b-c-d-e");
        assert!(!slug_from_content("Wait... what").contains('.'));
    }

    #[test]
    fn slug_drops_control_characters() {
        // A control character is not whitespace, so it must be replaced
        // explicitly — is_safe_bare_md_name() rejects control characters,
        // and a name carrying one could never be saved.
        assert_eq!(slug_from_content("hello\u{7}world"), "hello-world");
        assert_eq!(slug_from_content("a\u{0}b"), "a-b");
        // The generated NAME (not just the slug) must always be saveable.
        let name = generate_safe_file_name("hello\u{7}world");
        assert!(is_safe_bare_md_name(&name), "generated name must be valid: {name:?}");
        assert!(!name.chars().any(|c| c.is_control()));
    }

    #[test]
    fn every_generated_name_is_saveable() {
        // The safety net in generate_safe_file_name: no content, however
        // hostile, may produce a name that save_note() would refuse.
        let hostile = [
            "Wait... what",
            "\u{7}\u{1}\u{1f}",
            "a/b\\c:d*e?f\"g<h>i|j",
            " ",
            "",
            "\u{2028}line separator",
            "CON",
            "NUL.md",
        ];
        for content in hostile {
            let name = generate_safe_file_name(content);
            assert!(
                is_safe_bare_md_name(&name),
                "content {content:?} produced an unsaveable name {name:?}"
            );
        }
    }

    #[test]
    fn backup_framing_round_trips_exactly() {
        // The writer emits "\n{content}\n\n", so the reader must strip
        // exactly one leading and two trailing newlines — otherwise every
        // restore appends a stray "\n" to the note and the text grows on
        // every cycle.
        for content in ["hello", "hello\n", "hello\n\n", "\nleading", "trailing\n", ""] {
            let section = format!("\n{}\n\n", content);
            assert_eq!(
                strip_backup_framing(&section),
                content,
                "content {content:?} must survive the round trip"
            );
        }
    }

    #[test]
    fn export_path_does_not_overwrite_a_different_note() {
        // Two notes in different folders can share a bare name; the export
        // must never overwrite the first one.
        let dir = exports_dir();
        let name = format!("{}.md", unique_name("exportcollide"));
        let first = export_path_for(&dir, &name, "first content");
        fs::write(&first, "first content").unwrap();
        // The same content -> the same file (a refresh).
        assert_eq!(export_path_for(&dir, &name, "first content"), first);
        // Different content -> a different file, never an overwrite.
        let second = export_path_for(&dir, &name, "second content");
        assert_ne!(second, first);
        assert!(!second.exists());
        // And it is stable: exporting again picks the same slot.
        assert_eq!(export_path_for(&dir, &name, "second content"), second);
        let _ = fs::remove_file(&first);
    }

    #[test]
    fn backup_entries_ignore_divider_line_inside_body() {
        // A note body containing a FULL divider line (a Markdown setext
        // H1 underline is exactly that) must not split the backup — only a
        // divider followed by a FILE: header and another divider starts a
        // new entry.
        let divider = "=".repeat(80);
        let backup = format!(
            "# header\n{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nMy heading\n{divider}\nmore body\n\n{divider}\nFILE: b.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsecond body\n\n"
        );
        let entries = parse_backup_entries(&backup);
        assert_eq!(entries.len(), 2, "only the two real entries: {entries:?}");
        assert!(entries[0].0.contains("FILE: a.md"));
        let body_a = strip_backup_framing(entries[0].1);
        assert!(body_a.contains("My heading"), "body keeps its heading: {body_a:?}");
        assert!(body_a.contains(&divider), "body keeps its divider line: {body_a:?}");
        assert!(body_a.contains("more body"), "body keeps its tail: {body_a:?}");
        assert!(entries[1].0.contains("FILE: b.md"));
        assert_eq!(strip_backup_framing(entries[1].1), "second body");
    }

    #[test]
    fn backup_round_trip_with_fake_triplet_in_body() {
        // A note body containing a full fake entry header (divider +
        // FILE: line + divider) must round-trip as ONE entry: the
        // writer's LINES: count tells the parser exactly how many lines
        // the body has, so the fake triplet inside is never scanned.
        // (Under the pre-LINES triplet scan alone, this body split into
        // a phantom "phantom.md" entry on restore.)
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        // Start from no backup: the R3 degraded-scan guard refuses a
        // rewrite whose count is below the existing backup's header.
        let _ = fs::remove_file(get_app_dir().join("All Notes.txt"));
        let _ = fs::remove_file(get_app_dir().join("All Notes.previous.txt"));
        let divider = "=".repeat(80);
        let body = format!(
            "before\n{divider}\nFILE: phantom.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\nafter"
        );
        let note = Note {
            file_name: "2026-01-01_00-00-00_round-trip_abc123.md".to_string(),
            folder: String::new(),
            content: body.clone(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            pinned: false,
            size_bytes: body.len() as u64,
            content_hash: content_hash(&body),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: String::new(),
        };
        rewrite_backup_atomic(&[note], backup_tally_snapshot()).expect("rewrite_backup_atomic should succeed");
        let backup = fs::read_to_string(get_app_dir().join("All Notes.txt")).unwrap();
        assert!(backup.contains("LINES: "), "writer emits the count line");
        let entries = parse_backup_entries(&backup);
        assert_eq!(entries.len(), 1, "one real entry, no phantom: {entries:?}");
        assert!(entries[0]
            .0
            .contains("FILE: 2026-01-01_00-00-00_round-trip_abc123.md"));
        assert_eq!(strip_backup_framing(entries[0].1), body);
    }

    #[test]
    fn collect_notes_flags_folder_copy_of_duplicate_name() {
        // Duplicate bare names: the copy find_note_path resolves to
        // (the root copy — root wins) must stay canonical, and the
        // folder copy is the one flagged duplicate_name, regardless of
        // the order read_dir happens to return entries in.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let folder = unique_name("dupfolder");
        let bare = format!("{}.md", unique_name("dupnote"));
        let notes_dir = get_notes_dir();
        fs::create_dir_all(notes_dir.join(&folder)).unwrap();
        fs::write(notes_dir.join(&bare), "root copy").unwrap();
        fs::write(notes_dir.join(&folder).join(&bare), "folder copy").unwrap();

        let notes = collect_notes().expect("collect_notes should succeed");
        let root = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder.is_empty())
            .expect("root copy listed");
        assert!(root.name_valid, "root copy stays canonical");
        assert!(
            root.load_error.is_none(),
            "root copy has no load error: {:?}",
            root.load_error
        );
        let copy = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder == folder)
            .expect("folder copy listed");
        assert!(!copy.name_valid, "folder copy is flagged");
        assert_eq!(copy.load_error.as_deref(), Some("duplicate_name"));

        let _ = fs::remove_file(notes_dir.join(&bare));
        cleanup(&folder);
    }

    #[test]
    fn backup_rewrite_keeps_exact_format() {
        // The backup writer shares the atomic writer now: the bytes must
        // still be exactly the documented format (header, 80 '=' dividers,
        // FILE: / FOLDER: / CREATED: / MODIFIED: headers, bodies).
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("format check".to_string(), "".to_string())
            .expect("create_note should succeed");
        let notes = get_notes().expect("get_notes should succeed");
        rewrite_backup_atomic(&notes, backup_tally_snapshot()).expect("rewrite_backup_atomic should succeed");
        let backup = fs::read_to_string(get_app_dir().join("All Notes.txt")).unwrap();
        assert!(backup.starts_with("# FOLIO BACKUP - ATOMIC ALL NOTES\n"));
        assert!(backup.contains(&format!("FILE: {} | FOLDER: Root |", note.file_name)));
        assert!(backup.contains(&"=".repeat(80)));
        assert!(backup.contains("format check"));
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));
    }

    #[test]
    fn reserved_device_name_with_extension_rejected() {
        // Windows reserves CON, PRN, AUX, NUL, COM1-9, LPT1-9 with
        // or without an extension — "CON.foo.md" is reserved like "CON.md".
        assert!(!is_safe_bare_md_name("CON.foo.md"));
        assert!(!is_safe_bare_md_name("con.md"));
        assert!(!is_safe_bare_md_name("NUL.txt.md"));
        assert!(is_safe_bare_md_name("concert.md"));
    }

    #[test]
    fn restore_backup_survives_invalid_utf8() {
        // The backup is read lossily: one invalid byte must not make the
        // whole restore fail.
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let backup_path = app_dir.join("All Notes.txt");
        let existed = backup_path.is_file();
        let original = if existed {
            Some(fs::read(&backup_path).unwrap())
        } else {
            None
        };
        let divider = "=".repeat(80);
        let name = format!("{}.md", unique_name("lossyrestore"));
        let mut bytes = format!(
            "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nhello "
        )
        .into_bytes();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b" world\n");
        fs::write(&backup_path, &bytes).unwrap();

        let result = restore_backup().expect("restore_backup should not fail on invalid UTF-8");
        assert_eq!(
            result.restored_count, 1,
            "the readable note must be restored: {result:?}"
        );
        let restored_path = get_notes_dir().join(&name);
        assert!(restored_path.is_file(), "restored note must exist on disk");
        let _ = fs::remove_file(&restored_path);

        // Put the original backup back.
        if let Some(bytes) = original {
            let _ = fs::write(&backup_path, bytes);
        } else {
            let _ = fs::remove_file(&backup_path);
        }
    }

    // ---- Revamp: decoding reads ----

    #[test]
    fn decode_utf16le_note_with_bom() {
        // A common editor's UTF-16 save format: UTF-16LE with BOM.
        let text = "Hello سلام";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, text);
        assert!(needs_transcode, "UTF-16 must be flagged for transcode");
    }

    #[test]
    fn decode_strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("plain text".as_bytes());
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, "plain text");
        assert!(!needs_transcode);
    }

    #[test]
    fn decode_legacy_windows1256() {
        // "سلام" in windows-1256 (single-byte Arabic).
        let bytes: [u8; 4] = [0xD3, 0xE1, 0xC7, 0xE3];
        let (decoded, needs_transcode) = decode_note_bytes(&bytes);
        assert_eq!(decoded, "سلام");
        assert!(needs_transcode);
    }

    #[test]
    fn decode_plain_utf8_untouched() {
        let (decoded, needs_transcode) = decode_note_bytes("héllo".as_bytes());
        assert_eq!(decoded, "héllo");
        assert!(!needs_transcode);
    }

    // ---- Revamp: rename error classification ----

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

    // ---- Revamp: backup previous-generation fallback ----

    #[test]
    fn restore_falls_back_to_previous_when_main_has_zero_entries() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let main_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&main_path).ok();
        let saved_prev = fs::read(&prev_path).ok();

        let name = format!("{}.md", unique_name("prevfallback"));
        let divider = "=".repeat(80);
        // Main backup: garbage with zero recognizable entries.
        fs::write(&main_path, "not a folio backup at all").unwrap();
        // Previous generation: one valid entry.
        fs::write(
            &prev_path,
            format!(
                "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nfrom the previous generation\n"
            ),
        )
        .unwrap();

        let result = restore_backup().expect("restore should fall back to the previous generation");
        assert_eq!(result.restored_count, 1, "{result:?}");
        let restored = get_notes_dir().join(&name);
        assert!(restored.is_file());
        let _ = fs::remove_file(&restored);

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&main_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&main_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- Revamp: registry envelopes ----

    #[test]
    fn registries_read_v0_and_write_v1() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        // Seed v0 files: pins = bare array, trash = bare tuple array.
        let pins_file = app_dir.join("pins.json");
        let saved_pins = fs::read(&pins_file).ok();
        fs::write(&pins_file, "[\"some-note.md\"]").unwrap();
        let pins = read_pins();
        assert!(pins.contains("some-note.md"), "v0 pins must still parse");
        write_pins(&pins).unwrap();
        let written = fs::read_to_string(&pins_file).unwrap();
        assert!(written.contains("\"version\": 2"), "pins must upgrade to the v2 envelope: {written}");
        assert!(read_pins().contains("some-note.md"), "v2 pins must parse");

        let trash_file = app_dir.join("trash.json");
        let saved_trash = fs::read(&trash_file).ok();
        fs::write(&trash_file, "[[\"gone.md\",\"Work\",\"2026-01-01T00:00:00+03:30\"]]").unwrap();
        let reg = read_trash_registry();
        assert_eq!(reg.len(), 1, "v0 trash tuples must still parse");
        assert_eq!(reg[0].0, "gone.md");
        write_trash_registry(&reg).unwrap();
        let written = fs::read_to_string(&trash_file).unwrap();
        assert!(written.contains("\"version\": 1"), "trash must upgrade to the v1 envelope: {written}");
        let reg2 = read_trash_registry();
        assert_eq!(reg2.len(), 1, "v1 trash entries must parse");
        assert_eq!(reg2[0].1, "Work");

        match saved_pins {
            Some(bytes) => {
                let _ = fs::write(&pins_file, bytes);
            }
            None => {
                let _ = fs::remove_file(&pins_file);
            }
        }
        match saved_trash {
            Some(bytes) => {
                let _ = fs::write(&trash_file, bytes);
            }
            None => {
                let _ = fs::remove_file(&trash_file);
            }
        }
    }

    // ---- Revamp: revision snapshot throttle ----

    #[test]
    fn revision_snapshot_throttles_within_a_minute() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = format!("{}.md", unique_name("revthrottle"));
        let dir = history_dir().join(&name);
        let _ = fs::remove_dir_all(&dir);
        snapshot_revision_inner(&name, "version one", false);
        let first = get_note_revisions(name.clone()).unwrap();
        assert_eq!(first.len(), 1, "the first snapshot must be written");
        // A second snapshot inside the merge window is skipped.
        snapshot_revision_inner(&name, "version two", false);
        let second = get_note_revisions(name.clone()).unwrap();
        assert_eq!(second.len(), 1, "snapshots within the 20 s merge window must be throttled");
        let content = get_revision_content(name.clone(), first[0].id.clone()).unwrap();
        assert_eq!(content, "version one");
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- Revamp: save conflict check ----

    #[test]
    fn save_note_conflict_check() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("conflict check".to_string(), String::new())
            .expect("create_note should succeed");
        let baseline = note.content_hash.clone();
        // Matching hash: the save lands and returns the new hash.
        let new_hash = save_note(
            note.file_name.clone(),
            "edited once".to_string(),
            Some(baseline),
        )
        .expect("a matching hash must save");
        assert_ne!(new_hash, note.content_hash);
        // Stale hash: the file changed since the caller's baseline.
        let err = save_note(
            note.file_name.clone(),
            "edited twice".to_string(),
            Some(note.content_hash.clone()),
        )
        .expect_err("a stale hash must conflict");
        assert_eq!(err.kind(), "conflict");
        // Nothing was written by the conflicting save.
        let on_disk = get_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .expect("note must exist");
        assert_eq!(on_disk.content, "edited once");
        let _ = delete_note(note.file_name.clone());
        let _ = delete_note_permanent(note.file_name.clone());
    }

    // ---- Revamp: drafts round-trip ----

    #[test]
    fn drafts_round_trip() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = format!("{}.md", unique_name("draft"));
        save_draft(name.clone(), "Work".to_string(), "parked text".to_string(), "abc123".to_string())
            .expect("save_draft should succeed");
        let drafts = list_drafts().unwrap();
        let draft = drafts
            .iter()
            .find(|d| d.file_name == name)
            .expect("the draft must be listed");
        assert_eq!(draft.content, "parked text");
        assert_eq!(draft.folder, "Work");
        assert_eq!(draft.base_hash, "abc123");
        assert_eq!(draft.content_hash, content_hash("parked text"));
        // The guarded clear (C3) with the hash of the landed content.
        let cleared = clear_draft(
            name.clone(),
            "Work".to_string(),
            content_hash("parked text"),
        )
        .expect("clear_draft should succeed");
        assert!(cleared, "a matching hash must clear the draft");
        let drafts = list_drafts().unwrap();
        assert!(drafts.iter().all(|d| d.file_name != name), "the draft must be gone");
    }

    // ---- Revamp3: degraded backup guard (R3), reworked by SPEC4 R-1 ----

    #[test]
    fn backup_rewrite_refuses_a_degraded_scan() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let backup_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&backup_path).ok();
        let saved_prev = fs::read(&prev_path).ok();
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(&prev_path);

        let body = "healthy body";
        let healthy = Note {
            file_name: "2026-01-01_00-00-00_healthy_abc123.md".to_string(),
            folder: String::new(),
            content: body.to_string(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            pinned: false,
            size_bytes: body.len() as u64,
            content_hash: content_hash(body),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: String::new(),
        };
        rewrite_backup_atomic(&[healthy.clone()], backup_tally_snapshot()).expect("a healthy scan must write");
        let good_bytes = fs::read(&backup_path).unwrap();

        // A scan carrying a load error must refuse and leave the file
        // byte-identical.
        let mut degraded = healthy.clone();
        degraded.load_error = Some("unreadable".to_string());
        let err = rewrite_backup_atomic(&[degraded], backup_tally_snapshot()).expect_err("a degraded scan must be refused");
        assert!(err.contains("refused"), "{err}");
        assert_eq!(fs::read(&backup_path).unwrap(), good_bytes);

        // An UNEXPLAINED shrink — fewer notes than the backup holds,
        // with no deletions recorded since — must refuse too (SPEC4
        // R-1). A shrink the user's own deletions explain is a normal
        // rewrite instead; see backup_follows_legitimate_deletions.
        let two = vec![healthy.clone(), {
            let mut n = healthy.clone();
            n.file_name = "2026-01-01_00-00-00_second_abc123.md".to_string();
            n
        }];
        rewrite_backup_atomic(&two, backup_tally_snapshot()).expect("a growing scan must write");
        let grown_bytes = fs::read(&backup_path).unwrap();
        let err = rewrite_backup_atomic(&[healthy], backup_tally_snapshot()).expect_err("an unexplained shrink must be refused");
        assert!(err.contains("refused"), "{err}");
        assert_eq!(fs::read(&backup_path).unwrap(), grown_bytes);

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&backup_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&backup_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- SPEC4 R-1: the backup follows legitimate deletions ----

    #[test]
    fn backup_follows_legitimate_deletions() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let backup_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&backup_path).ok();
        let saved_prev = fs::read(&prev_path).ok();
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(&prev_path);

        // Two fresh notes in the library; the backup is written and
        // in sync. (The library may hold leftovers from other tests,
        // so the baseline count is read back, not assumed.)
        let keep = create_note("keeper body".to_string(), String::new())
            .expect("create_note should succeed");
        let drop = create_note("droppable body".to_string(), String::new())
            .expect("create_note should succeed");
        rewrite_backup_now().expect("the initial backup must write");
        let text = fs::read_to_string(&backup_path).unwrap();
        let baseline = backup_total_notes(&text).expect("the backup has a count header");
        assert!(baseline >= 2, "both new notes are in the backup: {text}");
        assert!(text.contains("droppable body"));

        // Trash one note (a legitimate deletion) and flush again: the
        // backup must FOLLOW the deletion — the header count drops by
        // one and the trashed body leaves the backup. (The pre-R-1
        // header-count guard refused this rewrite forever, freezing
        // the backup at the first deletion.)
        assert!(delete_note(drop.file_name.clone()).unwrap());
        rewrite_backup_now().expect("the backup must follow a legitimate deletion");
        let text = fs::read_to_string(&backup_path).unwrap();
        assert_eq!(
            backup_total_notes(&text),
            Some(baseline - 1),
            "the count drops by the deleted note: {text}"
        );
        assert!(!text.contains("droppable body"), "the deleted note leaves the backup");
        assert!(text.contains("keeper body"), "the surviving note stays");

        // An UNEXPLAINED shrink is still refused: an empty hand-built
        // scan with no deletions recorded since the last write.
        let err = rewrite_backup_atomic(&[], backup_tally_snapshot()).expect_err("an unexplained shrink must be refused");
        assert!(err.contains("refused"), "{err}");
        let text = fs::read_to_string(&backup_path).unwrap();
        assert_eq!(
            backup_total_notes(&text),
            Some(baseline - 1),
            "the refused rewrite leaves the backup untouched"
        );

        // Cleanup, then put the backup files back as they were.
        let _ = delete_note_permanent(drop.file_name.clone());
        let _ = fs::remove_file(get_notes_dir().join(&keep.file_name));
        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&backup_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&backup_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- SPEC5 R-1: a deletion landing mid-flush stays tallied ----

    #[test]
    fn backup_flush_keeps_deletion_tallied_mid_flush() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let backup_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&backup_path).ok();
        let saved_prev = fs::read(&prev_path).ok();
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(&prev_path);
        // Deterministic tally/streak state for this test.
        {
            let mut state = BACKUP_STATE.lock().unwrap();
            state.deletions_since_write = 0;
            state.refusal_streak = 0;
            state.refusal_streak_count = None;
        }

        let keep = create_note("midflush keeper body".to_string(), String::new())
            .expect("create_note should succeed");
        let drop = create_note("midflush droppable body".to_string(), String::new())
            .expect("create_note should succeed");
        rewrite_backup_now().expect("the initial backup must write");
        let baseline = backup_total_notes(&fs::read_to_string(&backup_path).unwrap())
            .expect("the backup has a count header");
        assert!(baseline >= 2, "both new notes are in the backup");

        // A flush starts — tally snapshot taken — and THEN the
        // deletion lands (file removed, tally incremented). The
        // flush's scan still holds the dropped note: rebuild it by
        // collecting now and pushing the dropped record back.
        let snap = backup_tally_snapshot();
        assert!(delete_note(drop.file_name.clone()).unwrap());
        let mut scan = collect_notes().unwrap();
        scan.push(drop.clone());
        rewrite_backup_atomic(&scan, snap).expect("the in-flight flush writes its scan");

        // The mid-flush deletion must SURVIVE the write's tally
        // accounting: the floor already accounts for it. (The old
        // unconditional reset zeroed the tally here, after which
        // every later flush was refused as an unexplained shrink.)
        assert_eq!(
            backup_count_floor(),
            Some(baseline - 1),
            "the mid-flush deletion stays tallied after the write"
        );

        // The next real flush follows the deletion instead of
        // refusing forever.
        rewrite_backup_now().expect("the next flush must follow the mid-flush deletion");
        let text = fs::read_to_string(&backup_path).unwrap();
        assert_eq!(backup_total_notes(&text), Some(baseline - 1));
        assert!(!text.contains("midflush droppable body"));

        // Cleanup, then put the backup files back as they were.
        let _ = delete_note_permanent(drop.file_name.clone());
        let _ = fs::remove_file(get_notes_dir().join(&keep.file_name));
        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&backup_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&backup_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- SPEC5 R-4: the count guard heals after stable refusals ----

    #[test]
    fn backup_guard_heals_after_repeated_stable_refusals() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let backup_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&backup_path).ok();
        let saved_prev = fs::read(&prev_path).ok();
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(&prev_path);
        {
            let mut state = BACKUP_STATE.lock().unwrap();
            state.deletions_since_write = 0;
            state.refusal_streak = 0;
            state.refusal_streak_count = None;
            state.load_error_refusal_logged = false;
        }
        let make = |name: &str, body: &str| Note {
            file_name: name.to_string(),
            folder: String::new(),
            content: body.to_string(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            pinned: false,
            size_bytes: body.len() as u64,
            content_hash: content_hash(body),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: String::new(),
        };
        let a = make(&format!("{}.md", unique_name("heala")), "heal a body");
        let b = make(&format!("{}.md", unique_name("healb")), "heal b body");
        rewrite_backup_atomic(&[a.clone(), b.clone()], backup_tally_snapshot())
            .expect("the initial write must land");
        assert_eq!(
            backup_total_notes(&fs::read_to_string(&backup_path).unwrap()),
            Some(2)
        );

        // An unexplained shrink to a STABLE count of 1: refused
        // twice, accepted as the new baseline on the third attempt.
        assert!(rewrite_backup_atomic(&[a.clone()], backup_tally_snapshot()).is_err());
        assert!(rewrite_backup_atomic(&[a.clone()], backup_tally_snapshot()).is_err());
        rewrite_backup_atomic(&[a.clone()], backup_tally_snapshot())
            .expect("the third identical refusal must heal and write");
        assert_eq!(
            backup_total_notes(&fs::read_to_string(&backup_path).unwrap()),
            Some(1),
            "the healed write makes the stable scan the new baseline"
        );

        // A load-error refusal resets the streak: shrink to 0 twice,
        // interleave a degraded scan, and the shrink needs a full new
        // streak of three before it heals.
        assert!(rewrite_backup_atomic(&[], backup_tally_snapshot()).is_err());
        assert!(rewrite_backup_atomic(&[], backup_tally_snapshot()).is_err());
        let mut degraded = a.clone();
        degraded.load_error = Some("unreadable".to_string());
        assert!(rewrite_backup_atomic(&[degraded], backup_tally_snapshot()).is_err());
        assert!(
            rewrite_backup_atomic(&[], backup_tally_snapshot()).is_err(),
            "the load-error refusal must have reset the streak"
        );
        assert!(rewrite_backup_atomic(&[], backup_tally_snapshot()).is_err());
        rewrite_backup_atomic(&[], backup_tally_snapshot())
            .expect("the third refusal of the new streak heals");
        assert_eq!(
            backup_total_notes(&fs::read_to_string(&backup_path).unwrap()),
            Some(0)
        );

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&backup_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&backup_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- SPEC5 R-15: parser parity with the TS mirror ----

    #[test]
    fn backup_section_start_skips_crlf_blank_line() {
        let lf = "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Format: Plain Markdown with dividers\n\nSECTION";
        assert_eq!(&lf[backup_section_start(lf).unwrap()..], "SECTION");
        // An externally re-saved CRLF file: the blank line after the
        // header is "\r\n" and must be skipped as one blank line.
        let crlf = "# FOLIO BACKUP - ATOMIC ALL NOTES\r\n# Format: Plain Markdown with dividers\r\n\r\nSECTION";
        assert_eq!(&crlf[backup_section_start(crlf).unwrap()..], "SECTION");
        // No blank line at all: the section starts right after the
        // header line.
        let bare = "# Format: x\nSECTION";
        assert_eq!(&bare[backup_section_start(bare).unwrap()..], "SECTION");
    }

    #[test]
    fn backup_lines_count_rejects_a_leading_plus() {
        let divider = "=".repeat(80);
        let framed = format!(
            "{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        let entries = parse_backup_entries(&framed);
        assert_eq!(entries.len(), 1, "a plain LINES: count frames the entry");
        assert_eq!(strip_backup_framing(entries[0].1), "body");
        // "LINES: +3" is outside the shared digits-only grammar: the
        // entry must not frame (and the LINES line is not a divider,
        // so it cannot parse as a legacy entry either).
        let plus = framed.replace("LINES: 3", "LINES: +3");
        assert!(
            parse_backup_entries(&plus).is_empty(),
            "a leading '+' must not frame the entry"
        );
    }

    // ---- SPEC5 R-6: find_note_path labels Notes/Root as root ----

    #[test]
    fn find_note_path_labels_a_root_directory_as_root() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let dir = get_notes_dir().join("Root");
        fs::create_dir_all(&dir).unwrap();
        let name = format!("{}.md", unique_name("rootlabel"));
        fs::write(dir.join(&name), "in the Root dir").unwrap();
        let (path, folder) = find_note_path(&name).expect("the note must resolve");
        assert_eq!(folder, "", "a note in Notes/Root is a root note");
        assert_eq!(path, dir.join(&name));
        let _ = fs::remove_file(dir.join(&name));
        let _ = fs::remove_dir(&dir);
    }

    // ---- SPEC5 R-7: a vanished baselined file is external ----

    #[test]
    fn filter_external_paths_reports_a_vanished_baselined_file() {
        let path = get_notes_dir().join(format!("{}.md", unique_name("watcher")));
        fs::write(&path, "watched body").unwrap();
        note_written(&path, "watched body");
        // Unchanged own write: not external.
        assert!(filter_external_paths(vec![path.clone()]).is_empty());
        // The file vanishes while its baseline still stands: Folio's
        // own deletes drop the baseline, so this was an external
        // delete and must be reported.
        let _ = fs::remove_file(&path);
        assert_eq!(
            filter_external_paths(vec![path.clone()]),
            vec![path.clone()],
            "a vanished file with a standing baseline is an external delete"
        );
    }

    // ---- SPEC5 R-14: the orphan sweep spares hex-named legacy bodies ----

    #[test]
    fn sweep_keeps_legacy_body_of_a_hex_named_note() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        // A note named with exactly 16 hex chars: its legacy draft
        // body ("<stem>.draft") is indistinguishable from a hashed
        // body by name alone.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let hex = format!("{:08x}{:08x}", std::process::id(), (nanos & 0xffff_ffff) as u32);
        assert_eq!(hex.len(), 16);
        let note_name = format!("{hex}.md");
        fs::write(get_notes_dir().join(&note_name), "hex note body").unwrap();
        let legacy_body = drafts_dir().join(format!("{hex}.draft"));
        fs::write(&legacy_body, "parked hex draft").unwrap();
        // A true orphan: a hashed-looking body whose stem names no
        // note anywhere.
        let orphan_hex = format!("{:08x}{:08x}", std::process::id().wrapping_add(1), (nanos & 0xffff_ffff) as u32);
        let orphan_body = drafts_dir().join(format!("{orphan_hex}.draft"));
        fs::write(&orphan_body, "true orphan").unwrap();

        sweep_orphan_draft_bodies();
        assert!(
            legacy_body.is_file(),
            "the hex-named note's legacy body must survive the sweep"
        );
        assert!(
            !orphan_body.is_file(),
            "a hashed body naming no note is still swept"
        );
        let _ = fs::remove_file(&legacy_body);
        let _ = fs::remove_file(get_notes_dir().join(&note_name));
    }

    // ---- SPEC5 R-13: a legacy draft body is adopted only once ----

    #[test]
    fn list_drafts_adopts_a_legacy_body_only_once() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = format!("{}.md", unique_name("legacyadopt"));
        // One shared legacy body; two metas (different folders) whose
        // hashed bodies are both missing.
        fs::write(draft_file_path(&name), "shared legacy text").unwrap();
        let mut metas = read_draft_metas();
        metas.push(DraftMeta {
            file_name: name.clone(),
            folder: "Work".to_string(),
            saved_at: "2026-01-01T00:00:00+00:00".to_string(),
            base_hash: String::new(),
            content_hash: String::new(),
        });
        metas.push(DraftMeta {
            file_name: name.clone(),
            folder: String::new(),
            saved_at: "2026-01-01T00:00:00+00:00".to_string(),
            base_hash: String::new(),
            content_hash: String::new(),
        });
        write_draft_metas(&metas).unwrap();

        let drafts = list_drafts().unwrap();
        let hits: Vec<&DraftEntry> = drafts.iter().filter(|d| d.file_name == name).collect();
        assert_eq!(
            hits.len(),
            1,
            "the legacy body is offered once, not once per meta: {hits:?}"
        );
        assert_eq!(hits[0].content, "shared legacy text");

        // Cleanup: drop the hand-made metas and the body.
        let mut metas = read_draft_metas();
        metas.retain(|m| m.file_name != name);
        let _ = write_draft_metas(&metas);
        let _ = fs::remove_file(draft_file_path(&name));
    }

    // ---- SPEC5 R-3: restore tallies every entry that does not land ----

    #[test]
    fn restore_tallies_every_entry_that_does_not_land() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let main_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&main_path).ok();
        let saved_prev = fs::read(&prev_path).ok();

        // A note that sits in Trash (its backup entry is skipped) and
        // an entry over the size cap (also skipped). Neither lands.
        let trashed = create_note("restore tally trashed body".to_string(), String::new())
            .expect("create_note should succeed");
        assert!(delete_note(trashed.file_name.clone()).unwrap());
        let big_name = format!("{}.md", unique_name("oversize"));
        let big_body = "x".repeat(MAX_CONTENT_BYTES + 1);
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 2\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsmall body\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\n{}\n",
            trashed.file_name, big_name, big_body
        );
        fs::write(&main_path, &text).unwrap();
        let _ = fs::remove_file(&prev_path);

        let tally_before = BACKUP_STATE.lock().unwrap().deletions_since_write;
        let result = restore_backup().expect("restore should succeed");
        assert_eq!(result.restored_count, 0, "neither entry may land: {result:?}");
        let tally_after = BACKUP_STATE.lock().unwrap().deletions_since_write;
        assert_eq!(
            tally_after,
            tally_before + 2,
            "the trash skip and the oversize skip are both tallied"
        );

        // Cleanup, then put the backup files back as they were.
        let _ = delete_note_permanent(trashed.file_name.clone());
        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&main_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&main_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- SPEC5 R-5: history follows a suffix rename in move_notes ----

    #[test]
    fn move_notes_suffix_rename_carries_history() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let folder = unique_name("movehist");
        assert!(create_folder(folder.clone()).unwrap());
        let name = format!("{}.md", unique_name("movehist"));
        // Existing note inside the folder, incoming note in root; the
        // move suffixes the incoming one.
        fs::write(get_notes_dir().join(&folder).join(&name), "IN FOLDER").unwrap();
        fs::write(get_notes_dir().join(&name), "IN ROOT").unwrap();
        // The incoming note has a revision history under its bare name.
        let hist = history_dir().join(&name);
        fs::create_dir_all(&hist).unwrap();
        fs::write(hist.join("20260101-000000.md"), "an old revision").unwrap();

        assert!(move_notes(vec![name.clone()], folder.clone()).unwrap());
        let moved_name = format!("{}_moved.md", md_stem(&name));
        assert!(
            history_dir().join(&moved_name).join("20260101-000000.md").is_file(),
            "the history must follow the suffixed name"
        );
        assert!(
            !history_dir().join(&name).exists(),
            "the history must not stay under the old name"
        );

        // Cleanup.
        let _ = fs::remove_dir_all(history_dir().join(&moved_name));
        let _ = fs::remove_file(get_notes_dir().join(&folder).join(&name));
        let _ = fs::remove_file(get_notes_dir().join(&folder).join(&moved_name));
        cleanup(&folder);
    }

    // ---- Revamp3: backup integrity trailer (C7) ----

    #[test]
    fn backup_trailer_verifies_and_corruption_falls_back() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let main_path = app_dir.join("All Notes.txt");
        let prev_path = app_dir.join("All Notes.previous.txt");
        let saved_main = fs::read(&main_path).ok();
        let saved_prev = fs::read(&prev_path).ok();

        let make_note = |name: &str, body: &str| Note {
            file_name: name.to_string(),
            folder: String::new(),
            content: body.to_string(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            pinned: false,
            size_bytes: body.len() as u64,
            content_hash: content_hash(body),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: String::new(),
        };

        // Build a valid backup by hand through the writer for a note
        // that exists only in the "previous" generation, and one for
        // the main file.
        let _ = fs::remove_file(&main_path);
        let _ = fs::remove_file(&prev_path);
        let prev_name = format!("{}.md", unique_name("trailerprev"));
        rewrite_backup_atomic(&[make_note(&prev_name, "previous generation body")], backup_tally_snapshot())
            .expect("writer should succeed");
        // Rotate the valid file into the previous slot.
        fs::rename(&main_path, &prev_path).unwrap();
        let prev_text = fs::read_to_string(&prev_path).unwrap();
        assert_eq!(check_backup_integrity(&prev_text), BackupIntegrity::Valid);

        let main_name = format!("{}.md", unique_name("trailermain"));
        rewrite_backup_atomic(&[make_note(&main_name, "main generation body")], backup_tally_snapshot())
            .expect("writer should succeed");
        let main_text = fs::read_to_string(&main_path).unwrap();
        assert!(main_text.contains("# Entries-FNV1a: "), "writer emits the trailer");
        assert_eq!(check_backup_integrity(&main_text), BackupIntegrity::Valid);

        // Corrupt one body byte: the hash no longer verifies.
        let corrupted = main_text.replacen("main generation body", "mXin generation body", 1);
        assert_eq!(check_backup_integrity(&corrupted), BackupIntegrity::Invalid);
        fs::write(&main_path, &corrupted).unwrap();

        // Restore must fall back to the previous generation and say so.
        let result = restore_backup().expect("restore should fall back");
        assert_eq!(result.restored_count, 1, "{result:?}");
        assert!(
            result.message.contains("integrity check"),
            "the message must say the previous backup was used: {}",
            result.message
        );
        let restored = get_notes_dir().join(&prev_name);
        assert!(restored.is_file(), "the previous generation's note is restored");
        let _ = fs::remove_file(&restored);
        assert!(!get_notes_dir().join(&main_name).exists(), "the corrupt entry is not restored");

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&main_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&main_path);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev_path);
            }
        }
    }

    // ---- Revamp3: settings generations (C2) ----

    #[test]
    fn settings_corrupt_main_recovers_from_previous() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let main = settings_path();
        let prev = previous_settings_path();
        let saved_main = fs::read(&main).ok();
        let saved_prev = fs::read(&prev).ok();

        // A valid previous generation (theme light) + a corrupt main.
        let mut previous = AppSettings::default();
        previous.theme = "light".to_string();
        fs::write(&prev, serde_json::to_string_pretty(&previous).unwrap()).unwrap();
        fs::write(&main, "{ not json at all").unwrap();
        let recovered = get_settings().expect("the previous generation must be used");
        assert_eq!(recovered.theme, "light");

        // Both corrupt → the dedicated kind, not silent defaults.
        fs::write(&prev, "also not json").unwrap();
        let err = get_settings().expect_err("both corrupt must error");
        assert_eq!(err.kind(), "corrupt");

        // Missing main → defaults.
        let _ = fs::remove_file(&main);
        let defaults = get_settings().expect("a missing file is defaults");
        assert_eq!(defaults.theme, AppSettings::default().theme);

        // save_settings rotates: after two saves the previous file
        // holds the first save's values.
        let mut first = AppSettings::default();
        first.theme = "light".to_string();
        save_settings(first).unwrap();
        let mut second = AppSettings::default();
        second.theme = "dark".to_string();
        save_settings(second).unwrap();
        let prev_text = fs::read_to_string(&prev).unwrap();
        let prev_settings: AppSettings = serde_json::from_str(&prev_text).unwrap();
        assert_eq!(prev_settings.theme, "light", "rotation keeps the prior generation");

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&main, bytes);
            }
            None => {
                let _ = fs::remove_file(&main);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev);
            }
        }
    }

    // ---- SPEC4 R-7: missing settings.json recovers from previous ----

    #[test]
    fn settings_missing_main_recovers_from_previous() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let main = settings_path();
        let prev = previous_settings_path();
        let saved_main = fs::read(&main).ok();
        let saved_prev = fs::read(&prev).ok();

        // A valid previous generation + NO main at all (the
        // save_settings rotation crash window): the previous settings
        // come back, not factory defaults.
        let mut previous = AppSettings::default();
        previous.theme = "light".to_string();
        fs::write(&prev, serde_json::to_string_pretty(&previous).unwrap()).unwrap();
        let _ = fs::remove_file(&main);
        let recovered = get_settings().expect("the previous generation must be used");
        assert_eq!(recovered.theme, "light");

        // An empty/whitespace main counts as missing too: same
        // recovery, never the corrupt error.
        fs::write(&main, "   \n").unwrap();
        let recovered = get_settings().expect("an empty main must recover from previous");
        assert_eq!(recovered.theme, "light");

        match saved_main {
            Some(bytes) => {
                let _ = fs::write(&main, bytes);
            }
            None => {
                let _ = fs::remove_file(&main);
            }
        }
        match saved_prev {
            Some(bytes) => {
                let _ = fs::write(&prev, bytes);
            }
            None => {
                let _ = fs::remove_file(&prev);
            }
        }
    }

    // ---- SPEC4 R-3/R-4: folder rename carries pins and drafts ----

    #[test]
    fn rename_folder_carries_pins_and_drafts() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let old = unique_name("renpinsrc");
        let new = unique_name("renpindst");
        assert!(create_folder(old.clone()).unwrap());
        let note = create_note("rename pins".to_string(), old.clone())
            .expect("create_note should succeed");
        assert!(toggle_pin(note.file_name.clone(), old.clone(), true).unwrap());
        save_draft(
            note.file_name.clone(),
            old.clone(),
            "parked in old folder".to_string(),
            "base".to_string(),
        )
        .expect("save_draft should succeed");
        assert!(rename_folder(old.clone(), new.clone()).unwrap());
        let notes = get_notes().expect("get_notes should succeed");
        let back = notes
            .iter()
            .find(|n| n.file_name == note.file_name)
            .expect("note should be listed");
        assert_eq!(back.folder, new);
        assert!(back.pinned, "the pin must follow the folder rename");
        let drafts = list_drafts().expect("list_drafts should succeed");
        let draft = drafts
            .iter()
            .find(|d| d.file_name == note.file_name)
            .expect("the draft should be listed");
        assert_eq!(draft.folder, new, "the draft must follow the folder rename");
        assert_eq!(draft.content, "parked in old folder");
        // Cleanup.
        let _ = clear_draft(note.file_name.clone(), new.clone(), String::new());
        let _ = toggle_pin(note.file_name.clone(), new.clone(), false);
        let _ = fs::remove_file(get_notes_dir().join(&new).join(&note.file_name));
        cleanup(&new);
    }

    // ---- SPEC4 R-14: move_notes reports an all-miss batch ----

    #[test]
    fn move_notes_reports_false_when_nothing_matches() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let ghost = format!("{}.md", unique_name("moveghost"));
        let moved = move_notes(vec![ghost], String::new()).expect("move_notes should not error");
        assert!(!moved, "an all-miss batch reports moved=false");
        let moved = move_notes(vec!["not a note.txt".to_string()], String::new())
            .expect("move_notes should not error");
        assert!(!moved, "an invalid name reports moved=false");
    }

    // ---- Revamp3: folders envelope (R14) ----

    #[test]
    fn folders_registry_envelope_and_salvage() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let path = folders_registry_path();
        let saved = fs::read(&path).ok();

        // v1 envelope parses.
        fs::write(&path, "{\"version\":1,\"folders\":[\"Alpha\",\"Beta\"]}").unwrap();
        assert_eq!(read_folders_registry(), vec!["Alpha".to_string(), "Beta".to_string()]);
        // Legacy bare array still parses.
        fs::write(&path, "[\"Gamma\"]").unwrap();
        assert_eq!(read_folders_registry(), vec!["Gamma".to_string()]);
        // A damaged envelope salvages its string entries.
        fs::write(&path, "{\"version\":1,\"folders\":[\"Delta\",42,null]}").unwrap();
        assert_eq!(read_folders_registry(), vec!["Delta".to_string()]);
        // Writes use the envelope.
        write_folders_registry(&["Epsilon".to_string()]).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("\"version\": 1"), "folders must write the v1 envelope: {written}");
        assert!(written.contains("\"folders\""), "{written}");
        assert_eq!(read_folders_registry(), vec!["Epsilon".to_string()]);

        match saved {
            Some(bytes) => {
                let _ = fs::write(&path, bytes);
            }
            None => {
                let _ = fs::remove_file(&path);
            }
        }
    }

    // ---- Revamp3: composite pins (C4) ----

    #[test]
    fn composite_pins_pin_one_folder_copy_only() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let app_dir = get_app_dir();
        let pins_file = app_dir.join("pins.json");
        let saved_pins = fs::read(&pins_file).ok();
        let _ = fs::remove_file(&pins_file);

        let folder = unique_name("pinfolder");
        let bare = format!("{}.md", unique_name("pinme"));
        let notes_dir = get_notes_dir();
        fs::create_dir_all(notes_dir.join(&folder)).unwrap();
        fs::write(notes_dir.join(&bare), "root copy").unwrap();
        fs::write(notes_dir.join(&folder).join(&bare), "folder copy").unwrap();

        // Pin only the folder copy, compositely.
        toggle_pin(bare.clone(), folder.clone(), true).expect("toggle_pin should succeed");
        let notes = collect_notes().expect("collect_notes should succeed");
        let root = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder.is_empty())
            .expect("root copy listed");
        let copy = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder == folder)
            .expect("folder copy listed");
        assert!(!root.pinned, "the root copy is not pinned by a composite pin");
        assert!(copy.pinned, "the folder copy is pinned");

        // A legacy bare pin (v1 file written by hand) pins BOTH copies.
        fs::write(&pins_file, "{\"version\":1,\"pins\":[\"".to_string() + &bare + "\"]}").unwrap();
        let notes = collect_notes().expect("collect_notes should succeed");
        assert!(
            notes.iter().filter(|n| n.file_name == bare).all(|n| n.pinned),
            "a bare legacy pin pins every copy"
        );

        let _ = fs::remove_file(notes_dir.join(&bare));
        cleanup(&folder);
        match saved_pins {
            Some(bytes) => {
                let _ = fs::write(&pins_file, bytes);
            }
            None => {
                let _ = fs::remove_file(&pins_file);
            }
        }
    }

    // ---- Revamp3: draft content-hash guard (C3) + save clears draft ----

    #[test]
    fn draft_clear_is_guarded_by_content_hash() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let name = format!("{}.md", unique_name("guarddraft"));
        save_draft(name.clone(), "Work".to_string(), "newest parked text".to_string(), "base".to_string())
            .expect("save_draft should succeed");
        // A clear carrying a STALE hash (an older save landing late)
        // must keep the draft.
        let cleared = clear_draft(name.clone(), "Work".to_string(), content_hash("older text"))
            .expect("clear_draft should succeed");
        assert!(!cleared, "a stale hash must not clear the draft");
        assert!(
            list_drafts().unwrap().iter().any(|d| d.file_name == name),
            "the draft survives a stale clear"
        );
        // The matching hash clears it.
        let cleared = clear_draft(
            name.clone(),
            "Work".to_string(),
            content_hash("newest parked text"),
        )
        .expect("clear_draft should succeed");
        assert!(cleared, "the matching hash clears the draft");
        assert!(list_drafts().unwrap().iter().all(|d| d.file_name != name));
    }

    #[test]
    fn save_note_clears_the_notes_draft() {
        let _guard = FOLDER_TEST_LOCK.lock().unwrap();
        let note = create_note("draft clearing".to_string(), String::new())
            .expect("create_note should succeed");
        save_draft(
            note.file_name.clone(),
            String::new(),
            "parked".to_string(),
            "base".to_string(),
        )
        .expect("save_draft should succeed");
        assert!(
            list_drafts().unwrap().iter().any(|d| d.file_name == note.file_name),
            "the draft is parked"
        );
        save_note(note.file_name.clone(), "landed".to_string(), None)
            .expect("save_note should succeed");
        assert!(
            list_drafts().unwrap().iter().all(|d| d.file_name != note.file_name),
            "a landed save clears the note's draft itself (C3)"
        );
        let _ = fs::remove_file(get_notes_dir().join(&note.file_name));
    }
}
