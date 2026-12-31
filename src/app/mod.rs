//! Starting Folio and running its window: the frame, the input, the timers
//! and the threads. Screens live in `render`, `editor` and `dialogs`; every
//! change to the data goes through `actions`.

pub mod actions;
pub mod adapter;
pub mod dialogs;
pub mod draw;
pub mod editor;
pub mod motion;
pub mod render;
pub mod state;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1, ID2D1DeviceContext4,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Matrix3x2;

use crate::app::dialogs::{DlgAct, DlgHit, Glass, ToggleKind};
use crate::app::draw::{Draw, color};
use crate::app::editor::EditorCache;
use crate::app::render::{Frame, Hit, Hits};
use crate::app::state::*;
use crate::error::Result;
use crate::model::log::Log;
use crate::model::paths;
use crate::model::theme::{self, Theme};
use crate::store::Store;
use crate::sys::blur::Frost;
use crate::sys::gfx::{Gfx, Surface, SwapChain};
use crate::sys::pure::{DropKind, RecoveryBudget};
use crate::sys::text::Text;
use crate::sys::window::{self, Events, Options, Window};
use crate::sys::{
    assets, clipboard, dialog, drop, gfx, ime, pool, shell, single_instance, spell, timing, watcher,
};
use crate::ui::geom::{Point, Rect};
use crate::ui::icons::IconSet;
use crate::ui::layout::{FocusVisible, Scroll, Slider, SliderKey};

/// A decoded preview picture, ready to draw.
pub struct Picture {
    bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
}

impl Picture {
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn draw(&self, context: &ID2D1DeviceContext4, dest: Rect) {
        let rect = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: dest.left(),
            top: dest.top(),
            right: dest.right(),
            bottom: dest.bottom(),
        };
        // Pictures are nearly always shown smaller than they are; the
        // high-quality filter keeps fine detail and text in them from
        // shimmering into jagged noise.
        unsafe {
            context.DrawBitmap(
                &self.bitmap,
                Some(&rect),
                1.0,
                windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            )
        };
    }
}

/// Load a preview image: a `data:` picture, or a file inside `Notes/`
/// (named relative to the note, or by an absolute local path that
/// really lands there). Remote pictures are never fetched. Anything
/// else is nothing.
pub fn load_preview_image(state: &State, src: &str) -> Option<Picture> {
    let bytes = if let Some(rest) = src.strip_prefix("data:") {
        let (_, encoded) = rest.split_once(',')?;
        // Encoded-size cap before decoding: base64 grows bytes by
        // a third, so a string past the cap scaled cannot decode
        // to a picture Folio would keep.
        if encoded.len() > crate::sys::pure::MAX_ENCODED_IMAGE_BYTES / 3 * 4 + 4 {
            return None;
        }
        let decoded = decode_base64(encoded)?;
        if !crate::sys::pure::encoded_image_within_cap(decoded.len()) {
            return None;
        }
        decoded
    } else if src.contains("://") {
        return None;
    } else {
        let note = state.selected_note()?;
        let decoded = percent_decode(src);
        // A network path (\\server\share, //server/share, and the mixed
        // spellings) is refused before anything touches it: even
        // canonicalising one would make Windows reach out to that
        // server. The verbatim \\?\ form goes with it; a plain
        // drive-absolute path says the same thing.
        let head = decoded.as_bytes();
        if head.len() >= 2 && matches!(head[0], b'/' | b'\\') && matches!(head[1], b'/' | b'\\') {
            return None;
        }
        let folder = DATA_FOLDER.with(|f| f.borrow().clone())?;
        let given = std::path::Path::new(&decoded);
        let path = if given.is_absolute() {
            // An absolute local path (C:\…\Notes\pic.png) is allowed
            // only when its real target, checked below, sits inside
            // Notes — a picture elsewhere on disk stays refused.
            given.to_path_buf()
        } else {
            // Relative: plain names against the note's folder. A colon
            // means drive-relative (C:pic.png) or a stream name, and
            // neither is a plain name.
            if decoded.contains(':')
                || !given.components().all(|part| {
                    matches!(
                        part,
                        std::path::Component::Normal(_)
                            | std::path::Component::CurDir
                            | std::path::Component::ParentDir
                    )
                })
            {
                return None;
            }
            folder.join("Notes").join(&note.folder).join(given)
        };
        let canonical = path.canonicalize().ok()?;
        let notes_root = folder.join("Notes").canonicalize().ok()?;
        if !canonical.starts_with(&notes_root) {
            return None;
        }
        // Encoded-size cap before the read, so a giant file in
        // Notes/ is refused by its metadata, never read whole.
        let size = std::fs::metadata(&canonical).ok()?.len();
        if size > crate::sys::pure::MAX_ENCODED_IMAGE_BYTES as u64 {
            return None;
        }
        let bytes = std::fs::read(&canonical).ok()?;
        if !crate::sys::pure::encoded_image_within_cap(bytes.len()) {
            return None;
        }
        bytes
    };
    // Preview pictures are shown at most a pane wide: decode a
    // thumbnail (longest side capped) instead of the full picture,
    // so a 60-megapixel photo costs a thumbnail, not 240 MB.
    let (width, height, pixels) = crate::sys::image::decode_thumbnail(&bytes)?;
    // The bitmap needs the drawing device; the app hands it over through a
    // thread-local set at frame start, because the preview cache lives
    // inside the draw.
    GFX.with(|gfx| {
        let gfx = gfx.borrow();
        let gfx = gfx.as_ref()?;
        let bitmap = crate::sys::image::bitmap(gfx, &pixels, width, height).ok()?;
        Some(Picture {
            bitmap,
            width,
            height,
        })
    })
}

thread_local! {
    static GFX: std::cell::RefCell<Option<Gfx>> = const { std::cell::RefCell::new(None) };
    static DATA_FOLDER: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Start Folio and run until its window closes. If that fails, the reason
/// goes to the log and to `folio-startup-error.txt` beside the exe, as it
/// does in 1.1.0.
pub fn run() -> Result<()> {
    let exe_folder = paths::program_folder()?;
    // A winget install keeps its data in Documents\\Folio: winget
    // deletes its own folder on uninstall, notes included. Data an
    // older winget copy left beside the exe is copied over first,
    // once only (the marker in the data folder stops later launches
    // resurrecting notes deleted from Documents).
    let folder = paths::data_folder(&exe_folder, shell::documents_dir().as_deref());
    if folder != exe_folder {
        let _ = std::fs::create_dir_all(&folder);
        paths::migrate_data(&exe_folder, &folder);
    }
    let log = Arc::new(Log::open(&folder));
    crate::panic::report_to(log.clone());
    let started = start(&folder, &log);
    if let Err(error) = &started {
        log.error(error);
        let message = format!("error while running Folio application: {error}\n");
        let _ = std::fs::write(folder.join("folio-startup-error.txt"), message);
    }
    started
}

fn start(folder: &Path, log: &Arc<Log>) -> Result<()> {
    // args_os: a file name with unpaired surrogates must not
    // panic the launch the way env::args would.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| folder.to_path_buf());
    // Update relaunch/rollback, before claiming: a new exe that
    // never reached a first frame rolls back after a few launches.
    let updated_launch = args.iter().any(|a| a == crate::model::update::UPDATED_ARG);
    // One Folio per data folder: a second launch from this folder
    // hands its note file to the first; a copy in another folder
    // claims its own mutex and runs beside it.
    // The updated copy spawns while the old one is still closing:
    // wait for its claim to free instead of handing over to a dying
    // window. Bounded, then the normal already-running path.
    let mut claim = single_instance::claim_for_folder(folder);
    if updated_launch {
        for _ in 0..50 {
            if !matches!(claim, single_instance::Claim::AlreadyRunning) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
            claim = single_instance::claim_for_folder(folder);
        }
    }
    let guard = match claim {
        single_instance::Claim::First(guard) => guard,
        single_instance::Claim::AlreadyRunning => {
            if !single_instance::send_to_first_in(folder, &args, &cwd) {
                dialog::message(
                    None,
                    "Folio",
                    &format!(
                        "Folio is already open from this folder, but it did not answer:\n\n{}\n\nBring that Folio to the front, or close it and start Folio again. Nothing was opened.",
                        folder.display()
                    ),
                    true,
                );
            }
            return Ok(());
        }
        single_instance::Claim::Failed(reason) => {
            return Err(crate::error::Error::internal(format!(
                "could not claim the single instance for this folder: {reason}"
            )));
        }
    };
    // Rollback accounting only for the copy that claimed the
    // folder: a second launch handing over to a running Folio is
    // not a failed start and must not bump the attempt count.
    if let Ok(exe) = std::env::current_exe() {
        if crate::model::update::update_launch_attempt(&exe) {
            drop(guard);
            let _ = crate::model::update::relaunch_updated(&exe);
            return Ok(());
        }
    }
    let _guard = guard;
    crate::sys::com::init()?;
    window::sharp_on_every_screen()?;
    let store = Arc::new(Store::open(folder.to_path_buf(), log.clone())?);
    timing::mark("store open");
    let (settings, recovered, settings_corrupt) = match store.load_settings() {
        Ok((settings, recovered)) => (settings, recovered, false),
        Err(_) => (crate::model::settings::Settings::default(), false, true),
    };
    let mut state = State::new(settings);
    state.settings_corrupt = settings_corrupt;
    if settings_corrupt {
        state.banners.push(Banner::Health(vec![
            "Your settings file could not be read, so Folio is using its defaults. The file was left untouched.".to_string(),
        ]));
    } else if recovered {
        state.banners.push(Banner::Health(vec![
            "Your settings were restored from the previous copy.".to_string(),
        ]));
    }
    DATA_FOLDER.with(|f| *f.borrow_mut() = Some(folder.to_path_buf()));
    {
        let mut actions = actions::Actions {
            state: &mut state,
            store: &store,
        };
        actions.refresh();
    }
    timing::mark("notes scanned");
    // Saved sort and scope, now that folders are known.
    adapter::load_view_prefs(&mut state);
    {
        let mut actions = actions::Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
    }
    let problems = store.health();
    if !problems.is_empty() {
        state.banners.push(Banner::Health(problems));
    }
    if let Some(warning) = store.backup_warning() {
        state.banners.push(Banner::Health(vec![warning]));
    }
    for draft in store.drafts() {
        let changed_on_disk = state
            .notes
            .iter()
            .find(|n| n.folder == draft.folder && n.file_name == draft.file_name)
            .is_some_and(|n| n.content_hash != draft.base_hash);
        let title = crate::model::display::title(&draft.content);
        state.banners.push(Banner::Draft {
            folder: draft.folder,
            file_name: draft.file_name,
            title,
            changed_on_disk,
            recovered_orphan: draft.recovered_orphan,
        });
    }
    let options = Options {
        title: "Folio",
        width: 960,
        height: 640,
        min_width: 640,
        min_height: 440,
    };
    let mut app = App::new(log.clone(), folder.to_path_buf(), store, state);
    app.launch_args = args.into_iter().map(|arg| (arg, cwd.clone())).collect();
    match window::run(&options, &mut app) {
        Ok(_code) => {
            // The loop ended without close() exiting first (a
            // GetMessage error, say): flush once more, then end
            // the process here rather than dropping the app, whose
            // pool join waits unboundedly for a worker job. Close
            // means gone, on every path out of the loop.
            app.flush_current();
            std::process::exit(0);
        }
        Err(error) => Err(error),
    }
}

/// What a background job handed back.
enum Done {
    Backup(std::result::Result<String, String>),
    /// The whole toast to show, already worded by the job that ran.
    Export(std::result::Result<String, String>),
    /// Restoring from the backup: its message is a sentence, not a
    /// path, and the note list must be re-read when it lands.
    RestoreBackup(std::result::Result<String, String>),
    /// A folder import: its toast sentence, and the list must be
    /// re-read when it lands, success or failure alike (a failed
    /// import may still have brought some notes in).
    Import(std::result::Result<String, String>),
}

/// A slider being dragged: the act, and the track geometry captured at
/// press time so a zoom change mid-drag does not chase its own layout.
#[derive(Clone)]
struct SliderDrag {
    act: DlgAct,
    track: Rect,
    zoom: f32,
}

/// Which scrollable region a thumb drag belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScrollTarget {
    Dialog,
    Drawer,
    List,
    Menu { submenu: bool },
    Editor,
    Preview,
}

/// A scrollbar thumb being dragged, with the geometry from press time.
#[derive(Clone, Copy)]
struct ScrollDrag {
    target: ScrollTarget,
    viewport: Rect,
    max: f32,
    start_y: f32,
    start_offset: f32,
    zoom: f32,
}

/// The value range of each slider act: zoom, glassiness, editor size.
fn slider_range(act: &DlgAct) -> Option<(f32, f32)> {
    match act {
        DlgAct::SliderZoom => Some((90.0, 150.0)),
        DlgAct::SliderGlass => Some((0.0, 100.0)),
        DlgAct::SliderSize => Some((12.0, 26.0)),
        _ => None,
    }
}

/// The agreed slider geometry: the act rect is the hit rect and the track;
/// the thumb (18 points at zoom 1) travels inside it.
fn slider_for(act: &DlgAct, track: Rect, zoom: f32) -> Option<Slider> {
    let (min, max) = slider_range(act)?;
    Some(Slider {
        track,
        thumb_d: 18.0 * zoom,
        min,
        max,
        step: 1.0,
    })
}

/// A layout `Scroll` for a region reported as viewport + max offset.
fn scroll_from(viewport: Rect, max: f32, offset: f32) -> Scroll {
    Scroll::new(viewport, viewport.height + max.max(0.0), offset)
}

/// Offset after pressing the scrollbar track at `y`: on the thumb it stays,
/// above or below it pages toward the press.
fn track_press_offset(scroll: &Scroll, y: f32, zoom: f32) -> f32 {
    let thumb = scroll.thumb(12.0 * zoom, 30.0 * zoom);
    // Half-open, like every painted rect: the row at the thumb's bottom
    // edge is track, not thumb, and pages.
    if thumb.height <= 0.0 || (y >= thumb.top() && y < thumb.bottom()) {
        scroll.offset
    } else if y < thumb.top() {
        scroll.clamp_offset(scroll.offset - scroll.viewport.height * 0.9)
    } else {
        scroll.clamp_offset(scroll.offset + scroll.viewport.height * 0.9)
    }
}

/// Whether `point` grabs the scrollbar lane at the viewport's right edge.
/// The painted lane is the rightmost `12 * zoom`; the grab extends two
/// points further left (a forgiving target over the content edge) but
/// never past the viewport's right or bottom edge — a press outside the
/// viewport belongs to whatever is painted there (the next pane, or
/// nothing, which closes a menu), not to this scrollbar.
fn in_scroll_lane(viewport: Rect, point: Point, zoom: f32) -> bool {
    point.x >= viewport.right() - 14.0 * zoom
        && point.x < viewport.right()
        && point.y >= viewport.top()
        && point.y < viewport.bottom()
}

/// The hit a press means. The editor and preview panes register their
/// scroll region over the whole body after the area (and, in preview,
/// after the task checkboxes), so the topmost hit over the text is the
/// scroll region, not the area. A press that reached here was not a
/// scrollbar-lane grab (that is tried first), so it is a press on the
/// text itself.
fn press_hit(hit: Option<Hit>) -> Option<Hit> {
    match hit {
        Some(Hit::ScrollEditor) => Some(Hit::EditorArea),
        Some(Hit::ScrollPreview) => Some(Hit::PreviewArea),
        other => other,
    }
}

/// Which window edges a point at (`x`, `y`) in a `w`×`h` window resizes
/// from, as (left, right, top, bottom). Each edge is the same width:
/// the right and bottom tests are `>= size - edge`, matching the left
/// and top `< edge` — with `>` they were one pixel narrower.
fn resize_edges(x: f32, y: f32, w: f32, h: f32, edge: f32) -> (bool, bool, bool, bool) {
    (x < edge, x >= w - edge, y < edge, y >= h - edge)
}

/// Is `point` on the note list's blank space — inside the list but
/// not on its scrollbar lane? Cards, the search field and the
/// folders row carry their own hits above the list's, so reaching
/// here with the list hit already means blank space (below the
/// last card, between cards, or an empty list); only the lane,
/// which shares the list rectangle, must be carved out, and only
/// while the list actually scrolls and the lane is drawn.
fn list_blank_at(point: Point, list: Rect, lane: f32, scrolls: bool) -> bool {
    list.contains(point) && !(scrolls && point.x >= list.right() - lane)
}

/// The editor row under content-space `y`: the row containing it, the
/// first row for a press above the text, the last for a press below it.
/// (Falling back to the last row for both put the caret at the end of
/// the note when clicking the padding above the first line.)
fn editor_row_at(rows: &[(usize, usize, f32, f32)], y: f32) -> Option<(usize, usize, f32, f32)> {
    rows.iter()
        .find(|(_, _, top, height)| y >= *top && y < top + height)
        .or_else(|| {
            if y < rows.first()?.2 {
                rows.first()
            } else {
                rows.last()
            }
        })
        .copied()
}

struct App {
    log: Arc<Log>,
    folder: PathBuf,
    store: Arc<Store>,
    state: State,
    window: Option<Window>,
    gfx: Option<Gfx>,
    chain: Option<SwapChain>,
    surface: Option<Surface>,
    surface_size: crate::sys::PixelSize,
    frost: Option<Frost>,
    text: Option<Text>,
    icons: Option<IconSet>,
    theme: Theme,
    cache: EditorCache,
    layouts: draw::Layouts,
    motion: motion::Motion,
    /// Is the 60 Hz frame timer running for an animation?
    animating: bool,
    /// Is Windows tracking the pointer's exit from the window for us?
    tracking_leave: bool,
    hits: Hits,
    dlg_acts: Vec<DlgHit>,
    frame: Frame,
    mouse: Point,
    mouse_down: bool,
    down_at: Point,
    down_hit: Option<Hit>,
    drag_note: Option<(String, String)>,
    dragging: bool,
    /// The icon's own pixels, decoded once.
    logo_src: Option<(u32, u32, Vec<u8>)>,
    logo_tried: bool,
    /// The icon shrunk to each pixel size on screen, so it is drawn one
    /// picture pixel to one screen pixel: sharp at any scale.
    logos: Vec<(u32, ID2D1Bitmap1)>,
    dragging_slider: Option<SliderDrag>,
    dragging_scroll: Option<ScrollDrag>,
    dlg_focus: Option<usize>,
    /// Focus-visible: the ring shows only after keyboard use, never
    /// after a mouse click (standard Windows behaviour).
    dlg_focus_visible: FocusVisible,
    /// A dialog button pressed and not yet released.
    pending_act: Option<DlgAct>,
    dialog_scroll_view: Option<dialogs::ScrollView>,
    menu_scroll_views: Vec<dialogs::ScrollView>,
    scene_scroll_regions: Vec<render::ScrollRegion>,
    dialog_seen: Option<(u8, usize)>,
    caret_since: Instant,
    /// Last double-click in the editor, for triple-click line select.
    last_double: Option<(Instant, Point)>,
    /// Focus to return to when a dialog closes.
    focus_before_dialog: Option<Focus>,
    /// Last split-sync inputs (note key, editor scroll, revision):
    /// sync only when they change, so manual preview scrolling
    /// in split view is not overridden every tick.
    last_sync: Option<(String, f32, u64)>,
    /// Selection at the last frame, for revealing the card when
    /// selection moves by keyboard or program.
    last_selected: Option<(String, String)>,
    /// The caret's blink phase in the last frame drawn.
    caret_shown: bool,
    /// Does the window have the keyboard? The caret only blinks when so.
    focused: bool,
    /// The first half of a character typed as two UTF-16 halves.
    high_surrogate: Option<u16>,
    /// A frame has been asked for and not drawn yet.
    frame_pending: std::cell::Cell<bool>,
    last_edit: Option<Instant>,
    /// When the current unsaved burst began: autosave fires after
    /// 500 ms idle OR 5 s of continuous typing, whichever first,
    /// so a crash never loses a whole long burst.
    edit_burst_since: Option<Instant>,
    settings_dirty_since: Option<Instant>,
    search_dirty_since: Option<Instant>,
    spell_dirty_since: Option<Instant>,
    spell_ranges: Vec<(usize, usize)>,
    spell_key: String,
    /// The misspelling a suggestions menu was opened on: where and what.
    spell_target: Option<(usize, usize, String)>,
    checker: Option<spell::Spell>,
    ime: ime::Ime,
    /// The caret rect last told to the IME candidate window, so it is
    /// only repositioned when the caret actually moved.
    ime_candidate: Option<Rect>,
    watcher: Option<watcher::Watcher>,
    watch_dirty: Arc<std::sync::atomic::AtomicBool>,
    /// Relative paths the watcher reported since the last
    /// reconcile decision, and whether any burst could not name
    /// its paths (overflow, a stumble): unknown always rescans.
    watch_paths: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    watch_unknown: Arc<std::sync::atomic::AtomicBool>,
    jobs: Vec<Receiver<Done>>,
    /// One worker for backups, exports and restores, kept for the life of
    /// the window so a job never runs on the window's own thread.
    pool: pool::Pool,
    /// The backup being written now, if one is.
    backup_job: Option<Receiver<Done>>,
    /// After a failed backup, none is tried again before this.
    backup_retry_at: Option<Instant>,
    backup_due: Instant,
    launch_args: Vec<(String, PathBuf)>,
    /// Closing has begun: no frame is asked for, drawn, or ticked
    /// after this, so nothing keeps the process alive past the
    /// window. A Cell because `ask_frame` only holds `&self`.
    closing: std::cell::Cell<bool>,
    /// The main-window Tab stop, when keyboard focus is on a control
    /// (the ring hugs exactly this hit's rect).
    tab_current: Option<Hit>,
    /// A dialog just opened (or changed page): give it its
    /// initial keyboard focus on the first frame, when the acts
    /// exist — Cancel on a danger confirm, so a bare Enter can
    /// never delete forever; the first content control otherwise.
    dialog_focus_pending: bool,
    /// Tooltip hover timer and the hit it is timing.
    tooltip_timer: crate::ui::core::TooltipTimer,
    tooltip_hit: Option<Hit>,
    tooltip_shown: bool,
    tooltip_epoch: Instant,
    /// Bounded graphics-device recovery (see `recover_device`).
    recovery: RecoveryBudget,
    /// Monotonic clock for the recovery budget.
    recovery_epoch: Instant,
    /// The device-loss message has been shown for this streak, so
    /// a dead device does not stack message boxes frame by frame.
    device_lost_told: bool,
    /// The first frame has presented (timing mark, once).
    first_frame_done: bool,
    /// The last backup warning shown, so it is said once per
    /// distinct warning, not after every backup.
    shown_backup_warning: Option<String>,
    /// A present failure has been logged for this streak. Logging
    /// every failed frame writes folio.log inside the watched
    /// folder, which wakes the watcher, which rescans and redraws,
    /// which fails and logs again — a self-feeding CPU loop.
    present_error_logged: bool,
    /// When the watcher last caused a rescan, for coalescing a
    /// burst of folder changes into at most one rescan per 250 ms.
    last_reconcile: Option<Instant>,
    /// Trailing-edge watcher debounce: first and latest wake of the
    /// current burst, so a change storm rescans once it goes quiet
    /// (or after a bounded wait), never back-to-back.
    watch_dirty_since: Option<Instant>,
    watch_last_wake: Option<Instant>,
    /// When a failed watcher start may be retried, and whether its
    /// failure was already logged for this streak.
    watcher_retry_at: Option<Instant>,
    watcher_warned: bool,
    /// Last device-recovery attempt from the heartbeat, spacing
    /// retries of a rebuild that failed transiently.
    last_recovery_attempt: Option<Instant>,
    update_rx: Option<Receiver<UpdateMsg>>,
    update_cancel: Arc<std::sync::atomic::AtomicBool>,
    update_progress: Arc<std::sync::Mutex<Option<crate::model::update::UpdateProgress>>>,
    update_manual: bool,
}

enum UpdateMsg {
    Checked(std::result::Result<crate::model::update::Release, String>),
    Installed(std::result::Result<std::path::PathBuf, String>),
}

impl App {
    fn new(log: Arc<Log>, folder: PathBuf, store: Arc<Store>, state: State) -> App {
        let theme = derive_theme(&state.settings);
        App {
            log,
            folder,
            store,
            state,
            window: None,
            gfx: None,
            chain: None,
            surface: None,
            surface_size: crate::sys::PixelSize::default(),
            frost: None,
            text: None,
            icons: None,
            theme,
            cache: EditorCache::default(),
            layouts: HashMap::new(),
            motion: motion::Motion::new(),
            animating: false,
            tracking_leave: false,
            hits: Hits::new(),
            dlg_acts: Vec::new(),
            frame: Frame::default(),
            mouse: Point::new(-100.0, -100.0),
            mouse_down: false,
            down_at: Point::ZERO,
            down_hit: None,
            drag_note: None,
            dragging: false,
            logo_src: None,
            logo_tried: false,
            logos: Vec::new(),
            dragging_slider: None,
            dragging_scroll: None,
            dlg_focus: None,
            dlg_focus_visible: FocusVisible::default(),
            pending_act: None,
            dialog_scroll_view: None,
            menu_scroll_views: Vec::new(),
            scene_scroll_regions: Vec::new(),
            dialog_seen: None,
            caret_since: Instant::now(),
            last_double: None,
            focus_before_dialog: None,
            last_sync: None,
            last_selected: None,
            caret_shown: true,
            focused: true,
            high_surrogate: None,
            frame_pending: std::cell::Cell::new(false),
            last_edit: None,
            edit_burst_since: None,
            settings_dirty_since: None,
            search_dirty_since: None,
            spell_dirty_since: None,
            spell_ranges: Vec::new(),
            spell_key: String::new(),
            spell_target: None,
            checker: None,
            ime: ime::Ime::new(),
            ime_candidate: None,
            watcher: None,
            watch_dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            watch_paths: Arc::new(std::sync::Mutex::new(Vec::new())),
            watch_unknown: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            jobs: Vec::new(),
            pool: pool::Pool::new(1),
            backup_job: None,
            backup_retry_at: None,
            backup_due: Instant::now() + Duration::from_secs(5),
            launch_args: Vec::new(),
            closing: std::cell::Cell::new(false),
            tab_current: None,
            dialog_focus_pending: false,
            tooltip_timer: crate::ui::core::TooltipTimer::default(),
            tooltip_hit: None,
            tooltip_shown: false,
            tooltip_epoch: Instant::now(),
            recovery: RecoveryBudget::new(),
            recovery_epoch: Instant::now(),
            device_lost_told: false,
            first_frame_done: false,
            shown_backup_warning: None,
            present_error_logged: false,
            last_reconcile: None,
            watch_dirty_since: None,
            watch_last_wake: None,
            watcher_retry_at: None,
            watcher_warned: false,
            last_recovery_attempt: None,
            update_rx: None,
            update_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            update_progress: Arc::new(std::sync::Mutex::new(None)),
            update_manual: false,
        }
    }

    fn zoom(&self) -> f32 {
        (self.state.settings.zoom as f32 / 100.0).clamp(0.9, 1.5)
    }

    fn refresh_theme(&mut self) {
        self.theme = derive_theme(&self.state.settings);
        // Run styles carry theme colours; cached preview layouts and
        // labels would keep the old palette's link/muted colours.
        self.cache.block_layouts.clear();
        self.cache.labels.clear();
        self.layouts.clear();
    }

    /// Ask for one frame. Asks that arrive before it is drawn share it, so
    /// a burst of pointer moves draws once, not once per move.
    fn ask_frame(&self) {
        if self.closing.get() {
            return;
        }
        if let Some(window) = self.window {
            if !self.frame_pending.replace(true) {
                window::post(window, window::FRAME);
            }
        }
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.state.toast(text);
        self.ask_frame();
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_since = Some(Instant::now());
        self.refresh_theme();
        self.ask_frame();
    }

    /// Is the caret in the shown half of its blink? Hidden while another
    /// window has the keyboard, as Windows hides its own carets.
    fn caret_phase(&self) -> bool {
        self.focused && self.caret_since.elapsed().as_millis() % 1060 < 530
    }

    fn mark_edited(&mut self) {
        if self.edit_burst_since.is_none() {
            self.edit_burst_since = Some(Instant::now());
        }
        self.last_edit = Some(Instant::now());
        self.cache.last_edit = Some(Instant::now());
        self.spell_dirty_since = Some(Instant::now());
        // The text just changed, so the squiggles describe a revision
        // that no longer exists. Clear them now; the recheck 400 ms
        // later draws the new ones.
        self.spell_ranges.clear();
        self.caret_since = Instant::now();
        if let Some((folder, name)) = &self.state.selected {
            if let Some(session) = self.state.sessions.get_mut(&format!("{folder}\n{name}")) {
                session.touch();
            }
        }
        self.ask_frame();
    }

    /// Open a dialog fresh: its page starts at the top and it
    /// takes a sensible initial keyboard focus on the first
    /// frame, ring visible, so keyboard users can see where they
    /// are without a first Tab to find out.
    fn open_dialog(&mut self, dialog: Dialog) {
        if self.state.dialog.is_none() {
            self.focus_before_dialog = Some(self.state.focus);
        }
        self.dialog_focus_pending = true;
        self.state.dialog = Some(dialog);
        self.state.dialog_scroll = 0.0;
        self.dlg_focus = None;
        self.dlg_focus_visible.mouse();
        self.dialog_scroll_view = None;
    }

    fn close_dialog(&mut self) {
        self.state.dialog = None;
        // Back to where the person was: closing Preferences from
        // the editor must not dump focus on the list, where Delete
        // would trash the note instead of deleting text.
        if let Some(focus) = self.focus_before_dialog.take() {
            self.state.focus = focus;
        }
        self.state.dialog_scroll = 0.0;
        self.dlg_focus = None;
        self.dlg_focus_visible.mouse();
        self.dialog_scroll_view = None;
    }
}

impl App {
    fn start_watcher(&mut self, window: Window) {
        let dirty = self.watch_dirty.clone();
        let paths = self.watch_paths.clone();
        let unknown = self.watch_unknown.clone();
        let wake = window.0.0 as isize;
        match watcher::Watcher::start(&self.folder, move |changed, unnamed| {
            if unnamed {
                unknown.store(true, std::sync::atomic::Ordering::SeqCst);
            } else if let Ok(mut queued) = paths.lock() {
                queued.extend(changed);
                if queued.len() > 4096 {
                    // A storm too large to vouch for path by
                    // path: rescan, and stop growing the queue.
                    queued.clear();
                    unknown.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            } else {
                unknown.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            dirty.store(true, std::sync::atomic::Ordering::SeqCst);
            window::post(
                Window(windows::Win32::Foundation::HWND(
                    wake as *mut core::ffi::c_void,
                )),
                window::WAKE,
            );
        }) {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                self.watcher_retry_at = None;
                if self.watcher_warned {
                    // The watch was down: anything that changed in
                    // the gap is picked up by one rescan. A first
                    // start needs none — the startup scan just ran.
                    self.watch_unknown
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    self.watch_dirty
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                self.watcher_warned = false;
            }
            Err(error) => {
                self.watcher = None;
                self.watcher_retry_at = Some(Instant::now() + Duration::from_secs(10));
                if !self.watcher_warned {
                    self.watcher_warned = true;
                    self.log.error(&error);
                }
            }
        }
    }
}

impl Events for App {
    fn opened(&mut self, window: Window) -> Result<()> {
        let gfx = Gfx::new()?;
        let chain = gfx.swap_chain(window, window::size(window))?;
        let text = Text::new()?;
        let icons = {
            let context = gfx.context2();
            let painter = crate::sys::draw::Painter::new(context);
            IconSet::new(&painter)?
        };
        let frost = Frost::new(gfx.context2())?;
        self.window = Some(window);
        self.chain = Some(chain);
        self.text = Some(text);
        self.icons = Some(icons);
        self.frost = Some(frost);
        GFX.with(|slot| *slot.borrow_mut() = Some(gfx.clone()));
        self.gfx = Some(gfx);
        // Watch the data folder for changes made outside Folio. A
        // failed start is logged and retried from the heartbeat:
        // silently never watching would hide outside edits for the
        // whole session.
        self.start_watcher(window);
        drop::accept_files(window);
        unsafe {
            SetTimer(Some(window.0), 1, 100, None);
        }
        window::show(window);
        // A note file given on the command line opens in Folio.
        let args = std::mem::take(&mut self.launch_args);
        for (arg, cwd) in args {
            self.open_launch_arg(&arg, &cwd);
        }
        self.ask_frame();
        if self.state.settings.update_check {
            self.start_update_check(false);
        }
        Ok(())
    }

    fn message(
        &mut self,
        window: Window,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        // Closing has begun: nothing acts on the dying window any
        // more. A parked WM_SIZE must not start device recovery, a
        // parked WM_KILLFOCUS must not flush again, a late handover
        // must not reopen notes — each of those is work (and CPU)
        // after the person closed Folio. WM_CLOSE still runs, once,
        // because it carries the final flush; close() itself guards
        // against running twice.
        if self.closing.get() && message != WM_CLOSE {
            return Some(LRESULT(0));
        }
        // Pointer and keyboard input can change hover, press or text
        // anywhere, so each asks for one frame (shared by the burst).
        if matches!(
            message,
            WM_MOUSEMOVE
                | WM_MOUSELEAVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_RBUTTONDOWN
                | WM_LBUTTONDBLCLK
                | WM_MOUSEWHEEL
                | WM_CAPTURECHANGED
                | WM_KEYDOWN
                | WM_SYSKEYDOWN
                | WM_CHAR
                | WM_COPYDATA
        ) {
            self.ask_frame();
        }
        match message {
            message if message == drop::DROP_MESSAGE => {
                let dropped = drop::parse(lparam);
                self.handle_drop(dropped);
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_SIZE => {
                let mut lost = false;
                if let (Some(gfx), Some(chain)) = (&self.gfx, &mut self.chain) {
                    if let Err(error) = chain.resize(gfx, window::size(window)) {
                        lost = gfx::is_device_lost(&error) || gfx.is_lost();
                        self.log.error(&error.into());
                    }
                }
                self.surface = None;
                if lost {
                    self.recover_device(window);
                }
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                self.surface = None;
                self.layouts.clear();
                self.cache.lines.clear();
                self.ask_frame();
                None
            }
            WM_PAINT => {
                window::validated(window);
                self.draw_frame(window);
                Some(LRESULT(0))
            }
            // A frame already drawn by `settled` is not drawn again.
            window::FRAME => {
                if self.frame_pending.get() {
                    self.draw_frame(window);
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                if wparam.0 == ANIMATION_TIMER {
                    self.draw_frame(window);
                } else {
                    self.tick(window);
                }
                Some(LRESULT(0))
            }
            window::WAKE => {
                self.tick(window);
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                self.close(window);
                Some(LRESULT(0))
            }
            WM_COPYDATA => {
                if let Some((args, cwd)) = single_instance::parse_copydata(lparam) {
                    for arg in &args {
                        self.open_launch_arg(arg, &cwd);
                    }
                    unsafe {
                        // Only a minimized window is restored: SW_RESTORE
                        // on a maximized one would shrink it back.
                        if IsIconic(window.0).as_bool() {
                            let _ = ShowWindow(window.0, SW_RESTORE);
                        }
                        let _ = SetForegroundWindow(window.0);
                    }
                    self.ask_frame();
                }
                Some(LRESULT(1))
            }
            WM_NCHITTEST => self.hit_test(window, lparam),
            WM_MOUSEMOVE => {
                self.mouse_move(window, lparam);
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                self.mouse = Point::new(-100.0, -100.0);
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                self.mouse_down(window, lparam, false);
                Some(LRESULT(0))
            }
            WM_RBUTTONDOWN => {
                self.mouse_down(window, lparam, true);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                self.mouse_up(window, lparam);
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                self.mouse_down = false;
                self.dragging_slider = None;
                self.dragging_scroll = None;
                self.dragging = false;
                self.drag_note = None;
                self.down_hit = None;
                self.pending_act = None;
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                self.double_click(window, lparam);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                self.wheel(window, wparam, lparam, false);
                Some(LRESULT(0))
            }
            // Nothing in Folio scrolls sideways; a tilt wheel must not
            // scroll up and down instead.
            WM_MOUSEHWHEEL => Some(LRESULT(0)),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Every key that does something is drawn at once, whatever
                // it changed.
                if self.key_down(window, wparam) {
                    self.ask_frame();
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_CHAR => {
                self.char_input(wparam);
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_IME_STARTCOMPOSITION => {
                self.ime.on_start();
                Some(LRESULT(0))
            }
            WM_IME_ENDCOMPOSITION => {
                self.ime.on_end();
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_IME_COMPOSITION => {
                let composition = self.ime.on_composition(window.0, lparam.0 as u32);
                // Finished text goes where typed letters go: the note, or
                // the search, find or dialog field that has the keyboard.
                if let Some(committed) = composition.committed {
                    if self.state.focus == Focus::Editor
                        && self.state.menu.is_none()
                        && self.state.dialog.is_none()
                    {
                        self.insert_text(&committed);
                    } else {
                        for ch in committed.chars() {
                            self.type_char(ch);
                        }
                    }
                }
                self.ask_frame();
                Some(LRESULT(0))
            }
            WM_IME_SETCONTEXT => {
                // Let Windows handle it, minus the composition window:
                // the composition text is drawn inline by the editor.
                let lparam = ime::suppress_composition_window(lparam);
                Some(unsafe { DefWindowProcW(window.0, message, wparam, lparam) })
            }
            WM_SETTINGCHANGE => {
                // "Show animations" may have been switched in Windows.
                crate::ui::anim::refresh();
                self.ask_frame();
                None
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                // Finish the word in place first, so the flush below
                // saves it with everything else instead of the commit
                // arriving after focus (and the save) has gone.
                if message == WM_KILLFOCUS {
                    self.finish_composition(window);
                }
                self.focused = message == WM_SETFOCUS;
                self.caret_since = Instant::now();
                if message == WM_KILLFOCUS {
                    self.flush_current();
                }
                self.ask_frame();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    /// Every message so far is handled: draw once if anything asked for a
    /// frame. An idle window (timer ticks, nothing changing) draws nothing.
    fn settled(&mut self, window: Window) {
        if !self.closing.get() && self.frame_pending.get() {
            self.draw_frame(window);
        }
    }
}

impl App {
    fn open_launch_arg(&mut self, arg: &str, cwd: &Path) {
        let path = if Path::new(arg).is_absolute() {
            PathBuf::from(arg)
        } else {
            cwd.join(arg)
        };
        if let Some((folder, name)) = note_identity(&self.folder, &path) {
            self.state.scope = if folder.is_empty() {
                Scope::All
            } else {
                Scope::Folder(folder.clone())
            };
            self.actions().select(folder.clone(), name.clone(), true);
            self.state.focus = Focus::Editor;
        }
    }

    fn close(&mut self, window: Window) {
        self.close_inner(window, false);
    }

    fn close_inner(&mut self, window: Window, force: bool) {
        if self.closing.get() {
            return;
        }
        // The exe swap itself must never be cut by process exit:
        // it takes a moment, then Folio reopens on the new copy.
        if matches!(
            self.state.update,
            crate::model::update::UpdateStatus::Installing { .. }
        ) {
            self.toast("Installing the update — Folio will reopen in a moment");
            return;
        }
        if !force {
            // Save first, then park whatever is still dirty. Text
            // that could be neither saved nor parked (a full
            // disk fails both) must not vanish with the window:
            // stay open and ask, with the loss named, instead of
            // exiting over a failure banner nobody will see.
            // Nothing is torn down yet, so staying is whole.
            self.actions().flush_current();
            let at_risk = self.actions().park_dirty_sessions();
            if !at_risk.is_empty() {
                let message = if at_risk.len() == 1 {
                    format!(
                        "“{}” could not be saved or parked as a draft, so closing now would lose its unsaved text. Free some space and close again, or close anyway.",
                        at_risk[0]
                    )
                } else {
                    format!(
                        "{} notes could not be saved or parked as drafts, so closing now would lose their unsaved text. Free some space and close again, or close anyway.",
                        at_risk.len()
                    )
                };
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Unsaved Text Would Be Lost".into(),
                    message,
                    danger: true,
                    action: ConfirmAction::CloseUnsaved,
                    input: None,
                }));
                self.ask_frame();
                return;
            }
        }
        self.update_cancel
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.closing.set(true);
        self.frame_pending.set(false);
        // Both timers die first: no heartbeat or animation frame
        // may land while the close flushes, or after the window
        // is gone.
        unsafe {
            let _ = KillTimer(Some(window.0), 1);
            let _ = KillTimer(Some(window.0), ANIMATION_TIMER);
        }
        self.animating = false;
        // Everything typed is saved before the window goes away.
        self.actions().flush_current();
        adapter::save_view_prefs(&mut self.state);
        if !self.state.settings_corrupt {
            let _ = self.store.save_settings(&self.state.settings);
        }
        // A backup already writing on the pool holds the backup
        // lock; waiting for it here would keep the window (and the
        // process) alive for as long as that write takes. Its
        // staged, atomic write is safe to leave to the exit below:
        // it either renamed into place or left a temp the next
        // start sweeps. Only flush here when no backup is in flight.
        if self.backup_job.is_none() {
            let _ = self.store.flush_backup(shell::documents_dir().as_deref());
        }
        if let Some(watcher) = self.watcher.take() {
            // Signal and detach, never join: joining waits on a
            // kernel drain (GetOverlappedResult after CancelIoEx)
            // with no timeout, and a watcher that cannot leave must
            // not keep a closed Folio alive.
            watcher.detach();
        }
        window::destroy(window);
        window::quit(0);
        // Exit outright. Everything the person typed, the settings
        // and (when none was in flight) the backup are already
        // flushed above, and every file write in Folio is staged
        // and renamed atomically, so no torn file can result. What
        // remains after this point in a normal return — joining
        // the pool worker, releasing graphics COM objects, the
        // message loop retrieving WM_QUIT behind parked messages —
        // is exactly the teardown that left a windowless Folio
        // burning CPU in Task Manager after close, twice, on a
        // real machine. Close must mean the process ends, promptly
        // and unconditionally; it must not depend on any of that.
        std::process::exit(0);
    }

    fn flush_current(&mut self) {
        self.actions().flush_current();
    }

    /// Files changed outside Folio: reload the list, keep unsaved text,
    /// adopt disk text where the editor is clean.
    fn reconcile(&mut self) {
        // HashMap both sides: the old nested scan was O(n^2) in the
        // library size on every external change.
        let before: HashMap<(String, String), String> = self
            .state
            .notes
            .iter()
            .map(|n| {
                (
                    (n.folder.clone(), n.file_name.clone()),
                    if n.load_error.is_none() {
                        n.content_hash.clone()
                    } else {
                        String::new()
                    },
                )
            })
            .collect();
        self.actions().refresh();
        let after: HashMap<(&str, &str), &str> = self
            .state
            .notes
            .iter()
            .map(|n| {
                (
                    (n.folder.as_str(), n.file_name.as_str()),
                    n.content_hash.as_str(),
                )
            })
            .collect();
        // Any outside difference — added, removed or edited —
        // makes the backup stale, so mark it for rewrite instead
        // of waiting for the next internal edit.
        let differs = before.len() != after.len()
            || before.iter().any(|((folder, name), hash)| {
                after
                    .get(&(folder.as_str(), name.as_str()))
                    .is_none_or(|now| now != hash)
            });
        if differs {
            self.store.mark_changed();
        }
        let changed: Vec<(String, String)> = before
            .into_iter()
            .filter(|((folder, name), hash)| {
                after
                    .get(&(folder.as_str(), name.as_str()))
                    .is_some_and(|now| *now != hash)
            })
            .map(|((folder, name), _)| (folder, name))
            .collect();
        for (folder, name) in changed {
            let key = format!("{folder}\n{name}");
            let dirty = self.state.sessions.get(&key).is_some_and(|s| s.dirty());
            if !dirty {
                self.actions().adopt_disk_text(&folder, &name);
            } else if self
                .state
                .sessions
                .get(&key)
                .is_some_and(|s| s.save == SaveState::Conflict)
            {
                // The save already reported the conflict and the
                // footer says "Not saved — file changed"; saying
                // it again on every external change would nag.
            } else if let Some(session) = self.state.sessions.get_mut(&key) {
                // Unsaved text plus an outside change: the next
                // save is refused as a conflict, so say it now,
                // in plain words, instead of letting the person
                // find out from a failure banner.
                session.save = SaveState::Conflict;
                let title = crate::model::display::title(&session.saved_text);
                let message = format!(
                    "“{title}” changed on disk while you had unsaved text in it. Your text is kept; Reload from Disk or Overwrite File decides what lands."
                );
                self.toast(message);
            }
        }
    }

    /// The 100 ms heartbeat: autosave, settings, search, spelling, backup,
    /// watcher, toast and the caret blink.
    fn tick(&mut self, window: Window) {
        if self.closing.get() {
            return;
        }
        let now = Instant::now();
        // A device rebuild that failed transiently left the window
        // with no chain/icons: draw_frame can only early-return, so
        // the heartbeat retries recovery (spaced, budget-bounded
        // inside recover_device) instead of wedging blank until
        // restart. After the budget window rolls this also heals.
        if self.window.is_some()
            && (self.gfx.is_none() || self.chain.is_none() || self.icons.is_none())
            && self
                .last_recovery_attempt
                .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(2))
        {
            self.last_recovery_attempt = Some(now);
            self.recover_device(window);
        }
        if self.watcher.is_none()
            && self.window.is_some()
            && self.watcher_retry_at.is_some_and(|at| now >= at)
        {
            self.start_watcher(window);
        }
        let mut redraw = false;
        if let Some(since) = self.last_edit {
            let burst = self
                .edit_burst_since
                .is_some_and(|start| now.duration_since(start) >= Duration::from_secs(5));
            if burst || now.duration_since(since) >= Duration::from_millis(500) {
                self.last_edit = None;
                self.edit_burst_since = None;
                self.actions().flush_current();
                redraw = true;
            }
        }
        if let Some(since) = self.settings_dirty_since {
            if now.duration_since(since) >= Duration::from_millis(400) {
                self.settings_dirty_since = None;
                adapter::save_view_prefs(&mut self.state);
                if self.state.settings_corrupt {
                    self.toast(
                        "Settings are not being saved: the settings file could not be read.",
                    );
                } else if let Err(error) = self.store.save_settings(&self.state.settings) {
                    self.log.error(&error);
                    self.toast("Settings could not be saved.");
                }
            }
        }
        if let Some(since) = self.search_dirty_since {
            if now.duration_since(since) >= Duration::from_millis(120) {
                self.search_dirty_since = None;
                self.state.search_applied = self.state.search.clone();
                self.actions().ensure_selection();
                redraw = true;
            }
        }
        if let Some(since) = self.spell_dirty_since {
            if now.duration_since(since) >= Duration::from_millis(400) {
                self.spell_dirty_since = None;
                self.run_spell();
                redraw = true;
            }
        }
        if self
            .watch_dirty
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            if self.watch_dirty_since.is_none() {
                self.watch_dirty_since = Some(now);
            }
            self.watch_last_wake = Some(now);
        }
        if let (Some(first), Some(last)) = (self.watch_dirty_since, self.watch_last_wake) {
            // Trailing edge: Folio's own writes (log, settings,
            // backup, placement) land in the watched folder too, and
            // a sync client can touch files continuously. Rescan
            // once the burst has been quiet 400 ms, or after 2 s at
            // the latest, and never more often than every 250 ms —
            // a storm must not become back-to-back full rescans on
            // the window thread.
            let quiet = now.duration_since(last) >= Duration::from_millis(400);
            let bounded = now.duration_since(first) >= Duration::from_secs(2);
            let spaced = self
                .last_reconcile
                .is_none_or(|at| now.duration_since(at) >= Duration::from_millis(250));
            if (quiet || bounded) && spaced {
                self.watch_dirty_since = None;
                self.watch_last_wake = None;
                self.last_reconcile = Some(now);
                // Folio's own writes wake the watcher too, and a
                // full rescan reads every note body: only rescan
                // when the burst holds something Folio cannot
                // vouch for as its own (or could not name).
                let unknown = self
                    .watch_unknown
                    .swap(false, std::sync::atomic::Ordering::SeqCst);
                let changed: Vec<PathBuf> = self
                    .watch_paths
                    .lock()
                    .map(|mut queued| std::mem::take(&mut *queued))
                    .unwrap_or_default();
                let absolute: Vec<PathBuf> =
                    changed.iter().map(|rel| self.folder.join(rel)).collect();
                if unknown || self.store.watcher_needs_rescan(&absolute) {
                    self.reconcile();
                    redraw = true;
                }
            }
        }
        if now >= self.backup_due {
            self.backup_due = now + Duration::from_secs(1);
            self.maybe_backup();
        }
        let mut done = Vec::new();
        if let Some(job) = &self.backup_job {
            match job.try_recv() {
                Ok(message) => {
                    self.backup_job = None;
                    done.push(message);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                // The job died without an answer: count it as a failure,
                // and say so once per failure streak, as the Err path
                // below does — a silent retry loop helps nobody.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.backup_job = None;
                    if self.backup_retry_at.is_none() {
                        self.toast("Backup failed — the backup stopped without finishing");
                    }
                    self.backup_retry_at = Some(Instant::now() + Duration::from_secs(60));
                }
            }
        }
        self.jobs.retain(|job| match job.try_recv() {
            Ok(message) => {
                done.push(message);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
        for message in done {
            match message {
                Done::Backup(Ok(_)) => {
                    self.backup_retry_at = None;
                    // A backup that healed or left notes out says
                    // so once per distinct warning.
                    let warning = self.store.backup_warning();
                    if warning.is_some() && warning != self.shown_backup_warning {
                        self.shown_backup_warning = warning.clone();
                        if let Some(warning) = warning {
                            self.toast(warning);
                        }
                    }
                }
                Done::Backup(Err(error)) => {
                    // Said once per failure streak, not once a minute.
                    if self.backup_retry_at.is_none() {
                        self.toast(format!("Backup failed — {error}"));
                    }
                    self.backup_retry_at = Some(Instant::now() + Duration::from_secs(60));
                }
                Done::Export(Ok(message)) => self.toast(message),
                Done::Export(Err(error)) => self.toast(format!("Export failed — {error}")),
                Done::RestoreBackup(Ok(message)) => {
                    self.actions().refresh();
                    self.open_dialog(Dialog::Notice {
                        title: "Restore from Backup".into(),
                        message,
                    });
                }
                Done::RestoreBackup(Err(error)) => self.toast(format!("Restore failed — {error}")),
                Done::Import(Ok(message)) => {
                    self.actions().refresh();
                    self.toast(message);
                }
                Done::Import(Err(error)) => {
                    self.actions().refresh();
                    self.toast(format!("Import failed — {error}"));
                }
            }
            redraw = true;
        }
        if let Some((text, since)) = &self.state.toast {
            let elapsed = since.elapsed().as_millis();
            let toast_ms = toast_ms(text, self.state.toast_action.is_some());
            if elapsed >= toast_ms {
                self.state.toast = None;
                self.state.toast_action = None;
                redraw = true;
            } else if elapsed + TOAST_FADE_MS >= toast_ms {
                // A frame inside the fade window, so the fade-out
                // actually plays instead of vanishing from opaque.
                redraw = true;
            }
        }
        // Split view: the preview follows the editor's top line exactly,
        // by source line.
        if self.state.settings.view_mode == "split" {
            self.sync_preview();
        }
        // Caret blink: a frame only when the caret turns on or off, not
        // every tick, so a still window draws twice a second at most.
        if self.state.focus == Focus::Editor
            && self.state.dialog.is_none()
            && self.state.menu.is_none()
            && self.caret_phase() != self.caret_shown
        {
            redraw = true;
        }
        // A tooltip coming due, and a debounced preview re-parse,
        // each need a frame even when nothing else moves.
        if self.tooltip_hit.is_some() && !self.tooltip_shown {
            redraw = true;
        }
        if self.preview_pending() {
            redraw = true;
        }
        if self.poll_update() {
            redraw = true;
        }
        if redraw {
            self.ask_frame();
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        use crate::model::update::UpdateStatus;
        if self.state.update.busy() {
            return;
        }
        self.update_manual = manual;
        self.state.update = UpdateStatus::Checking;
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(UpdateMsg::Checked(crate::model::update::check_latest()));
        });
        self.ask_frame();
    }

    fn start_update_install(&mut self) {
        use crate::model::update::UpdateStatus;
        // Winget owns this copy: swapping the exe inside its folder
        // would fight winget's own version tracking.
        if crate::model::update::winget_managed() {
            self.toast("Installed with winget — update with: winget upgrade iK4w4.Folio");
            return;
        }
        let Some(release) = self.state.update.release().cloned() else {
            return;
        };
        if self.state.update.busy() {
            return;
        }
        // Flush before the swap: notes/settings are saved by the
        // normal paths, and the restart must not lose a keystroke.
        self.actions().flush_current();
        if !self.state.settings_corrupt {
            let _ = self.store.save_settings(&self.state.settings);
        }
        self.update_cancel
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut slot) = self.update_progress.lock() {
            *slot = None;
        }
        self.state.update = UpdateStatus::Downloading {
            release: release.clone(),
            done: 0,
            total: release.asset.as_ref().map(|a| a.size).unwrap_or(0),
        };
        let cancel = self.update_cancel.clone();
        let progress = self.update_progress.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        std::thread::spawn(move || {
            let result =
                crate::model::update::download_and_install_progress(&release, &mut |phase| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = Some(phase);
                    }
                    !cancel.load(std::sync::atomic::Ordering::SeqCst)
                });
            let _ = tx.send(UpdateMsg::Installed(result));
        });
        self.ask_frame();
    }

    /// Poll the update thread; true when the UI changed.
    fn poll_update(&mut self) -> bool {
        use crate::model::update::{UpdateProgress, UpdateStatus};
        let mut changed = false;
        if let Ok(slot) = self.update_progress.lock() {
            if let Some(phase) = *slot {
                if let Some(release) = self.state.update.release().cloned() {
                    let next = match phase {
                        UpdateProgress::Downloading { done, total } => UpdateStatus::Downloading {
                            release,
                            done,
                            total,
                        },
                        UpdateProgress::Verifying => UpdateStatus::Verifying { release },
                        UpdateProgress::Installing => UpdateStatus::Installing { release },
                    };
                    if next != self.state.update {
                        self.state.update = next;
                        changed = true;
                    }
                }
            }
        }
        let Some(rx) = &self.update_rx else {
            return changed;
        };
        match rx.try_recv() {
            Ok(UpdateMsg::Checked(Ok(release))) => {
                self.update_rx = None;
                if crate::model::update::is_newer(
                    &release.version,
                    crate::model::update::CURRENT_VERSION,
                ) {
                    let version = release.version.clone();
                    self.state.update = UpdateStatus::Available(release);
                    if crate::model::update::update_banner_visible(
                        Some(&version),
                        &self.state.settings.update_dismissed,
                        self.state.settings.update_check,
                        self.update_manual,
                    ) && !self
                        .state
                        .banners
                        .iter()
                        .any(|b| matches!(b, Banner::Update { .. }))
                    {
                        self.state.banners.push(Banner::Update { version });
                    }
                } else {
                    self.state.update = UpdateStatus::UpToDate;
                    if self.update_manual {
                        self.toast("Folio is up to date");
                    }
                }
                changed = true;
            }
            Ok(UpdateMsg::Checked(Err(error))) => {
                self.update_rx = None;
                // Auto-check fails silently (offline is normal);
                // a manual check always answers plainly.
                if self.update_manual {
                    self.state.update = UpdateStatus::Failed(error);
                } else {
                    self.state.update = UpdateStatus::Idle;
                }
                changed = true;
            }
            Ok(UpdateMsg::Installed(Ok(exe))) => {
                self.update_rx = None;
                self.toast("Update installed — reopening Folio");
                self.actions().flush_current();
                if !self.state.settings_corrupt {
                    let _ = self.store.save_settings(&self.state.settings);
                }
                if self.backup_job.is_none() {
                    let _ = self.store.flush_backup(shell::documents_dir().as_deref());
                }
                match crate::model::update::relaunch_updated(&exe) {
                    Ok(()) => std::process::exit(0),
                    Err(error) => {
                        self.state.update = UpdateStatus::Failed(format!(
                            "installed, but reopening failed: {error}. Close and open Folio again"
                        ));
                    }
                }
                changed = true;
            }
            Ok(UpdateMsg::Installed(Err(error))) => {
                self.update_rx = None;
                if let Some(rest) = error.strip_prefix("installed:") {
                    // Installed but unguarded: reopen, never retry
                    // the swap (that would destroy the rollback).
                    self.toast(rest.to_string());
                    self.actions().flush_current();
                    if !self.state.settings_corrupt {
                        let _ = self.store.save_settings(&self.state.settings);
                    }
                    if let Ok(exe) = std::env::current_exe() {
                        if crate::model::update::relaunch_updated(&exe).is_ok() {
                            std::process::exit(0);
                        }
                    }
                    self.state.update = UpdateStatus::Failed(rest.to_string());
                } else if error == "cancelled" {
                    if let Some(release) = self.state.update.release().cloned() {
                        self.state.update = UpdateStatus::Available(release);
                    }
                    self.toast("Update download cancelled");
                } else {
                    self.state.update = UpdateStatus::Failed(error);
                }
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_rx = None;
                if self.state.update.busy() {
                    self.state.update =
                        UpdateStatus::Failed("the update stopped without finishing".into());
                    changed = true;
                }
            }
        }
        changed
    }

    fn maybe_backup(&mut self) {
        // One backup at a time, and a failed one waits a minute rather
        // than retrying (and saying so) every second.
        if self.backup_job.is_some()
            || self.backup_retry_at.is_some_and(|at| Instant::now() < at)
            || !self.store.backup_due()
        {
            return;
        }
        let store = self.store.clone();
        let receiver = self.pool.run(move || {
            let documents = shell::documents_dir();
            Done::Backup(
                store
                    .flush_backup(documents.as_deref())
                    .map(|_| String::new())
                    .map_err(|e| e.to_string()),
            )
        });
        self.backup_job = Some(receiver);
    }

    fn run_spell(&mut self) {
        if !self.state.settings.spell_check || self.state.scope.read_only() {
            self.spell_ranges.clear();
            return;
        }
        let Some(note) = self.state.selected_note().cloned() else {
            return;
        };
        let session = self.state.sessions.get(&note.key());
        // Keyed by the text's revision, not its length: an edit that keeps
        // the length (a letter typed over a selected letter) still rechecks.
        let key = match session {
            Some(session) => format!("{}:r{}", note.key(), session.buffer.revision()),
            None => format!(
                "{}:h{}",
                note.key(),
                crate::model::fnv::fnv1a_hex(note.content.as_bytes())
            ),
        };
        let content = session.map_or_else(|| note.content.clone(), |s| s.buffer.text().to_string());
        // Same revision, already checked — including a clean note,
        // whose empty ranges are the answer, not a reason to recheck.
        if key == self.spell_key {
            return;
        }
        self.spell_key = key;
        if self.checker.is_none() {
            self.checker = spell::Spell::new();
        }
        self.spell_ranges = match &self.checker {
            Some(checker) => checker.check(&content),
            None => Vec::new(),
        };
    }
}

impl App {
    fn actions(&mut self) -> actions::Actions<'_> {
        actions::Actions {
            state: &mut self.state,
            store: &self.store,
        }
    }

    /// Is a debounced preview re-parse waiting? The tick keeps
    /// frames coming until it lands.
    fn preview_pending(&self) -> bool {
        if self.state.settings.view_mode == "edit" {
            return false;
        }
        let Some(preview) = &self.cache.preview else {
            return false;
        };
        let revision = self.cache.text_revision.unwrap_or(0);
        preview.revision != revision && revision != 0
    }

    /// One frame: the scene into the backdrop picture, then the picture and
    /// everything frosted over it onto the window.
    fn draw_frame(&mut self, window: Window) {
        self.frame_pending.set(false);
        if self.closing.get() {
            return;
        }
        // A minimized window draws nothing: presenting to it can
        // fail as device-lost, and the recovery path asking for
        // another frame would spin unthrottled while hidden.
        if unsafe { IsIconic(window.0) }.as_bool() {
            if self.animating {
                self.animating = false;
                unsafe {
                    let _ = KillTimer(Some(window.0), ANIMATION_TIMER);
                }
            }
            return;
        }
        self.motion.begin();
        self.draw_scene_and_overlays(window);
        self.motion.end();
        self.keep_animating(window);
    }

    fn draw_scene_and_overlays(&mut self, window: Window) {
        // The real icon, decoded once.
        if !self.logo_tried {
            self.logo_tried = true;
            // The icon already inside the exe (its largest frame),
            // decoded scaled: no second copy of the picture is
            // carried in the binary for the title bar and About.
            self.logo_src = crate::sys::image::app_icon(256);
        }
        // A dialog opened outside this file (a notice from actions) or a
        // Preferences page change starts at the top with fresh focus.
        let dialog_key = match &self.state.dialog {
            None => None,
            Some(Dialog::Preferences { page }) => Some((0, *page)),
            Some(Dialog::About) => Some((1, 0)),
            Some(Dialog::Shortcuts) => Some((2, 0)),
            Some(Dialog::QuickSwitcher { .. }) => Some((3, 0)),
            Some(Dialog::Confirm(_)) => Some((4, 0)),
            Some(Dialog::Notice { .. }) => Some((5, 0)),
            Some(Dialog::Versions { .. }) => Some((6, 0)),
            Some(Dialog::FolderForm { .. }) => Some((7, 0)),
        };
        if self.state.dialog.is_some() {
            // A notice can arrive from a background job while a menu
            // is open; the dialog is modal, so the menu goes.
            self.state.menu = None;
        }
        if dialog_key != self.dialog_seen {
            self.dialog_seen = dialog_key;
            self.state.dialog_scroll = 0.0;
            self.dlg_focus = None;
            self.dlg_focus_visible.mouse();
            self.dialog_scroll_view = None;
        }
        // A note switch settles before the first frame is presented:
        // spell ranges belong to the new note (never the previous
        // note's, painted at the same byte places), and the selected
        // card is already revealed. Doing either after present made
        // the switch rearrange itself in a second frame.
        if self.state.selected != self.last_selected {
            self.last_selected = self.state.selected.clone();
            self.spell_ranges.clear();
            self.run_spell();
            if let Some(region) = self.scene_scroll_regions.iter().find(|r| !r.drawer)
                && let Some((folder, name)) = self.state.selected.clone()
            {
                let visible = actions::visible_indices(&self.state);
                let pool = self.state.pool();
                if let Some(pos) = visible
                    .iter()
                    .position(|&i| pool[i].folder == folder && pool[i].file_name == name)
                {
                    let zoom = self.zoom();
                    let card_h = 84.0 * zoom;
                    let step = card_h + 8.0 * zoom;
                    let top = pos as f32 * step;
                    let view_h = region.viewport.height;
                    if top < self.state.list_scroll {
                        self.state.list_scroll = top;
                    } else if top + card_h > self.state.list_scroll + view_h {
                        self.state.list_scroll = top + card_h - view_h;
                    }
                    self.state.list_scroll = self.state.list_scroll.clamp(0.0, region.max.max(0.0));
                }
            }
        }
        let zoom = self.zoom();
        // One-shot transitions, solved before any drawing borrows the
        // motion table: the dialog and menu arriving, the toast sliding in.
        let ease = crate::ui::anim::Ease::OutCubic;
        let dialog_appear = match dialog_key {
            Some(key) => self.motion.enter(
                motion::key_of("dialog", 0u8),
                motion::key_of("dialog-kind", key.0),
                motion::dur::DIALOG,
                0.0,
                ease,
            ),
            None => 1.0,
        };
        let menu_appear = match &self.state.menu {
            Some(menu) => self.motion.enter(
                motion::key_of("menu", 0u8),
                motion::key_of(
                    &format!("{:?}", menu.kind),
                    (menu.x.round() as i32, menu.y.round() as i32),
                ),
                motion::dur::MENU,
                0.0,
                ease,
            ),
            None => 1.0,
        };
        let toast_appear = match &self.state.toast {
            Some((text, since)) => self.motion.enter(
                motion::key_of("toast", 0u8),
                motion::key_of("toast-text", (text, since)),
                motion::dur::TOAST,
                0.0,
                crate::ui::anim::Ease::OutBack,
            ),
            None => 1.0,
        };
        let pixels = window::size(window);
        if pixels.width == 0 || pixels.height == 0 {
            return;
        }
        // The swap chain follows the client area every frame, not
        // only on WM_SIZE: a resize message can be parked, dropped
        // or never sent (reopening maximized sent it before the
        // owner was listening), and a stale chain draws cropped
        // into the top-left with black everywhere else. Layout and
        // the scene surface already read the live size; the chain
        // now reconciles the same way, so the whole class of
        // missed-resize bugs heals on the next frame.
        let mut lost = false;
        if let (Some(gfx), Some(chain)) = (&self.gfx, &mut self.chain)
            && chain.size() != pixels
        {
            if let Err(error) = chain.resize(gfx, pixels) {
                lost = gfx::is_device_lost(&error) || gfx.is_lost();
                self.log.error(&error.into());
            }
            self.surface = None;
        }
        if lost {
            self.recover_device(window);
            return;
        }
        let (Some(gfx), Some(chain), Some(text), Some(icons)) =
            (&self.gfx, &self.chain, &self.text, &mut self.icons)
        else {
            return;
        };
        if self.surface.is_none() || self.surface_size != pixels {
            match gfx.surface(pixels) {
                Ok(surface) => {
                    self.surface = Some(surface);
                    self.surface_size = pixels;
                }
                Err(error) => {
                    let lost = gfx::is_device_lost(&error) || gfx.is_lost();
                    self.log.error(&error.into());
                    if lost {
                        self.recover_device(window);
                    }
                    return;
                }
            }
        }
        let dpi = window::dpi(window) as f32;
        let k = dpi / 96.0;
        // The icon at the exact pixel sizes this frame shows it: the title
        // bar's and the About dialog's.
        let wanted = [
            crate::app::render::logo_pixels(zoom, k),
            (64.0 * zoom * k).round() as u32,
        ];
        self.logos.retain(|(side, _)| wanted.contains(side));
        if let Some((width, height, pixels)) = &self.logo_src {
            for side in wanted {
                if side == 0 || self.logos.iter().any(|(s, _)| *s == side) {
                    continue;
                }
                let small = crate::ui::pixels::shrink(pixels, *width, *height, side, side);
                if small.is_empty() {
                    continue;
                }
                let (w, h) = (side.min(*width), side.min(*height));
                if let Ok(bitmap) = crate::sys::image::bitmap(gfx, &small, w, h) {
                    self.logos.push((side, bitmap));
                }
            }
        }
        let points = Point::new(pixels.width as f32 / k, pixels.height as f32 / k);
        self.frame =
            render::frame_layout(Rect::new(0.0, 0.0, points.x, points.y), &self.state, zoom);
        let caret_on = self.focused && self.caret_since.elapsed().as_millis() % 1060 < 530;
        self.caret_shown = caret_on;
        // The IME composition, drawn inline while it lasts, in
        // whichever field has the keyboard: editor, find, or replace.
        let composition = (self.ime.is_composing()
            && matches!(
                self.state.focus,
                Focus::Editor | Focus::Find | Focus::Replace
            ))
        .then(|| (self.ime.text().to_string(), self.ime.cursor()));
        let mut scene_regions: Vec<render::ScrollRegion> = Vec::new();
        let mut menu_views: Vec<dialogs::ScrollView> = Vec::new();
        let mut dialog_view: Option<dialogs::ScrollView> = None;
        let theme = self.theme;
        let mut hits = Hits::new();
        let mut dlg_acts: Vec<DlgHit> = Vec::new();
        // Scene.
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let drawn = surface.draw(gfx, |context| {
            unsafe {
                context.SetTransform(&Matrix3x2::scale(k, k));
            }
            let mut draw = Draw {
                painter: crate::sys::draw::Painter::new(context),
                text,
                icons,
                theme: &theme,
                zoom,
                bold_ui: self.state.settings.ui_bold,
                mouse: self.mouse,
                mouse_down: self.mouse_down,
                clicked: false,
                layouts: &mut self.layouts,
                motion: &mut self.motion,
                logos: &self.logos,
                pixel: k,
                caret_on,
            };
            scene_regions = render::draw_scene(
                &mut draw,
                &self.state,
                &self.frame,
                &mut hits,
                window::is_maximized(window),
            );
            editor::draw_editor(
                &mut draw,
                &self.state,
                self.frame.editor_column,
                &mut hits.0,
                &mut self.cache,
                caret_on,
                &self.spell_ranges,
                composition
                    .as_ref()
                    .map(|(text, cursor)| (text.as_str(), *cursor)),
            );
        });
        if let Err(error) = drawn {
            let lost = gfx::is_device_lost(&error) || gfx.is_lost();
            self.log.error(&error.into());
            if lost {
                self.recover_device(window);
            }
            return;
        }
        // Frosted overlays over the scene picture. The backdrop
        // pass runs only when something frosted is actually over
        // the scene (a menu or a dialog); a plain frame skips it.
        if self.state.menu.is_some() || self.state.dialog.is_some() {
            if let Some(frost) = &mut self.frost {
                let _ = frost.set_backdrop_scaled(
                    surface.bitmap(),
                    self.state.settings.glassiness as f32,
                    k,
                );
            }
        }
        let backdrop = surface.bitmap().clone();
        let presented = chain.draw(gfx, window::dpi(window), |context| {
            unsafe {
                context.SetDpi(96.0, 96.0);
                context.SetTransform(&Matrix3x2::scale(k, k));
                let dest = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: points.x,
                    bottom: points.y,
                };
                context.DrawBitmap(
                    &backdrop,
                    Some(&dest),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
            let mut draw = Draw {
                painter: crate::sys::draw::Painter::new(context),
                text,
                icons,
                theme: &theme,
                zoom,
                bold_ui: self.state.settings.ui_bold,
                mouse: self.mouse,
                mouse_down: self.mouse_down,
                clicked: false,
                layouts: &mut self.layouts,
                motion: &mut self.motion,
                logos: &self.logos,
                pixel: k,
                caret_on,
            };
            let mut glass = Glass {
                frost: self.frost.as_mut(),
            };
            let window_rect = Rect::new(0.0, 0.0, points.x, points.y);
            if let Some(menu) = self.state.menu.clone() {
                // One call draws the menu and its submenu, and reports
                // both scroll regions.
                menu_views = dialogs::draw_menu(
                    &mut draw,
                    &menu,
                    window_rect,
                    &mut glass,
                    &mut hits.0,
                    menu_appear,
                );
            }
            let notes_folder = self.folder.join("Notes");
            dialog_view = dialogs::draw_dialog(
                &mut draw,
                &self.state,
                &notes_folder,
                window_rect,
                &mut glass,
                &mut hits.0,
                &mut dlg_acts,
                self.dlg_focus
                    .filter(|_| self.dlg_focus_visible.is_visible()),
                dialog_appear,
            );
            draw_toast(&mut draw, &self.state, points, toast_appear, &mut hits.0);
            draw_tab_ring(
                &mut draw,
                &hits,
                self.tab_current.as_ref(),
                self.state.selected.as_ref(),
                self.state.dialog.is_some() || self.state.menu.is_some(),
            );
            let (hit, shown) = draw_tooltip(
                &mut draw,
                &hits,
                points,
                &self.state,
                self.mouse,
                self.mouse_down,
                self.tab_current.as_ref(),
                &mut self.tooltip_timer,
                self.tooltip_epoch,
            );
            self.tooltip_hit = hit;
            self.tooltip_shown = shown;
            draw_drag_ghost(
                &mut draw,
                &self.state,
                points,
                self.mouse,
                self.dragging,
                &self.drag_note,
            );
        });
        match presented.and_then(|()| chain.present()) {
            Ok(()) => {
                // A clean present: the device is healthy, so the
                // recovery budget starts over.
                self.recovery.recovered();
                self.device_lost_told = false;
                self.present_error_logged = false;
                if !self.first_frame_done {
                    self.first_frame_done = true;
                    timing::mark("first frame");
                    crate::model::update::confirm_update_started();
                }
            }
            Err(error) => {
                let lost = gfx::is_device_lost(&error) || gfx.is_lost();
                if !self.present_error_logged {
                    self.present_error_logged = true;
                    self.log.error(&error.into());
                }
                if lost {
                    self.recover_device(window);
                }
            }
        }
        self.hits = hits;
        self.dlg_acts = dlg_acts;
        if self.dialog_focus_pending {
            self.dialog_focus_pending = false;
            if let Some(dialog) = &self.state.dialog {
                self.dlg_focus = initial_dialog_focus(&self.dlg_acts, dialog);
                if self.dlg_focus.is_some() {
                    // Visible from the start, danger Cancel above
                    // all: focus the user cannot see is a trap.
                    self.dlg_focus_visible.keyboard();
                }
            }
        }
        self.scene_scroll_regions = scene_regions;
        self.menu_scroll_views = menu_views;
        self.dialog_scroll_view = dialog_view;
        // Keep every offset inside the range its painter just reported.
        if let Some(view) = &self.dialog_scroll_view {
            self.state.dialog_scroll = self.state.dialog_scroll.clamp(0.0, view.max.max(0.0));
        }
        for region in &self.scene_scroll_regions {
            let max = region.max.max(0.0);
            if region.drawer {
                self.state.drawer_scroll = self.state.drawer_scroll.clamp(0.0, max);
            } else {
                self.state.list_scroll = self.state.list_scroll.clamp(0.0, max);
            }
        }
        // Session scroll offsets stay inside their content.
        if let Some(session) = self.state.session() {
            let editor_max = (self.cache.editor_total - self.cache.text_rect.height).max(0.0);
            if self.cache.editor_total > 0.0 {
                session.editor_scroll = session.editor_scroll.clamp(0.0, editor_max);
            }
            let preview_max = (self.cache.preview_total - self.cache.preview_rect.height).max(0.0);
            session.preview_scroll = session.preview_scroll.clamp(0.0, preview_max);
        }
        if let Some(menu) = &mut self.state.menu {
            for view in &self.menu_scroll_views {
                let max = view.max.max(0.0);
                if view.submenu {
                    if let Some(submenu) = &mut menu.submenu {
                        submenu.scroll = submenu.scroll.clamp(0.0, max);
                    }
                } else {
                    menu.scroll = menu.scroll.clamp(0.0, max);
                }
            }
        }
        // While composing, keep the IME candidate window beside the
        // caret the editor just painted (points to client pixels).
        if self.ime.is_composing() && self.state.focus == Focus::Editor {
            if let Some(rect) = self.cache.caret_rect {
                if self.ime_candidate != Some(rect) {
                    self.ime_candidate = Some(rect);
                    ime::set_candidate_window(
                        window.0,
                        (rect.left() * k).round() as i32,
                        (rect.top() * k).round() as i32,
                        (rect.width * k).round() as i32,
                        (rect.height * k).round() as i32,
                    );
                }
            }
        } else {
            self.ime_candidate = None;
        }
    }

    /// While anything moves, a 60 Hz timer keeps frames coming; once all
    /// of it rests the timer stops and the window draws only on change.
    fn keep_animating(&mut self, window: Window) {
        let moving = self.motion.moving();
        if moving == self.animating {
            return;
        }
        self.animating = moving;
        unsafe {
            if moving {
                SetTimer(Some(window.0), ANIMATION_TIMER, 15, None);
            } else {
                let _ = KillTimer(Some(window.0), ANIMATION_TIMER);
            }
        }
    }
}

/// Is `hit` a button that acts when released over it? Cards, text areas,
/// the search field and menu items answer the press itself.
fn acts_on_release(hit: &Hit) -> bool {
    !matches!(
        hit,
        Hit::NoteCard(..)
            | Hit::EditorArea
            | Hit::PreviewArea
            | Hit::SearchField
            | Hit::FindField
            | Hit::ReplaceField
            | Hit::MenuItem(_)
            | Hit::MenuSubItem(_)
            | Hit::ScrollList
            | Hit::ScrollEditor
            | Hit::ScrollPreview
            | Hit::TitleDrag
    )
}

/// The timer that drives animation frames; the 100 ms housekeeping timer
/// is id 1.
const ANIMATION_TIMER: usize = 2;

/// Sent once the pointer leaves the window, after `TrackMouseEvent`.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// How long a toast stays, scaled to its words: a short "Saved"
/// needs a glance, a long failure sentence needs reading time
/// (about 55 ms a character past the first beat, capped so a
/// pathological error cannot squat). A toast with an Undo button
/// stays at least long enough to reach it.
fn toast_ms(text: &str, has_action: bool) -> u128 {
    let reading = 1200 + 55 * text.chars().count() as u128;
    let floor = if has_action { 6000 } else { 2600 };
    reading.clamp(floor, 12000)
}
const TOAST_FADE_MS: u128 = 320;

fn draw_toast(
    draw: &mut Draw,
    state: &State,
    points: Point,
    appear: f32,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let Some((text, since)) = &state.toast else {
        return;
    };
    let t = draw.theme;
    let elapsed = since.elapsed().as_millis();
    let toast_ms = toast_ms(text, state.toast_action.is_some());
    let leave = if elapsed + TOAST_FADE_MS >= toast_ms {
        draw.motion.hold();
        (toast_ms.saturating_sub(elapsed)) as f32 / TOAST_FADE_MS as f32
    } else {
        1.0
    };
    let opacity = appear.clamp(0.0, 1.0) * leave.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    let font = draw.font_weight(12.0, crate::sys::text::Weight::Semibold);
    let icon_side = draw.z(16.0);
    // 16 padding, icon, 10 gap, text, 16 padding: the same clear
    // space at both ends of the pill. The text budget is what is
    // left after the icon, padding, Undo and a window margin, so
    // the pill never outgrows a small window at high zoom.
    let undo_w = if state.toast_action.is_some() {
        draw.measure(
            "Undo",
            draw.font_weight(12.0, crate::sys::text::Weight::Semibold),
        ) + draw.z(28.0)
    } else {
        0.0
    };
    let chrome = icon_side + draw.z(10.0) + draw.z(32.0) + undo_w;
    let text_w = draw
        .measure(text, font)
        .min((points.x - draw.z(24.0) - chrome).max(0.0))
        .max(0.0);
    let width = (text_w + chrome).min((points.x - draw.z(24.0)).max(0.0));
    // A long message in a small window wraps instead of clipping
    // mid-word: the pill grows upward, capped at a third of the
    // window so it never covers the note.
    let text_h = draw.measure_paragraph(text, font, text_w.max(1.0));
    let height = (text_h + draw.z(20.0))
        .max(draw.z(40.0))
        .min((points.y / 3.0).max(draw.z(40.0)));
    let rise = (1.0 - appear) * draw.z(18.0);
    let rect = Rect::new(
        (points.x - width) / 2.0,
        points.y - draw.z(24.0) - height + rise,
        width,
        height,
    );
    draw.painter.push_opacity(opacity);
    let mut style = crate::ui::paint::Style::dialog(
        color(t.glass_strong),
        color(t.glass_border),
        color(t.glass_highlight),
        color(t.shadow),
    )
    .scaled(draw.zoom);
    style.radius = (rect.height / 2.0).min(draw.z(20.0));
    draw.surface(rect, &style);
    let failed = text.contains("failed") || text.contains("Could not") || text.contains("Couldn");
    let (icon, tint) = if failed {
        (crate::ui::icons::Icon::AlertTriangle, t.danger)
    } else {
        (crate::ui::icons::Icon::CheckCircle2, t.ok)
    };
    draw.icon(
        icon,
        Rect::new(
            rect.left() + draw.z(16.0),
            rect.top() + (rect.height - icon_side) / 2.0,
            icon_side,
            icon_side,
        ),
        tint,
    );
    draw.paragraph_mid(
        Rect::new(
            rect.left() + draw.z(16.0) + icon_side + draw.z(10.0),
            rect.top() + draw.z(10.0),
            text_w,
            (rect.height - draw.z(20.0)).max(0.0),
        ),
        text,
        font,
        t.text,
    );
    if state.toast_action.is_some() {
        let undo = Rect::new(
            rect.right() - draw.z(8.0) - undo_w,
            rect.top() + (rect.height - draw.z(28.0)) / 2.0,
            undo_w,
            draw.z(28.0),
        );
        let _ = draw.button(undo, "Undo", draw::ButtonKind::Ghost, true);
        hits.push((undo, Hit::ToastUndo));
    }
    draw.painter.pop_layer();
}

fn draw_drag_ghost(
    draw: &mut Draw,
    state: &State,
    points: Point,
    mouse: Point,
    dragging: bool,
    drag_note: &Option<(String, String)>,
) {
    if !dragging {
        return;
    }
    let Some((folder, name)) = drag_note else {
        return;
    };
    let title = state
        .notes
        .iter()
        .find(|n| &n.folder == folder && &n.file_name == name)
        .map(|n| crate::model::display::title(&n.content))
        .unwrap_or_default();
    let t = draw.theme;
    // Beside the pointer, but never off the window: dragging a note to
    // a folder at the right or bottom edge used to clip the ghost.
    let margin = draw.z(8.0);
    let window = Rect::new(
        margin,
        margin,
        (points.x - margin * 2.0).max(0.0),
        (points.y - margin * 2.0).max(0.0),
    );
    let rect = Rect::new(
        mouse.x + draw.z(14.0),
        mouse.y + draw.z(10.0),
        draw.z(200.0),
        draw.z(34.0),
    )
    .clamped_inside(window);
    draw.surface(
        rect,
        &crate::ui::paint::Style::card_raised(
            color(t.glass_strong),
            color(t.glass_border),
            color(t.glass_highlight),
            color(t.shadow),
        )
        .scaled(draw.zoom),
    );
    draw.label(
        Rect::new(
            rect.left() + draw.z(12.0),
            rect.top(),
            rect.width - draw.z(24.0),
            rect.height,
        ),
        &title,
        draw.font(12.0),
        t.text,
    );
}

impl App {
    fn point(&self, window: Window, lparam: LPARAM) -> Point {
        let x = (lparam.0 & 0xffff) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
        let k = window::dpi(window) as f32 / 96.0;
        Point::new(x / k, y / k)
    }

    fn hit_test(&mut self, window: Window, lparam: LPARAM) -> Option<LRESULT> {
        // Screen coordinates to client points.
        let mut point = windows::Win32::Foundation::POINT {
            x: (lparam.0 & 0xffff) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
        };
        unsafe {
            let _ = ScreenToClient(window.0, &mut point);
        }
        let k = window::dpi(window) as f32 / 96.0;
        let p = Point::new(point.x as f32 / k, point.y as f32 / k);
        let size = window::size(window);
        let w = size.width as f32 / k;
        let h = size.height as f32 / k;
        let edge = 6.0;
        let maximized = window::is_maximized(window);
        // Caption buttons win over the resize edges: the close
        // button meets the window's top-right corner, and a flick
        // into that corner must close, not start a resize. The
        // 6-point edge zones used to steal exactly that corner.
        if p.y < render::TITLE_H * self.zoom()
            && matches!(
                self.hits.at(p),
                Some(Hit::Close) | Some(Hit::Maximize) | Some(Hit::Minimize)
            )
        {
            return Some(LRESULT(HTCLIENT as isize));
        }
        if !maximized {
            let (left, right, top, bottom) = resize_edges(p.x, p.y, w, h, edge);
            let code = match (left, right, top, bottom) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => 0,
            };
            if code != 0 {
                return Some(LRESULT(code as isize));
            }
        }
        if p.y < render::TITLE_H * self.zoom() {
            match self.hits.at(p) {
                Some(Hit::TitleDrag) | None => return Some(LRESULT(HTCAPTION as isize)),
                _ => {}
            }
        }
        Some(LRESULT(HTCLIENT as isize))
    }

    /// Current offset of a scroll region.
    fn scroll_offset(&self, target: ScrollTarget) -> f32 {
        match target {
            ScrollTarget::Dialog => self.state.dialog_scroll,
            ScrollTarget::Drawer => self.state.drawer_scroll,
            ScrollTarget::List => self.state.list_scroll,
            ScrollTarget::Menu { submenu } => self.state.menu.as_ref().map_or(0.0, |menu| {
                if submenu {
                    menu.submenu.as_ref().map_or(0.0, |sub| sub.scroll)
                } else {
                    menu.scroll
                }
            }),
            ScrollTarget::Editor => self.cache.scroll,
            ScrollTarget::Preview => self
                .state
                .selected_note()
                .and_then(|note| self.state.sessions.get(&note.key()))
                .map_or(0.0, |s| s.preview_scroll),
        }
    }

    fn set_scroll_offset(&mut self, target: ScrollTarget, offset: f32) {
        let offset = offset.max(0.0);
        match target {
            ScrollTarget::Dialog => self.state.dialog_scroll = offset,
            ScrollTarget::Drawer => self.state.drawer_scroll = offset,
            ScrollTarget::List => self.state.list_scroll = offset,
            ScrollTarget::Menu { submenu } => {
                if let Some(menu) = &mut self.state.menu {
                    if submenu {
                        if let Some(sub) = &mut menu.submenu {
                            sub.scroll = offset;
                        }
                    } else {
                        menu.scroll = offset;
                    }
                }
            }
            ScrollTarget::Editor => {
                if let Some(session) = self.state.session() {
                    session.editor_scroll = offset;
                }
            }
            ScrollTarget::Preview => {
                if let Some(session) = self.state.session() {
                    session.preview_scroll = offset;
                }
            }
        }
    }

    /// Start a scrollbar drag when `point` grabs the lane of a region that
    /// actually scrolls. A press on the track pages first, then drags.
    fn begin_scroll_drag(
        &mut self,
        target: ScrollTarget,
        viewport: Rect,
        max: f32,
        point: Point,
    ) -> bool {
        let zoom = self.zoom();
        if max <= 0.5 || !in_scroll_lane(viewport, point, zoom) {
            return false;
        }
        let scroll = scroll_from(viewport, max, self.scroll_offset(target));
        let start_offset = track_press_offset(&scroll, point.y, zoom);
        self.set_scroll_offset(target, start_offset);
        self.dragging_scroll = Some(ScrollDrag {
            target,
            viewport,
            max,
            start_y: point.y,
            start_offset,
            zoom,
        });
        true
    }

    /// Try the stored regions of one layer, topmost first.
    fn try_scroll_drag(&mut self, point: Point) -> bool {
        if self.state.menu.is_some() {
            // Submenu first: it paints over the parent menu.
            let views: Vec<(Rect, f32, bool)> = self
                .menu_scroll_views
                .iter()
                .map(|v| (v.viewport, v.max, v.submenu))
                .collect();
            for (viewport, max, submenu) in views.into_iter().rev() {
                if self.begin_scroll_drag(ScrollTarget::Menu { submenu }, viewport, max, point) {
                    return true;
                }
            }
            return false;
        }
        if self.state.dialog.is_some() {
            if let Some(view) = &self.dialog_scroll_view {
                let (viewport, max) = (view.viewport, view.max);
                return self.begin_scroll_drag(ScrollTarget::Dialog, viewport, max, point);
            }
            return false;
        }
        let regions: Vec<(Rect, f32, bool)> = self
            .scene_scroll_regions
            .iter()
            .map(|r| (r.viewport, r.max, r.drawer))
            .collect();
        for (viewport, max, drawer) in regions.into_iter().rev() {
            let target = if drawer {
                ScrollTarget::Drawer
            } else {
                ScrollTarget::List
            };
            if self.begin_scroll_drag(target, viewport, max, point) {
                return true;
            }
        }
        // Editor thumb: viewport and content height from the last
        // frame. The content height is the whole note's, as painted;
        // the cached rows are only the visible segment.
        if let Some((rect, _)) = self
            .hits
            .0
            .iter()
            .rev()
            .find(|(_, hit)| *hit == Hit::ScrollEditor)
            .cloned()
        {
            let content_h = self.cache.editor_total + 64.0 * self.zoom();
            let max = (content_h - rect.height).max(0.0);
            if self.begin_scroll_drag(ScrollTarget::Editor, rect, max, point) {
                return true;
            }
        }
        if let Some((rect, _)) = self
            .hits
            .0
            .iter()
            .rev()
            .find(|(_, hit)| *hit == Hit::ScrollPreview)
            .cloned()
        {
            let max = (self.cache.preview_total - rect.height).max(0.0);
            if max > 0.0 && self.begin_scroll_drag(ScrollTarget::Preview, rect, max, point) {
                return true;
            }
        }
        false
    }

    /// The editor's scroll maximum from the last frame, when known.
    fn editor_scroll_max(&self) -> Option<f32> {
        let (rect, _) = self
            .hits
            .0
            .iter()
            .rev()
            .find(|(_, hit)| *hit == Hit::ScrollEditor)?;
        if self.cache.rows.is_empty() {
            return None;
        }
        let content_h = self.cache.editor_total + 64.0 * self.zoom();
        Some((content_h - rect.height).max(0.0))
    }

    /// Live-apply a slider value: state changes now, saving is debounced
    /// by the settings timer and flushed on close.
    fn apply_slider_value(&mut self, act: &DlgAct, value: f32) {
        let value = value.round() as i32;
        match act {
            DlgAct::SliderZoom => self.state.settings.zoom = value.clamp(90, 150),
            DlgAct::SliderGlass => self.state.settings.glassiness = value.clamp(0, 100),
            DlgAct::SliderSize => {
                self.state.settings.editor_font_size = value.clamp(12, 26);
                self.cache.lines.clear();
            }
            _ => return,
        }
        self.mark_settings_dirty();
    }

    fn slider_value(&self, act: &DlgAct) -> f32 {
        match act {
            DlgAct::SliderZoom => self.state.settings.zoom as f32,
            DlgAct::SliderGlass => self.state.settings.glassiness as f32,
            DlgAct::SliderSize => self.state.settings.editor_font_size as f32,
            _ => 0.0,
        }
    }

    /// Press on a slider: value jumps to the pointer, then the drag owns
    /// the pointer (capture) until release, wherever it wanders.
    fn begin_slider_drag(&mut self, act: DlgAct, track: Rect) {
        let zoom = self.zoom();
        if let Some(slider) = slider_for(&act, track, zoom) {
            let value = slider.value_at(self.mouse.x);
            self.apply_slider_value(&act, value);
        }
        self.dragging_slider = Some(SliderDrag { act, track, zoom });
    }

    fn continue_slider_drag(&mut self) {
        let Some(drag) = self.dragging_slider.clone() else {
            return;
        };
        if let Some(slider) = slider_for(&drag.act, drag.track, drag.zoom) {
            let value = slider.value_at(self.mouse.x);
            if (value - self.slider_value(&drag.act)).abs() > f32::EPSILON {
                self.apply_slider_value(&drag.act, value);
            }
        }
    }

    fn mouse_move(&mut self, window: Window, lparam: LPARAM) {
        self.mouse = self.point(window, lparam);
        // Ask Windows to say when the pointer leaves, so hover states
        // clear instead of sticking to the last control touched.
        if !self.tracking_leave {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window.0,
                dwHoverTime: 0,
            };
            self.tracking_leave = unsafe { TrackMouseEvent(&mut track) }.is_ok();
        }
        if self.mouse_down && self.dragging_slider.is_some() {
            // Slider capture drag: the value follows the pointer even
            // outside the track; the Slider math clamps it.
            self.continue_slider_drag();
        } else if self.mouse_down && self.dragging_scroll.is_some() {
            let Some(drag) = self.dragging_scroll else {
                self.ask_frame();
                return;
            };
            let scroll = scroll_from(drag.viewport, drag.max, drag.start_offset);
            let offset = scroll.drag_offset(
                drag.start_offset,
                self.mouse.y - drag.start_y,
                30.0 * drag.zoom,
            );
            self.set_scroll_offset(drag.target, offset);
        } else if self.mouse_down {
            if let Some((folder, name)) = self.drag_note.clone() {
                let dx = self.mouse.x - self.down_at.x;
                let dy = self.mouse.y - self.down_at.y;
                // Six points of travel before a press becomes a drag.
                // Points are already DPI-scaled and deliberately not
                // app-zoom-scaled: the hand moves the same distance at
                // every zoom.
                if dx * dx + dy * dy > 36.0 {
                    self.dragging = true;
                }
                let _ = (folder, name);
            }
            if self.state.focus == Focus::Editor && self.down_hit == Some(Hit::EditorArea) {
                self.editor_click(self.mouse, true);
            }
        }
        self.ask_frame();
    }

    /// Click-to-place caret in a one-line field, from grapheme
    /// prefix widths measured with the field's font.
    fn field_click_caret(&mut self, which: Hit) {
        let Some((rect, _)) = self
            .hits
            .0
            .iter()
            .rev()
            .find(|(_, hit)| hit == &which)
            .cloned()
        else {
            return;
        };
        let (text, inset) = match which {
            Hit::SearchField => (self.state.search.clone(), 32.0 * self.zoom()),
            _ => (
                if which == Hit::FindField {
                    self.state.find_query.clone()
                } else {
                    self.state.replace_text.clone()
                },
                10.0 * self.zoom(),
            ),
        };
        let Some(text_engine) = &self.text else {
            return;
        };
        let font = crate::sys::text::Font::new(crate::sys::text::Family::Sans, 12.0 * self.zoom());
        let boundaries = crate::ui::core::grapheme_boundaries(&text);
        let widths: Vec<f32> = boundaries
            .iter()
            .map(|at| {
                text_engine
                    .layout_styled(
                        &text[..*at],
                        font,
                        100000.0,
                        crate::sys::text::Wrap::Off,
                        crate::sys::text::Direction::LeftToRight,
                        None,
                        &[],
                    )
                    .map_or(0.0, |layout| layout.size().0)
            })
            .collect();
        let pos =
            crate::ui::core::caret_at_x(&boundaries, &widths, self.mouse.x - rect.left() - inset);
        match which {
            Hit::SearchField => self.state.search_edit.set_caret(&text, pos),
            Hit::FindField => self.state.find_edit.set_caret(&text, pos),
            _ => self.state.replace_edit.set_caret(&text, pos),
        }
        self.caret_since = Instant::now();
    }

    fn mouse_down(&mut self, window: Window, lparam: LPARAM, right: bool) {
        // Mouse use hides the keyboard focus ring until the keyboard
        // is used again. The focused control itself stays focused,
        // so arrow keys after a slider click still work — and show it.
        self.dlg_focus_visible.mouse();
        self.tab_current = None;
        self.tooltip_hit = None;
        self.tooltip_shown = false;
        self.tooltip_timer.clear();
        // A word still being composed is finished where it is before the
        // click moves the caret or opens another note.
        self.finish_composition(window);
        self.mouse = self.point(window, lparam);
        self.mouse_down = true;
        self.down_at = self.mouse;
        unsafe {
            let _ = SetCapture(window.0);
            let _ = SetFocus(Some(window.0));
        }
        if right {
            // A dialog is modal: right-clicks do not reach through it,
            // and never press its controls. A menu just closes.
            if self.state.menu.is_some() {
                self.state.menu = None;
            } else if self.state.dialog.is_none() {
                let hit = press_hit(self.hits.at(self.mouse));
                self.down_hit = None;
                self.right_click(hit);
            }
            // A right press opens a menu or nothing; it holds no drag, so
            // the pointer is not kept captured until some later release.
            self.mouse_down = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.ask_frame();
            return;
        }
        // Caption buttons are never modal: Close, Minimize and
        // Maximize work with a dialog or menu open, as Windows' own
        // caption does. Swallowing them left a window whose X did
        // nothing while Preferences was open.
        if matches!(
            press_hit(self.hits.at(self.mouse)),
            Some(Hit::Close) | Some(Hit::Maximize) | Some(Hit::Minimize)
        ) {
            self.down_hit = press_hit(self.hits.at(self.mouse));
            self.ask_frame();
            return;
        }
        // Menu layer: its scrollbar lanes first, then its items; a press
        // anywhere else closes it (handled by the hit match below).
        if self.state.menu.is_some() && self.try_scroll_drag(self.mouse) {
            self.ask_frame();
            return;
        }
        // Dialog layer (modal): controls, then its scrollbar lane; every
        // other press is swallowed so nothing behind the scrim fires.
        if self.state.dialog.is_some() {
            if let Some((index, rect, act)) = self
                .dlg_acts
                .iter()
                .enumerate()
                .rev()
                .find(|(_, hit)| hit.contains_visible(self.mouse))
                .map(|(index, hit)| (index, hit.rect, hit.act))
            {
                self.dlg_focus = Some(index);
                if slider_range(&act).is_some() {
                    self.begin_slider_drag(act, rect);
                } else {
                    // Buttons act on release, as Windows' own do: the press
                    // shows, and sliding off before letting go cancels.
                    self.pending_act = Some(act);
                }
            } else {
                let _ = self.try_scroll_drag(self.mouse);
            }
            self.ask_frame();
            return;
        }
        // Scene scrollbar lanes win over the cards and text beneath them.
        if self.state.menu.is_none() && self.try_scroll_drag(self.mouse) {
            self.ask_frame();
            return;
        }
        let hit = press_hit(self.hits.at(self.mouse));
        self.down_hit = hit.clone();
        if self.state.menu.is_some()
            && !matches!(hit, Some(Hit::MenuItem(_)) | Some(Hit::MenuSubItem(_)))
        {
            // This press only closes the menu; its release must not open
            // it again or press what is under it.
            self.state.menu = None;
            self.down_hit = None;
            self.ask_frame();
            return;
        }
        match hit {
            Some(Hit::NoteCard(folder, name)) => {
                self.drag_note = Some((folder.clone(), name.clone()));
                self.actions().select(folder, name, false);
                self.state.focus = Focus::List;
            }
            Some(Hit::EditorArea) => {
                self.state.focus = Focus::Editor;
                let triple = self.last_double.is_some_and(|(at, pos)| {
                    at.elapsed() < std::time::Duration::from_millis(500)
                        && (pos.x - self.mouse.x).abs() < 6.0
                        && (pos.y - self.mouse.y).abs() < 6.0
                });
                if triple {
                    self.last_double = None;
                    if let Some(offset) = self.editor_offset(self.mouse)
                        && let Some(session) = self.state.session()
                    {
                        session.buffer.select_line_at(offset);
                    }
                    self.ask_frame();
                } else {
                    let extend = key_down_now(VK_SHIFT.0 as i32);
                    self.editor_click(self.mouse, extend);
                }
            }
            Some(Hit::PreviewArea) => {
                self.preview_click(self.mouse);
            }
            Some(Hit::SearchField) => {
                self.state.focus = Focus::Search;
                self.field_click_caret(Hit::SearchField);
            }
            Some(Hit::FindField) => {
                self.state.focus = Focus::Find;
                self.field_click_caret(Hit::FindField);
            }
            Some(Hit::ReplaceField) => {
                self.state.focus = Focus::Replace;
                self.field_click_caret(Hit::ReplaceField);
            }
            Some(Hit::MenuItem(index)) => self.menu_pick(index, false),
            Some(Hit::MenuSubItem(index)) => self.menu_pick(index, true),
            // Buttons act on release (see `mouse_up`).
            Some(_) => {}
            None => {
                if self.state.menu.is_some() {
                    self.state.menu = None;
                }
            }
        }
        self.ask_frame();
    }

    fn mouse_up(&mut self, window: Window, lparam: LPARAM) {
        self.mouse = self.point(window, lparam);
        self.mouse_down = false;
        // A slider released outside its track still lands on the clamped
        // value under the pointer, then the settings save is queued.
        if self.dragging_slider.is_some() {
            self.continue_slider_drag();
            self.dragging_slider = None;
            self.mark_settings_dirty();
        }
        self.dragging_scroll = None;
        // A button pressed and released on the same control acts now.
        if let Some(act) = self.pending_act.take() {
            let still_on = self
                .dlg_acts
                .iter()
                .rev()
                .find(|hit| hit.contains_visible(self.mouse))
                .is_some_and(|hit| hit.act == act);
            if still_on && self.state.dialog.is_some() {
                self.dialog_action(act);
            }
        }
        if !self.dragging
            && (self.state.dialog.is_none()
                || matches!(
                    self.down_hit,
                    Some(Hit::Close) | Some(Hit::Maximize) | Some(Hit::Minimize)
                ))
            && let Some(pressed) = self.down_hit.clone()
            && acts_on_release(&pressed)
            && press_hit(self.hits.at(self.mouse)).as_ref() == Some(&pressed)
        {
            self.activate(pressed, window);
        }
        if self.dragging {
            if let Some((folder, name)) = self.drag_note.take() {
                if let Some(dest) = self.drop_folder(self.mouse) {
                    if dest != folder {
                        let moved = self.actions().move_note(&folder, &name, &dest);
                        if moved && self.state.dialog.is_none() {
                            self.toast(if dest.is_empty() {
                                "Moved to No folder".to_string()
                            } else {
                                format!("Moved to {dest}")
                            });
                        }
                    }
                }
            }
        }
        self.dragging = false;
        self.drag_note = None;
        self.down_hit = None;
        // Released last: WM_CAPTURECHANGED clears drag state, and the
        // drop above must see it first.
        unsafe {
            let _ = ReleaseCapture();
        }
        self.ask_frame();
    }

    fn drop_folder(&self, point: Point) -> Option<String> {
        for (rect, hit) in self.hits.0.iter().rev() {
            if rect.contains(point) {
                match hit {
                    Hit::ScopeFolder(name) => return Some(name.clone()),
                    Hit::ScopeNoFolder => return Some(String::new()),
                    // "All notes" is a view, not a folder: dropping
                    // there must not quietly un-folder the note (the
                    // "No folder" row is the way to do that).
                    Hit::ScopeAll => {}
                    _ => {}
                }
            }
        }
        None
    }

    fn double_click(&mut self, window: Window, lparam: LPARAM) {
        self.mouse = self.point(window, lparam);
        if self.state.dialog.is_some() || self.state.menu.is_some() {
            return;
        }
        match press_hit(self.hits.at(self.mouse)) {
            Some(Hit::NoteCard(folder, name)) => {
                self.actions().select(folder, name, true);
                self.state.focus = Focus::Editor;
            }
            Some(Hit::EditorArea) => {
                self.state.focus = Focus::Editor;
                self.last_double = Some((Instant::now(), self.mouse));
                self.editor_double_click(self.mouse);
            }
            _ => {}
        }
        self.ask_frame();
    }

    fn wheel(&mut self, window: Window, wparam: WPARAM, lparam: LPARAM, _horizontal: bool) {
        let delta = ((wparam.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
        let mut point = windows::Win32::Foundation::POINT {
            x: (lparam.0 & 0xffff) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
        };
        unsafe {
            let _ = ScreenToClient(window.0, &mut point);
        }
        let k = window::dpi(window) as f32 / 96.0;
        let p = Point::new(point.x as f32 / k, point.y as f32 / k);
        self.mouse = p;
        let step = delta * 48.0 * self.zoom();
        // Topmost layer first: menu, then dialog, then the scene. Every
        // offset clamps to the maximum its painter reported.
        if self.state.menu.is_some() {
            let views: Vec<(Rect, f32, bool)> = self
                .menu_scroll_views
                .iter()
                .map(|v| (v.viewport, v.max, v.submenu))
                .collect();
            for (viewport, max, submenu) in views.into_iter().rev() {
                if viewport.contains(p) {
                    // The wheel takes over from the keyboard row:
                    // the painter reveals the active row every
                    // frame, which would snap this scroll back.
                    if let Some(menu) = &mut self.state.menu {
                        menu.active = None;
                        if let Some(sub) = &mut menu.submenu {
                            sub.active = None;
                        }
                    }
                    let target = ScrollTarget::Menu { submenu };
                    let offset = (self.scroll_offset(target) - step).clamp(0.0, max.max(0.0));
                    self.set_scroll_offset(target, offset);
                    break;
                }
            }
            self.ask_frame();
            return;
        }
        if self.state.dialog.is_some() {
            if let Some(Dialog::QuickSwitcher { query, active }) = self.state.dialog.clone() {
                // The switcher scrolls by its active row, so the
                // wheel moves that row (a notch is one row).
                let picks = dialogs::quick_rows(&self.state, &query);
                if !picks.is_empty() && delta != 0.0 {
                    let rows = delta.abs().ceil() as usize;
                    let next = if delta > 0.0 {
                        active.saturating_sub(rows)
                    } else {
                        (active + rows).min(picks.len() - 1)
                    };
                    self.state.dialog = Some(Dialog::QuickSwitcher {
                        query,
                        active: next,
                    });
                }
                self.ask_frame();
                return;
            }
            if let Some(view) = &self.dialog_scroll_view {
                let max = view.max.max(0.0);
                // Anywhere over the modal dialog scrolls its page.
                self.state.dialog_scroll = (self.state.dialog_scroll - step).clamp(0.0, max);
            }
            self.ask_frame();
            return;
        }
        // Drawer and list regions from the last frame.
        let regions: Vec<(Rect, f32, bool)> = self
            .scene_scroll_regions
            .iter()
            .map(|r| (r.viewport, r.max, r.drawer))
            .collect();
        for (viewport, max, drawer) in regions.into_iter().rev() {
            if viewport.contains(p) {
                let target = if drawer {
                    ScrollTarget::Drawer
                } else {
                    ScrollTarget::List
                };
                let offset = (self.scroll_offset(target) - step).clamp(0.0, max.max(0.0));
                self.set_scroll_offset(target, offset);
                self.ask_frame();
                return;
            }
        }
        match self.hits.at(p) {
            Some(Hit::ScrollEditor) | Some(Hit::EditorArea) => {
                let max = self.editor_scroll_max();
                if let Some(session) = self.state.session() {
                    session.editor_scroll = (session.editor_scroll - step).max(0.0);
                    if let Some(max) = max {
                        session.editor_scroll = session.editor_scroll.min(max);
                    }
                }
            }
            Some(Hit::ScrollPreview) | Some(Hit::PreviewArea) => {
                let max = self
                    .hits
                    .0
                    .iter()
                    .rev()
                    .find(|(_, hit)| *hit == Hit::ScrollPreview)
                    .map(|(rect, _)| (self.cache.preview_total - rect.height).max(0.0));
                if let Some(session) = self.state.session() {
                    session.preview_scroll = (session.preview_scroll - step).max(0.0);
                    if let Some(max) = max {
                        session.preview_scroll = session.preview_scroll.min(max);
                    }
                }
            }
            Some(Hit::ScrollList) => {
                self.state.list_scroll = (self.state.list_scroll - step).max(0.0);
            }
            _ => {
                if p.x < self.frame.editor_column.left() && !self.state.focus_mode {
                    self.state.list_scroll = (self.state.list_scroll - step).max(0.0);
                }
            }
        }
        self.ask_frame();
    }

    fn right_click(&mut self, hit: Option<Hit>) {
        match hit {
            Some(Hit::NoteCard(folder, name)) => {
                self.actions().select(folder.clone(), name.clone(), false);
                let trash = self.state.scope == Scope::Trash;
                self.open_note_menu(folder, name, trash);
            }
            Some(Hit::ScopeFolder(name)) => self.open_folder_menu(name),
            Some(Hit::ScrollList) => {
                // Blank space in the note list (below the last
                // card, between cards, an empty list): create
                // here. The scrollbar lane shares the list
                // rectangle and is not blank space.
                let scrolls = self
                    .scene_scroll_regions
                    .iter()
                    .any(|region| !region.drawer && region.max > 0.0);
                let lane = crate::ui::layout::space::SCROLL_LANE * self.zoom();
                // The list rectangle as last drawn (the frame's
                // own list field is never filled in).
                let list = self
                    .hits
                    .0
                    .iter()
                    .rev()
                    .find(|(_, hit)| *hit == Hit::ScrollList)
                    .map(|(rect, _)| *rect);
                if list.is_some_and(|list| list_blank_at(self.mouse, list, lane, scrolls)) {
                    self.open_list_blank_menu();
                } else {
                    self.state.menu = None;
                }
            }
            Some(Hit::EditorArea) => {
                self.state.focus = Focus::Editor;
                self.open_editor_text_menu();
            }
            _ => {
                self.state.menu = None;
            }
        }
    }
}

/// Tab order rank of a hit, or None when it is not a Tab stop.
/// Groups that act as one stop (scopes, view modes, toolbar tools,
/// the note list) share a rank; arrows move inside the group.
fn tab_rank(hit: &Hit) -> Option<usize> {
    Some(match hit {
        Hit::NewNote => 0,
        Hit::Shortcuts => 1,
        Hit::Preferences => 2,
        Hit::About => 3,
        Hit::SearchField => 4,
        Hit::FoldersToggle => 5,
        Hit::NewFolder => 6,
        Hit::SortMenu => 7,
        Hit::ScopeAll
        | Hit::ScopeNoFolder
        | Hit::ScopeFolder(_)
        | Hit::ScopeArchive
        | Hit::ScopeTrash => 8,
        Hit::EmptyTrash => 9,
        // The empty state's button stands where the list would be.
        Hit::NoteCard(..) | Hit::EmptyAction => 10,
        // A flagged card's Repair button, then the banner buttons
        // above the editor (Restore/Dismiss, Retry): every action
        // the pointer can take, the keyboard can reach. These are
        // individual stops, not one group stop — see tab_stops_of.
        Hit::Repair(..) => 11,
        Hit::BannerButton(..) => 12,
        Hit::FolderPick => 13,
        Hit::PinToggle => 14,
        Hit::ViewMode(_) => 15,
        Hit::FocusMode => 16,
        Hit::Undo => 17,
        Hit::Redo => 18,
        Hit::FindOpen => 19,
        Hit::Versions => 20,
        Hit::ExportNote => 21,
        Hit::TrashNote => 22,
        Hit::MoreMenu => 23,
        Hit::ToolbarOverflow => 24,
        Hit::Toolbar(_) => 25,
        Hit::EditorArea | Hit::PreviewArea => 26,
        _ => return None,
    })
}

/// Plain-words tooltip for an icon button, with its shortcut.
fn tooltip_text(hit: &Hit, state: &State) -> Option<String> {
    let text = match hit {
        Hit::NewNote => "New note (Ctrl+N)",
        Hit::Shortcuts => "Keyboard shortcuts (Ctrl+/)",
        Hit::Preferences => "Preferences (Ctrl+,)",
        Hit::About => "About Folio",
        Hit::ClearSearch => "Clear search",
        Hit::SearchField => {
            "Search — tag:work  folder:Name  after:2026-01-01  before:2026-02-01  -word  \"exact phrase\""
        }
        Hit::FoldersToggle => "Folders",
        Hit::NewFolder => "New folder",
        Hit::SortMenu => "Sort notes",
        Hit::EmptyTrash => "Delete everything in Trash forever",
        Hit::FolderPick => "Move to folder",
        Hit::PinToggle => {
            let pinned = state.selected_note().is_some_and(|n| n.pinned);
            if pinned {
                "Unpin note (Ctrl+Shift+P)"
            } else {
                "Pin note (Ctrl+Shift+P)"
            }
        }
        Hit::ViewMode(mode) => match *mode {
            "edit" => "Edit only",
            "split" => "Edit and preview",
            _ => "Preview only",
        },
        Hit::FocusMode => "Focus mode (Ctrl+Shift+F)",
        Hit::Undo => "Undo (Ctrl+Z)",
        Hit::Redo => "Redo (Ctrl+Y)",
        Hit::FindOpen => "Find in note (Ctrl+F)",
        Hit::Versions => "Previous versions",
        Hit::ExportNote => "Export note",
        Hit::TrashNote => {
            if state.scope == Scope::Trash {
                "Delete forever"
            } else if state.scope == Scope::Archive {
                "Unarchive note"
            } else {
                "Move to Trash (Delete)"
            }
        }
        Hit::MoreMenu => "More actions",
        Hit::ToolbarOverflow => "More formatting tools",
        Hit::Toolbar(index) => {
            let (label, hint) = editor::TOOL_LABELS.get(*index).copied().flatten()?;
            return Some(if hint.is_empty() {
                label.to_string()
            } else {
                format!("{label} ({hint})")
            });
        }
        Hit::FindClose => "Close find (Esc)",
        Hit::FindPrev => "Previous match (Shift+Enter)",
        Hit::FindNext => "Next match (Enter)",
        Hit::ReplaceOne => "Replace",
        Hit::ReplaceAll => "Replace all",
        Hit::Tag(tag) => return Some(format!("Show notes tagged #{tag}")),
        Hit::ToastUndo => "Undo",
        _ => return None,
    };
    Some(text.to_string())
}

/// The Tab stops among `hits`, in ring order. Groups that act as
/// one stop (scopes, view modes, toolbar tools, the note list)
/// collapse to their current member; banner buttons and Repair
/// buttons each keep their own stop, in draw order.
fn tab_stops_of(
    hits: &[(Rect, Hit)],
    selected: Option<&(String, String)>,
    view_mode: &str,
    scope: &Scope,
) -> Vec<(Rect, Hit)> {
    let mut stops: Vec<(usize, usize, Rect, Hit)> = Vec::new();
    for (seq, (rect, hit)) in hits.iter().enumerate() {
        let Some(rank) = tab_rank(hit) else {
            continue;
        };
        if rect.width <= 0.0 || rect.height <= 0.0 {
            continue;
        }
        let own_stop = matches!(hit, Hit::BannerButton(..) | Hit::Repair(..));
        let slot = if own_stop {
            None
        } else {
            stops.iter_mut().find(|(r, _, _, _)| *r == rank)
        };
        match slot {
            Some(slot) => {
                // Prefer the current member of a group.
                let better = match (&slot.3, hit) {
                    (Hit::NoteCard(f, n), Hit::NoteCard(f2, n2)) => selected
                        .is_some_and(|(sf, sn)| f2 == sf && n2 == sn && !(f == sf && n == sn)),
                    (Hit::ViewMode(_), Hit::ViewMode(mode)) => *mode == view_mode,
                    (Hit::ScopeFolder(_), Hit::ScopeFolder(name)) => {
                        *scope == Scope::Folder(name.clone())
                    }
                    _ => false,
                };
                if better {
                    slot.2 = *rect;
                    slot.3 = hit.clone();
                }
            }
            None => stops.push((rank, seq, *rect, hit.clone())),
        }
    }
    stops.sort_by_key(|(rank, seq, _, _)| (*rank, *seq));
    stops
        .into_iter()
        .map(|(_, _, rect, hit)| (rect, hit))
        .collect()
}

impl App {
    /// The Tab stops of the last frame, in order, one per group
    /// (banner and Repair buttons are stops of their own). The
    /// list stop is the selected card when it is on screen.
    fn tab_stops(&self) -> Vec<(Rect, Hit)> {
        tab_stops_of(
            &self.hits.0,
            self.state.selected.as_ref(),
            &self.state.settings.view_mode,
            &self.state.scope,
        )
    }

    /// Move the Tab ring. From the editor, Ctrl+Tab is the way out
    /// (plain Tab indents there, the standard editor exception).
    fn tab_move(&mut self, shift: bool) {
        let stops = self.tab_stops();
        if stops.is_empty() {
            return;
        }
        let current = self.tab_current.as_ref().and_then(|current| {
            stops
                .iter()
                .position(|(_, hit)| hit == current)
                .or_else(|| {
                    stops
                        .iter()
                        .position(|(_, hit)| tab_rank(hit) == tab_rank(current))
                })
        });
        let next = crate::ui::core::ring_next(current, stops.len(), shift).unwrap_or(0);
        let hit = stops[next].1.clone();
        self.tab_current = Some(hit.clone());
        match hit {
            Hit::SearchField => {
                self.state.focus = Focus::Search;
                self.state.search_edit =
                    crate::ui::core::FieldEdit::at_end(&self.state.search.clone());
            }
            Hit::NoteCard(..) => self.state.focus = Focus::List,
            Hit::EditorArea | Hit::PreviewArea => self.state.focus = Focus::Editor,
            _ => {
                if self.state.focus == Focus::Editor {
                    self.state.focus = Focus::List;
                }
            }
        }
        self.caret_since = Instant::now();
        self.ask_frame();
    }
}

/// Where keyboard focus starts in a dialog, as an index into its
/// acts. A danger confirm starts on Cancel (a bare Enter must
/// never delete forever); a confirm or folder form with a text
/// field starts in the field; a plain confirm starts on its
/// confirm button, which Enter already meant; Preferences starts
/// on its first content control, past the header Close; the
/// informational dialogs start on Close/Done, so Enter closes
/// instead of firing the first link or restore inside them. The
/// quick switcher keeps its caret and active row, no act focus.
fn initial_dialog_focus(acts: &[DlgHit], dialog: &Dialog) -> Option<usize> {
    let position = |wanted: DlgAct| acts.iter().position(|hit| hit.act == wanted);
    match dialog {
        Dialog::QuickSwitcher { .. } => None,
        Dialog::Confirm(confirm) if confirm.danger => position(DlgAct::Cancel),
        Dialog::Confirm(confirm) if confirm.input.is_some() => position(DlgAct::Field),
        Dialog::Confirm(_) => position(DlgAct::Confirm),
        Dialog::FolderForm { .. } => position(DlgAct::Field),
        Dialog::Preferences { .. } => acts.iter().position(|hit| hit.act != DlgAct::Close),
        Dialog::About | Dialog::Shortcuts | Dialog::Notice { .. } | Dialog::Versions { .. } => {
            acts.iter().rposition(|hit| hit.act == DlgAct::Close)
        }
    }
}

/// The focus ring: exactly the Tab stop's rect, nothing wider.
fn draw_tab_ring(
    draw: &mut Draw,
    hits: &Hits,
    current: Option<&Hit>,
    selected: Option<&(String, String)>,
    overlay: bool,
) {
    if overlay {
        return;
    }
    let Some(current) = current else {
        return;
    };
    // On the list stop the ring follows the selection: arrow keys
    // and search-Down move the selection, and a ring left on the
    // card Tab first landed on would point at the wrong note.
    let followed;
    let current = match (current, selected) {
        (Hit::NoteCard(..), Some((folder, name))) => {
            followed = Hit::NoteCard(folder.clone(), name.clone());
            &followed
        }
        _ => current,
    };
    // Banner/Repair stops are individual buttons: only the exact
    // one may wear the ring, never a same-rank neighbour.
    let own_stop = matches!(current, Hit::BannerButton(..) | Hit::Repair(..));
    let Some((rect, _)) = hits
        .0
        .iter()
        .rev()
        .find(|(_, hit)| tab_rank(hit) == tab_rank(current) && hit == current)
        .or_else(|| {
            (!own_stop).then(|| {
                hits.0
                    .iter()
                    .rev()
                    .find(|(_, hit)| tab_rank(hit) == tab_rank(current))
            })?
        })
    else {
        return;
    };
    let ring = crate::ui::layout::focus_ring(*rect, draw.zoom);
    let _ = draw.painter.stroke_rounded(
        ring,
        draw.z(8.0),
        (1.5 * draw.zoom).max(1.0),
        color(draw.theme.ring),
    );
}

/// Tooltip for the hovered (or Tab-focused) icon button, after
/// the standard half-second delay.
#[allow(clippy::too_many_arguments)]
fn draw_tooltip(
    draw: &mut Draw,
    hits: &Hits,
    points: Point,
    state: &State,
    mouse: Point,
    mouse_down: bool,
    tab_current: Option<&Hit>,
    timer: &mut crate::ui::core::TooltipTimer,
    epoch: Instant,
) -> (Option<Hit>, bool) {
    if state.dialog.is_some() || state.menu.is_some() || mouse_down {
        timer.clear();
        return (None, false);
    }
    // Hover wins; otherwise the Tab stop explains itself.
    let hovered = hits
        .0
        .iter()
        .rev()
        .find(|(rect, hit)| rect.contains(mouse) && tooltip_text(hit, state).is_some())
        .map(|(rect, hit)| (*rect, hit.clone()));
    let candidate = hovered.or_else(|| {
        let current = tab_current.cloned()?;
        hits.0
            .iter()
            .rev()
            .find(|(_, hit)| hit == &current)
            .map(|(rect, hit)| (*rect, hit.clone()))
    });
    let Some((rect, hit)) = candidate else {
        timer.clear();
        return (None, false);
    };
    let Some(text) = tooltip_text(&hit, state) else {
        return (None, false);
    };
    let key = crate::model::fnv::fnv1a(format!("{hit:?}").as_bytes());
    let now_ms = epoch.elapsed().as_millis() as u64;
    let shown = timer.update(Some(key), now_ms);
    if !shown {
        draw.motion.hold();
        return (Some(hit), false);
    }
    let t = draw.theme;
    let font = draw.font(11.0);
    let text_w = draw.measure(&text, font);
    let tip_w = text_w + draw.z(20.0);
    let tip_h = draw.z(26.0);
    let window = Rect::new(0.0, 0.0, points.x, points.y);
    let tip = crate::ui::core::tooltip_rect(rect, tip_w, tip_h, window, draw.z(6.0));
    draw.surface(
        tip,
        &crate::ui::paint::Style::card_raised(
            color(t.glass_strong),
            color(t.glass_border),
            color(t.glass_highlight),
            color(t.shadow),
        )
        .scaled(draw.zoom),
    );
    draw.label(
        Rect::new(
            tip.left() + draw.z(10.0),
            tip.top(),
            text_w.min((tip.width - draw.z(20.0)).max(0.0)),
            tip.height,
        ),
        &text,
        font,
        t.text,
    );
    (Some(hit), true)
}

impl App {
    /// Trash is instant, with Undo on the toast (the standard
    /// pattern); only delete-forever asks first.
    fn trash_instant(&mut self, folder: &str, name: &str) {
        if let Some(trash_name) = self.actions().trash_note(folder, name) {
            self.state.toast_undo_trash("Moved to Trash", trash_name);
        }
        // A refused trash already said why (dialog or the
        // already-gone toast); never overwrite it here.
        self.ask_frame();
    }

    fn delete_forever_confirm(&mut self, name: String) {
        let (title, content_hash) = self
            .state
            .trash
            .iter()
            .find(|n| n.file_name == name)
            .map(|n| {
                (
                    actions::cached_title(&self.state, n),
                    if n.load_error.is_none() {
                        n.content_hash.clone()
                    } else {
                        String::new()
                    },
                )
            })
            .unwrap_or_else(|| ("Untitled".into(), String::new()));
        self.open_dialog(Dialog::Confirm(Confirm {
            title: "Delete Forever?".into(),
            message: format!(
                "\u{201c}{title}\u{201d} will be deleted forever. This cannot be undone."
            ),
            danger: true,
            action: ConfirmAction::DeleteForever {
                file_name: name,
                content_hash,
            },
            input: None,
        }));
    }

    fn show_adapter(&mut self, answer: adapter::AdapterAnswer) {
        match answer {
            adapter::AdapterAnswer::Toast(text) => self.toast(text),
            adapter::AdapterAnswer::Notice(title, message) => {
                self.open_dialog(Dialog::Notice { title, message });
            }
            adapter::AdapterAnswer::SettingsImported(text) => {
                // Apply the imported settings whole: theme, caches
                // that carry colours or font metrics, spelling,
                // and the saved sort/scope already in the state.
                self.settings_dirty_since = None;
                self.refresh_theme();
                self.cache.lines.clear();
                self.spell_key.clear();
                self.spell_dirty_since = Some(Instant::now());
                self.actions().ensure_selection();
                self.toast(text);
            }
        }
        self.ask_frame();
    }

    /// Import a folder of notes: pick it here (the dialog needs
    /// the window thread), run the import on the worker pool, and
    /// refresh + toast the report summary when it lands
    /// (`Done::Import` in the tick). A cancel does nothing.
    fn start_import_folder(&mut self) {
        let Some(path) = adapter::pick_import_folder() else {
            return;
        };
        self.toast("Importing notes…");
        let store = self.store.clone();
        let receiver = self
            .pool
            .run(move || Done::Import(adapter::run_import_folder(&store, &path)));
        self.jobs.push(receiver);
        self.ask_frame();
    }

    /// The graphics device was lost (driver reset, dock change,
    /// RDP switch): keep the text first, then rebuild everything
    /// device-bound within the recovery budget. Budget spent:
    /// one plain message, and the process, window and drafts all
    /// stay — closing and restarting is the person's call.
    fn recover_device(&mut self, window: Window) {
        // Budget first: with it spent, the heartbeat retries
        // every two seconds, and re-parking every draft and
        // re-flushing on each retry would write to disk forever
        // for a rebuild that is not going to run. The first
        // attempt already parked everything.
        let now_ms = self.recovery_epoch.elapsed().as_millis() as u64;
        if !self.recovery.try_recover(now_ms) {
            if !self.device_lost_told {
                self.device_lost_told = true;
                dialog::device_lost(Some(window));
            }
            return;
        }
        // Drafts next: every dirty session is parked on disk
        // before anything graphical is touched, and the open
        // note gets its normal flush too.
        let dirty: Vec<(String, String, String, String)> = self
            .state
            .sessions
            .iter()
            .filter(|(_, session)| session.dirty() && !session.read_only())
            .filter_map(|(key, session)| {
                let (folder, name) = key.split_once('\n')?;
                Some((
                    folder.to_string(),
                    name.to_string(),
                    session.buffer.text().to_string(),
                    session.base_hash.clone(),
                ))
            })
            .collect();
        for (folder, name, text, base) in &dirty {
            let _ = self.store.save_draft(folder, name, text, base);
        }
        self.flush_current();
        // Drop the old device's whole set before making the new
        // one: chain, surface, frost, icons, logo bitmaps and
        // cached preview pictures all belong to the dead device.
        self.chain = None;
        self.surface = None;
        self.frost = None;
        self.icons = None;
        self.logos.clear();
        self.cache.images.clear();
        self.cache.image_failures = crate::ui::core::NegativeCache::default();
        self.layouts.clear();
        self.cache.lines.clear();
        self.cache.labels.clear();
        self.cache.block_layouts.clear();
        GFX.with(|slot| *slot.borrow_mut() = None);
        self.gfx = None;
        let rebuilt = (|| -> Result<()> {
            let gfx = Gfx::new()?;
            let chain = gfx.swap_chain(window, window::size(window))?;
            let icons = {
                let context = gfx.context2();
                let painter = crate::sys::draw::Painter::new(context);
                IconSet::new(&painter)?
            };
            let frost = Frost::new(gfx.context2())?;
            self.chain = Some(chain);
            self.icons = Some(icons);
            self.frost = Some(frost);
            GFX.with(|slot| *slot.borrow_mut() = Some(gfx.clone()));
            self.gfx = Some(gfx);
            Ok(())
        })();
        match rebuilt {
            Ok(()) => {
                self.log.write("graphics device recovered; window rebuilt");
                self.ask_frame();
            }
            Err(error) => {
                self.log.error(&error);
                // Try again on the next frame; the budget bounds
                // the attempts and ends in the plain message.
                self.ask_frame();
            }
        }
    }

    /// Files dropped on the window: pictures are copied into
    /// `Notes/assets/` and linked at the caret, note files are
    /// imported into the current folder duplicate-safe, and
    /// anything else is refused by name.
    fn handle_drop(&mut self, dropped: Vec<drop::Dropped>) {
        if dropped.is_empty() {
            return;
        }
        let notes_dir = self.folder.join("Notes");
        let current_folder = match &self.state.scope {
            Scope::Folder(name) => name.clone(),
            _ => String::new(),
        };
        let mut messages: Vec<String> = Vec::new();
        let mut text_files: Vec<PathBuf> = Vec::new();
        for file in dropped {
            match file.kind {
                DropKind::Image => {
                    if !self.can_edit_open_note() {
                        messages.push(
                            "Open a note you can edit first, then drop the picture again."
                                .to_string(),
                        );
                        continue;
                    }
                    match assets::copy_dropped_image(&notes_dir, &file.path) {
                        Ok(saved) => self.insert_picture_link(&saved),
                        Err(error) => messages.push(format!(
                            "Could not keep {}: {error}",
                            file.path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| file.path.display().to_string())
                        )),
                    }
                }
                DropKind::Text => text_files.push(file.path),
                DropKind::Other => messages.push(format!(
                    "Folio cannot use {} — drop a picture or a note file (.md or .txt).",
                    file.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.path.display().to_string())
                )),
            }
        }
        if !text_files.is_empty() {
            match adapter::import_dropped_files(&self.store, &text_files, &current_folder) {
                Ok(summary) => {
                    self.actions().refresh();
                    messages.push(summary);
                }
                Err(error) => messages.push(format!("Import failed — {error}")),
            }
        }
        if !messages.is_empty() {
            self.toast(messages.join(" "));
        }
        self.ask_frame();
    }

    /// Whether the open note can take an edit right now.
    fn can_edit_open_note(&mut self) -> bool {
        !self.state.scope.read_only()
            && self
                .state
                .session()
                .is_some_and(|session| !session.read_only())
    }

    /// Insert `![](assets/…)` for a picture kept in
    /// `Notes/assets/`, at the caret, as its own undo step. The
    /// target climbs out of the note's folder first when the
    /// note sits in one.
    fn insert_picture_link(&mut self, saved: &assets::Saved) {
        let depth = usize::from(
            self.state
                .selected
                .as_ref()
                .is_some_and(|(folder, _)| !folder.is_empty()),
        );
        let link = format!("![]({})", saved.markdown_target(depth));
        self.edit_kind(crate::model::history::Kind::Other, true, |session| {
            session.buffer.insert(&link);
        });
        self.state.focus = Focus::Editor;
    }

    /// Scope changes persist (saved sort/scope) like other settings.
    fn change_scope(&mut self, scope: Scope) {
        self.actions().set_scope(scope);
        adapter::save_view_prefs(&mut self.state);
        self.mark_settings_dirty();
    }

    fn activate(&mut self, hit: Hit, window: Window) {
        match hit {
            Hit::TitleDrag => {}
            Hit::Minimize => unsafe {
                let _ = ShowWindow(window.0, SW_MINIMIZE);
            },
            Hit::Maximize => unsafe {
                let _ = ShowWindow(
                    window.0,
                    if window::is_maximized(window) {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            Hit::Close => self.close(window),
            Hit::NewNote => {
                self.actions().new_note();
                self.state.focus = Focus::Editor;
            }
            Hit::EmptyAction => {
                // The empty state's button is "Search all notes"
                // while a search in one scope found nothing, and
                // "New note" otherwise (see render::draw_empty).
                if !self.state.search_applied.trim().is_empty() && self.state.scope != Scope::All {
                    self.actions().set_scope(Scope::All);
                } else {
                    self.actions().new_note();
                    self.state.focus = Focus::Editor;
                }
            }
            Hit::Shortcuts => self.open_dialog(Dialog::Shortcuts),
            Hit::Preferences => self.open_dialog(Dialog::Preferences { page: 0 }),
            Hit::About => self.open_dialog(Dialog::About),
            Hit::ClearSearch => {
                self.state.search.clear();
                self.state.search_applied.clear();
                self.state.search_edit = crate::ui::core::FieldEdit::default();
                self.state.focus = Focus::Search;
            }
            Hit::FoldersToggle => {
                self.state.drawer_open = !self.state.drawer_open;
            }
            Hit::NewFolder => {
                self.state.folder_name.clear();
                self.state.folder_edit = crate::ui::core::FieldEdit::default();
                self.open_dialog(Dialog::FolderForm { error: None });
                self.state.focus = Focus::FolderName;
            }
            Hit::SortMenu => self.open_sort_menu(),
            Hit::ScopeAll => self.change_scope(Scope::All),
            Hit::ScopeNoFolder => self.change_scope(Scope::NoFolder),
            Hit::ScopeFolder(name) => self.change_scope(Scope::Folder(name)),
            Hit::ScopeArchive => self.change_scope(Scope::Archive),
            Hit::ScopeTrash => self.change_scope(Scope::Trash),
            Hit::EmptyTrash => {
                let pinned: Vec<(String, String)> = self
                    .state
                    .trash
                    .iter()
                    .map(|n| (n.file_name.clone(), n.content_hash.clone()))
                    .collect();
                let count = pinned.len();
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Empty Trash?".into(),
                    message: format!(
                        "All {count} {} in Trash will be deleted forever. This cannot be undone.",
                        if count == 1 { "note" } else { "notes" }
                    ),
                    danger: true,
                    action: ConfirmAction::EmptyTrash { pinned },
                    input: None,
                }));
            }
            Hit::Tag(tag) => {
                self.state.search =
                    crate::ui::core::with_tag_query(&self.state.search.clone(), &tag);
                self.state.search_edit =
                    crate::ui::core::FieldEdit::at_end(&self.state.search.clone());
                self.state.focus = Focus::Search;
                self.search_changed();
            }
            Hit::ToastUndo => {
                if let Some(ToastAction::UndoTrash { file_name }) = self.state.toast_action.take() {
                    self.state.toast = None;
                    if self.actions().restore_note_quiet(&file_name) {
                        self.toast("Note restored");
                    }
                    // A refused restore already said why.
                }
            }
            Hit::ToolbarOverflow => self.open_toolbar_menu(),
            Hit::Repair(folder, name) => self.actions().repair_name(&folder, &name),
            Hit::FolderPick => self.open_folder_pick_menu(),
            Hit::PinToggle => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    self.actions().toggle_pin(&folder, &name);
                }
            }
            Hit::ViewMode(mode) => {
                self.state.settings.view_mode = mode.to_string();
                self.mark_settings_dirty();
            }
            Hit::Undo => self.undo(),
            Hit::Redo => self.redo(),
            Hit::MoreMenu => self.open_more_menu(),
            Hit::Toolbar(index) => self.toolbar(index),
            Hit::FindClose => {
                self.state.find_open = false;
                self.state.focus = Focus::Editor;
            }
            Hit::FindNext => self.find_step(true),
            Hit::FindPrev => self.find_step(false),
            Hit::ReplaceOne => self.replace_one(),
            Hit::ReplaceAll => self.replace_all(),
            Hit::BannerButton(index, button) => self.banner_button(index, button),
            Hit::Versions => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    self.open_versions(folder, name);
                }
            }
            Hit::ExportNote => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    self.actions().export_note(&folder, &name);
                }
            }
            Hit::TrashNote => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    if self.state.scope == Scope::Trash {
                        self.delete_forever_confirm(name);
                    } else if self.state.scope == Scope::Archive {
                        let answer = self.actions().unarchive_note(&name);
                        self.show_adapter(answer);
                    } else {
                        self.trash_instant(&folder, &name);
                    }
                }
            }
            Hit::FindOpen => self.open_find(),
            Hit::FocusMode => {
                self.state.focus_mode = !self.state.focus_mode;
            }
            _ => {}
        }
        self.ask_frame();
    }

    fn open_find(&mut self) {
        self.state.find_open = true;
        self.state.focus = Focus::Find;
        if let Some(session) = self.state.session() {
            let selected = session.buffer.selected_text();
            if !selected.is_empty() && !selected.contains('\n') {
                self.state.find_query = selected.to_string();
            }
        }
        self.state.find_edit = crate::ui::core::FieldEdit::at_end(&self.state.find_query.clone());
        self.caret_since = Instant::now();
        self.ask_frame();
    }

    fn banner_button(&mut self, index: usize, button: usize) {
        let Some(banner) = self.state.banners.get(index).cloned() else {
            return;
        };
        match banner {
            Banner::Health(_) | Banner::LoadFailed(_) => {
                self.state.banners.remove(index);
                self.actions().refresh();
            }
            Banner::Draft {
                folder,
                file_name,
                changed_on_disk,
                ..
            } => {
                if button == 0 {
                    if changed_on_disk {
                        self.open_dialog(Dialog::Confirm(Confirm {
                            title: "Restore Unsaved Text?".into(),
                            message: "The file also changed on disk since this text was written. Restoring replaces the current file text with the recovered text.".into(),
                            danger: false,
                            action: ConfirmAction::DraftConflict {
                                folder: folder.clone(),
                                file_name: file_name.clone(),
                            },
                            input: None,
                        }));
                    } else if self.restore_draft(&folder, &file_name) {
                        self.state.banners.remove(index);
                    }
                } else {
                    let _ = self.store.clear_draft(&folder, &file_name, "");
                    self.state.banners.remove(index);
                }
            }
            Banner::Update { version } => {
                self.state.banners.remove(index);
                if button == 0 {
                    self.open_dialog(Dialog::About);
                } else {
                    self.state.settings.update_dismissed = version;
                    self.mark_settings_dirty();
                }
            }
            Banner::SaveFailed {
                folder, file_name, ..
            } => {
                if button == 0 {
                    self.actions().save_note(&folder, &file_name, false);
                }
                self.state.banners.remove(index);
            }
        }
    }

    fn restore_draft(&mut self, folder: &str, name: &str) -> bool {
        let Some(draft) = self
            .store
            .drafts()
            .into_iter()
            .find(|d| d.folder == folder && d.file_name == name)
        else {
            return false;
        };
        // Where the note itself is now decides how the text can
        // land. In no pool (deleted outside Folio), only in the
        // Archive or Trash (read-only places, never edited in
        // place), or live but unreadable: selecting it and
        // flushing would fail or be refused, drop the banner and
        // strand the text again. Bring the text back as a new
        // live note instead; the archived, trashed or unreadable
        // original stays exactly as it is.
        let live = self
            .state
            .notes
            .iter()
            .find(|note| note.folder == folder && note.file_name == name);
        let bring_back =
            draft.recovered_orphan || live.is_none_or(|note| note.load_error.is_some());
        if bring_back {
            // The note it belonged to is unknown, gone, or cannot
            // be written: keep the text as a new note instead of
            // dropping it into a note that may not be its own.
            self.actions().flush_current();
            let home = if draft.recovered_orphan
                || folder.eq_ignore_ascii_case(crate::model::names::ARCHIVE_FOLDER)
            {
                ""
            } else {
                folder
            };
            return match self.store.create_note(home, &draft.content) {
                Ok(note) => {
                    if self.state.scope.read_only() {
                        self.state.scope = Scope::All;
                    }
                    // The ghost session's text now lives in the
                    // new note; leaving it would keep a dirty
                    // Orphan nothing can reach.
                    self.state.sessions.remove(&format!("{folder}\n{name}"));
                    let id = note.id();
                    self.actions().insert_note(note);
                    self.state.selected = Some(id);
                    self.actions().open_selected(true);
                    let _ = self.store.clear_draft(folder, name, "");
                    true
                }
                Err(_) => false,
            };
        }
        // Live note: leave a read-only scope (or a folder scope
        // the note is not in) first, or the restore is refused
        // and the banner is a dead end. Restore means go to it.
        let in_scope = match &self.state.scope {
            Scope::All => true,
            Scope::NoFolder => folder.is_empty(),
            Scope::Folder(scope_folder) => scope_folder == folder,
            Scope::Trash | Scope::Archive => false,
        };
        if !in_scope {
            self.actions().flush_current();
            self.state.scope = Scope::All;
        }
        self.actions()
            .select(folder.to_string(), name.to_string(), true);
        if self.state.session().is_none_or(|s| s.read_only()) {
            // Keep the draft: clearing it here would destroy the
            // recovery text without applying it anywhere.
            return false;
        }
        if let Some(session) = self.state.session() {
            let caret = draft.content.len();
            session.buffer.set_text(&draft.content);
            session.buffer.set_selection(caret, caret);
            session.history.reset(&draft.content, caret);
        }
        self.mark_edited();
        // Save now instead of clearing the draft and waiting for
        // autosave: the save parks the draft first and clears it
        // only once the note lands, so a crash in between loses
        // nothing.
        self.actions().flush_current();
        // The banner goes only when the save landed. A refused
        // save (conflict, vanished file, write failure) keeps the
        // banner and the parked draft, so Restore can be tried
        // again instead of the text vanishing with the banner.
        self.state
            .session()
            .is_some_and(|s| !s.dirty() && s.save == SaveState::Saved)
    }

    fn menu_item(
        label: &str,
        icon: Option<crate::ui::icons::Icon>,
        action: MenuAction,
    ) -> MenuItem {
        Self::menu_item_hint(label, icon, action, "")
    }

    fn menu_item_hint(
        label: &str,
        icon: Option<crate::ui::icons::Icon>,
        action: MenuAction,
        hint: &str,
    ) -> MenuItem {
        MenuItem {
            label: label.to_string(),
            hint: if hint.is_empty() {
                None
            } else {
                Some(hint.to_string())
            },
            icon,
            danger: false,
            disabled: false,
            checked: false,
            action,
        }
    }

    fn open_note_menu(&mut self, folder: String, name: String, trash: bool) {
        use crate::ui::icons::Icon;
        let pinned = self
            .state
            .notes
            .iter()
            .any(|n| n.folder == folder && n.file_name == name && n.pinned);
        let archived = self.state.scope == Scope::Archive;
        let items = if trash {
            vec![
                Self::menu_item_hint(
                    "Restore",
                    Some(Icon::RotateCcw),
                    MenuAction::RestoreNote,
                    "Ctrl+Shift+T",
                ),
                Self::menu_item("-", None, MenuAction::None),
                MenuItem {
                    danger: true,
                    ..Self::menu_item_hint(
                        "Delete Forever",
                        Some(Icon::Trash2),
                        MenuAction::DeleteForever,
                        "Delete",
                    )
                },
            ]
        } else if archived {
            vec![
                Self::menu_item("Unarchive", Some(Icon::Archive), MenuAction::UnarchiveNote),
                Self::menu_item("Export as HTML", Some(Icon::Upload), MenuAction::ExportHtml),
                Self::menu_item("-", None, MenuAction::None),
                MenuItem {
                    danger: true,
                    ..Self::menu_item_hint(
                        "Move to Trash",
                        Some(Icon::Trash2),
                        MenuAction::TrashNote,
                        "Delete",
                    )
                },
            ]
        } else {
            vec![
                Self::menu_item_hint(
                    if pinned { "Unpin" } else { "Pin" },
                    Some(if pinned { Icon::PinOff } else { Icon::Pin }),
                    MenuAction::Pin,
                    "Ctrl+Shift+P",
                ),
                Self::menu_item("Archive", Some(Icon::Archive), MenuAction::ArchiveNote),
                Self::menu_item("Duplicate", Some(Icon::Files), MenuAction::Duplicate),
                Self::menu_item("Copy Markdown", Some(Icon::Copy), MenuAction::CopyMarkdown),
                Self::menu_item("Export Note…", Some(Icon::Upload), MenuAction::ExportNote),
                Self::menu_item("Export as HTML", Some(Icon::Upload), MenuAction::ExportHtml),
                Self::menu_item(
                    "Download Note",
                    Some(Icon::Download),
                    MenuAction::DownloadNote,
                ),
                Self::menu_item(
                    "Move to Folder",
                    Some(Icon::FolderInput),
                    MenuAction::Submenu,
                ),
                Self::menu_item("-", None, MenuAction::None),
                MenuItem {
                    danger: true,
                    ..Self::menu_item_hint(
                        "Move to Trash",
                        Some(Icon::Trash2),
                        MenuAction::TrashNote,
                        "Delete",
                    )
                },
            ]
        };
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 250.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::Note {
                folder,
                file_name: name,
                trash,
            },
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn open_folder_menu(&mut self, name: String) {
        use crate::ui::icons::Icon;
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 200.0 * self.zoom(),
            items: vec![
                Self::menu_item_hint(
                    "Rename Folder",
                    Some(Icon::Edit2),
                    MenuAction::RenameFolder,
                    "F2",
                ),
                MenuItem {
                    danger: true,
                    ..Self::menu_item(
                        "Delete Folder",
                        Some(Icon::Trash2),
                        MenuAction::DeleteFolder,
                    )
                },
            ],
            active: None,
            submenu: None,
            kind: MenuKind::Folder { name },
            keyboard: false,
            scroll: 0.0,
        });
    }

    /// Right-click on the note list's blank space: create here, in
    /// the current folder or scope. Two items only — the same
    /// menu surface, icons and hints as every other Folio menu.
    fn open_list_blank_menu(&mut self) {
        use crate::ui::icons::Icon;
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 220.0 * self.zoom(),
            items: vec![
                Self::menu_item_hint("New note", Some(Icon::Plus), MenuAction::NewNote, "Ctrl+N"),
                Self::menu_item("New folder", Some(Icon::FolderPlus), MenuAction::NewFolder),
            ],
            active: None,
            submenu: None,
            kind: MenuKind::ListBlank,
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn open_sort_menu(&mut self) {
        let items = [Sort::Created, Sort::Newest, Sort::Oldest, Sort::Az]
            .into_iter()
            .map(|sort| MenuItem {
                checked: self.state.sort == sort,
                ..Self::menu_item(sort.label(), None, MenuAction::Sort(sort))
            })
            .collect();
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 180.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::Sort,
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn open_more_menu(&mut self) {
        use crate::ui::icons::Icon;
        let Some((folder, name)) = self.state.selected.clone() else {
            return;
        };
        let trash = self.state.scope == Scope::Trash;
        let archived = self.state.scope == Scope::Archive;
        let collapsed = self.cache.collapsed;
        let mut items: Vec<MenuItem> = Vec::new();
        // Whatever the command bar could not fit comes first, so a
        // collapsed action always has a menu home.
        if collapsed.undo {
            items.push(Self::menu_item_hint(
                "Undo",
                Some(Icon::Undo2),
                MenuAction::Undo,
                "Ctrl+Z",
            ));
        }
        if collapsed.redo {
            items.push(Self::menu_item_hint(
                "Redo",
                Some(Icon::Redo2),
                MenuAction::Redo,
                "Ctrl+Y",
            ));
        }
        if collapsed.find {
            items.push(Self::menu_item_hint(
                "Find in Note",
                Some(Icon::Search),
                MenuAction::Find,
                "Ctrl+F",
            ));
        }
        if collapsed.pin && !trash && !archived {
            let pinned = self.state.selected_note().is_some_and(|n| n.pinned);
            items.push(Self::menu_item_hint(
                if pinned { "Unpin" } else { "Pin" },
                Some(if pinned { Icon::PinOff } else { Icon::Pin }),
                MenuAction::Pin,
                "Ctrl+Shift+P",
            ));
        }
        if collapsed.folder_pick && !trash && !archived {
            items.push(Self::menu_item(
                "Move to Folder",
                Some(Icon::FolderInput),
                MenuAction::Submenu,
            ));
        }
        if !items.is_empty() {
            items.push(Self::menu_item("-", None, MenuAction::None));
        }
        items.push(MenuItem {
            checked: self.state.focus_mode,
            ..Self::menu_item_hint(
                "Focus Mode",
                Some(Icon::Maximize),
                MenuAction::FocusMode,
                "Ctrl+Shift+F",
            )
        });
        items.push(Self::menu_item(
            "Previous Versions",
            Some(Icon::History),
            MenuAction::PreviousVersions,
        ));
        items.push(Self::menu_item_hint(
            "Daily Note",
            Some(Icon::FileText),
            MenuAction::DailyNote,
            "Ctrl+Shift+D",
        ));
        items.push(Self::menu_item("-", None, MenuAction::None));
        let troubled = self.state.session().is_some_and(|s| {
            matches!(
                s.save,
                crate::app::state::SaveState::Conflict | crate::app::state::SaveState::Orphan
            )
        });
        if troubled && !trash {
            items.push(Self::menu_item(
                "Reload from Disk",
                Some(Icon::RotateCcw),
                MenuAction::ReloadNote,
            ));
            items.push(Self::menu_item(
                "Overwrite File",
                Some(Icon::Download),
                MenuAction::OverwriteNote,
            ));
            items.push(Self::menu_item(
                "Save a Copy",
                Some(Icon::Files),
                MenuAction::SaveCopy,
            ));
            items.push(Self::menu_item("-", None, MenuAction::None));
        }
        if trash {
            items.push(Self::menu_item_hint(
                "Restore",
                Some(Icon::RotateCcw),
                MenuAction::RestoreNote,
                "Ctrl+Shift+T",
            ));
            items.push(MenuItem {
                danger: true,
                ..Self::menu_item_hint(
                    "Delete Forever",
                    Some(Icon::Trash2),
                    MenuAction::DeleteForever,
                    "Delete",
                )
            });
        } else if archived {
            items.push(Self::menu_item(
                "Unarchive",
                Some(Icon::Archive),
                MenuAction::UnarchiveNote,
            ));
            items.push(Self::menu_item(
                "Export as HTML",
                Some(Icon::Upload),
                MenuAction::ExportHtml,
            ));
            items.push(Self::menu_item("-", None, MenuAction::None));
            items.push(MenuItem {
                danger: true,
                ..Self::menu_item_hint(
                    "Move to Trash",
                    Some(Icon::Trash2),
                    MenuAction::TrashNote,
                    "Delete",
                )
            });
        } else {
            items.push(Self::menu_item(
                "Archive",
                Some(Icon::Archive),
                MenuAction::ArchiveNote,
            ));
            items.push(Self::menu_item(
                "Duplicate",
                Some(Icon::Files),
                MenuAction::Duplicate,
            ));
            items.push(Self::menu_item(
                "Copy Markdown",
                Some(Icon::Copy),
                MenuAction::CopyMarkdown,
            ));
            items.push(Self::menu_item(
                "Export Note…",
                Some(Icon::Upload),
                MenuAction::ExportNote,
            ));
            items.push(Self::menu_item(
                "Export as HTML",
                Some(Icon::Upload),
                MenuAction::ExportHtml,
            ));
            items.push(Self::menu_item(
                "Download Note",
                Some(Icon::Download),
                MenuAction::DownloadNote,
            ));
            items.push(Self::menu_item(
                "Import Folder…",
                Some(Icon::FolderInput),
                MenuAction::ImportFolder,
            ));
            items.push(Self::menu_item("-", None, MenuAction::None));
            items.push(MenuItem {
                danger: true,
                ..Self::menu_item_hint(
                    "Move to Trash",
                    Some(Icon::Trash2),
                    MenuAction::TrashNote,
                    "Delete",
                )
            });
        }
        self.state.menu = Some(Menu {
            x: (self.mouse.x - 250.0 * self.zoom()).max(8.0),
            y: self.mouse.y,
            width: 250.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::Note {
                folder,
                file_name: name,
                trash,
            },
            keyboard: false,
            scroll: 0.0,
        });
    }

    /// Formatting tools that did not fit the toolbar rows.
    fn open_toolbar_menu(&mut self) {
        let items: Vec<MenuItem> = self
            .cache
            .toolbar_hidden
            .iter()
            .filter_map(|&index| {
                let (label, hint) = editor::TOOL_LABELS.get(index).copied().flatten()?;
                Some(Self::menu_item_hint(
                    label,
                    None,
                    MenuAction::ToolbarTool(index),
                    hint,
                ))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        self.state.menu = Some(Menu {
            x: (self.mouse.x - 220.0 * self.zoom()).max(8.0),
            y: self.mouse.y,
            width: 220.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::Toolbar,
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn open_folder_pick_menu(&mut self) {
        use crate::ui::icons::Icon;
        if self.state.scope.read_only() {
            return;
        }
        let Some((folder, name)) = self.state.selected.clone() else {
            return;
        };
        let mut items = vec![MenuItem {
            checked: folder.is_empty(),
            ..Self::menu_item(
                "No folder",
                Some(Icon::Folder),
                MenuAction::MoveToFolder(String::new()),
            )
        }];
        for info in &self.state.folders {
            items.push(MenuItem {
                checked: info.name == folder,
                ..Self::menu_item(
                    &info.name.clone(),
                    Some(Icon::Folder),
                    MenuAction::MoveToFolder(info.name.clone()),
                )
            });
        }
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 220.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::MoveTo {
                folder,
                file_name: name,
            },
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn open_editor_text_menu(&mut self) {
        use crate::ui::icons::Icon;
        let has_selection = self
            .state
            .session()
            .is_some_and(|s| s.buffer.has_selection());
        let read_only =
            self.state.session().is_some_and(|s| s.read_only()) || self.state.scope.read_only();
        let mut items = vec![
            MenuItem {
                disabled: !has_selection || read_only,
                ..Self::menu_item_hint("Cut", Some(Icon::Scissors), MenuAction::Cut, "Ctrl+X")
            },
            MenuItem {
                disabled: !has_selection,
                ..Self::menu_item_hint("Copy", Some(Icon::Copy), MenuAction::Copy, "Ctrl+C")
            },
            MenuItem {
                disabled: read_only,
                ..Self::menu_item_hint(
                    "Paste",
                    Some(Icon::ClipboardPaste),
                    MenuAction::Paste,
                    "Ctrl+V",
                )
            },
            Self::menu_item_hint("Select All", None, MenuAction::SelectAll, "Ctrl+A"),
        ];
        // Spelling suggestions for the word under the caret.
        if self.state.settings.spell_check && !read_only {
            if let Some((word, suggestions)) = self.spell_suggestions() {
                items.push(Self::menu_item("-", None, MenuAction::None));
                for suggestion in suggestions {
                    items.push(Self::menu_item(
                        &suggestion.clone(),
                        Some(Icon::Check),
                        MenuAction::SpellFix(suggestion),
                    ));
                }
                items.push(Self::menu_item(
                    &format!("Add “{word}” to Dictionary"),
                    None,
                    MenuAction::SpellAdd(word.clone()),
                ));
                items.push(Self::menu_item(
                    &format!("Ignore “{word}”"),
                    None,
                    MenuAction::SpellIgnore(word),
                ));
            }
        }
        self.state.menu = Some(Menu {
            x: self.mouse.x,
            y: self.mouse.y,
            width: 240.0 * self.zoom(),
            items,
            active: None,
            submenu: None,
            kind: MenuKind::EditorText,
            keyboard: false,
            scroll: 0.0,
        });
    }

    fn spell_suggestions(&mut self) -> Option<(String, Vec<String>)> {
        // The word under the pointer, not wherever the caret sits:
        // right-clicking a misspelling must offer its fixes.
        let caret = self
            .editor_offset(self.mouse)
            .unwrap_or_else(|| self.state.session().map_or(0, |s| s.buffer.caret()));
        let session = self.state.session()?;
        let (start, end) = self
            .spell_ranges
            .iter()
            .find(|(s, e)| caret >= *s && caret <= *e)
            .copied()?;
        // The marks may be from before the last edit; a range that no
        // longer falls on characters is not offered.
        let word = session.buffer.text().get(start..end)?.to_string();
        self.spell_target = Some((start, end, word.clone()));
        if self.checker.is_none() {
            self.checker = spell::Spell::new();
        }
        let suggestions = self
            .checker
            .as_ref()
            .map(|c| c.suggest(&word))
            .unwrap_or_default();
        Some((word, suggestions.into_iter().take(5).collect()))
    }

    fn menu_pick(&mut self, index: usize, submenu: bool) {
        let Some(menu) = self.state.menu.clone() else {
            return;
        };
        let items = if submenu {
            menu.submenu
                .as_ref()
                .map(|s| s.items.clone())
                .unwrap_or_default()
        } else {
            menu.items.clone()
        };
        let Some(item) = items.get(index).cloned() else {
            return;
        };
        if item.disabled || item.label == "-" {
            return;
        }
        if item.action == MenuAction::Submenu {
            self.open_move_submenu(&menu);
            self.ask_frame();
            return;
        }
        self.state.menu = None;
        self.menu_action(&menu.kind, item.action);
        self.ask_frame();
    }

    fn open_move_submenu(&mut self, menu: &Menu) {
        use crate::ui::icons::Icon;
        let MenuKind::Note {
            folder, file_name, ..
        } = &menu.kind
        else {
            return;
        };
        let mut items = vec![MenuItem {
            checked: folder.is_empty(),
            ..Self::menu_item(
                "No folder",
                Some(Icon::Folder),
                MenuAction::MoveToFolder(String::new()),
            )
        }];
        for info in &self.state.folders {
            items.push(MenuItem {
                checked: &info.name == folder,
                ..Self::menu_item(
                    &info.name.clone(),
                    Some(Icon::Folder),
                    MenuAction::MoveToFolder(info.name.clone()),
                )
            });
        }
        let zoom = self.zoom();
        if let Some(open) = &mut self.state.menu {
            open.submenu = Some(Box::new(Menu {
                x: open.x + open.width + 4.0,
                y: open.y,
                width: 200.0 * zoom,
                items,
                active: None,
                submenu: None,
                kind: MenuKind::MoveTo {
                    folder: folder.clone(),
                    file_name: file_name.clone(),
                },
                keyboard: false,
                scroll: 0.0,
            }));
        }
    }

    fn menu_action(&mut self, kind: &MenuKind, action: MenuAction) {
        match (kind, action) {
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::Pin,
            ) => self.actions().toggle_pin(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::Duplicate,
            ) => self.actions().duplicate(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::CopyMarkdown,
            ) => {
                // copy_markdown toasts only when the clipboard took it.
                self.actions().copy_markdown(folder, file_name);
            }
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::ExportNote,
            ) => self.actions().export_note(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::DownloadNote,
            ) => {
                // download_note toasts the path, or notices the failure.
                self.actions().download_note(folder, file_name);
            }
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::TrashNote,
            ) => self.trash_instant(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::ArchiveNote,
            ) => {
                let answer = self.actions().archive_note(folder, file_name);
                self.show_adapter(answer);
            }
            (MenuKind::Note { file_name, .. }, MenuAction::UnarchiveNote) => {
                let answer = self.actions().unarchive_note(file_name);
                self.show_adapter(answer);
            }
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::ExportHtml,
            ) => {
                let answer = adapter::export_html(&self.store, folder, file_name);
                self.show_adapter(answer);
            }
            (_, MenuAction::NewNote) => {
                self.actions().new_note();
                self.state.focus = Focus::Editor;
            }
            (_, MenuAction::NewFolder) => {
                self.state.folder_name.clear();
                self.state.folder_edit = crate::ui::core::FieldEdit::default();
                self.open_dialog(Dialog::FolderForm { error: None });
                self.state.focus = Focus::FolderName;
            }
            (_, MenuAction::ImportFolder) => {
                self.start_import_folder();
            }
            (_, MenuAction::DailyNote) => {
                self.actions().daily_note();
                self.state.focus = Focus::Editor;
            }
            (_, MenuAction::Undo) => self.undo(),
            (_, MenuAction::Redo) => self.redo(),
            (_, MenuAction::Find) => self.open_find(),
            (_, MenuAction::ToolbarTool(index)) => self.toolbar(index),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::ReloadNote,
            ) => self.actions().reload_note(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::OverwriteNote,
            ) => self.actions().overwrite_note(folder, file_name),
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::SaveCopy,
            ) => self.actions().save_copy(folder, file_name),
            (MenuKind::Note { file_name, .. }, MenuAction::RestoreNote) => {
                if self.actions().restore_note(file_name) && self.state.dialog.is_none() {
                    self.toast("Note restored");
                }
            }
            (MenuKind::Note { file_name, .. }, MenuAction::DeleteForever) => {
                self.delete_forever_confirm(file_name.clone());
            }
            (MenuKind::MoveTo { folder, file_name }, MenuAction::MoveToFolder(dest)) => {
                if &dest != folder {
                    self.actions().move_note(folder, file_name, &dest);
                }
            }
            (MenuKind::Folder { name }, MenuAction::RenameFolder) => {
                self.state.confirm_edit = crate::ui::core::FieldEdit::all(&name.clone());
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Rename Folder".into(),
                    message: "The notes inside stay where they are.".into(),
                    danger: false,
                    action: ConfirmAction::RenameFolder { name: name.clone() },
                    input: Some(name.clone()),
                }));
                self.state.focus = Focus::Dialog;
            }
            (MenuKind::Folder { name }, MenuAction::DeleteFolder) => {
                let note_names: Vec<String> = self
                    .state
                    .notes
                    .iter()
                    .filter(|n| &n.folder == name)
                    .map(|n| n.file_name.clone())
                    .collect();
                let count = note_names.len();
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Delete Folder?".into(),
                    message: format!(
                        "“{name}” will be deleted. Its {count} {} move to No folder.",
                        if count == 1 { "note" } else { "notes" }
                    ),
                    danger: true,
                    action: ConfirmAction::DeleteFolder {
                        name: name.clone(),
                        note_names,
                    },
                    input: None,
                }));
            }
            (_, MenuAction::Sort(sort)) => {
                self.state.sort = sort;
                self.actions().ensure_selection();
                adapter::save_view_prefs(&mut self.state);
                self.mark_settings_dirty();
            }
            (_, MenuAction::FocusMode) => {
                self.state.focus_mode = !self.state.focus_mode;
            }
            (
                MenuKind::Note {
                    folder, file_name, ..
                },
                MenuAction::PreviousVersions,
            ) => self.open_versions(folder.clone(), file_name.clone()),
            (_, MenuAction::Cut) => self.cut(),
            (_, MenuAction::Copy) => self.copy(),
            (_, MenuAction::Paste) => self.paste(),
            (_, MenuAction::SelectAll) => {
                if let Some(session) = self.state.session() {
                    session.buffer.select_all();
                }
            }
            (_, MenuAction::SpellFix(word)) => self.spell_fix(&word),
            (_, MenuAction::SpellAdd(word)) => {
                if let Some(checker) = &self.checker {
                    checker.add(&word);
                }
                self.spell_key.clear();
                self.run_spell();
            }
            (_, MenuAction::SpellIgnore(word)) => {
                if let Some(checker) = &self.checker {
                    checker.ignore(&word);
                }
                self.spell_key.clear();
                self.run_spell();
            }
            _ => {}
        }
    }

    fn open_versions(&mut self, folder: String, name: String) {
        let list = self.store.revisions(&folder, &name);
        self.state.versions_list = list
            .into_iter()
            .map(|r| {
                let label = if r.is_binary {
                    format!("{} (original file)", r.created_at)
                } else {
                    r.created_at.clone()
                };
                (r.id, label, format!("{} bytes", r.size_bytes))
            })
            .collect();
        self.open_dialog(Dialog::Versions {
            folder,
            file_name: name,
        });
    }

    /// Put `word` in place of the misspelling the menu was opened on, if
    /// that text is still exactly there.
    fn spell_fix(&mut self, word: &str) {
        let Some((start, end, shown)) = self.spell_target.take() else {
            return;
        };
        let Some(session) = self.state.session() else {
            return;
        };
        if session.buffer.text().get(start..end) != Some(shown.as_str()) {
            return;
        }
        self.edit(|session| {
            session.buffer.replace_range(start, end, word);
        });
    }
}

impl App {
    /// Run a command-palette command by id (see ui::core::COMMANDS).
    fn run_command(&mut self, id: &str) {
        match id {
            "new-note" => {
                self.actions().new_note();
                self.state.focus = Focus::Editor;
            }
            "daily-note" => {
                self.actions().daily_note();
                self.state.focus = Focus::Editor;
            }
            "preferences" => self.open_dialog(Dialog::Preferences { page: 0 }),
            "shortcuts" => self.open_dialog(Dialog::Shortcuts),
            "about" => self.open_dialog(Dialog::About),
            "focus-mode" => self.state.focus_mode = !self.state.focus_mode,
            "cycle-view" => {
                let next = match self.state.settings.view_mode.as_str() {
                    "edit" => "split",
                    "split" => "preview",
                    _ => "edit",
                };
                self.state.settings.view_mode = next.into();
                self.mark_settings_dirty();
            }
            "pin" => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    if !self.state.scope.read_only() {
                        self.actions().toggle_pin(&folder, &name);
                    }
                }
            }
            "archive" => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    let answer = if self.state.scope == Scope::Archive {
                        self.actions().unarchive_note(&name)
                    } else if self.state.scope == Scope::Trash {
                        adapter::AdapterAnswer::Toast(
                            "Restore the note first, then archive it.".to_string(),
                        )
                    } else {
                        self.actions().archive_note(&folder, &name)
                    };
                    self.show_adapter(answer);
                }
            }
            "trash" => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    if self.state.scope == Scope::Trash {
                        self.delete_forever_confirm(name);
                    } else {
                        self.trash_instant(&folder, &name);
                    }
                }
            }
            "restore-last" => {
                if let Some(note) = self.state.trash.first() {
                    let name = note.file_name.clone();
                    if self.actions().restore_note(&name) && self.state.dialog.is_none() {
                        self.toast("Note restored");
                    }
                } else {
                    self.toast("Trash is empty");
                }
            }
            "empty-trash" => {
                if self.state.trash.is_empty() {
                    self.toast("Trash is empty");
                } else {
                    let pinned: Vec<(String, String)> = self
                        .state
                        .trash
                        .iter()
                        .map(|n| (n.file_name.clone(), n.content_hash.clone()))
                        .collect();
                    let count = pinned.len();
                    self.open_dialog(Dialog::Confirm(Confirm {
                        title: "Empty Trash?".into(),
                        message: format!(
                            "All {count} {} in Trash will be deleted forever. This cannot be undone.",
                            if count == 1 { "note" } else { "notes" }
                        ),
                        danger: true,
                        action: ConfirmAction::EmptyTrash { pinned },
                        input: None,
                    }));
                }
            }
            "new-folder" => {
                self.state.folder_name.clear();
                self.state.folder_edit = crate::ui::core::FieldEdit::default();
                self.open_dialog(Dialog::FolderForm { error: None });
                self.state.focus = Focus::FolderName;
            }
            "import-folder" => {
                self.start_import_folder();
            }
            "export-html" => {
                if let Some((folder, name)) = self.state.selected.clone() {
                    let answer = adapter::export_html(&self.store, &folder, &name);
                    self.show_adapter(answer);
                }
            }
            "find" => self.open_find(),
            _ => {}
        }
        self.ask_frame();
    }

    fn dialog_action(&mut self, act: DlgAct) {
        match act {
            DlgAct::Close | DlgAct::Cancel => {
                self.close_dialog();
            }
            DlgAct::Confirm => self.confirm_dialog(),
            DlgAct::Page(page) => {
                if let Some(Dialog::Preferences { page: current }) = &mut self.state.dialog {
                    if *current != page {
                        *current = page;
                        // A new page starts at the top, with its
                        // initial focus on the first frame.
                        self.state.dialog_scroll = 0.0;
                        self.dlg_focus = None;
                        self.dialog_focus_pending = true;
                        self.dialog_scroll_view = None;
                    }
                }
            }
            // A text field act only takes keyboard focus (set by the
            // press or by Tab); there is nothing to activate.
            DlgAct::Field => {}
            DlgAct::Preset(index) => {
                if let Some(preset) = crate::model::settings::PRESETS.get(index) {
                    preset.apply(&mut self.state.settings);
                    self.cache.lines.clear();
                    self.mark_settings_dirty();
                }
            }
            DlgAct::Palette(id) => {
                self.state.settings.palette = id.to_string();
                self.mark_settings_dirty();
            }
            DlgAct::Mode(dark) => {
                self.state.settings.theme = if dark { "dark".into() } else { "light".into() };
                self.mark_settings_dirty();
            }
            DlgAct::Toggle(kind) => {
                match kind {
                    ToggleKind::UiBold => {
                        self.state.settings.ui_bold = !self.state.settings.ui_bold
                    }
                    ToggleKind::SpellCheck => {
                        self.state.settings.spell_check = !self.state.settings.spell_check;
                        self.spell_key.clear();
                        self.spell_dirty_since = Some(Instant::now());
                    }
                    ToggleKind::LineNumbers => {
                        self.state.settings.line_numbers = !self.state.settings.line_numbers
                    }
                    ToggleKind::UpdateCheck => {
                        self.state.settings.update_check = !self.state.settings.update_check
                    }
                }
                self.mark_settings_dirty();
            }
            DlgAct::EditorFont(family) => {
                self.state.settings.editor_font_family = family.to_string();
                self.cache.lines.clear();
                self.mark_settings_dirty();
            }
            DlgAct::BackupRestore => {
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Restore from Backup?".into(),
                    message: "Notes in the backup that are missing will be added back. Nothing you have now is overwritten.".into(),
                    danger: false,
                    action: ConfirmAction::RestoreBackup,
                    input: None,
                }));
            }
            DlgAct::BackupCopy => {
                let store = self.store.clone();
                let receiver = self.pool.run(move || {
                    Done::Export(
                        store
                            .save_backup_copy_report(shell::documents_dir().as_deref())
                            .map(|report| report.message)
                            .map_err(|e| e.to_string()),
                    )
                });
                self.jobs.push(receiver);
            }
            DlgAct::ExportFiles => {
                let store = self.store.clone();
                let receiver = self
                    .pool
                    .run(move || Done::Export(store.export_all().map_err(|e| e.to_string())));
                self.jobs.push(receiver);
            }
            DlgAct::ImportFolder => {
                self.start_import_folder();
            }
            DlgAct::ExportHtml => {
                let answer = adapter::export_all_html(&self.store);
                self.show_adapter(answer);
            }
            DlgAct::SettingsExport => {
                let answer = adapter::export_settings(&self.store);
                self.show_adapter(answer);
            }
            DlgAct::SettingsImport => {
                if let Some(answer) = adapter::import_settings(&self.store, &mut self.state) {
                    self.show_adapter(answer);
                }
            }
            DlgAct::SettingsReset => {
                self.open_dialog(Dialog::Confirm(Confirm {
                    title: "Reset Settings?".into(),
                    message: "Every setting goes back to its default. Your notes are not touched."
                        .into(),
                    danger: false,
                    action: ConfirmAction::ResetSettings,
                    input: None,
                }));
            }
            DlgAct::OpenDataFolder => {
                if !shell::open_folder(&self.folder) {
                    self.toast("Could not open the data folder");
                }
            }
            DlgAct::OpenNotesFolder => {
                if !shell::open_folder(&self.folder.join("Notes")) {
                    self.toast("Could not open the Notes folder");
                }
            }
            DlgAct::UpdateCheck => self.start_update_check(true),
            DlgAct::UpdateInstall => self.start_update_install(),
            DlgAct::UpdateCancel => {
                self.update_cancel
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            DlgAct::UpdateViewRelease => {
                let url = self
                    .state
                    .update
                    .release()
                    .map(|r| r.html_url.clone())
                    .unwrap_or_else(|| crate::model::update::RELEASES_PAGE.to_string());
                if !shell::open_url(&url) {
                    self.toast("Could not open GitHub");
                }
            }
            DlgAct::OpenShortcuts => self.open_dialog(Dialog::Shortcuts),
            DlgAct::OpenPreferences => self.open_dialog(Dialog::Preferences { page: 0 }),
            DlgAct::Support => {
                if !shell::open_url("https://t.me/AskKawaBot") {
                    self.toast("Could not open Telegram — support is @AskKawaBot");
                }
            }
            DlgAct::Github => {
                if !shell::open_url("https://github.com/iK4w4/Folio") {
                    self.toast("Could not open GitHub");
                }
            }
            DlgAct::QuickPick(index) => {
                if let Some(Dialog::QuickSwitcher { query, .. }) = &self.state.dialog.clone() {
                    // The same rows the switcher drew, so the row
                    // clicked is the note opened or command run.
                    match dialogs::quick_rows(&self.state, query).get(index) {
                        Some(dialogs::QuickRow::Note(i)) => {
                            if let Some(note) = self
                                .state
                                .notes
                                .get(*i)
                                .map(|note| (note.folder.clone(), note.file_name.clone()))
                            {
                                self.close_dialog();
                                self.actions().select(note.0, note.1, true);
                                self.state.focus = Focus::Editor;
                            }
                        }
                        Some(dialogs::QuickRow::Command(id)) => {
                            let id = *id;
                            self.close_dialog();
                            self.run_command(id);
                        }
                        None => {}
                    }
                }
            }
            DlgAct::VersionRestore(index) => {
                if let Some(Dialog::Versions { folder, file_name }) = self.state.dialog.clone() {
                    if let Some((id, _, _)) = self.state.versions_list.get(index).cloned() {
                        match self.store.read_revision(&folder, &file_name, &id) {
                            Ok(text) => {
                                self.close_dialog();
                                self.actions()
                                    .select(folder.clone(), file_name.clone(), true);
                                if self.state.scope.read_only()
                                    || self.state.session().is_none_or(|s| s.read_only())
                                {
                                    self.toast("Restore the note first, then restore a version");
                                } else if let Some(session) = self.state.session() {
                                    let caret = text.len();
                                    session.buffer.set_text(&text);
                                    session.buffer.set_selection(caret, caret);
                                    session.history.record(
                                        &text,
                                        caret,
                                        caret,
                                        crate::model::history::Kind::Other,
                                        true,
                                    );
                                    session.dirty_since = Some(Instant::now());
                                    self.mark_edited();
                                    self.toast("Previous version restored");
                                }
                            }
                            Err(error) => {
                                self.open_dialog(Dialog::Notice {
                                    title: "Restore Failed".into(),
                                    message: actions::plain_error(&error),
                                });
                            }
                        }
                    }
                }
            }
            // Sliders are driven by pointer drag (mouse_down/move/up) and
            // by arrow keys; activating one changes nothing by itself.
            DlgAct::SliderZoom | DlgAct::SliderGlass | DlgAct::SliderSize => {}
        }
        self.ask_frame();
    }

    fn confirm_dialog(&mut self) {
        let Some(Dialog::Confirm(confirm)) = self.state.dialog.clone() else {
            // Folder form confirm.
            if matches!(self.state.dialog, Some(Dialog::FolderForm { .. })) {
                let name = self.state.folder_name.trim().to_string();
                if name.is_empty() {
                    // The CONFIRM button is disabled then; Enter
                    // and a click on it do nothing either.
                    return;
                }
                match self.actions().create_folder(&name) {
                    Ok(()) => {
                        self.close_dialog();
                        self.change_scope(Scope::Folder(name));
                        self.state.focus = Focus::List;
                    }
                    Err(error) => {
                        self.open_dialog(Dialog::FolderForm { error: Some(error) });
                    }
                }
            }
            return;
        };
        self.close_dialog();
        match confirm.action {
            ConfirmAction::TrashNote { folder, file_name } => {
                self.trash_instant(&folder, &file_name);
            }
            ConfirmAction::ResetSettings => {
                let answer = adapter::reset_settings(&self.store, &mut self.state);
                self.refresh_theme();
                self.cache.lines.clear();
                self.show_adapter(answer);
            }
            ConfirmAction::DeleteForever {
                file_name,
                content_hash,
            } => {
                if self.actions().delete_forever(&file_name, &content_hash)
                    && self.state.dialog.is_none()
                {
                    self.toast("Deleted forever");
                }
            }
            ConfirmAction::EmptyTrash { pinned } => {
                let emptied = self.actions().empty_trash(&pinned);
                if self.state.dialog.is_none() {
                    if emptied {
                        self.toast("Trash emptied");
                    } else if !self.state.trash.is_empty() {
                        self.toast(
                            "Deleted the notes that were in Trash when you confirmed — newer arrivals were kept",
                        );
                    }
                }
            }
            ConfirmAction::DeleteFolder { name, note_names } => {
                if self.actions().delete_folder(&name, &note_names) && self.state.dialog.is_none() {
                    self.toast("Folder deleted — its notes moved to No folder");
                }
            }
            ConfirmAction::RenameFolder { name } => {
                let new_name = confirm.input.unwrap_or_default();
                self.actions().rename_folder(&name, &new_name);
            }
            ConfirmAction::DraftConflict {
                folder,
                file_name: name,
            } => {
                if self.restore_draft(&folder, &name) {
                    // Only a restore that landed drops the banner;
                    // a refused one keeps it, like the plain
                    // Restore button.
                    self.state.banners.retain(|b| !matches!(b, Banner::Draft { folder: f, file_name: n, .. } if f == &folder && n == &name));
                }
            }
            ConfirmAction::CloseUnsaved => {
                if let Some(window) = self.window {
                    self.close_inner(window, true);
                }
            }
            ConfirmAction::RestoreBackup => {
                let store = self.store.clone();
                let receiver = self.pool.run(move || {
                    Done::RestoreBackup(store.restore_backup().map_err(|e| e.to_string()))
                });
                self.jobs.push(receiver);
                self.toast("Restoring from backup…");
            }
        }
        self.ask_frame();
    }
}

impl App {
    /// Run one edit on the open note: record history, mark dirty, redraw.
    fn edit(&mut self, change: impl FnOnce(&mut NoteSession)) {
        self.edit_kind(crate::model::history::Kind::Other, true, change);
    }

    fn edit_kind(
        &mut self,
        kind: crate::model::history::Kind,
        force: bool,
        change: impl FnOnce(&mut NoteSession),
    ) {
        if self.state.scope.read_only() {
            return;
        }
        let Some(session) = self.state.session() else {
            return;
        };
        if session.read_only() {
            return;
        }
        // The revision says whether the text changed, so a keystroke costs
        // no copies of the whole note.
        let before_revision = session.buffer.revision();
        let before_caret = session.buffer.caret();
        let before_anchor = session.buffer.anchor();
        change(session);
        let after_caret = session.buffer.caret();
        let after_anchor = session.buffer.anchor();
        let changed = session.buffer.revision() != before_revision;
        if changed {
            session.history.record_selection(
                session.buffer.text(),
                (before_anchor, before_caret),
                (after_anchor, after_caret),
                kind,
                force,
            );
            session.dirty_since = Some(Instant::now());
            self.mark_edited();
        }
        self.caret_since = Instant::now();
        // Typing, pasting and every other edit keep the caret in view.
        if changed || after_caret != before_caret {
            self.scroll_caret_into_view();
        }
        self.ask_frame();
    }

    fn insert_text(&mut self, text: &str) {
        // Preview is for reading, whichever path the text took
        // (typing, IME commit, paste): never edit unseen text.
        if self.state.settings.view_mode == "preview" {
            return;
        }
        let text = text.to_string();
        self.edit_kind(crate::model::history::Kind::Type, false, |session| {
            session.buffer.insert(&text);
        });
    }

    /// Finish a composition in place, before a click or a focus loss
    /// moves the caret: the half-typed word is inserted directly
    /// where typing was going, then the composition is cancelled.
    /// Asking the IME to complete instead (`CPS_COMPLETE`) only parks
    /// the commit in a later `WM_IME_COMPOSITION`, which lands after
    /// the click has already moved the caret — the word would arrive
    /// at the click point, not where it was typed. Cancelling after
    /// the direct insert tells the IME the composition is over
    /// without asking it for a result string, so nothing is owed.
    /// Not yet proven against a real IME on Windows.
    fn finish_composition(&mut self, window: Window) {
        if !self.ime.is_composing() {
            return;
        }
        let text = self.ime.text().to_string();
        self.ime.on_end();
        self.ime_candidate = None;
        if !text.is_empty() {
            // The same routing a committed composition takes.
            if self.state.focus == Focus::Editor
                && self.state.menu.is_none()
                && self.state.dialog.is_none()
            {
                self.insert_text(&text);
            } else {
                for ch in text.chars() {
                    self.type_char(ch);
                }
            }
        }
        ime::cancel(window.0);
    }

    fn undo(&mut self) {
        if self.state.scope.read_only() || self.state.session().is_some_and(|s| s.read_only()) {
            return;
        }
        let mut done = false;
        if let Some(session) = self.state.session() {
            if let Some((text, anchor, caret)) = session.history.undo_selection() {
                session.buffer.set_text(&text);
                session.buffer.set_selection(anchor, caret);
                session.dirty_since = Some(Instant::now());
                done = true;
            }
        }
        if done {
            self.mark_edited();
            // The caret may land far from the current view (the
            // toolbar button especially: no key handler scrolls for
            // it), so bring it back on screen.
            self.scroll_caret_into_view();
        }
        self.ask_frame();
    }

    fn redo(&mut self) {
        if self.state.scope.read_only() || self.state.session().is_some_and(|s| s.read_only()) {
            return;
        }
        let mut done = false;
        if let Some(session) = self.state.session() {
            if let Some((text, anchor, caret)) = session.history.redo_selection() {
                session.buffer.set_text(&text);
                session.buffer.set_selection(anchor, caret);
                session.dirty_since = Some(Instant::now());
                done = true;
            }
        }
        if done {
            self.mark_edited();
            self.scroll_caret_into_view();
        }
        self.ask_frame();
    }

    fn cut(&mut self) {
        let selected = self.state.session().and_then(|s| {
            let text = s.buffer.selected_text();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        });
        if let Some(text) = selected {
            if !clipboard::set_text(&text) {
                // The clipboard refused: deleting now would lose
                // the text outright.
                self.toast("Could not copy — nothing was cut");
                return;
            }
            // Cut is its own undo step, never merged with typing.
            self.edit_kind(crate::model::history::Kind::Delete, true, |session| {
                session.buffer.delete_selection();
            });
        }
    }

    fn copy(&mut self) {
        // Copy with no selection copies nothing and leaves the clipboard
        // alone.
        if let Some(session) = self.state.session() {
            let text = session.buffer.selected_text();
            if !text.is_empty() {
                clipboard::set_text(text);
            }
        }
    }

    fn paste(&mut self) {
        // A picture on the clipboard pastes as a picture: kept
        // in Notes/assets/ and linked at the caret. Text is the
        // fallback, so Ctrl+V never does nothing when there was
        // text to paste.
        if self.can_edit_open_note()
            && clipboard::has_image()
            && let Some(image) = clipboard::get_image()
        {
            let notes_dir = self.folder.join("Notes");
            match assets::save_pasted_png(&notes_dir, &image.png) {
                Ok(saved) => {
                    self.insert_picture_link(&saved);
                    return;
                }
                Err(error) => {
                    // The picture could not be kept, but a clipboard
                    // can hold text beside an image: fall through so
                    // Ctrl+V still pastes the text instead of doing
                    // nothing.
                    self.toast(format!("Could not keep the pasted picture: {error}"));
                }
            }
        }
        if let Some(text) = clipboard::get_text() {
            if !text.is_empty() {
                // Paste is its own undo step, never merged with typing.
                self.edit_kind(crate::model::history::Kind::Other, true, |session| {
                    session.buffer.insert(&text);
                });
            }
        }
    }

    /// Byte offset under a point in the editor, from the last frame's rows.
    fn editor_offset(&mut self, point: Point) -> Option<usize> {
        let rect = self.cache.text_rect;
        if rect.width <= 0.0 {
            return None;
        }
        let y = point.y - rect.top() + self.cache.scroll;
        let (start, end, top, _) = editor_row_at(&self.cache.rows, y)?;
        let font = editor::editor_font(&self.state, self.zoom());
        let session = self.state.selected_session()?;
        // Rows are from the last frame; text changed since must not be cut
        // mid-character.
        let text = session.buffer.text().get(start..end)?;
        let text_engine = self.text.as_ref()?;
        let layout = text_engine
            .layout_styled(
                text,
                font,
                rect.width,
                crate::sys::text::Wrap::AtWords,
                crate::sys::text::Direction::of(text),
                Some(crate::model::caret::line_height(font.size)),
                &[],
            )
            .ok()?;
        let hit = layout.hit(point.x - rect.left(), y - top).ok()?;
        // DirectWrite reports the character under the point and whether
        // the point is on its trailing half; the caret then goes after the
        // whole character, however many units it spans.
        let position = hit.position as usize + if hit.trailing { hit.length as usize } else { 0 };
        let byte = crate::textedit::buffer::utf16_to_byte(text, position);
        Some(start + byte)
    }

    fn editor_click(&mut self, point: Point, extend: bool) {
        let Some(offset) = self.editor_offset(point) else {
            return;
        };
        if let Some(session) = self.state.session() {
            if extend {
                let anchor = session.buffer.anchor();
                session.buffer.set_selection(anchor, offset);
            } else {
                session.buffer.set_selection(offset, offset);
            }
        }
        self.caret_since = Instant::now();
        self.ask_frame();
    }

    fn editor_double_click(&mut self, point: Point) {
        let Some(offset) = self.editor_offset(point) else {
            return;
        };
        if let Some(session) = self.state.session() {
            session.buffer.select_word_at(offset);
        }
        self.ask_frame();
    }

    fn preview_click(&mut self, point: Point) {
        // Task checkboxes are recorded as Toolbar hits with the source
        // line encoded; plain preview clicks do nothing. The preview's
        // scroll region is registered over the whole pane after the
        // checkboxes, so scan for the checkbox under the point instead
        // of taking the topmost hit.
        let code = self
            .hits
            .0
            .iter()
            .rev()
            .find(|(rect, hit)| {
                rect.contains(point) && matches!(hit, Hit::Toolbar(code) if *code >= 1000)
            })
            .and_then(|(_, hit)| match hit {
                Hit::Toolbar(code) => Some(*code),
                _ => None,
            });
        if let Some(code) = code {
            self.toggle_task(code - 1000);
        }
    }

    fn toggle_task(&mut self, index: usize) {
        if self.state.scope.read_only() {
            return;
        }
        self.edit(|session| {
            let text = session.buffer.text().to_string();
            if let Some((pos, checked)) = crate::model::markdown::find_task_checkbox(&text, index) {
                let caret = session.buffer.caret();
                let replacement = if checked { " " } else { "x" };
                session.buffer.replace_range(pos, pos + 1, replacement);
                session.buffer.set_selection(caret, caret);
            }
        });
    }

    fn toolbar(&mut self, index: usize) {
        if index >= 1000 {
            self.toggle_task(index - 1000);
            return;
        }
        self.state.focus = Focus::Editor;
        if let Some(command) = crate::model::format::command_for_toolbar(index) {
            self.format(command);
        }
    }

    /// One formatting command through the engine in
    /// `model::format`: toggles instead of stacking, and lands as
    /// exactly one undo step (a selection-only result, like pressing
    /// Link inside a link, records none).
    fn format(&mut self, command: crate::model::format::Command) {
        self.edit(|session| {
            let edit = crate::model::format::apply_command(
                session.buffer.text(),
                session.buffer.anchor(),
                session.buffer.caret(),
                command,
            );
            if let Some(edit) = edit {
                session
                    .buffer
                    .replace_range(edit.start, edit.end, &edit.insert);
                session.buffer.set_selection(edit.anchor, edit.caret);
            }
        });
    }

    fn find_matches(&mut self) -> Vec<(usize, usize)> {
        if self.state.find_query.is_empty() {
            return Vec::new();
        }
        let query = self.state.find_query.clone();
        let Some(session) = self.state.session() else {
            return Vec::new();
        };
        self.cache.text_revision = Some(session.buffer.revision());
        self.cache
            .find_hits(session.buffer.text(), &query)
            .ranges
            .clone()
    }

    fn find_step(&mut self, forward: bool) {
        let matches = self.find_matches();
        if matches.is_empty() {
            return;
        }
        let (sel_start, sel_end) = self
            .state
            .session()
            .map_or((0, 0), |s| s.buffer.selection());
        // Forward starts at the end of the current match, so a match that
        // touches it (find "a" in "aaa") is the next one, not skipped.
        let index = if forward {
            matches
                .iter()
                .position(|(start, _)| *start >= sel_end)
                .unwrap_or(0)
        } else {
            matches
                .iter()
                .rposition(|(start, _)| *start < sel_start)
                .unwrap_or(matches.len() - 1)
        };
        self.select_match(&matches, index);
    }

    fn select_match(&mut self, matches: &[(usize, usize)], index: usize) {
        self.state.find_current = index;
        let (start, end) = matches[index];
        if let Some(session) = self.state.session() {
            session.buffer.set_selection(start, end);
        }
        self.scroll_caret_into_view();
        self.ask_frame();
    }

    /// Replace the match that is selected; with none selected, first
    /// select the next match so the person sees what will change.
    fn replace_one(&mut self) {
        if self.state.scope.read_only() || self.state.session().is_some_and(|s| s.read_only()) {
            return;
        }
        let matches = self.find_matches();
        if matches.is_empty() {
            return;
        }
        let selection = self.state.session().map(|s| s.buffer.selection());
        let Some(index) = selection.and_then(|sel| matches.iter().position(|m| *m == sel)) else {
            self.find_step(true);
            return;
        };
        let (start, end) = matches[index];
        let replacement = self.state.replace_text.clone();
        let after = start + replacement.len();
        self.edit(|session| {
            session.buffer.replace_range(start, end, &replacement);
            session.buffer.set_selection(after, after);
        });
        // Look on from just after the replacement, never inside it.
        let matches = self.find_matches();
        if let Some(next) = matches.iter().position(|(s, _)| *s >= after) {
            self.select_match(&matches, next);
        } else if !matches.is_empty() {
            self.select_match(&matches, 0);
        }
    }

    /// Replace every match in the note in one pass over the
    /// text (`search::replace_all`): the old cap-sized passes
    /// re-folded the note per pass and went quadratic on
    /// match-dense notes.
    fn replace_all(&mut self) {
        if self.state.scope.read_only() || self.state.session().is_some_and(|s| s.read_only()) {
            return;
        }
        let query = self.state.find_query.clone();
        if query.is_empty() {
            return;
        }
        let Some(text) = self.state.session().map(|s| s.buffer.text().to_string()) else {
            return;
        };
        let replacement = self.state.replace_text.clone();
        let (out, count) = crate::model::search::replace_all(&text, &query, &replacement);
        if count == 0 {
            return;
        }
        self.edit(|session| {
            let caret = session.buffer.caret().min(out.len());
            session.buffer.set_text(&out);
            session.buffer.set_selection(caret, caret);
        });
        self.state.find_current = 0;
        self.toast(if count == 1 {
            "Replaced 1 match".to_string()
        } else {
            format!("Replaced {count} matches")
        });
    }

    fn scroll_caret_into_view(&mut self) {
        let font_size = self.state.settings.editor_font_size as f32 * self.zoom();
        let Some(session) = self.state.session() else {
            return;
        };
        let caret = session.buffer.caret();
        // Exact when the caret is in the laid-out rows; estimated
        // from them when it jumped outside (Ctrl+End in a long
        // note), where the old lookup found nothing and never
        // scrolled.
        let Some((top, height)) = crate::model::caret::caret_row(
            session.buffer.text(),
            caret,
            &self.cache.rows,
            self.cache.text_rect.width,
            font_size,
        ) else {
            return;
        };
        let view = self.cache.text_rect.height;
        if top < session.editor_scroll {
            session.editor_scroll = top;
        } else if top + height > session.editor_scroll + view {
            session.editor_scroll = (top + height - view).max(0.0);
        }
    }
}

fn derive_theme(settings: &crate::model::settings::Settings) -> Theme {
    Theme::derive(
        theme::palette(&settings.palette),
        theme::Mode::from_setting(&settings.theme),
        settings.glassiness,
    )
}

fn key_down_now(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

impl App {
    /// One key in a one-line field: Ctrl+A selects (never clears),
    /// paste/cut/copy work, caret and selection move like a standard
    /// field. Returns true when the text changed.
    fn field_key(
        text: &mut String,
        edit: &mut crate::ui::core::FieldEdit,
        vk: u32,
        ctrl: bool,
        shift: bool,
    ) -> Option<bool> {
        edit.clamp_to(text);
        let changed = match vk {
            0x41 if ctrl => {
                edit.select_all(text);
                false
            }
            0x43 if ctrl => {
                let selected = edit.selected(text).to_string();
                if !selected.is_empty() {
                    clipboard::set_text(&selected);
                }
                false
            }
            0x58 if ctrl => {
                let selected = edit.selected(text).to_string();
                if selected.is_empty() {
                    return Some(false);
                }
                if !clipboard::set_text(&selected) {
                    return Some(false);
                }
                edit.backspace(text)
            }
            0x56 if ctrl => match clipboard::get_text() {
                Some(pasted) => edit.insert(text, &pasted),
                None => false,
            },
            0x08 if ctrl => edit.delete_word_back(text),
            0x08 => edit.backspace(text),
            0x2E if ctrl => edit.delete_word_forward(text),
            0x2E => edit.delete(text),
            0x25 if ctrl => {
                edit.move_word_left(text, shift);
                false
            }
            0x25 => {
                edit.move_left(text, shift);
                false
            }
            0x27 if ctrl => {
                edit.move_word_right(text, shift);
                false
            }
            0x27 => {
                edit.move_right(text, shift);
                false
            }
            0x24 => {
                edit.home(text, shift);
                false
            }
            0x23 => {
                edit.end(text, shift);
                false
            }
            // Page Up / Page Down move ten lines, selecting with
            // Shift, as every standard field does.
            0x21 => {
                let line = edit.line_of(text);
                edit.move_to_line(text, line.saturating_sub(10), shift);
                false
            }
            0x22 => {
                let line = edit.line_of(text);
                let last = text.matches('\n').count();
                edit.move_to_line(text, (line + 10).min(last), shift);
                false
            }
            _ => return None,
        };
        Some(changed)
    }

    /// Enter/Space/arrows on the current Tab stop. True when handled.
    fn tab_stop_key(&mut self, vk: u32, window: Window) -> bool {
        let Some(current) = self.tab_current.clone() else {
            return false;
        };
        match vk {
            0x0D | 0x20 => {
                match current {
                    Hit::SearchField => {
                        self.state.focus = Focus::Search;
                    }
                    Hit::NoteCard(..) => {
                        self.actions().open_selected(true);
                        self.state.focus = Focus::Editor;
                        self.tab_current = None;
                    }
                    Hit::EditorArea | Hit::PreviewArea => {
                        self.state.focus = Focus::Editor;
                        self.tab_current = None;
                    }
                    Hit::ScopeAll
                    | Hit::ScopeNoFolder
                    | Hit::ScopeFolder(_)
                    | Hit::ScopeArchive
                    | Hit::ScopeTrash
                    | Hit::ViewMode(_)
                    | Hit::Toolbar(_) => {
                        self.activate(current, window);
                    }
                    hit => {
                        // A banner/Repair/empty-state button removes
                        // itself when it fires; the ring must not be
                        // left pointing at whatever takes its place.
                        let self_removing = matches!(
                            hit,
                            Hit::BannerButton(..) | Hit::Repair(..) | Hit::EmptyAction
                        );
                        self.activate(hit, window);
                        // Menus and dialogs take the keyboard now.
                        if self_removing || self.state.menu.is_some() || self.state.dialog.is_some()
                        {
                            self.tab_current = None;
                        }
                    }
                }
                self.ask_frame();
                true
            }
            // Shift+F10 / the Menu key: the context menu of the
            // stop the ring is on — a folder's Rename/Delete menu
            // was right-click only before this.
            0x5D | 0x79 if vk == 0x5D || key_down_now(VK_SHIFT.0 as i32) => {
                let anchor = self
                    .hits
                    .0
                    .iter()
                    .rev()
                    .find(|(_, hit)| hit == &current)
                    .map(|(rect, _)| Point::new(rect.left() + 8.0, rect.bottom()));
                match current {
                    Hit::ScopeFolder(name) => {
                        if let Some(at) = anchor {
                            self.mouse = at;
                        }
                        self.open_folder_menu(name);
                    }
                    Hit::NoteCard(folder, name) => {
                        self.actions().select(folder.clone(), name.clone(), false);
                        if let Some(at) = anchor {
                            self.mouse = at;
                        }
                        let trash = self.state.scope == Scope::Trash;
                        self.open_note_menu(folder, name, trash);
                    }
                    _ => return false,
                }
                if let Some(menu) = &mut self.state.menu {
                    menu.keyboard = true;
                    menu.active = Some(first_menu_index(menu));
                }
                self.tab_current = None;
                self.ask_frame();
                true
            }
            0x25..=0x28 => {
                let step: i32 = if matches!(vk, 0x27 | 0x28) { 1 } else { -1 };
                match current {
                    Hit::ScopeAll
                    | Hit::ScopeNoFolder
                    | Hit::ScopeFolder(_)
                    | Hit::ScopeArchive
                    | Hit::ScopeTrash => {
                        let scopes: Vec<Hit> = self
                            .hits
                            .0
                            .iter()
                            .map(|(_, hit)| hit.clone())
                            .filter(|hit| tab_rank(hit) == Some(8))
                            .collect();
                        if scopes.is_empty() {
                            return false;
                        }
                        let at = scopes.iter().position(|hit| hit == &current).unwrap_or(0);
                        let next = scopes
                            [(at as i32 + step).rem_euclid(scopes.len() as i32) as usize]
                            .clone();
                        self.tab_current = Some(next.clone());
                        self.activate(next, window);
                        true
                    }
                    Hit::ViewMode(_) => {
                        let modes = ["edit", "split", "preview"];
                        let at = modes
                            .iter()
                            .position(|mode| *mode == self.state.settings.view_mode)
                            .unwrap_or(0);
                        let next =
                            modes[(at as i32 + step).rem_euclid(modes.len() as i32) as usize];
                        self.tab_current = Some(Hit::ViewMode(next));
                        self.activate(Hit::ViewMode(next), window);
                        true
                    }
                    Hit::Toolbar(index) => {
                        let tools: Vec<usize> = self
                            .hits
                            .0
                            .iter()
                            .filter_map(|(_, hit)| match hit {
                                Hit::Toolbar(i) if *i < 1000 => Some(*i),
                                _ => None,
                            })
                            .collect();
                        if tools.is_empty() {
                            return false;
                        }
                        let at = tools.iter().position(|i| *i == index).unwrap_or(0);
                        let next =
                            tools[(at as i32 + step).rem_euclid(tools.len() as i32) as usize];
                        self.tab_current = Some(Hit::Toolbar(next));
                        self.ask_frame();
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// True when the key was handled and Windows should not see it again.
    fn key_down(&mut self, window: Window, wparam: WPARAM) -> bool {
        // While an IME composition is open it owns the keys:
        // acting on them here too double-inserts or moves focus
        // out from under the composition.
        if self.ime.is_composing() {
            return true;
        }
        let vk = wparam.0 as u32;
        let ctrl = key_down_now(VK_CONTROL.0 as i32);
        let shift = key_down_now(VK_SHIFT.0 as i32);
        let alt = key_down_now(VK_MENU.0 as i32);
        // Menus eat navigation first.
        if self.state.menu.is_some() {
            return self.menu_key(vk, shift);
        }
        if self.state.dialog.is_some() {
            return self.dialog_key(vk, ctrl, shift);
        }
        // Global bindings.
        if ctrl && !alt {
            match vk {
                0x4E => {
                    // N
                    self.actions().new_note();
                    self.state.focus = Focus::Editor;
                    return true;
                }
                0x4F => {
                    // O
                    self.state.quick_edit = crate::ui::core::FieldEdit::default();
                    self.open_dialog(Dialog::QuickSwitcher {
                        query: String::new(),
                        active: 0,
                    });
                    return true;
                }
                0xBC => {
                    // , Preferences
                    self.open_dialog(Dialog::Preferences { page: 0 });
                    self.ask_frame();
                    return true;
                }
                0x44 if shift => {
                    // Shift+D daily note
                    self.actions().daily_note();
                    self.state.focus = Focus::Editor;
                    self.ask_frame();
                    return true;
                }
                0x09 => {
                    // Ctrl+Tab / Ctrl+Shift+Tab: the Tab ring from
                    // anywhere, including the editor.
                    self.tab_move(shift);
                    return true;
                }
                0x46 if shift => {
                    // Shift+F focus mode
                    self.state.focus_mode = !self.state.focus_mode;
                    self.ask_frame();
                    return true;
                }
                0x46 => {
                    // F
                    if self.state.focus == Focus::Editor || self.state.focus == Focus::Find {
                        self.open_find();
                    } else {
                        self.state.focus = Focus::Search;
                    }
                    self.ask_frame();
                    return true;
                }
                0x45 => {
                    // E cycle view
                    let next = match self.state.settings.view_mode.as_str() {
                        "edit" => "split",
                        "split" => "preview",
                        _ => "edit",
                    };
                    self.state.settings.view_mode = next.into();
                    self.mark_settings_dirty();
                    return true;
                }
                0x50 if shift => {
                    // Shift+P pin
                    if let Some((folder, name)) = self.state.selected.clone() {
                        self.actions().toggle_pin(&folder, &name);
                    }
                    self.ask_frame();
                    return true;
                }
                0x54 if shift => {
                    // Shift+T restore last trashed
                    if let Some(note) = self.state.trash.first() {
                        let name = note.file_name.clone();
                        if self.actions().restore_note(&name) && self.state.dialog.is_none() {
                            self.toast("Note restored");
                        }
                    }
                    self.ask_frame();
                    return true;
                }
                0xBF => {
                    // /
                    self.open_dialog(Dialog::Shortcuts);
                    self.ask_frame();
                    return true;
                }
                0xBB | 0x6B => {
                    // = or numpad +
                    self.state.settings.zoom = (self.state.settings.zoom + 10).min(150);
                    self.mark_settings_dirty();
                    return true;
                }
                0xBD | 0x6D => {
                    // - or numpad -
                    self.state.settings.zoom = (self.state.settings.zoom - 10).max(90);
                    self.mark_settings_dirty();
                    return true;
                }
                0x30 | 0x60 => {
                    // 0 or numpad 0
                    self.state.settings.zoom = 100;
                    self.mark_settings_dirty();
                    return true;
                }
                _ => {}
            }
        }
        // Plain Tab walks the main-window ring except where Tab has
        // its standard local job (editor indent, find/replace swap).
        if vk == 0x09 && !ctrl && matches!(self.state.focus, Focus::List | Focus::Search) {
            self.tab_move(shift);
            return true;
        }
        if self.tab_current.is_some()
            && matches!(self.state.focus, Focus::List)
            && self.tab_stop_key(vk, window)
        {
            return true;
        }
        match vk {
            0x1B => {
                // Esc
                if self.tab_current.take().is_some() {
                    // First Esc just drops the ring.
                } else if self.state.find_open {
                    self.state.find_open = false;
                    self.state.focus = Focus::Editor;
                } else if self.state.focus_mode {
                    self.state.focus_mode = false;
                } else if !self.state.search.is_empty() {
                    self.state.search.clear();
                    self.state.search_applied.clear();
                    self.state.search_edit = crate::ui::core::FieldEdit::default();
                } else if self.state.focus == Focus::Search {
                    // Search already clear: Esc leaves the field
                    // for the list instead of doing nothing.
                    self.state.focus = Focus::List;
                } else if self.state.focus == Focus::Editor {
                    self.state.focus = Focus::List;
                }
                self.ask_frame();
                true
            }
            0x2E if self.state.focus != Focus::Editor
                && self.state.focus != Focus::Search
                && self.state.focus != Focus::Find
                && self.state.focus != Focus::Replace =>
            {
                // Delete: trash the open note at once, with Undo on
                // the toast (delete forever in Trash asks first).
                if let Some((folder, name)) = self.state.selected.clone() {
                    if self.state.scope == Scope::Trash {
                        self.delete_forever_confirm(name);
                    } else {
                        self.trash_instant(&folder, &name);
                    }
                }
                self.ask_frame();
                true
            }
            0x71 => {
                // F2 rename folder
                if let Scope::Folder(name) = self.state.scope.clone() {
                    self.state.confirm_edit = crate::ui::core::FieldEdit::all(&name.clone());
                    self.open_dialog(Dialog::Confirm(Confirm {
                        title: "Rename Folder".into(),
                        message: "The notes inside stay where they are.".into(),
                        danger: false,
                        action: ConfirmAction::RenameFolder { name: name.clone() },
                        input: Some(name),
                    }));
                    self.state.focus = Focus::Dialog;
                    self.ask_frame();
                    true
                } else {
                    false
                }
            }
            _ => match self.state.focus {
                Focus::Editor if self.state.settings.view_mode == "preview" => {
                    self.preview_key(vk, shift)
                }
                Focus::Editor => self.editor_key(vk, ctrl, shift, alt),
                Focus::Search => self.search_key(vk, ctrl, shift),
                Focus::Find => self.find_key(vk, ctrl, shift),
                Focus::Replace => self.replace_key(vk, ctrl, shift),
                Focus::List => self.list_key(vk, shift),
                _ => false,
            },
        }
        .also(|_| self.ask_frame())
    }

    fn menu_key(&mut self, vk: u32, shift: bool) -> bool {
        let _ = shift;
        let Some(menu) = &mut self.state.menu else {
            return false;
        };
        // While the submenu is open the keys belong to it: Down
        // used to keep walking the parent menu behind it, and
        // Enter re-picked the submenu row, so "Move to Folder"
        // could never be finished from the keyboard.
        let in_submenu = menu.submenu.is_some();
        match vk {
            0x1B => {
                // Esc closes one layer
                if in_submenu {
                    menu.submenu = None;
                } else {
                    self.state.menu = None;
                }
            }
            0x28 | 0x26 | 0x24 | 0x23 | 0x22 | 0x21 => {
                let target: &mut Menu = match menu.submenu.as_deref_mut() {
                    Some(submenu) => submenu,
                    None => menu,
                };
                match vk {
                    0x28 => target.active = Some(next_menu_index(target, 1)),
                    0x26 => target.active = Some(next_menu_index(target, -1)),
                    0x24 => target.active = Some(first_menu_index(target)),
                    0x23 => target.active = Some(last_menu_index(target)),
                    0x22 => {
                        // PageDown: ten rows on.
                        for _ in 0..10 {
                            target.active = Some(next_menu_index(target, 1));
                        }
                    }
                    _ => {
                        for _ in 0..10 {
                            target.active = Some(next_menu_index(target, -1));
                        }
                    }
                }
            }
            0x27 => {
                // Right opens the submenu and lands on its first row.
                if !in_submenu {
                    if let Some(active) = menu.active {
                        if menu
                            .items
                            .get(active)
                            .is_some_and(|i| i.action == MenuAction::Submenu)
                        {
                            let snapshot = menu.clone();
                            self.open_move_submenu(&snapshot);
                            if let Some(submenu) = self
                                .state
                                .menu
                                .as_mut()
                                .and_then(|menu| menu.submenu.as_deref_mut())
                            {
                                submenu.active = Some(first_menu_index(submenu));
                            }
                        }
                    }
                }
            }
            0x25 => {
                // Left closes the submenu, back to the parent row.
                menu.submenu = None;
            }
            0x0D | 0x20 => {
                // Enter / Space picks from the menu the keys are in.
                let active = if in_submenu {
                    menu.submenu.as_ref().and_then(|submenu| submenu.active)
                } else {
                    menu.active
                };
                if let Some(active) = active {
                    self.menu_pick(active, in_submenu);
                    return true;
                }
            }
            0x09 => {
                // Tab closes
                self.state.menu = None;
            }
            _ => return false,
        }
        self.reveal_menu_active();
        self.ask_frame();
        true
    }

    /// Keep the keyboard-active menu row inside the menu viewport.
    fn reveal_menu_active(&mut self) {
        let Some(menu) = &self.state.menu else {
            return;
        };
        let in_submenu = menu.submenu.is_some();
        let target: &Menu = match menu.submenu.as_deref() {
            Some(submenu) => submenu,
            None => menu,
        };
        let Some(active) = target.active else {
            return;
        };
        let zoom = self.zoom();
        let row_h = 34.0 * zoom;
        let content_h = target.items.len() as f32 * row_h;
        let view_h = self
            .menu_scroll_views
            .iter()
            .find(|v| v.submenu == in_submenu)
            .map(|v| v.viewport.height)
            // No frame yet: the menu caps at the window minus its 8-point
            // margins, and its viewport is that minus 6 points of padding
            // top and bottom (all before zoom, as the painter solves it).
            .unwrap_or_else(|| content_h.min((self.frame.window.height - 28.0 * zoom).max(row_h)));
        let max = self
            .menu_scroll_views
            .iter()
            .find(|v| v.submenu == in_submenu)
            .map(|v| v.max.max(0.0))
            .unwrap_or_else(|| (content_h - view_h).max(0.0));
        let scroll = Scroll::new(Rect::new(0.0, 0.0, 0.0, view_h), content_h, target.scroll);
        let offset = scroll.reveal(active as f32 * row_h, row_h).clamp(0.0, max);
        if let Some(menu) = &mut self.state.menu {
            match menu.submenu.as_deref_mut() {
                Some(submenu) => submenu.scroll = offset,
                None => menu.scroll = offset,
            }
        }
    }

    /// Move dialog keyboard focus by `step` acts, wrapping. Field acts
    /// are focusable like any other control.
    fn cycle_dlg_focus(&mut self, step: i32) {
        self.dialog_focus_pending = false;
        self.dlg_focus_visible.keyboard();
        let count = self.dlg_acts.len();
        if count == 0 {
            self.dlg_focus = None;
            return;
        }
        let next = match self.dlg_focus {
            Some(current) if current < count => {
                (current as i32 + step).rem_euclid(count as i32) as usize
            }
            _ if step < 0 => count - 1,
            _ => 0,
        };
        self.dlg_focus = Some(next);
        self.reveal_focused_act();
    }

    /// Scroll the dialog page so the focused act is fully visible.
    fn reveal_focused_act(&mut self) {
        let Some(index) = self.dlg_focus else {
            return;
        };
        let Some(hit) = self.dlg_acts.get(index).copied() else {
            return;
        };
        // The unclipped rect: a scrolled-out control's visible part
        // is empty or partial, and revealing that would not move.
        let rect = hit.rect;
        let Some(view) = &self.dialog_scroll_view else {
            return;
        };
        let (viewport, max) = (view.viewport, view.max.max(0.0));
        if max <= 0.0 {
            return;
        }
        // Act rects are screen coords at the current offset; convert to
        // content coords and reveal with the least movement.
        let content_y = rect.top() - viewport.top() + self.state.dialog_scroll;
        let scroll = scroll_from(viewport, max, self.state.dialog_scroll);
        self.state.dialog_scroll = scroll.reveal(content_y, rect.height).clamp(0.0, max);
    }

    /// The choice-group an act belongs to, for Left/Right movement:
    /// pages, palettes, mode, fonts and the discrete step choices.
    fn dlg_group(act: &DlgAct) -> Option<u8> {
        match act {
            DlgAct::Page(_) => Some(0),
            DlgAct::Palette(_) => Some(1),
            DlgAct::Mode(_) => Some(2),
            DlgAct::EditorFont(_) => Some(3),
            DlgAct::Preset(_) => Some(4),
            _ => None,
        }
    }

    /// Left/Right inside a choice group: focus and activate the
    /// neighbouring choice, wrapping within the group.
    fn dlg_group_step(&mut self, step: i32) -> bool {
        self.dlg_focus_visible.keyboard();
        let Some(current) = self.dlg_focus else {
            return false;
        };
        let Some(act) = self.dlg_acts.get(current).map(|hit| hit.act) else {
            return false;
        };
        let Some(group) = Self::dlg_group(&act) else {
            return false;
        };
        let members: Vec<usize> = self
            .dlg_acts
            .iter()
            .enumerate()
            .filter(|(_, hit)| Self::dlg_group(&hit.act) == Some(group))
            .map(|(i, _)| i)
            .collect();
        if members.len() < 2 {
            return false;
        }
        let position = members.iter().position(|&i| i == current).unwrap_or(0);
        let next = members[(position as i32 + step).rem_euclid(members.len() as i32) as usize];
        self.dlg_focus = Some(next);
        let act = self.dlg_acts[next].act;
        self.dialog_action(act);
        // A page change resets focus; otherwise keep the new choice shown.
        if self.dlg_focus == Some(next) {
            self.reveal_focused_act();
        }
        true
    }

    /// Keyboard for a plain dialog (Preferences, About, Shortcuts,
    /// Versions, Notice): Tab focus, Space/Enter activation, slider
    /// arrows, group Left/Right, page scrolling, Esc.
    fn generic_dialog_key(&mut self, vk: u32, shift: bool) -> bool {
        let focused = self.dlg_focus.and_then(|i| self.dlg_acts.get(i).copied());
        let on_slider = focused.is_some_and(|hit| slider_range(&hit.act).is_some());
        match vk {
            0x1B => {
                self.close_dialog();
            }
            0x09 => self.cycle_dlg_focus(if shift { -1 } else { 1 }),
            0x0D | 0x20 => {
                self.dlg_focus_visible.keyboard();
                // Enter / Space activates the focused control; with no
                // focus, Enter takes the dialog's confirm/close act.
                if let Some(hit) = focused {
                    if slider_range(&hit.act).is_none() {
                        self.dialog_action(hit.act);
                    }
                } else if vk == 0x0D {
                    let act = self
                        .dlg_acts
                        .iter()
                        .map(|hit| hit.act)
                        .find(|a| *a == DlgAct::Confirm)
                        .or_else(|| {
                            self.dlg_acts
                                .iter()
                                .map(|hit| hit.act)
                                .find(|a| *a == DlgAct::Close)
                        });
                    if let Some(act) = act {
                        self.dialog_action(act);
                    }
                }
            }
            0x21..=0x28 => {
                let key = match vk {
                    0x25 => SliderKey::Left,
                    0x27 => SliderKey::Right,
                    0x26 => SliderKey::Up,
                    0x28 => SliderKey::Down,
                    0x24 => SliderKey::Home,
                    0x23 => SliderKey::End,
                    0x21 => SliderKey::PageUp,
                    _ => SliderKey::PageDown,
                };
                if on_slider {
                    self.dlg_focus_visible.keyboard();
                    let Some(hit) = focused else {
                        return true;
                    };
                    let (rect, act) = (hit.rect, hit.act);
                    if let Some(slider) = slider_for(&act, rect, self.zoom()) {
                        let value = slider.key_value(self.slider_value(&act), key);
                        self.apply_slider_value(&act, value);
                    }
                } else if matches!(key, SliderKey::Left | SliderKey::Right)
                    && self.dlg_group_step(if key == SliderKey::Left { -1 } else { 1 })
                {
                    // Moved within the choice group.
                } else {
                    match key {
                        SliderKey::Up | SliderKey::Left => self.cycle_dlg_focus(-1),
                        SliderKey::Down | SliderKey::Right => self.cycle_dlg_focus(1),
                        SliderKey::Home => {
                            self.dlg_focus_visible.keyboard();
                            if !self.dlg_acts.is_empty() {
                                self.dlg_focus = Some(0);
                                self.reveal_focused_act();
                            }
                        }
                        SliderKey::End => {
                            self.dlg_focus_visible.keyboard();
                            if !self.dlg_acts.is_empty() {
                                self.dlg_focus = Some(self.dlg_acts.len() - 1);
                                self.reveal_focused_act();
                            }
                        }
                        SliderKey::PageUp | SliderKey::PageDown => {
                            self.dlg_focus_visible.keyboard();
                            if let Some(view) = &self.dialog_scroll_view {
                                let (viewport, max) = (view.viewport, view.max.max(0.0));
                                let page = viewport.height * 0.9;
                                let delta = if key == SliderKey::PageUp {
                                    -page
                                } else {
                                    page
                                };
                                self.state.dialog_scroll =
                                    (self.state.dialog_scroll + delta).clamp(0.0, max);
                            }
                        }
                    }
                }
            }
            _ => return false,
        }
        self.ask_frame();
        true
    }

    /// Keys on a focused dialog button (not the text field):
    /// Space presses it, arrows/Home/End move between controls.
    /// Without this, Tabbing to Cancel in a rename dialog and
    /// pressing Space or Left edited the name invisibly instead.
    /// True when the key was taken.
    fn dlg_button_key(&mut self, vk: u32) -> bool {
        let Some(act) = self
            .dlg_focus
            .and_then(|i| self.dlg_acts.get(i).map(|hit| hit.act))
        else {
            return false;
        };
        if act == DlgAct::Field {
            return false;
        }
        match vk {
            0x20 => self.dialog_action(act),
            0x25 | 0x26 => self.cycle_dlg_focus(-1),
            0x27 | 0x28 => self.cycle_dlg_focus(1),
            0x24 => {
                self.dlg_focus_visible.keyboard();
                if !self.dlg_acts.is_empty() {
                    self.dlg_focus = Some(0);
                    self.reveal_focused_act();
                }
            }
            0x23 => {
                self.dlg_focus_visible.keyboard();
                if !self.dlg_acts.is_empty() {
                    self.dlg_focus = Some(self.dlg_acts.len() - 1);
                    self.reveal_focused_act();
                }
            }
            _ => return false,
        }
        true
    }

    /// Is a dialog button (not its text field) keyboard-focused?
    fn dlg_button_focused(&self) -> bool {
        self.dlg_focus
            .and_then(|i| self.dlg_acts.get(i).map(|hit| hit.act))
            .is_some_and(|act| act != DlgAct::Field)
    }

    fn dialog_key(&mut self, vk: u32, ctrl: bool, shift: bool) -> bool {
        match self.state.dialog.clone() {
            Some(Dialog::QuickSwitcher { query, active }) => match vk {
                0x1B => self.close_dialog(),
                0x28 | 0x22 => {
                    // Down / PageDown through the rows.
                    let picks = dialogs::quick_rows(&self.state, &query);
                    let step = if vk == 0x22 { 10 } else { 1 };
                    let next = (active + step).min(picks.len().saturating_sub(1));
                    self.state.dialog = Some(Dialog::QuickSwitcher {
                        query,
                        active: next,
                    });
                }
                0x26 | 0x21 => {
                    let step = if vk == 0x21 { 10 } else { 1 };
                    let next = active.saturating_sub(step);
                    self.state.dialog = Some(Dialog::QuickSwitcher {
                        query,
                        active: next,
                    });
                }
                0x0D => {
                    self.dialog_action(DlgAct::QuickPick(active));
                    return true;
                }
                _ => {
                    let mut query = query;
                    let mut edit = self.state.quick_edit;
                    match Self::field_key(&mut query, &mut edit, vk, ctrl, shift) {
                        Some(_) => {
                            self.state.quick_edit = edit;
                            self.state.dialog = Some(Dialog::QuickSwitcher { query, active: 0 });
                        }
                        None => return false,
                    }
                }
            },
            Some(Dialog::Confirm(confirm)) => match vk {
                0x1B => {
                    self.close_dialog();
                }
                0x09 => self.cycle_dlg_focus(if shift { -1 } else { 1 }),
                0x0D => {
                    // Enter takes the focused button when there is one
                    // (Tab to Cancel, Enter cancels), else confirms.
                    match self
                        .dlg_focus
                        .and_then(|i| self.dlg_acts.get(i).map(|hit| hit.act))
                    {
                        Some(act) if act != DlgAct::Field => self.dialog_action(act),
                        _ => self.confirm_dialog(),
                    }
                    return true;
                }
                _ if self.dlg_button_key(vk) => {}
                _ => {
                    if confirm.input.is_none() || self.dlg_button_focused() {
                        return false;
                    }
                    let mut text = confirm.input.clone().unwrap_or_default();
                    let mut edit = self.state.confirm_edit;
                    match Self::field_key(&mut text, &mut edit, vk, ctrl, shift) {
                        Some(_) => {
                            self.state.confirm_edit = edit;
                            if let Some(Dialog::Confirm(current)) = &mut self.state.dialog {
                                current.input = Some(text);
                            }
                        }
                        None => return false,
                    }
                }
            },
            Some(Dialog::FolderForm { .. }) => match vk {
                0x1B => {
                    self.close_dialog();
                }
                0x09 => self.cycle_dlg_focus(if shift { -1 } else { 1 }),
                0x0D => {
                    match self
                        .dlg_focus
                        .and_then(|i| self.dlg_acts.get(i).map(|hit| hit.act))
                    {
                        Some(act) if act != DlgAct::Field => self.dialog_action(act),
                        _ => self.confirm_dialog(),
                    }
                    return true;
                }
                _ if self.dlg_button_key(vk) => {}
                _ => {
                    if self.dlg_button_focused() {
                        return false;
                    }
                    let mut text = std::mem::take(&mut self.state.folder_name);
                    let mut edit = self.state.folder_edit;
                    let handled = Self::field_key(&mut text, &mut edit, vk, ctrl, shift);
                    self.state.folder_name = text;
                    self.state.folder_edit = edit;
                    if handled.is_none() {
                        return false;
                    }
                }
            },
            Some(_) => return self.generic_dialog_key(vk, shift),
            None => return false,
        }
        self.ask_frame();
        true
    }

    fn list_key(&mut self, vk: u32, shift: bool) -> bool {
        let visible = actions::visible_indices(&self.state);
        if visible.is_empty() {
            return false;
        }
        let pool = self.state.pool();
        let current = self.state.selected.as_ref().and_then(|(f, n)| {
            visible
                .iter()
                .position(|&i| &pool[i].folder == f && &pool[i].file_name == n)
        });
        let pick = |app: &mut App, index: usize| {
            let pool = app.state.pool();
            let note = &pool[visible[index]];
            let (folder, name) = (note.folder.clone(), note.file_name.clone());
            app.actions().select(folder.clone(), name.clone(), false);
            // The Tab ring on the list stop follows the selection
            // the arrows just moved (search-Down lands here too).
            if matches!(app.tab_current, Some(Hit::NoteCard(..))) {
                app.tab_current = Some(Hit::NoteCard(folder, name));
            }
        };
        match vk {
            0x28 => {
                let next = current.map_or(0, |c| (c + 1).min(visible.len() - 1));
                pick(self, next);
                true
            }
            0x26 => {
                let next = current.map_or(0, |c| c.saturating_sub(1));
                pick(self, next);
                true
            }
            0x24 => {
                pick(self, 0);
                true
            }
            0x23 => {
                pick(self, visible.len() - 1);
                true
            }
            0x22 => {
                // PageDown: ten notes on.
                let next = current.map_or(0, |c| (c + 10).min(visible.len() - 1));
                pick(self, next);
                true
            }
            0x21 => {
                let next = current.map_or(0, |c| c.saturating_sub(10));
                pick(self, next);
                true
            }
            0x0D => {
                self.actions().open_selected(true);
                self.state.focus = Focus::Editor;
                true
            }
            0x5D | 0x79 if vk == 0x5D || shift => {
                // Shift+F10 / Menu key: the note's menu
                if let Some((folder, name)) = self.state.selected.clone() {
                    let trash = self.state.scope == Scope::Trash;
                    self.mouse = Point::new(160.0, 200.0);
                    self.open_note_menu(folder, name, trash);
                    if let Some(menu) = &mut self.state.menu {
                        menu.keyboard = true;
                        menu.active = Some(first_menu_index(menu));
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn search_key(&mut self, vk: u32, ctrl: bool, shift: bool) -> bool {
        match vk {
            0x0D => {
                let visible = actions::visible_indices(&self.state);
                let pool = self.state.pool();
                if let Some(&first) = visible.first() {
                    let note = &pool[first];
                    let (folder, name) = (note.folder.clone(), note.file_name.clone());
                    self.actions().select(folder, name, true);
                    self.state.focus = Focus::Editor;
                }
                true
            }
            0x28 => {
                self.state.focus = Focus::List;
                self.list_key(vk, false)
            }
            _ => {
                let mut text = std::mem::take(&mut self.state.search);
                let mut edit = self.state.search_edit;
                let handled = Self::field_key(&mut text, &mut edit, vk, ctrl, shift);
                self.state.search = text;
                self.state.search_edit = edit;
                match handled {
                    Some(true) => {
                        self.search_changed();
                        true
                    }
                    Some(false) => true,
                    None => false,
                }
            }
        }
    }

    fn search_changed(&mut self) {
        self.search_dirty_since = Some(Instant::now());
        self.state.list_scroll = 0.0;
        self.ask_frame();
    }

    fn find_key(&mut self, vk: u32, ctrl: bool, shift: bool) -> bool {
        match vk {
            0x0D => {
                self.find_step(!shift);
                true
            }
            0x09 => {
                self.state.focus = Focus::Replace;
                self.state.replace_edit =
                    crate::ui::core::FieldEdit::at_end(&self.state.replace_text.clone());
                true
            }
            0x72 => {
                // F3
                self.find_step(!shift);
                true
            }
            _ => {
                let mut text = std::mem::take(&mut self.state.find_query);
                let mut edit = self.state.find_edit;
                let handled = Self::field_key(&mut text, &mut edit, vk, ctrl, shift);
                self.state.find_query = text;
                self.state.find_edit = edit;
                match handled {
                    Some(true) => {
                        self.state.find_current = 0;
                        true
                    }
                    Some(false) => true,
                    None => false,
                }
            }
        }
    }

    fn replace_key(&mut self, vk: u32, ctrl: bool, shift: bool) -> bool {
        match vk {
            // Ctrl+Enter replaces all: the Replace All button's
            // keyboard path (Enter alone replaces one).
            0x0D if ctrl => {
                self.replace_all();
                true
            }
            0x0D => {
                self.replace_one();
                true
            }
            0x09 => {
                self.state.focus = Focus::Find;
                self.state.find_edit =
                    crate::ui::core::FieldEdit::at_end(&self.state.find_query.clone());
                true
            }
            _ => {
                let mut text = std::mem::take(&mut self.state.replace_text);
                let mut edit = self.state.replace_edit;
                let handled = Self::field_key(&mut text, &mut edit, vk, ctrl, shift);
                self.state.replace_text = text;
                self.state.replace_edit = edit;
                handled.is_some()
            }
        }
    }

    /// `WM_CHAR`. A character past U+FFFF (an emoji, say) arrives as two
    /// UTF-16 halves in two messages; the first is held for the second.
    fn char_input(&mut self, wparam: WPARAM) {
        if self.ime.is_composing() {
            return;
        }
        let unit = wparam.0 as u32;
        let ch = match unit {
            0xD800..=0xDBFF => {
                self.high_surrogate = Some(unit as u16);
                return;
            }
            0xDC00..=0xDFFF => {
                let Some(high) = self.high_surrogate.take() else {
                    return;
                };
                match char::decode_utf16([high, unit as u16]).next() {
                    Some(Ok(ch)) => ch,
                    _ => return,
                }
            }
            _ => {
                self.high_surrogate = None;
                let Some(ch) = char::from_u32(unit) else {
                    return;
                };
                ch
            }
        };
        self.type_char(ch);
    }

    /// One typed character, sent to whatever has the keyboard.
    fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.state.menu.is_some() {
            // Type-ahead in menus: the menu the keys are in,
            // skipping separators and disabled rows, cycling past
            // the current row so a repeated letter walks its rows.
            if let Some(menu) = &mut self.state.menu {
                let needle = ch.to_lowercase().to_string();
                let target: &mut Menu = match menu.submenu.as_deref_mut() {
                    Some(submenu) => submenu,
                    None => menu,
                };
                let count = target.items.len();
                let start = target.active.map_or(0, |active| active + 1);
                for step in 0..count {
                    let index = (start + step) % count.max(1);
                    let item = &target.items[index];
                    if item.label != "-"
                        && !item.disabled
                        && item.label.to_lowercase().starts_with(&needle)
                    {
                        target.active = Some(index);
                        break;
                    }
                }
            }
            self.reveal_menu_active();
            self.ask_frame();
            return;
        }
        match &self.state.dialog {
            Some(Dialog::QuickSwitcher { query, .. }) => {
                let mut query = query.clone();
                let mut edit = self.state.quick_edit;
                edit.insert(&mut query, &ch.to_string());
                self.state.quick_edit = edit;
                self.state.dialog = Some(Dialog::QuickSwitcher { query, active: 0 });
            }
            Some(Dialog::Confirm(confirm)) => {
                if self.dlg_button_focused() {
                    // Focus is on a button: letters do not edit.
                } else if let Some(input) = &confirm.input {
                    let mut text = input.clone();
                    let mut edit = self.state.confirm_edit;
                    edit.insert(&mut text, &ch.to_string());
                    self.state.confirm_edit = edit;
                    if let Some(Dialog::Confirm(current)) = &mut self.state.dialog {
                        current.input = Some(text);
                    }
                }
            }
            Some(Dialog::FolderForm { .. }) => {
                if self.dlg_button_focused() {
                    self.ask_frame();
                    return;
                }
                let mut text = std::mem::take(&mut self.state.folder_name);
                let mut edit = self.state.folder_edit;
                edit.insert(&mut text, &ch.to_string());
                self.state.folder_name = text;
                self.state.folder_edit = edit;
            }
            Some(_) => {}
            None => match self.state.focus {
                // Preview is for reading: typed characters must
                // not edit a note the user cannot see.
                Focus::Editor if self.state.settings.view_mode != "preview" => {
                    self.insert_text(&ch.to_string())
                }
                Focus::Search => {
                    let mut text = std::mem::take(&mut self.state.search);
                    let mut edit = self.state.search_edit;
                    edit.insert(&mut text, &ch.to_string());
                    self.state.search = text;
                    self.state.search_edit = edit;
                    self.search_changed();
                }
                Focus::Find => {
                    let mut text = std::mem::take(&mut self.state.find_query);
                    let mut edit = self.state.find_edit;
                    edit.insert(&mut text, &ch.to_string());
                    self.state.find_query = text;
                    self.state.find_edit = edit;
                    self.state.find_current = 0;
                }
                Focus::Replace => {
                    let mut text = std::mem::take(&mut self.state.replace_text);
                    let mut edit = self.state.replace_edit;
                    edit.insert(&mut text, &ch.to_string());
                    self.state.replace_text = text;
                    self.state.replace_edit = edit;
                }
                _ => {}
            },
        }
        self.ask_frame();
    }
}

trait Also: Sized {
    fn also(self, f: impl FnOnce(&Self)) -> Self {
        f(&self);
        self
    }
}

impl Also for bool {}

fn first_menu_index(menu: &Menu) -> usize {
    menu.items
        .iter()
        .position(|i| i.label != "-" && !i.disabled)
        .unwrap_or(0)
}

fn last_menu_index(menu: &Menu) -> usize {
    menu.items
        .iter()
        .rposition(|i| i.label != "-" && !i.disabled)
        .unwrap_or(0)
}

fn next_menu_index(menu: &Menu, step: i32) -> usize {
    let count = menu.items.len() as i32;
    if count == 0 {
        return 0;
    }
    let mut index = menu
        .active
        .map_or(if step > 0 { -1 } else { 0 }, |a| a as i32);
    for _ in 0..count {
        index = (index + step).rem_euclid(count);
        let item = &menu.items[index as usize];
        if item.label != "-" && !item.disabled {
            return index as usize;
        }
    }
    0
}

impl App {
    /// A key while reading the preview: the standard reading
    /// keys scroll it (arrows, Page Up/Down, Space, Home/End).
    /// Editing keys do nothing here — the toolbar is already
    /// disabled in preview, and the keyboard must match it
    /// instead of editing text nobody can see. Global bindings
    /// (Ctrl+E back to editing, Ctrl+N, …) are handled earlier.
    fn preview_key(&mut self, vk: u32, shift: bool) -> bool {
        let page = (self.cache.preview_rect.height * 0.9).max(0.0);
        let line = crate::model::caret::line_height(
            self.state.settings.editor_font_size as f32 * self.zoom(),
        ) * 3.0;
        let max = (self.cache.preview_total - self.cache.preview_rect.height).max(0.0);
        let delta = match vk {
            0x28 => line,              // Down
            0x26 => -line,             // Up
            0x22 => page,              // PageDown
            0x21 => -page,             // PageUp
            0x20 if shift => -page,    // Shift+Space
            0x20 => page,              // Space
            0x24 => f32::NEG_INFINITY, // Home
            0x23 => f32::INFINITY,     // End
            _ => return false,
        };
        if let Some(session) = self.state.session() {
            session.preview_scroll = (session.preview_scroll + delta).clamp(0.0, max);
        }
        true
    }

    /// A key in the editor. Whatever it did, the caret stays in view.
    fn editor_key(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        let mark = |app: &mut App| {
            app.state
                .session()
                .map(|s| (s.buffer.caret(), s.buffer.revision()))
        };
        let before = mark(self);
        let handled = self.editor_key_inner(vk, ctrl, shift, alt);
        // Only when the caret moved or the text changed: saving or copying
        // must not pull a scrolled-away view back. Select All is the
        // exception: its caret is the document end by definition, and
        // scrolling there would throw away the place being read.
        let select_all = ctrl && !alt && vk == 0x41;
        if handled && !select_all && mark(self) != before {
            self.scroll_caret_into_view();
        }
        handled
    }

    fn editor_key_inner(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        let read_only =
            self.state.session().is_some_and(|s| s.read_only()) || self.state.scope.read_only();
        if ctrl && !alt {
            match vk {
                0x5A if shift => {
                    self.redo();
                    return true;
                } // Shift+Z
                0x5A => {
                    self.undo();
                    return true;
                } // Z
                0x59 => {
                    self.redo();
                    return true;
                } // Y
                0x58 if shift => {
                    self.format(crate::model::format::Command::Strike);
                    return true;
                } // Shift+X strikethrough
                0x58 => {
                    self.cut();
                    return true;
                } // X
                0x43 => {
                    self.copy();
                    return true;
                } // C
                0x56 => {
                    self.paste();
                    return true;
                } // V
                0x41 => {
                    if let Some(session) = self.state.session() {
                        session.buffer.select_all();
                    }
                    return true;
                }
                0x42 if !shift => {
                    self.format(crate::model::format::Command::Bold);
                    return true;
                } // B
                0x49 if !shift => {
                    self.format(crate::model::format::Command::Italic);
                    return true;
                } // I
                0x4B if !shift => {
                    self.format(crate::model::format::Command::Link);
                    return true;
                } // K
                0x31..=0x33 if !shift => {
                    // 1/2/3 headings (Ctrl+0 is zoom reset, so there
                    // is no paragraph shortcut; pressing the same
                    // heading again clears it).
                    self.format(crate::model::format::Command::Heading((vk - 0x30) as u8));
                    return true;
                }
                0x53 => {
                    // S save now. Say so only when it saved: a
                    // failed save keeps the session dirty (and
                    // raises its banner), a trashed or read-only
                    // note saves nothing.
                    self.actions().flush_current();
                    let saved = !self.state.scope.read_only()
                        && self
                            .state
                            .session()
                            .is_some_and(|s| !s.read_only() && !s.dirty());
                    if saved {
                        self.toast("Saved");
                    }
                    return true;
                }
                0x44 => {
                    self.duplicate_line();
                    return true;
                } // D
                0x25 => {
                    self.move_caret(|b| b.move_word_left(shift));
                    return true;
                }
                0x27 => {
                    self.move_caret(|b| b.move_word_right(shift));
                    return true;
                }
                0x24 => {
                    self.move_caret(|b| b.move_document_start(shift));
                    return true;
                }
                0x23 => {
                    self.move_caret(|b| b.move_document_end(shift));
                    return true;
                }
                0x08 => {
                    self.edit_kind(crate::model::history::Kind::Delete, false, |s| {
                        s.buffer.delete_word_back();
                    });
                    return true;
                }
                0x2E => {
                    self.edit_kind(crate::model::history::Kind::Delete, false, |s| {
                        s.buffer.delete_word_forward();
                    });
                    return true;
                }
                _ => return false,
            }
        }
        if alt && (vk == 0x26 || vk == 0x28) {
            self.move_line(vk == 0x26);
            return true;
        }
        match vk {
            0x25 => self.move_caret(|b| b.move_left(shift)),
            0x27 => self.move_caret(|b| b.move_right(shift)),
            0x26 => self.move_caret(|b| b.move_up(shift)),
            0x28 => self.move_caret(|b| b.move_down(shift)),
            0x24 => self.move_caret(|b| b.move_line_start(shift)),
            0x23 => self.move_caret(|b| b.move_line_end(shift)),
            0x21 => self.page_move(true, shift),
            0x22 => self.page_move(false, shift),
            0x72 => self.find_step(!shift), // F3
            0x0D if !read_only => self.enter_key(),
            0x08 if !read_only => {
                let handled = self.state.session().is_some_and(|s| {
                    let (start, end) = s.buffer.selection();
                    start == end
                        && crate::model::continue_markup::backspace(s.buffer.text(), start)
                            .is_some()
                });
                if handled {
                    self.edit_kind(crate::model::history::Kind::Delete, true, |s| {
                        let caret = s.buffer.caret();
                        if let Some(edit) =
                            crate::model::continue_markup::backspace(s.buffer.text(), caret)
                        {
                            let text = edit.apply(s.buffer.text());
                            s.buffer.set_text(&text);
                            s.buffer.set_selection(edit.caret, edit.caret);
                        }
                    });
                } else {
                    self.edit_kind(crate::model::history::Kind::Delete, false, |s| {
                        s.buffer.backspace();
                    });
                }
            }
            0x2E if !read_only => {
                self.edit_kind(crate::model::history::Kind::Delete, false, |s| {
                    s.buffer.delete_forward();
                });
            }
            0x09 if !read_only => self.tab_key(shift),
            _ => return false,
        }
        self.scroll_caret_into_view();
        true
    }

    fn move_caret(&mut self, movement: impl FnOnce(&mut crate::textedit::buffer::Buffer)) {
        if let Some(session) = self.state.session() {
            movement(&mut session.buffer);
        }
        self.caret_since = Instant::now();
    }

    fn page_move(&mut self, up: bool, shift: bool) {
        let rows = (self.cache.text_rect.height
            / crate::model::caret::line_height(
                self.state.settings.editor_font_size as f32 * self.zoom(),
            ))
        .max(1.0) as usize;
        if let Some(session) = self.state.session() {
            for _ in 0..rows {
                if up {
                    session.buffer.move_up(shift);
                } else {
                    session.buffer.move_down(shift);
                }
            }
        }
        self.caret_since = Instant::now();
    }

    fn enter_key(&mut self) {
        self.edit(|session| {
            let (start, end) = session.buffer.selection();
            match crate::model::continue_markup::enter(session.buffer.text(), start, end) {
                Some(edit) => {
                    let text = edit.apply(session.buffer.text());
                    session.buffer.set_text(&text);
                    session.buffer.set_selection(edit.caret, edit.caret);
                }
                None => session.buffer.insert("\n"),
            }
        });
    }

    /// Tab indents and Shift+Tab outdents every line the selection
    /// touches, by two spaces (or one tab when outdenting). With nothing
    /// selected Tab types two spaces and Shift+Tab outdents the caret's
    /// whole line, wherever the caret sits in it.
    fn tab_key(&mut self, shift: bool) {
        self.edit(|session| {
            let (start, end) = session.buffer.selection();
            if start == end && !shift {
                session.buffer.insert("  ");
                return;
            }
            let collapsed = start == end;
            let block_end = if collapsed {
                session.buffer.line_bounds(start).1
            } else {
                end
            };
            // `None` is an unchanged block (Shift+Tab with nothing to
            // outdent): replacing it with itself would bump the
            // revision and mark the note dirty for no edit.
            let Some(change) = crate::textedit::buffer::reindent_block(
                session.buffer.text(),
                start,
                block_end,
                shift,
            ) else {
                return;
            };
            session
                .buffer
                .replace_range(change.start, change.end, &change.text);
            let new_start = (start as i64 + change.first_shift).max(change.start as i64) as usize;
            if collapsed {
                session.buffer.set_selection(new_start, new_start);
            } else {
                let new_end = (end as i64 + change.delta).max(new_start as i64) as usize;
                session.buffer.set_selection(new_start, new_end);
            }
        });
    }

    fn duplicate_line(&mut self) {
        self.edit(|session| {
            let (start, end) = session.buffer.selection();
            let text = session.buffer.text().to_string();
            if start != end {
                let selected = text[start..end].to_string();
                session.buffer.replace_range(end, end, &selected);
                session
                    .buffer
                    .set_selection(start + selected.len(), end + selected.len());
            } else {
                let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
                let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
                let line = text[line_start..line_end].to_string();
                let insert = format!("\n{line}");
                session.buffer.replace_range(line_end, line_end, &insert);
                let caret = start + insert.len();
                session.buffer.set_selection(caret, caret);
            }
        });
    }

    /// Alt+Up / Alt+Down: swap the caret's line with the one above or
    /// below. The break between them keeps its own form (CR LF stays
    /// CR LF), and the caret stays at its column in the moved line.
    fn move_line(&mut self, up: bool) {
        self.edit(|session| {
            let caret = session.buffer.caret();
            let (line_start, line_end) = session.buffer.line_bounds(caret);
            let text = session.buffer.text();
            let (first, second) = if up {
                if line_start == 0 {
                    return;
                }
                (
                    session.buffer.line_bounds(line_start - 1),
                    (line_start, line_end),
                )
            } else {
                let Some(next) = text[line_end..].find('\n').map(|i| line_end + i + 1) else {
                    return;
                };
                ((line_start, line_end), session.buffer.line_bounds(next))
            };
            let separator = text[first.1..second.0].to_string();
            let swapped = format!(
                "{}{separator}{}",
                &text[second.0..second.1],
                &text[first.0..first.1]
            );
            let column = caret.saturating_sub(line_start);
            let moved_len = line_end - line_start;
            let new_start = if up {
                first.0
            } else {
                first.0 + (second.1 - second.0) + separator.len()
            };
            session.buffer.replace_range(first.0, second.1, &swapped);
            let new_caret = new_start + column.min(moved_len);
            session.buffer.set_selection(new_caret, new_caret);
        });
    }
}

/// Which note a file path names, when it lives in the data folder.
fn note_identity(folder: &Path, path: &Path) -> Option<(String, String)> {
    // A launch argument is only ever a note file name, and WM_COPYDATA
    // can come from any process that knows the magic. The path must
    // be a safe bare `.md` name before anything touches the disk:
    // no traversal, no absolute path smuggled through a relative one.
    let name = path.file_name()?.to_str()?;
    if !crate::model::names::is_safe_bare_md_name(name) {
        return None;
    }
    // A network path is refused before canonicalising: even that
    // would make Windows reach out to the named server. The one
    // double-slash form allowed is the verbatim local drive
    // (`\\?\C:\…`), which names this machine only; verbatim UNC
    // (`\\?\UNC\…`) and device paths stay refused.
    let raw = path.as_os_str().to_string_lossy();
    let head = raw.as_bytes();
    if head.len() >= 2 && matches!(head[0], b'/' | b'\\') && matches!(head[1], b'/' | b'\\') {
        let verbatim_drive = head.len() >= 7
            && head[2] == b'?'
            && matches!(head[3], b'/' | b'\\')
            && head[4].is_ascii_alphabetic()
            && head[5] == b':'
            && matches!(head[6], b'/' | b'\\');
        if !verbatim_drive {
            return None;
        }
    }
    let canonical = path.canonicalize().ok()?;
    let notes = folder.join("Notes").canonicalize().ok()?;
    let relative = canonical.strip_prefix(&notes).ok()?;
    let name = relative.file_name()?.to_string_lossy().into_owned();
    let parent = relative
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some((parent, name))
}

/// Base64 for `data:` pictures. Whitespace is skipped; anything else
/// unexpected fails the whole picture.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '=' {
            continue;
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            values.push((acc >> bits) as u8);
        }
    }
    Some(values)
}

impl App {
    fn sync_preview(&mut self) {
        if self.cache.preview_blocks.is_empty() || self.cache.rows.is_empty() {
            return;
        }
        let selected_key = self
            .state
            .selected
            .as_ref()
            .map(|(f, n)| format!("{f}\n{n}"))
            .unwrap_or_default();
        let Some(session) = self.state.session() else {
            return;
        };
        let scroll = session.editor_scroll;
        let sync_key = (selected_key, scroll, session.buffer.revision());
        if self.last_sync.as_ref() == Some(&sync_key) {
            return;
        }
        self.last_sync = Some(sync_key);
        // Top visible editor row -> its source line (1-based).
        let content = session.buffer.text().to_string();
        let top_row = self
            .cache
            .rows
            .iter()
            .find(|(_, _, top, height)| top + height > scroll);
        let Some((start, _, _, _)) = top_row else {
            return;
        };
        // Rows are from the last frame; an edit since must not
        // slice past the new text or mid-character.
        let Some(head) = content.get(..*start) else {
            return;
        };
        let line = head.matches('\n').count() + 1;
        let target = self
            .cache
            .preview_blocks
            .iter()
            .rev()
            .find(|(source_line, _, _)| *source_line <= line)
            .map(|(_, top, _)| *top);
        if let Some(target) = target {
            if let Some(session) = self.state.session() {
                if (session.preview_scroll - target).abs() > 1.0 {
                    session.preview_scroll = target.max(0.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod drag_tests {
    //! Input simulation for the pure drag logic: press, move (including
    //! outside the track), release. This module is Windows-only, so these
    //! run in CI on Windows; the maths itself is host-independent.
    use super::*;

    #[test]
    fn toast_stays_long_enough_to_read() {
        // Short confirmations keep the glance-length floor.
        assert_eq!(toast_ms("Saved", false), 2600);
        assert_eq!(toast_ms("Moved to Trash", true), 6000);
        // A long failure sentence gets reading time, capped.
        let long = "Backup failed — ".repeat(6);
        assert!(toast_ms(&long, false) > 6000);
        assert_eq!(toast_ms(&"x".repeat(1000), false), 12000);
        // Monotonic in length.
        assert!(toast_ms(&"x".repeat(80), false) > toast_ms(&"x".repeat(40), false));
    }

    #[test]
    fn banner_and_repair_buttons_are_individual_tab_stops() {
        let r = Rect::new(0.0, 0.0, 40.0, 28.0);
        let hits = vec![
            (r, Hit::EditorArea),
            (r, Hit::BannerButton(0, 1)),
            (r, Hit::BannerButton(0, 0)),
            (r, Hit::Repair("".into(), "a.md".into())),
            (r, Hit::NoteCard("".into(), "a.md".into())),
            (r, Hit::NoteCard("".into(), "b.md".into())),
            (r, Hit::Tag("work".into())),
            (r, Hit::EmptyAction),
        ];
        let selected = (String::new(), "b.md".to_string());
        let stops = tab_stops_of(&hits, Some(&selected), "edit", &Scope::All);
        let order: Vec<&Hit> = stops.iter().map(|(_, hit)| hit).collect();
        // List group collapses to the selected card; Repair and
        // both banner buttons keep their own stops in draw order,
        // all before the editor. Tag chips are not stops (the
        // search field's tag: query is their keyboard path).
        assert_eq!(
            order,
            vec![
                &Hit::NoteCard("".into(), "b.md".into()),
                &Hit::Repair("".into(), "a.md".into()),
                &Hit::BannerButton(0, 1),
                &Hit::BannerButton(0, 0),
                &Hit::EditorArea,
            ]
        );
    }

    #[test]
    fn slider_press_move_release_outside_clamps_to_the_ends() {
        // Zoom slider track as the dialog reports it: act rect = track.
        let track = Rect::new(100.0, 50.0, 300.0, 32.0);
        let slider = slider_for(&DlgAct::SliderZoom, track, 1.0).unwrap();
        // Press at the left end, drag far past both ends, release outside.
        assert_eq!(slider.value_at(109.0), 90.0);
        assert_eq!(slider.value_at(-400.0), 90.0);
        assert_eq!(slider.value_at(4000.0), 150.0);
        // Centre of thumb travel is the middle value, snapped to step 1.
        assert_eq!(slider.value_at(250.0), 120.0);
        // Editor size and glassiness ranges.
        let size = slider_for(&DlgAct::SliderSize, track, 1.25).unwrap();
        assert_eq!(size.value_at(-10.0), 12.0);
        assert_eq!(size.value_at(9999.0), 26.0);
        let glass = slider_for(&DlgAct::SliderGlass, track, 0.9).unwrap();
        assert_eq!(glass.value_at(-10.0), 0.0);
        assert_eq!(glass.value_at(9999.0), 100.0);
        assert!(slider_for(&DlgAct::Close, track, 1.0).is_none());
    }

    #[test]
    fn slider_keyboard_steps_stay_in_range() {
        let track = Rect::new(0.0, 0.0, 200.0, 32.0);
        let slider = slider_for(&DlgAct::SliderSize, track, 1.0).unwrap();
        assert_eq!(slider.key_value(12.0, SliderKey::Left), 12.0);
        assert_eq!(slider.key_value(25.0, SliderKey::Right), 26.0);
        assert_eq!(slider.key_value(20.0, SliderKey::PageUp), 26.0);
        assert_eq!(slider.key_value(20.0, SliderKey::PageDown), 12.0);
        assert_eq!(slider.key_value(20.0, SliderKey::Home), 12.0);
        assert_eq!(slider.key_value(20.0, SliderKey::End), 26.0);
    }

    #[test]
    fn scroll_thumb_drag_and_track_press_page() {
        let viewport = Rect::new(0.0, 0.0, 300.0, 200.0);
        let scroll = scroll_from(viewport, 800.0, 0.0);
        assert_eq!(scroll.max_offset(), 800.0);
        // Press on the thumb: no jump. Below it: page down. Above: page up.
        let thumb = scroll.thumb(12.0, 30.0);
        assert_eq!(track_press_offset(&scroll, thumb.top() + 1.0, 1.0), 0.0);
        assert_eq!(track_press_offset(&scroll, 199.0, 1.0), 180.0);
        let deep = scroll_from(viewport, 800.0, 800.0);
        assert_eq!(track_press_offset(&deep, 1.0, 1.0), 620.0);
        // Dragging the thumb its full travel reaches the end; dragging
        // back past the start clamps to zero.
        let travel = 200.0 - thumb.height;
        assert!((scroll.drag_offset(0.0, travel, 30.0) - 800.0).abs() < 0.01);
        assert_eq!(scroll.drag_offset(400.0, -9999.0, 30.0), 0.0);
        assert_eq!(scroll.drag_offset(400.0, 9999.0, 30.0), 800.0);
    }

    #[test]
    fn scroll_lane_is_the_right_edge_only() {
        let viewport = Rect::new(10.0, 20.0, 300.0, 200.0);
        assert!(in_scroll_lane(viewport, Point::new(305.0, 100.0), 1.0));
        assert!(!in_scroll_lane(viewport, Point::new(200.0, 100.0), 1.0));
        assert!(!in_scroll_lane(viewport, Point::new(305.0, 10.0), 1.0));
        assert!(!in_scroll_lane(viewport, Point::new(305.0, 230.0), 1.0));
    }

    #[test]
    fn scroll_lane_never_reaches_outside_the_viewport() {
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let viewport = Rect::new(10.0, 20.0, 300.0 * zoom, 200.0 * zoom);
            let mid_y = viewport.top() + 10.0;
            // Painted lane and the two forgiving points left of it.
            assert!(in_scroll_lane(
                viewport,
                Point::new(viewport.right() - 14.0 * zoom, mid_y),
                zoom
            ));
            assert!(in_scroll_lane(
                viewport,
                Point::new(viewport.right() - 0.5, mid_y),
                zoom
            ));
            // One point past the right or bottom edge is not the lane.
            assert!(!in_scroll_lane(
                viewport,
                Point::new(viewport.right(), mid_y),
                zoom
            ));
            assert!(!in_scroll_lane(
                viewport,
                Point::new(viewport.right() + 2.0 * zoom, mid_y),
                zoom
            ));
            assert!(!in_scroll_lane(
                viewport,
                Point::new(viewport.right() - 1.0, viewport.bottom()),
                zoom
            ));
            assert!(!in_scroll_lane(
                viewport,
                Point::new(viewport.right() - 14.0 * zoom - 0.5, mid_y),
                zoom
            ));
        }
    }

    #[test]
    fn track_press_on_the_thumb_bottom_edge_pages() {
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let viewport = Rect::new(0.0, 0.0, 300.0 * zoom, 200.0 * zoom);
            let scroll = scroll_from(viewport, 800.0 * zoom, 0.0);
            let thumb = scroll.thumb(12.0 * zoom, 30.0 * zoom);
            assert_eq!(
                track_press_offset(&scroll, thumb.bottom() - 0.5, zoom),
                0.0,
                "z{zoom}"
            );
            assert_eq!(
                track_press_offset(&scroll, thumb.bottom(), zoom),
                180.0 * zoom,
                "z{zoom}"
            );
        }
    }

    #[test]
    fn a_press_over_the_text_is_an_editor_press_not_a_scroll_press() {
        assert_eq!(press_hit(Some(Hit::ScrollEditor)), Some(Hit::EditorArea));
        assert_eq!(press_hit(Some(Hit::ScrollPreview)), Some(Hit::PreviewArea));
        assert_eq!(press_hit(Some(Hit::EditorArea)), Some(Hit::EditorArea));
        assert_eq!(press_hit(Some(Hit::ScrollList)), Some(Hit::ScrollList));
        assert_eq!(press_hit(None), None);
    }

    #[test]
    fn list_blank_space_is_inside_the_list_but_not_on_its_scrollbar() {
        for zoom in [0.9, 1.0, 1.5] {
            let list = Rect::new(24.0, 120.0, 300.0 * zoom, 500.0);
            let lane = 12.0 * zoom;
            // Below the last card, and an empty list's middle.
            assert!(list_blank_at(Point::new(100.0, 600.0), list, lane, true));
            assert!(list_blank_at(Point::new(100.0, 300.0), list, lane, false));
            // The scrollbar lane, only while it is drawn.
            let on_lane = Point::new(list.right() - lane / 2.0, 300.0);
            assert!(!list_blank_at(on_lane, list, lane, true));
            assert!(list_blank_at(on_lane, list, lane, false));
            // Just left of the lane is still blank space.
            assert!(list_blank_at(
                Point::new(list.right() - lane - 0.5, 300.0),
                list,
                lane,
                true
            ));
            // Search field and folders row live above the list;
            // the editor is right of it. Neither is blank space.
            assert!(!list_blank_at(Point::new(100.0, 60.0), list, lane, true));
            assert!(!list_blank_at(
                Point::new(list.right() + 40.0, 300.0),
                list,
                lane,
                true
            ));
        }
    }

    #[test]
    fn resize_edges_are_the_same_width_on_all_four_sides() {
        for (w, h) in [(640.0, 440.0), (960.0, 640.0), (1920.0, 1080.0)] {
            let edge = 6.0;
            // Last pixel column/row inside each edge resizes; the first
            // one past it does not.
            assert!(resize_edges(5.0, h / 2.0, w, h, edge).0);
            assert!(!resize_edges(6.0, h / 2.0, w, h, edge).0);
            assert!(resize_edges(w - 6.0, h / 2.0, w, h, edge).1);
            assert!(!resize_edges(w - 7.0, h / 2.0, w, h, edge).1);
            assert!(resize_edges(w / 2.0, 5.0, w, h, edge).2);
            assert!(!resize_edges(w / 2.0, 6.0, w, h, edge).2);
            assert!(resize_edges(w / 2.0, h - 6.0, w, h, edge).3);
            assert!(!resize_edges(w / 2.0, h - 7.0, w, h, edge).3);
            // Corners report both edges.
            assert_eq!(
                resize_edges(0.0, 0.0, w, h, edge),
                (true, false, true, false)
            );
            assert_eq!(
                resize_edges(w - 1.0, h - 1.0, w, h, edge),
                (false, true, false, true)
            );
        }
    }

    #[test]
    fn editor_row_fallback_follows_the_press_direction() {
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let row_h = 24.0 * zoom;
            let rows = [
                (0, 5, 0.0, row_h),
                (6, 11, row_h, row_h),
                (12, 17, row_h * 2.0, row_h),
            ];
            // Above the first row: first row, not last.
            assert_eq!(editor_row_at(&rows, -10.0 * zoom), Some(rows[0]));
            // On a shared edge: the lower row (half-open).
            assert_eq!(editor_row_at(&rows, row_h), Some(rows[1]));
            assert_eq!(editor_row_at(&rows, row_h - 0.5), Some(rows[0]));
            // Below the last row: last row.
            assert_eq!(editor_row_at(&rows, row_h * 10.0), Some(rows[2]));
            assert_eq!(editor_row_at(&[], 0.0), None);
        }
    }

    #[test]
    fn restoring_a_vanished_notes_draft_brings_the_text_back() {
        // The parked-draft banner for a note deleted outside
        // Folio: Restore must recreate the text as a note, not
        // select the ghost, fail the save and drop the banner.
        let scratch = crate::model::scratch::Scratch::new("restore-vanished");
        let store = Arc::new(Store::for_test(scratch.path()));
        store
            .save_draft("", "ghost.md", "Kept title\nbody", "base")
            .unwrap();
        let state = State::new(crate::model::settings::Settings::default());
        let mut app = App::new(
            Arc::new(Log::open(scratch.path())),
            scratch.path().to_path_buf(),
            store.clone(),
            state,
        );
        assert!(app.restore_draft("", "ghost.md"));
        assert!(
            app.state
                .notes
                .iter()
                .any(|note| note.content == "Kept title\nbody"),
            "restored text is a live note"
        );
        assert_eq!(
            app.state.selected_note().map(|note| note.content.as_str()),
            Some("Kept title\nbody")
        );
        assert!(store.drafts().is_empty(), "draft cleared once landed");
    }

    #[test]
    fn restoring_a_draft_from_archive_or_trash_scope_lands() {
        // Live note, but the user is browsing the Archive when
        // they click Restore: the read-only scope used to refuse
        // and the banner was a dead end.
        let scratch = crate::model::scratch::Scratch::new("restore-archive-scope");
        let store = Arc::new(Store::for_test(scratch.path()));
        let note = store.create_note("", "Original title\nbody").unwrap();
        store
            .save_draft("", &note.file_name, "Recovered title\nbody", "base")
            .unwrap();
        let state = State::new(crate::model::settings::Settings::default());
        let mut app = App::new(
            Arc::new(Log::open(scratch.path())),
            scratch.path().to_path_buf(),
            store.clone(),
            state,
        );
        app.actions().refresh();
        app.state.scope = Scope::Archive;
        assert!(app.restore_draft("", &note.file_name));
        assert_eq!(app.state.scope, Scope::All);
        assert_eq!(
            app.state.selected_note().map(|n| n.content.as_str()),
            Some("Recovered title\nbody")
        );

        // The note itself archived after the draft was parked:
        // the text comes back as a new live note and the archived
        // original is untouched.
        let archived = store.create_note("", "To archive\nbody").unwrap();
        store
            .archive_notes(&[(String::new(), archived.file_name.clone())])
            .unwrap();
        store
            .save_draft(
                crate::model::names::ARCHIVE_FOLDER,
                &archived.file_name,
                "Archived recovered\nbody",
                "base",
            )
            .unwrap();
        app.actions().refresh();
        app.state.scope = Scope::Trash;
        assert!(app.restore_draft(crate::model::names::ARCHIVE_FOLDER, &archived.file_name));
        assert!(
            app.state
                .notes
                .iter()
                .any(|n| n.content == "Archived recovered\nbody"),
            "recovered text is a live note"
        );
        assert!(
            app.state
                .archive
                .iter()
                .any(|n| n.content == "To archive\nbody"),
            "archived original untouched"
        );
        assert!(store.drafts().is_empty(), "drafts cleared once landed");
    }

    #[test]
    fn dialog_initial_focus_is_sensible() {
        let acts = |list: &[DlgAct]| -> Vec<DlgHit> {
            list.iter()
                .map(|act| DlgHit {
                    rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                    clip: Rect::new(0.0, 0.0, 100.0, 100.0),
                    act: *act,
                })
                .collect()
        };
        let confirm = |danger: bool, input: Option<String>| {
            Dialog::Confirm(Confirm {
                title: "T".into(),
                message: "M".into(),
                danger,
                action: ConfirmAction::DraftConflict {
                    folder: String::new(),
                    file_name: String::new(),
                },
                input,
            })
        };
        // Danger starts on Cancel, never the destructive button.
        let list = acts(&[DlgAct::Cancel, DlgAct::Confirm]);
        assert_eq!(initial_dialog_focus(&list, &confirm(true, None)), Some(0));
        assert_eq!(initial_dialog_focus(&list, &confirm(false, None)), Some(1));
        // A field confirm starts in the field.
        let list = acts(&[DlgAct::Field, DlgAct::Cancel, DlgAct::Confirm]);
        assert_eq!(
            initial_dialog_focus(&list, &confirm(false, Some("x".into()))),
            Some(0)
        );
        // Preferences starts past the header Close, on content.
        let list = acts(&[DlgAct::Close, DlgAct::Page(0), DlgAct::Page(1)]);
        assert_eq!(
            initial_dialog_focus(&list, &Dialog::Preferences { page: 0 }),
            Some(1)
        );
        // Informational dialogs start on Close/Done, not a link
        // or a restore inside them.
        let list = acts(&[DlgAct::Close, DlgAct::Github, DlgAct::Close]);
        assert_eq!(initial_dialog_focus(&list, &Dialog::About), Some(2));
        let list = acts(&[DlgAct::Close, DlgAct::VersionRestore(0)]);
        assert_eq!(
            initial_dialog_focus(
                &list,
                &Dialog::Versions {
                    folder: String::new(),
                    file_name: "a.md".into(),
                }
            ),
            Some(0)
        );
        // The quick switcher keeps caret + active row.
        let list = acts(&[DlgAct::QuickPick(0)]);
        assert_eq!(
            initial_dialog_focus(
                &list,
                &Dialog::QuickSwitcher {
                    query: String::new(),
                    active: 0,
                }
            ),
            None
        );
    }

    #[test]
    fn note_identity_refuses_network_paths_but_not_verbatim_local_ones() {
        let scratch = crate::model::scratch::Scratch::new("note-identity");
        let notes = scratch.path().join("Notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("note.md"), "text").unwrap();
        // Network and verbatim-UNC forms never reach the disk.
        assert_eq!(
            note_identity(scratch.path(), Path::new(r"\\server\share\Notes\note.md")),
            None
        );
        assert_eq!(
            note_identity(
                scratch.path(),
                Path::new(r"\\?\UNC\server\share\Notes\note.md")
            ),
            None
        );
        // The verbatim form of the local path still names the note.
        let verbatim = format!(r"\\?\{}\Notes\note.md", scratch.path().display());
        assert_eq!(
            note_identity(scratch.path(), Path::new(&verbatim)),
            Some((String::new(), "note.md".to_string()))
        );
    }
}
