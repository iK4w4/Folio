//! Drawing the window: title bar, sidebar, note cards, folder drawer, and
//! the frame the editor sits in. Every clickable thing registers a hit
//! region as it is drawn; the message handler answers clicks from the last
//! frame's regions, so what is seen is exactly what can be clicked.
//!
//! Layout is solved from the space available (`crate::ui::layout`): the
//! sidebar width comes from the window and zoom, clipped regions scroll
//! with a reserved lane, and hit rects are intersected with their
//! viewport so nothing invisible can be clicked.

use crate::app::actions::{card_key, visible_indices};
use crate::app::draw::{
    ButtonKind, Draw, aurora, blend, centred_in, color, dim, field_text, icon_label_group,
    inner_stroke,
};
use crate::app::motion::{self, dur, half};
use crate::app::state::*;
use crate::model::display;
use crate::model::search;
use crate::model::stats;
use crate::model::time::Moment;
use crate::sys::text::Weight;
use crate::ui::geom::Rect;
use crate::ui::icons::Icon;
use crate::ui::layout::{self, Scroll};
use crate::ui::paint::Style;

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    TitleDrag,
    NewNote,
    Shortcuts,
    Preferences,
    About,
    Minimize,
    Maximize,
    Close,
    SearchField,
    ClearSearch,
    FoldersToggle,
    NewFolder,
    SortMenu,
    ScopeAll,
    ScopeNoFolder,
    ScopeFolder(String),
    ScopeTrash,
    ScopeArchive,
    EmptyTrash,
    Tag(String),
    ToastUndo,
    ToolbarOverflow,
    NoteCard(String, String),
    Repair(String, String),
    EmptyAction,
    EditorArea,
    PreviewArea,
    FolderPick,
    PinToggle,
    ViewMode(&'static str),
    Undo,
    Redo,
    MoreMenu,
    Versions,
    ExportNote,
    TrashNote,
    FindOpen,
    FocusMode,
    Toolbar(usize),
    FindField,
    ReplaceField,
    FindClose,
    FindPrev,
    FindNext,
    ReplaceOne,
    ReplaceAll,
    BannerButton(usize, usize),
    MenuItem(usize),
    MenuSubItem(usize),
    ScrollList,
    ScrollEditor,
    ScrollPreview,
}

/// A sidebar region that currently scrolls: the app routes the
/// wheel and thumb drags by viewport, clamping to `max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollRegion {
    pub viewport: Rect,
    pub max: f32,
    pub drawer: bool,
}

pub struct Hits(pub Vec<(Rect, Hit)>);

impl Default for Hits {
    fn default() -> Hits {
        Hits::new()
    }
}

impl Hits {
    pub fn new() -> Hits {
        Hits(Vec::new())
    }
    pub fn add(&mut self, rect: Rect, hit: Hit) {
        self.0.push((rect, hit));
    }
    pub fn at(&self, point: crate::ui::geom::Point) -> Option<Hit> {
        self.0
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(point))
            .map(|(_, hit)| hit.clone())
    }
}

/// The rectangles of one frame, shared by drawing and clicking.
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub window: Rect,
    pub title: Rect,
    pub sidebar: Rect,
    pub editor_column: Rect,
    pub list: Rect,
    pub drawer: Rect,
}

/// The title bar icon's side, in points at 100% zoom.
const LOGO_SIDE: f32 = 24.0;

/// The title bar's height, in points at 100% zoom.
pub const TITLE_H: f32 = 44.0;

/// The title bar icon's size in screen pixels, at `zoom` and `k` screen
/// pixels per point, so the app can make a copy of the icon that size.
pub fn logo_pixels(zoom: f32, k: f32) -> u32 {
    (LOGO_SIDE * zoom * k).round() as u32
}

/// Width of a labelled sidebar-row button: 10 pad, 14 icon, 6 gap,
/// the label, 6 gap, a tail (count chip or chevron), 10 pad.
fn row_button_width(label_w: f32, tail_w: f32, zoom: f32) -> f32 {
    label_w + tail_w + 46.0 * zoom
}

/// The two middles a note card is built on: the title line's centre
/// (the pin badge centres on it) and the meta line's centre (the
/// error icon and the Repair button centre on it).
fn card_centres(card: Rect, zoom: f32) -> (f32, f32) {
    (card.top() + 19.0 * zoom, card.bottom() - 15.0 * zoom)
}

/// The sidebar's grid: one control height for the search field and the
/// button row, one gap between every block, one inset inside a card.
const CONTROL_H: f32 = 34.0;
const GAP: f32 = 8.0;
const CARD_PAD: f32 = 14.0;

pub fn frame_layout(window: Rect, state: &State, zoom: f32) -> Frame {
    let z = |v: f32| v * zoom;
    let title_h = z(TITLE_H).min(window.height.max(0.0));
    let title = Rect::new(0.0, 0.0, window.width.max(0.0), title_h);
    let body = Rect::new(
        0.0,
        title.height,
        window.width.max(0.0),
        (window.height - title.height).max(0.0),
    );
    if state.focus_mode {
        // Centred reading column, clamped inside the window with a margin.
        let width = z(760.0).min((body.width - z(24.0)).max(0.0));
        let column = Rect::new(
            ((body.width - width) / 2.0).max(0.0),
            body.top(),
            width,
            body.height,
        );
        return Frame {
            window,
            title,
            sidebar: Rect::ZERO,
            editor_column: column,
            list: Rect::ZERO,
            drawer: Rect::ZERO,
        };
    }
    let sidebar_w = layout::sidebar_width(window.width.max(0.0), zoom);
    let sidebar = Rect::new(
        z(12.0).min(body.width),
        (body.top() + z(12.0)).min(body.bottom()),
        sidebar_w.min((body.width - z(12.0)).max(0.0)),
        (body.height - z(24.0)).max(0.0),
    );
    let column_left = (sidebar.right() + z(12.0)).min(body.right());
    let column = Rect::new(
        column_left,
        body.top(),
        (body.right() - column_left).max(0.0),
        body.height,
    );
    Frame {
        window,
        title,
        sidebar,
        editor_column: column,
        list: Rect::ZERO,
        drawer: Rect::ZERO,
    }
}

pub fn draw_scene(
    draw: &mut Draw,
    state: &State,
    frame: &Frame,
    hits: &mut Hits,
    maximized: bool,
) -> Vec<ScrollRegion> {
    let _ = aurora(draw, frame.window);
    draw_title(draw, state, frame, hits, maximized);
    if state.focus_mode {
        Vec::new()
    } else {
        draw_sidebar(draw, state, frame, hits)
    }
}

fn draw_title(draw: &mut Draw, state: &State, frame: &Frame, hits: &mut Hits, maximized: bool) {
    let t = draw.theme;
    let bar = frame.title;
    let _ = draw.painter.fill(bar, color(t.glass_solid));
    let _ = draw.painter.fill(
        Rect::new(0.0, bar.bottom() - 1.0, bar.width, 1.0),
        color(t.border),
    );
    // Drag first: every control registered after it wins the hit test.
    hits.add(bar, Hit::TitleDrag);
    let _ = state;

    // Right cluster, solved as one tight group: New | shortcuts,
    // preferences, about | window controls. One spacing system: 4 inside
    // a group, 12 between groups, 12 from the edge.
    // Controls are 30 points in a 44-point bar: 7 points of clear space
    // above and below, so nothing ever touches the top of the screen.
    let btn = draw.z(30.0);
    let gap_in = draw.z(4.0);
    let gap_group = draw.z(12.0);
    let edge = draw.z(14.0);
    let new_full = draw.z(80.0);
    // Left identity: real icon + wordmark. The wordmark hides first when
    // the two sides would meet; then New shrinks to its icon.
    let logo_side = draw.z(LOGO_SIDE);
    let word_font = draw.font_weight(14.0, Weight::Semibold);
    let word_w = draw.measure("Folio", word_font);
    let left_full = edge + logo_side + draw.z(10.0) + word_w;
    let captions_w = 3.0 * draw.z(46.0);
    let cluster = |new_w: f32, icons: usize| {
        new_w
            + gap_group
            + icons as f32 * btn
            + icons.saturating_sub(1) as f32 * gap_in
            + gap_group
            + captions_w
    };
    let show_word = left_full + gap_group + cluster(new_full, 3) <= bar.width;
    let left_min = edge + logo_side + gap_group;
    let icons = if left_min + cluster(new_full, 3) <= bar.width {
        3
    } else if left_min + cluster(new_full, 2) <= bar.width {
        2
    } else {
        1
    };
    let new_w = if left_min + cluster(new_full, icons) <= bar.width {
        new_full
    } else {
        btn
    };
    let logo = Rect::new(
        edge,
        bar.top() + (bar.height - logo_side) / 2.0,
        logo_side,
        logo_side,
    );
    let logo = draw.logo(logo);
    if show_word {
        // The wordmark hangs off the icon as drawn (pixel-snapped),
        // centred on the icon's own middle.
        draw.label(
            Rect::new(
                logo.right() + draw.z(10.0),
                logo.centre().y - bar.height / 2.0,
                word_w,
                bar.height,
            ),
            "Folio",
            word_font,
            t.text,
        );
    }

    // Window controls, right to left: close, maximize, minimize. They
    // span the bar's full height and meet the window's right edge, as
    // Windows' own caption buttons do, so a flick to the corner closes.
    let caption_w = draw.z(46.0);
    let mut x = bar.right();
    for (icon, hit, danger, turn) in [
        (Icon::X, Hit::Close, true, 0.0),
        (
            if maximized { Icon::Copy } else { Icon::Square },
            Hit::Maximize,
            false,
            // Restore is the copy glyph turned half round, so the
            // front square sits bottom-left as Windows draws it.
            if maximized { 180.0 } else { 0.0 },
        ),
        (Icon::Minus, Hit::Minimize, false, 0.0),
    ] {
        x -= caption_w;
        let rect = Rect::new(x, bar.top(), caption_w, (bar.height - 1.0).max(0.0));
        let h = draw.hover("caption", rect, true);
        let p = draw.press("caption-press", rect, true);
        if h > 0.01 {
            let fill = if danger {
                blend(t.danger, t.danger.mix(crate::model::theme::BLACK, 0.18), p)
            } else {
                t.text.fade(0.07 + 0.05 * f64::from(p))
            };
            let _ = draw.painter.fill(rect, color(dim(fill, h)));
        }
        let fg = if danger {
            blend(t.muted, t.danger_text, h)
        } else {
            blend(t.muted, t.text, h)
        };
        let side = draw.z(if danger { 15.0 } else { 13.0 });
        // Centred in the whole bar, like the logo and the buttons
        // beside it; the hover fill stops above the border line,
        // the icon does not move up with it.
        let icon_box = Rect::new(rect.left(), bar.top(), rect.width, bar.height);
        draw.icon_turned(icon, centred_in(icon_box, side, side), fg, turn);
        hits.add(rect, hit);
    }
    x -= gap_group;
    // Right to left: About drops first, then Shortcuts; Preferences and
    // New are the last to go.
    let icon_buttons: &[(Icon, Hit)] = match icons {
        3 => &[
            (Icon::Info, Hit::About),
            (Icon::Settings, Hit::Preferences),
            (Icon::HelpCircle, Hit::Shortcuts),
        ],
        2 => &[
            (Icon::Settings, Hit::Preferences),
            (Icon::HelpCircle, Hit::Shortcuts),
        ],
        _ => &[(Icon::Settings, Hit::Preferences)],
    };
    for (icon, hit) in icon_buttons.iter().map(|(i, h)| (*i, h.clone())) {
        x -= btn;
        let rect = Rect::new(x, bar.top() + (bar.height - btn) / 2.0, btn, btn);
        draw.icon_button(rect, icon, false, true);
        hits.add(rect, hit);
        x -= gap_in;
    }
    x = x + gap_in - gap_group;
    let new_rect = Rect::new(x - new_w, bar.top() + (bar.height - btn) / 2.0, new_w, btn);
    let h = draw.hover("new", new_rect, true);
    let p = draw.press("new-press", new_rect, true);
    draw.button_surface(new_rect, ButtonKind::Accent, h, p, true);
    let plus_side = draw.z(14.0);
    if new_w > btn + draw.z(8.0) {
        let font = draw.font_weight(12.0, Weight::Semibold);
        let text_w = draw.measure("New", font);
        let (icon_rect, label_rect) = icon_label_group(new_rect, plus_side, draw.z(6.0), text_w);
        draw.icon(Icon::Plus, icon_rect, t.on_accent);
        draw.label(label_rect, "New", font, t.on_accent);
    } else {
        draw.icon(
            Icon::Plus,
            centred_in(new_rect, plus_side, plus_side),
            t.on_accent,
        );
    }
    hits.add(new_rect, Hit::NewNote);
}

fn draw_sidebar(
    draw: &mut Draw,
    state: &State,
    frame: &Frame,
    hits: &mut Hits,
) -> Vec<ScrollRegion> {
    let t = draw.theme;
    let panel = frame.sidebar;
    draw.panel(panel);
    let pad = draw.z(12.0);
    let inner = Rect::new(
        panel.left() + pad,
        panel.top() + pad,
        (panel.width - pad * 2.0).max(0.0),
        (panel.height - pad * 2.0).max(0.0),
    );
    let mut regions = Vec::new();
    draw.painter.clip(inner);
    // Search field. The clear slot is always reserved so the text never
    // jumps when a query appears.
    let search_rect = Rect::new(inner.left(), inner.top(), inner.width, draw.z(CONTROL_H));
    let focused = state.focus == Focus::Search;
    let h = draw.hover("search", search_rect, true);
    let f = draw.spring(
        motion::key_of("search-focus", 0u8),
        if focused { 1.0 } else { 0.0 },
        half::SLIDE,
    );
    let radius = draw.z(10.0);
    // No halo: a text field shows the caret and a quiet border, the
    // standard way. Clicking it must not outline the sidebar.
    let fill = blend(t.bg.fade(0.40), t.bg.fade(0.62), h.max(f));
    let _ = draw.painter.fill_rounded(search_rect, radius, color(fill));
    let border = blend(
        blend(t.glass_border, t.border_strong, h * 0.6),
        blend(t.border_strong, t.ring, 0.55),
        f,
    );
    let (border_rect, border_radius) = inner_stroke(search_rect, radius, 1.0);
    let _ = draw
        .painter
        .stroke_rounded(border_rect, border_radius, 1.0, color(border));
    draw.icon(
        Icon::Search,
        centred_in(
            Rect::new(
                search_rect.left() + draw.z(11.0),
                search_rect.top(),
                draw.z(14.0),
                search_rect.height,
            ),
            draw.z(14.0),
            draw.z(14.0),
        ),
        blend(t.faint, t.accent_text, f),
    );
    let text_rect = Rect::new(
        search_rect.left() + draw.z(32.0),
        search_rect.top(),
        (search_rect.width - draw.z(32.0) - draw.z(34.0)).max(0.0),
        search_rect.height,
    );
    // Caret, selection and horizontal shift like every other field.
    field_text(
        draw,
        text_rect,
        &state.search.clone(),
        state.search_edit,
        "Search notes",
        draw.font(12.0),
        focused,
        draw.caret_on,
        None,
    );
    if state.search.is_empty() {
        if !focused {
            // The shortcut as a key cap, where the clear button will be.
            let font = draw.mono(10.0);
            let cap_w = draw.measure("Ctrl F", font) + draw.z(12.0);
            let cap = Rect::new(
                search_rect.right() - draw.z(8.0) - cap_w,
                search_rect.top() + (search_rect.height - draw.z(20.0)) / 2.0,
                cap_w,
                draw.z(20.0),
            );
            if cap.left()
                > text_rect.left() + draw.measure("Search notes", draw.font(12.0)) + draw.z(8.0)
            {
                let _ = draw
                    .painter
                    .fill_rounded(cap, draw.z(6.0), color(t.text.fade(0.06)));
                let (cap_border, cap_radius) = inner_stroke(cap, draw.z(6.0), 1.0);
                let _ =
                    draw.painter
                        .stroke_rounded(cap_border, cap_radius, 1.0, color(t.glass_border));
                let w = draw.measure("Ctrl F", font);
                draw.label(
                    Rect::new(cap.left() + (cap.width - w) / 2.0, cap.top(), w, cap.height),
                    "Ctrl F",
                    font,
                    t.faint,
                );
            }
        }
    }
    // Field first, clear after: the clear button must win its own rect.
    hits.add(search_rect.intersect(inner), Hit::SearchField);
    if !state.search.is_empty() {
        let clear = Rect::new(
            search_rect.right() - draw.z(30.0),
            search_rect.top() + (search_rect.height - draw.z(24.0)) / 2.0,
            draw.z(24.0),
            draw.z(24.0),
        );
        draw.icon_button(clear, Icon::X, false, true);
        hits.add(clear.intersect(inner), Hit::ClearSearch);
    }
    let mut y = search_rect.bottom() + draw.z(GAP);
    // Result line.
    let visible = visible_indices(state);
    if !state.search_applied.trim().is_empty() || state.scope != Scope::All {
        let scope_text = match &state.scope {
            Scope::All => String::new(),
            other => format!(" in {}", other.label()),
        };
        let count = visible.len();
        let line = format!(
            "{count} {}{scope_text}",
            if count == 1 { "note" } else { "notes" }
        );
        draw.label(
            Rect::new(inner.left(), y, inner.width, draw.z(14.0)),
            &line,
            draw.font(10.0),
            t.faint,
        );
        y += draw.z(14.0 + GAP);
    }
    // Folders toggle + new folder (left job) and sort (right job), widths
    // measured from their labels. When the row is narrow the sort shrinks
    // to its icon first, then the toggle; nothing overlaps.
    let row_h = draw.z(CONTROL_H);
    let row = Rect::new(inner.left(), y, inner.width, row_h);
    let folder_count = state.folders.len().to_string();
    let count_w = draw.measure(&folder_count, draw.mono(10.0)) + draw.z(10.0);
    // One geometry for the row's labelled buttons: 10 pad, 14 icon,
    // 6 gap, label, 6 gap, then chip/chevron and 10 pad.
    let toggle_full = row_button_width(
        draw.measure("Folders", draw.font_weight(12.0, Weight::Semibold)),
        count_w,
        draw.zoom,
    );
    let sort_full = row_button_width(
        draw.measure(state.sort.label(), draw.font_weight(12.0, Weight::Semibold)),
        draw.z(14.0),
        draw.zoom,
    );
    let plus_w = row_h;
    let gap = draw.z(GAP);
    let mut toggle_w = toggle_full;
    let mut sort_w = sort_full;
    if toggle_w + gap + plus_w + gap + sort_w > row.width {
        sort_w = row_h; // icon only
    }
    if toggle_w + gap + plus_w + gap + sort_w > row.width {
        toggle_w = row_h; // icon only
    }
    // Last resort at extreme narrowness: the toggle takes what remains.
    toggle_w = toggle_w.min((row.width - gap - plus_w - gap - sort_w).max(0.0));
    let toggle = Rect::new(row.left(), row.top(), toggle_w, row.height);
    if toggle_w >= toggle_full - 0.5 {
        let open = state.drawer_open;
        let h = draw.hover("folders", toggle, true);
        let p = draw.press("folders-press", toggle, true);
        let on = draw.spring(
            motion::key_of("folders-on", 0u8),
            if open { 1.0 } else { 0.0 },
            half::SLIDE,
        );
        let fg = draw.choice_surface(toggle, on, h, p);
        let side = draw.z(14.0);
        draw.icon(
            if open { Icon::FolderOpen } else { Icon::Folder },
            Rect::new(
                toggle.left() + draw.z(10.0),
                toggle.top() + (toggle.height - side) / 2.0,
                side,
                side,
            ),
            fg,
        );
        let font = draw.font_weight(12.0, Weight::Semibold);
        let label_w = draw.measure("Folders", font);
        draw.label(
            Rect::new(
                toggle.left() + draw.z(30.0),
                toggle.top(),
                label_w,
                toggle.height,
            ),
            "Folders",
            font,
            fg,
        );
        let chip = Rect::new(
            toggle.left() + draw.z(36.0) + label_w,
            toggle.top() + (toggle.height - draw.z(18.0)) / 2.0,
            count_w,
            draw.z(18.0),
        );
        let chip_fill = blend(t.text.fade(0.08), t.accent.fade(0.16), on);
        let _ = draw
            .painter
            .fill_rounded(chip, chip.height / 2.0, color(chip_fill));
        let w = draw.measure(&folder_count, draw.mono(10.0));
        draw.label(
            Rect::new(
                chip.left() + (chip.width - w) / 2.0,
                chip.top(),
                w,
                chip.height,
            ),
            &folder_count,
            draw.mono(10.0),
            blend(t.muted, t.accent_text, on),
        );
    } else {
        draw.icon_button(toggle, Icon::Folder, state.drawer_open, true);
    }
    hits.add(toggle.intersect(inner), Hit::FoldersToggle);
    let plus = Rect::new(toggle.right() + gap, row.top(), plus_w, row.height);
    draw.icon_button(plus, Icon::Plus, false, true);
    hits.add(plus.intersect(inner), Hit::NewFolder);
    let sort_rect = Rect::new(row.right() - sort_w, row.top(), sort_w, row.height);
    if sort_w >= sort_full - 0.5 {
        // Icon, label and chevron as one row, so the label can never run
        // under the chevron.
        let h = draw.hover("sort", sort_rect, true);
        let p = draw.press("sort-press", sort_rect, true);
        draw.button_surface(sort_rect, ButtonKind::Ghost, h, p, true);
        let side = draw.z(14.0);
        let mid = sort_rect.top() + (sort_rect.height - side) / 2.0;
        draw.icon(
            Icon::ArrowUpDown,
            Rect::new(sort_rect.left() + draw.z(10.0), mid, side, side),
            t.muted,
        );
        let font = draw.font_weight(12.0, Weight::Semibold);
        draw.label(
            Rect::new(
                sort_rect.left() + draw.z(30.0),
                sort_rect.top(),
                (sort_rect.width - draw.z(60.0)).max(0.0),
                sort_rect.height,
            ),
            state.sort.label(),
            font,
            t.text,
        );
        draw.icon(
            Icon::ChevronDown,
            Rect::new(sort_rect.right() - draw.z(24.0), mid, side, side),
            blend(t.muted, t.text, h),
        );
    } else {
        draw.icon_button(sort_rect, Icon::ArrowUpDown, false, true);
    }
    hits.add(sort_rect.intersect(inner), Hit::SortMenu);
    y = row.bottom() + draw.z(GAP);
    // Folder drawer: desired height from its rows, capped so the list
    // keeps a usable minimum; the rows scroll inside what remains.
    if state.drawer_open {
        let rows = 4 + state.folders.len();
        let header_h = draw.z(36.0);
        let desired = header_h + rows as f32 * draw.z(36.0);
        let min_list = draw.z(96.0);
        let available = (inner.bottom() - y - draw.z(8.0) - min_list).max(0.0);
        let drawer_h = desired.min(draw.z(280.0)).min(available.max(draw.z(72.0)));
        let drawer = Rect::new(
            inner.left(),
            y,
            inner.width,
            drawer_h.min((inner.bottom() - y).max(0.0)),
        );
        // Radius 12, like the search field above it, not the
        // sidebar panel's 18: the drawer sits inside that panel.
        let mut drawer_style = Style::panel(
            color(t.bg),
            color(t.glass_border),
            color(t.glass_highlight),
            color(t.shadow),
        );
        drawer_style.radius = 12.0;
        draw.surface_scaled(drawer, &drawer_style);
        if let Some(region) = draw_drawer(draw, state, drawer, hits) {
            regions.push(region);
        }
        y = drawer.bottom() + draw.z(GAP);
    }
    // Empty Trash lives in the Trash scope, where the trash is.
    if state.scope == Scope::Trash && !state.trash.is_empty() {
        let btn = Rect::new(inner.left(), y, inner.width, draw.z(34.0));
        let label = format!(
            "Empty Trash ({} {})",
            state.trash.len(),
            if state.trash.len() == 1 {
                "note"
            } else {
                "notes"
            }
        );
        let _ = draw.button(btn, &label, ButtonKind::DangerGhost, true);
        hits.add(btn.intersect(inner), Hit::EmptyTrash);
        y = btn.bottom() + draw.z(GAP);
    }
    // Notes list takes whatever height is left, never negative.
    let list = Rect::new(
        inner.left(),
        y.min(inner.bottom()),
        inner.width,
        (inner.bottom() - y).max(0.0),
    );
    if let Some(region) = draw_list(draw, state, list, &visible, hits) {
        regions.push(region);
    }
    draw.painter.unclip();
    regions
}

fn draw_drawer(
    draw: &mut Draw,
    state: &State,
    drawer: Rect,
    hits: &mut Hits,
) -> Option<ScrollRegion> {
    let t = draw.theme;
    let pad = draw.z(10.0);
    // Pinned header: title, count, new-folder button sized by its label.
    let header_h = draw.z(36.0);
    let new_w = draw.measure("New folder", draw.font_weight(12.0, Weight::Semibold)) + draw.z(24.0);
    let new_btn_w = new_w.min((drawer.width - pad * 2.0).max(0.0));
    let new_btn = Rect::new(
        (drawer.right() - pad - new_btn_w).max(drawer.left() + pad),
        drawer.top() + draw.z(5.0),
        new_btn_w,
        draw.z(26.0),
    );
    let title_w = draw.measure("FOLDERS", draw.font_weight(11.0, Weight::Semibold));
    draw.label(
        Rect::new(
            drawer.left() + pad,
            drawer.top(),
            title_w.min((new_btn.left() - drawer.left() - pad - draw.z(36.0)).max(0.0)),
            header_h,
        ),
        "FOLDERS",
        draw.font_weight(11.0, Weight::Semibold),
        t.muted,
    );
    let count = format!("{}", state.folders.len());
    draw.label(
        Rect::new(
            drawer.left() + pad + title_w + draw.z(6.0),
            drawer.top(),
            draw.z(30.0),
            header_h,
        ),
        &count,
        draw.mono(10.0),
        t.faint,
    );
    let _ = draw.button(new_btn, "New folder", ButtonKind::Ghost, true);
    hits.add(new_btn.intersect(drawer), Hit::NewFolder);

    // Scrolling rows under the header.
    let row_h = draw.z(36.0);
    let rows = 4 + state.folders.len();
    let viewport = Rect::new(
        drawer.left(),
        drawer.top() + header_h,
        drawer.width,
        (drawer.height - header_h).max(0.0),
    );
    let content_h = rows as f32 * row_h;
    let scroll = Scroll::new(viewport, content_h, state.drawer_scroll);
    let lane = layout::space::SCROLL_LANE * draw.zoom;
    let row_w = (scroll.content_width(lane) - draw.z(12.0)).max(0.0);
    let mut y = viewport.top() + draw.z(2.0) - scroll.offset;
    draw.painter.clip(viewport);
    let mut row = |draw: &mut Draw,
                   hits: &mut Hits,
                   icon: Icon,
                   key: &str,
                   label: &str,
                   count: Option<usize>,
                   selected: bool,
                   hit: Hit,
                   icon_color: crate::model::theme::Rgb| {
        let rect = Rect::new(drawer.left() + draw.z(6.0), y, row_w, row_h - draw.z(4.0));
        y += row_h;
        if rect.bottom() < viewport.top() || rect.top() > viewport.bottom() {
            return;
        }
        let visible_row = rect.intersect(viewport);
        let h = draw.hover("drawer-row", visible_row, !visible_row.is_empty());
        let on = draw.spring(
            motion::key_of("drawer-on", key),
            if selected { 1.0 } else { 0.0 },
            half::SLIDE,
        );
        let radius = draw.z(10.0);
        let fill = blend(t.raised.fade(0.0), t.raised, (0.65 * h).max(on));
        if fill.a > 0 {
            let _ = draw.painter.fill_rounded(rect, radius, color(fill));
        }
        if on > 0.01 {
            // The chosen row carries an accent bar at its leading edge.
            let bar_h = rect.height * (0.35 + 0.25 * on);
            let _ = draw.painter.fill_rounded(
                Rect::new(
                    rect.left() + draw.z(3.0),
                    rect.top() + (rect.height - bar_h) / 2.0,
                    draw.z(3.0),
                    bar_h,
                ),
                draw.z(1.5),
                color(dim(t.ring, on)),
            );
        }
        draw.icon(
            icon,
            Rect::new(
                rect.left() + draw.z(10.0),
                rect.top() + (rect.height - draw.z(14.0)) / 2.0,
                draw.z(14.0),
                draw.z(14.0),
            ),
            icon_color,
        );
        let fg = blend(t.text, t.accent_text, on);
        draw.label(
            Rect::new(
                rect.left() + draw.z(32.0),
                rect.top(),
                (rect.width - draw.z(70.0)).max(0.0),
                rect.height,
            ),
            label,
            draw.font(12.0),
            fg,
        );
        if let Some(count) = count {
            let text = count.to_string();
            let w = draw.measure(&text, draw.mono(10.0));
            draw.label(
                Rect::new(rect.right() - draw.z(10.0) - w, rect.top(), w, rect.height),
                &text,
                draw.mono(10.0),
                t.faint,
            );
        }
        let hit_rect = rect.intersect(viewport);
        if !hit_rect.is_empty() {
            hits.add(hit_rect, hit);
        }
    };
    row(
        draw,
        hits,
        Icon::Files,
        "scope-all",
        "All notes",
        Some(state.notes.len()),
        state.scope == Scope::All,
        Hit::ScopeAll,
        t.accent_text,
    );
    row(
        draw,
        hits,
        Icon::Inbox,
        "scope-no-folder",
        "No folder",
        Some(state.root_count),
        state.scope == Scope::NoFolder,
        Hit::ScopeNoFolder,
        t.pin,
    );
    for folder in &state.folders {
        let selected = state.scope == Scope::Folder(folder.name.clone());
        row(
            draw,
            hits,
            Icon::Folder,
            &folder.name.clone(),
            &folder.name.clone(),
            Some(folder.count),
            selected,
            Hit::ScopeFolder(folder.name.clone()),
            t.faint,
        );
    }
    row(
        draw,
        hits,
        Icon::Archive,
        "scope-archive",
        "Archive",
        Some(state.archive.len()),
        state.scope == Scope::Archive,
        Hit::ScopeArchive,
        t.muted,
    );
    row(
        draw,
        hits,
        Icon::Trash2,
        "scope-trash",
        "Trash",
        Some(state.trash.len()),
        state.scope == Scope::Trash,
        Hit::ScopeTrash,
        t.danger,
    );
    draw.painter.unclip();
    if scroll.scrolls() {
        let thumb = scroll.thumb(lane, draw.z(30.0));
        draw.scrollbar(viewport, thumb);
        Some(ScrollRegion {
            viewport,
            max: scroll.max_offset(),
            drawer: true,
        })
    } else {
        None
    }
}

fn draw_list(
    draw: &mut Draw,
    state: &State,
    list: Rect,
    visible: &[usize],
    hits: &mut Hits,
) -> Option<ScrollRegion> {
    let t = draw.theme;
    hits.add(list, Hit::ScrollList);
    if visible.is_empty() {
        draw_empty(draw, state, list, hits);
        return None;
    }
    let pool = state.pool();
    let card_h = draw.z(84.0);
    let gap = draw.z(GAP);
    let content_h = visible.len() as f32 * (card_h + gap) - gap;
    let scroll = Scroll::new(list, content_h, state.list_scroll);
    let lane = layout::space::SCROLL_LANE * draw.zoom;
    let card_w = scroll.content_width(lane);
    let now = Moment::now();
    // The list arrives card by card whenever what it shows changes (a new
    // folder, another sort; not each keystroke of a search): each card
    // fades in and rises a few
    // points, a beat after the one above it. Cards scrolled into view
    // later are simply there.
    let token = motion::key_of(
        "list-token",
        (format!("{:?}", state.scope), state.sort.label()),
    );
    let total = dur::LIST + 8.0 * dur::STAGGER;
    let elapsed = total
        * draw.motion.enter(
            motion::key_of("list", 0u8),
            token,
            total,
            0.0,
            crate::ui::anim::Ease::Linear,
        );
    let mut on_screen = 0usize;
    let mut pending_tag_hits: Vec<(Rect, Hit)> = Vec::new();
    draw.painter.clip(list);
    for (pos, &index) in visible.iter().enumerate() {
        let top = list.top() + pos as f32 * (card_h + gap) - scroll.offset;
        if top + card_h < list.top() || top > list.bottom() {
            continue;
        }
        let note = &pool[index];
        let rect = Rect::new(list.left(), top, card_w, card_h);
        let selected = state
            .selected
            .as_ref()
            .is_some_and(|(f, n)| f == &note.folder && n == &note.file_name);
        let identity = (note.folder.as_str(), note.file_name.as_str());
        let arrive = crate::ui::anim::Ease::OutCubic
            .at(((elapsed - on_screen.min(8) as f32 * dur::STAGGER) / dur::LIST).clamp(0.0, 1.0));
        on_screen += 1;
        let hovered = draw.hovered(rect.intersect(list)) && !draw.mouse_down;
        let lift = draw.spring(
            motion::key_of("card-lift", identity),
            if hovered && !selected { 1.0 } else { 0.0 },
            half::HOVER,
        );
        let on = draw.spring(
            motion::key_of("card-on", identity),
            if selected { 1.0 } else { 0.0 },
            half::SLIDE,
        );
        let shown = rect.offset(0.0, -draw.z(2.0) * lift + (1.0 - arrive) * draw.z(10.0));
        let fading = arrive < 0.999;
        if fading {
            draw.painter.push_opacity(arrive);
        }
        let raised = lift.max(on);
        if raised < 0.01 {
            draw.surface_scaled(
                shown,
                &Style::card(
                    color(t.glass_solid),
                    color(t.card_border),
                    color(t.glass_highlight),
                ),
            );
        } else {
            // Every part of the chosen look is a short step from rest:
            // the border steps resting → hover → chosen (solid,
            // contrast-floored tokens, so it never fades out), a
            // faint tint, a soft shadow.
            let border = blend(
                blend(t.card_border, t.card_border_hover, lift),
                t.card_border_selected,
                on,
            );
            draw.surface_scaled(
                shown,
                &Style::card_raised(
                    color(blend(t.glass_solid, t.glass_solid.mix(t.accent, 0.07), on)),
                    color(border),
                    color(t.glass_highlight),
                    color(dim(t.shadow, 0.5 * raised)),
                ),
            );
        }
        if on > 0.01 {
            // The open note carries an accent bar down its leading edge.
            let bar_h = (shown.height - draw.z(28.0)) * (0.5 + 0.5 * on);
            let _ = draw.painter.fill_rounded(
                Rect::new(
                    shown.left() + draw.z(3.0),
                    shown.top() + (shown.height - bar_h) / 2.0,
                    draw.z(3.0),
                    bar_h,
                ),
                draw.z(1.5),
                color(dim(t.ring, on)),
            );
        }
        let pad = draw.z(CARD_PAD);
        let (title_centre, meta_centre) = card_centres(shown, draw.zoom);
        let mut text_x = shown.left() + pad;
        if note.pinned && !state.scope.read_only() {
            // Centred on the title line's middle (title rect top+8,
            // height 18), not a point below it.
            let badge = Rect::new(
                text_x,
                title_centre - draw.z(8.0),
                draw.z(16.0),
                draw.z(16.0),
            );
            let _ = draw
                .painter
                .fill_rounded(badge, draw.z(8.0), color(t.pin.fade(0.18)));
            draw.icon(
                Icon::Pin,
                centred_in(badge, draw.z(10.0), draw.z(10.0)),
                t.pin,
            );
            text_x += draw.z(22.0);
        }
        // Title, preview and tags from the per-revision card cache:
        // scanning the body for them every frame taxed scrolling.
        let card = state
            .card_cache
            .borrow_mut()
            .get(card_key(note), || crate::ui::core::CardText {
                title: display::title(&note.content),
                preview: display::preview(&note.content),
                tags: stats::tags(&note.content),
            })
            .clone();
        let title = card.title.clone();
        // One weight in every state, so the title never jumps width.
        let title_font = draw.font_weight(12.0, Weight::Semibold);
        let title_color = blend(t.text, t.accent_text, on);
        draw.label(
            Rect::new(
                text_x,
                title_centre - draw.z(9.0),
                (shown.right() - text_x - pad).max(0.0),
                draw.z(18.0),
            ),
            &title,
            title_font,
            title_color,
        );
        // Preview: matching snippet while searching, else the preview lines.
        let query = state.search_applied.trim();
        let (preview, preview_ranges) = if query.is_empty() {
            (card.preview.clone(), Vec::new())
        } else {
            let snippet_key = crate::model::fnv::fnv1a_mix(card_key(note), query.as_bytes());
            state
                .card_cache
                .borrow_mut()
                .snippet(snippet_key, || {
                    search::snippet_with_ranges(&note.content, query)
                        .map(|snippet| (snippet.text, snippet.ranges))
                        .unwrap_or_else(|| (card.preview.clone(), Vec::new()))
                })
                .clone()
        };
        let preview_rect = Rect::new(
            shown.left() + pad,
            shown.top() + draw.z(30.0),
            (shown.width - pad * 2.0).max(0.0),
            draw.z(30.0),
        );
        if preview_ranges.is_empty() {
            draw.paragraph(preview_rect, &preview, draw.font(11.0), t.muted);
        } else {
            draw.paragraph_highlighted(
                preview_rect,
                &preview,
                &preview_ranges,
                draw.font(11.0),
                t.muted,
                t.accent_text,
            );
        }
        // Meta line. A Repair button, when the card has one, takes
        // its width out of the meta line instead of covering it.
        let repair_w = if note.load_error.is_some() && !note.name_valid {
            draw.measure("Repair", draw.font_weight(12.0, Weight::Semibold)) + draw.z(20.0)
        } else {
            0.0
        };
        let meta_reserve = if repair_w > 0.0 {
            repair_w + draw.z(8.0)
        } else {
            0.0
        };
        // Meta segments laid out left to right; tag segments are
        // clickable and set the tag: filter.
        let mut meta_segments: Vec<(String, Option<String>)> =
            vec![(display::date_label(note.modified, now), None)];
        if !note.folder.is_empty() {
            meta_segments.push((note.folder.clone(), None));
        }
        for tag in card.tags.iter().take(3) {
            meta_segments.push((format!("#{tag}"), Some(tag.clone())));
        }
        if let Some(error) = &note.load_error {
            let label = match error.as_str() {
                "too_large" => "Too large to open",
                "duplicate_name" => "Duplicate name",
                "invalid_name" => "Name can't be used on Windows",
                _ => "Could not be read",
            };
            draw.icon(
                Icon::AlertTriangle,
                Rect::new(
                    shown.left() + pad,
                    meta_centre - draw.z(6.0),
                    draw.z(12.0),
                    draw.z(12.0),
                ),
                t.danger,
            );
            draw.label(
                Rect::new(
                    shown.left() + pad + draw.z(16.0),
                    meta_centre - draw.z(8.0),
                    (shown.width - pad * 2.0 - draw.z(16.0) - meta_reserve).max(0.0),
                    draw.z(16.0),
                ),
                label,
                draw.font(10.0),
                t.danger,
            );
        } else {
            let meta_font = draw.font(10.0);
            let sep = "  ·  ";
            let sep_w = draw.measure(sep, meta_font);
            let meta_right = shown.right() - pad - meta_reserve;
            let mut mx = shown.left() + pad;
            for (i, (segment, tag)) in meta_segments.iter().enumerate() {
                if i > 0 {
                    if mx + sep_w > meta_right {
                        break;
                    }
                    draw.label(
                        Rect::new(mx, meta_centre - draw.z(8.0), sep_w, draw.z(16.0)),
                        sep,
                        meta_font,
                        t.faint,
                    );
                    mx += sep_w;
                }
                let w = draw.measure(segment, meta_font);
                if mx + w > meta_right && i > 0 {
                    break;
                }
                let seg_rect = Rect::new(
                    mx,
                    meta_centre - draw.z(8.0),
                    w.min((meta_right - mx).max(0.0)),
                    draw.z(16.0),
                );
                let rgb = if tag.is_some() {
                    blend(
                        t.faint,
                        t.accent_text,
                        draw.hover("card-tag", seg_rect, true),
                    )
                } else {
                    t.faint
                };
                draw.label(seg_rect, segment, meta_font, rgb);
                if let Some(tag) = tag {
                    // Tag hits register after the card hit below, so
                    // they win their own rect: 24 points tall, the
                    // smallest standard target, centred on the meta
                    // line (the painted text is shorter).
                    pending_tag_hits.push((
                        Rect::new(
                            rect.left() + (seg_rect.left() - shown.left()),
                            card_centres(rect, draw.zoom).1 - draw.z(12.0),
                            seg_rect.width,
                            draw.z(24.0),
                        ),
                        Hit::Tag(tag.clone()),
                    ));
                }
                mx += w;
            }
        }
        // A note whose name is unsafe or duplicated gets a Repair
        // button on its card, as in 1.1.0.
        let repair = if repair_w > 0.0 {
            // Centred on the meta line's middle (bottom-16).
            let btn = Rect::new(
                shown.right() - pad - repair_w,
                meta_centre - draw.z(10.0),
                repair_w,
                draw.z(20.0),
            );
            let _ = draw.button(btn, "Repair", ButtonKind::DangerGhost, true);
            // The hit rect is 24 points tall (the smallest
            // standard target) around the 20-point painted button.
            Some(Rect::new(
                rect.right() - pad - repair_w,
                card_centres(rect, draw.zoom).1 - draw.z(12.0),
                repair_w,
                draw.z(24.0),
            ))
        } else {
            None
        };
        if fading {
            draw.painter.pop_layer();
        }
        // The hit rect is the card's resting place, not where the hover
        // lift drew it, so its bottom edge never goes dead.
        let hit_rect = rect.intersect(list);
        if !hit_rect.is_empty() {
            hits.add(
                hit_rect,
                Hit::NoteCard(note.folder.clone(), note.file_name.clone()),
            );
        }
        if let Some(btn) = repair {
            let btn = btn.intersect(list);
            if !btn.is_empty() {
                hits.add(
                    btn,
                    Hit::Repair(note.folder.clone(), note.file_name.clone()),
                );
            }
        }
        for (tag_rect, tag_hit) in pending_tag_hits.drain(..) {
            let tag_rect = tag_rect.intersect(list);
            if !tag_rect.is_empty() {
                hits.add(tag_rect, tag_hit);
            }
        }
    }
    draw.painter.unclip();
    if scroll.scrolls() {
        let thumb = scroll.thumb(lane, draw.z(30.0));
        draw.scrollbar(list, thumb);
        Some(ScrollRegion {
            viewport: list,
            max: scroll.max_offset(),
            drawer: false,
        })
    } else {
        None
    }
}

fn draw_empty(draw: &mut Draw, state: &State, list: Rect, hits: &mut Hits) {
    let t = draw.theme;
    let (icon, title, text, button) = if let Some(error) = &state.list_error {
        (
            Icon::FileWarning,
            "Couldn't load notes".to_string(),
            error.clone(),
            None,
        )
    } else if !state.search_applied.trim().is_empty() {
        (
            Icon::SearchX,
            "No notes found".to_string(),
            format!("No notes match “{}”", state.search_applied.trim()),
            if state.scope != Scope::All {
                Some("Search all notes")
            } else {
                None
            },
        )
    } else {
        match &state.scope {
            Scope::Trash => (Icon::Trash2, "Trash is empty".into(),
                "Deleted notes land here and can be restored. Anything in Trash is kept until you delete it forever.".into(), None),
            Scope::Archive => (Icon::Archive, "Archive is empty".into(),
                "Archived notes land here, out of the way but kept. Unarchive one to bring it back.".into(), None),
            Scope::Folder(name) => (Icon::Folder, format!("“{name}” is empty"),
                format!("Write a note in “{name}” or drag notes here to organize."), Some("New note")),
            _ => (Icon::FileText, "No notes yet".into(),
                "Write your thoughts without titles or clutter. Everything autosaves.".into(), Some("New note (Ctrl+N)")),
        }
    };
    // One centred block solved from the list rect: tile, title, measured
    // text, button. Clipped to the list; the button hit is intersected.
    let block_w = (list.width - draw.z(48.0)).clamp(0.0, draw.z(300.0));
    let text_h = draw.measure_paragraph(&text, draw.font(11.0), block_w);
    let tile_side = draw.z(48.0);
    let button_h = if button.is_some() { draw.z(44.0) } else { 0.0 };
    let block_h = tile_side + draw.z(14.0) + draw.z(20.0) + draw.z(8.0) + text_h + button_h;
    let block = Rect::new(
        list.left() + (list.width - block_w) / 2.0,
        (list.top() + (list.height - block_h) / 2.0).max(list.top()),
        block_w,
        block_h,
    );
    draw.painter.clip(list);
    let cx = block.left() + block.width / 2.0;
    let tile = Rect::new(cx - tile_side / 2.0, block.top(), tile_side, tile_side);
    draw.surface_scaled(tile, &Style::chip(color(t.glass), color(t.glass_border)));
    draw.icon(
        icon,
        centred_in(tile, draw.z(24.0), draw.z(24.0)),
        t.accent_text,
    );
    let title_font = draw.font_weight(13.0, Weight::Semibold);
    let title_w = draw.measure(&title, title_font).min(block.width);
    draw.label(
        Rect::new(
            cx - title_w / 2.0,
            tile.bottom() + draw.z(14.0),
            title_w,
            draw.z(20.0),
        ),
        &title,
        title_font,
        t.text,
    );
    let text_rect = Rect::new(
        block.left(),
        tile.bottom() + draw.z(42.0),
        block.width,
        text_h,
    );
    draw.paragraph_centred(text_rect, &text, draw.font(11.0), t.muted);
    if let Some(label) = button {
        let btn_w = (draw.measure(label, draw.font_weight(12.0, Weight::Semibold)) + draw.z(36.0))
            .min(block.width.max(draw.z(96.0)));
        let rect = Rect::new(
            cx - btn_w / 2.0,
            text_rect.bottom() + draw.z(12.0),
            btn_w,
            draw.z(32.0),
        );
        let _ = draw.button(rect, label, ButtonKind::Accent, true);
        let hit_rect = rect.intersect(list);
        if !hit_rect.is_empty() {
            hits.add(hit_rect, Hit::EmptyAction);
        }
    }
    draw.painter.unclip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::settings::Settings;

    const ZOOMS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn frame_margins_are_one_spacing_at_every_zoom() {
        let state = State::new(Settings::default());
        for zoom in ZOOMS {
            for (w, h) in [(960.0, 640.0), (1280.0, 800.0), (1920.0, 1080.0)] {
                let frame = frame_layout(Rect::new(0.0, 0.0, w, h), &state, zoom);
                assert!(near(frame.title.height, TITLE_H * zoom));
                // Sidebar: 12 from the left, top and bottom of the
                // body, and the editor column 12 after it.
                assert!(near(frame.sidebar.left(), 12.0 * zoom));
                assert!(near(
                    frame.sidebar.top() - frame.title.bottom(),
                    12.0 * zoom
                ));
                assert!(near(h - frame.sidebar.bottom(), 12.0 * zoom));
                assert!(near(
                    frame.editor_column.left() - frame.sidebar.right(),
                    12.0 * zoom
                ));
                assert!(near(frame.editor_column.right(), w));
            }
        }
    }

    #[test]
    fn row_button_width_is_pad_icon_gaps_label_tail_pad() {
        for zoom in ZOOMS {
            let label_w = 40.0 * zoom;
            let tail_w = 18.0 * zoom;
            let width = row_button_width(label_w, tail_w, zoom);
            // Left pad equals right pad once the parts are placed:
            // icon at 10, label at 30, tail 6 after the label.
            let tail_left = 36.0 * zoom + label_w;
            assert!(near(width - (tail_left + tail_w), 10.0 * zoom));
            assert!(near(30.0 * zoom - (10.0 * zoom + 14.0 * zoom), 6.0 * zoom));
        }
    }

    #[test]
    fn card_badge_and_repair_centre_on_their_lines() {
        for zoom in ZOOMS {
            let card = Rect::new(0.0, 100.0, 300.0 * zoom, 86.0 * zoom);
            let (title_centre, meta_centre) = card_centres(card, zoom);
            // Title rect (18 tall) and pin badge (16) share a middle.
            assert!(near(
                title_centre - 9.0 * zoom + 18.0 * zoom / 2.0,
                title_centre
            ));
            assert!(near(
                title_centre - 8.0 * zoom + 16.0 * zoom / 2.0,
                title_centre
            ));
            // Meta label (16), error icon (12) and Repair (20) too.
            assert!(near(
                meta_centre - 8.0 * zoom + 16.0 * zoom / 2.0,
                meta_centre
            ));
            assert!(near(
                meta_centre - 6.0 * zoom + 12.0 * zoom / 2.0,
                meta_centre
            ));
            assert!(near(
                meta_centre - 10.0 * zoom + 20.0 * zoom / 2.0,
                meta_centre
            ));
            // The preview block sits between the two lines.
            assert!(title_centre < card.top() + 28.0 * zoom);
            assert!(meta_centre > card.top() + 60.0 * zoom);
        }
    }

    #[test]
    fn logo_pixels_match_the_drawn_side() {
        for zoom in ZOOMS {
            for pixel in [1.0, 1.25, 1.5, 2.0] {
                assert_eq!(
                    logo_pixels(zoom, pixel),
                    (LOGO_SIDE * zoom * pixel).round() as u32
                );
            }
        }
    }
}
