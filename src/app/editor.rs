//! The editor column: banners, header bar, tags, formatting toolbar, find
//! bar, the edit and preview panes, and the footer. Text is laid out a
//! paragraph at a time with DirectWrite; only rows on screen are laid out
//! exactly, the rest are estimated so a 1 MB note opens at once.

use std::collections::HashMap;
use std::rc::Rc;

use crate::app::draw::{ButtonKind, Draw, blend, color, dim, field_text, inner_stroke};
use crate::app::render::Hit;
use crate::app::state::*;
use crate::model::caret::{
    FontMetrics, baseline_aligned_top, baseline_offset, caret_bar, estimated_line_rows, fit_within,
    gutter_number_left, gutter_width, line_height, line_number_digits, placeholder_left,
    squiggle_span, squiggle_step, task_checkbox,
};
use crate::model::markdown::{Align, Block, BlockKind, Document, Span};
use crate::model::search;
use crate::model::stats;
use crate::model::theme::Rgb;
use crate::sys::text::{Direction, Family, Font, Layout, RunStyle, Weight, Wrap};
use crate::textedit::buffer;
use crate::ui::geom::Rect;
use crate::ui::icons::Icon;
use crate::ui::layout::{self, Group, Scroll, StatusItem};
use crate::ui::paint::Style;

/// The parsed preview, keyed by the content revision it was parsed
/// from (never by comparing the whole text), with its measured block
/// heights for one (width, base size, zoom).
pub struct PreviewState {
    pub note_key: String,
    pub revision: u64,
    pub document: Document,
    pub heights: Option<(u32, u32, u32, Vec<f32>)>,
    /// When this document was put on screen (debounce bookkeeping).
    pub shown_at: std::time::Instant,
}
pub type PreviewCache = Option<PreviewState>;

/// Which command-bar buttons the last frame could not fit. The
/// overflow menu is built from this, so collapsed actions always
/// have a menu home instead of silently dropping.
#[derive(Clone, Copy, Debug, Default)]
pub struct Collapsed {
    pub folder_pick: bool,
    pub pin: bool,
    pub focus: bool,
    pub undo: bool,
    pub redo: bool,
    pub find: bool,
    pub versions: bool,
    pub export: bool,
    pub trash: bool,
}

/// Caches that live across frames: paragraph layouts and the parsed preview.
/// Editor row plan: (revision, width, font size, rows).
pub type RowsPlan = (u64, u32, u32, Vec<(usize, usize, f32)>);

#[derive(Default)]
pub struct EditorCache {
    pub lines: HashMap<u64, Rc<Layout>>,
    /// Single-line layouts drawn on a shared baseline (gutter numbers,
    /// tag chips, list markers, table cells), keyed by text and font.
    pub labels: HashMap<u64, Rc<Layout>>,
    /// The parsed preview for its source text, with the block heights
    /// measured for one (width, base size, zoom) — measuring a block
    /// lays it out, and doing that for every block every frame made
    /// split view walk the whole note through DirectWrite per frame.
    pub preview: PreviewCache,
    /// Visible preview block layouts, keyed by text+style+width:
    /// drawing a block no longer re-lays it out every frame.
    pub block_layouts: HashMap<u64, Rc<Layout>>,
    /// Block heights by (block address in the cached document, width,
    /// base size). Cleared whenever the document is replaced, so an
    /// address can never name a different block.
    pub block_heights: HashMap<(usize, u32, u32), f32>,
    pub table_heights: HashMap<(usize, u32, u32), Vec<f32>>,
    /// Code highlighting per (text, language).
    pub highlights: HashMap<u64, Vec<(usize, usize, crate::model::highlight::Role)>>,
    pub images: HashMap<String, crate::app::Picture>,
    /// Failed image loads with their retry time: a broken link does
    /// not touch the filesystem every frame.
    pub image_failures: crate::ui::core::NegativeCache,
    /// Command-bar buttons that did not fit last frame.
    pub collapsed: Collapsed,
    /// Formatting tools that did not fit the toolbar rows last frame.
    pub toolbar_hidden: Vec<usize>,
    /// Editor row plan: (revision, width, font size, lines, total).
    /// Line starts and height estimates are worked out once per
    /// revision, not scanned from the text every frame.
    pub rows_plan: Option<RowsPlan>,
    /// Frame-clock epoch for the image retry cache.
    pub epoch: Option<std::time::Instant>,
    /// When the text last changed, for the preview debounce.
    pub last_edit: Option<std::time::Instant>,
    /// Footer line/column for (revision, caret).
    pub line_col: Option<(u64, usize, usize, usize)>,
    pub spell: HashMap<String, Vec<(usize, usize)>>,
    /// Where the editor text stood in the last frame, for clicking.
    pub text_rect: Rect,
    /// The laid-out rows near the viewport: (start, end, top, height).
    pub rows: Vec<(usize, usize, f32, f32)>,
    /// The whole note's height from the last frame. `rows` holds only
    /// the visible segment, so scroll maths must take the total from
    /// here, never from the rows' bottom.
    pub editor_total: f32,
    /// Where the caret bar stood in the last frame, for telling the
    /// IME candidate window where to open. `None` when no caret was
    /// in the laid-out rows.
    pub caret_rect: Option<Rect>,
    pub scroll: f32,
    pub content_len: usize,
    /// Preview blocks from the last frame: (source line, top, height).
    pub preview_blocks: Vec<(usize, f32, f32)>,
    /// Preview content height from the last frame, for scroll clamping.
    pub preview_total: f32,
    /// The preview pane from the last frame, for clipping hits.
    pub preview_rect: Rect,
    /// Counts and tags for the text they were taken from, so the footer
    /// and the tags row do not walk the whole note every frame.
    pub stats: Option<NoteStats>,
    /// The revision of the note text this frame draws, when it is being
    /// edited: work derived from the text is kept while it is unchanged.
    pub text_revision: Option<u64>,
    /// Find matches for (revision, query), shared by the find bar and the
    /// pane and kept until the text or the query changes.
    pub find: Option<(u64, String, Rc<search::FindRanges>)>,
    /// Toolbar buttons on for (revision, anchor, caret), so the
    /// paragraph parse behind them runs once per caret move, not
    /// once per frame.
    pub toolbar_active: Option<(u64, usize, usize, [bool; 18])>,
}

/// What the footer and the tags row show about a note's text.
pub struct NoteStats {
    /// The text counted, kept only when it has no revision to key on.
    /// `None` must not read as the empty text: an empty note shown
    /// after a counted one would otherwise keep the old counts.
    source: Option<String>,
    revision: Option<u64>,
    pub words: usize,
    pub characters: usize,
    pub read_minutes: usize,
    pub lines: usize,
    pub tags: Vec<String>,
}

impl EditorCache {
    /// The counts for `content`, worked out again only when it changed.
    pub fn stats(&mut self, content: &str) -> &NoteStats {
        let revision = self.text_revision;
        let fresh = self
            .stats
            .as_ref()
            .is_some_and(|s| match (revision, s.revision) {
                (Some(now), Some(then)) => now == then,
                (None, None) => s.source.as_deref() == Some(content),
                _ => false,
            });
        if !fresh {
            let counted = stats::stats(content);
            self.stats = Some(NoteStats {
                source: revision.is_none().then(|| content.to_string()),
                revision,
                words: counted.words,
                characters: counted.characters,
                read_minutes: counted.reading_time_minutes,
                lines: content.bytes().filter(|&b| b == b'\n').count() + 1,
                tags: stats::tags(content),
            });
        }
        self.stats.as_ref().expect("filled just above")
    }

    /// Find matches for `query` in `content`, searched again only when the
    /// text's revision or the query changed. Text with no revision (a note
    /// not open for editing) is searched each time.
    pub fn find_hits(&mut self, content: &str, query: &str) -> Rc<search::FindRanges> {
        if query.is_empty() {
            return Rc::new(search::FindRanges {
                ranges: Vec::new(),
                truncated: false,
            });
        }
        if let (Some(revision), Some((then, q, hits))) = (self.text_revision, &self.find)
            && *then == revision
            && q == query
        {
            return hits.clone();
        }
        let hits = Rc::new(search::find_matches(content, query));
        if let Some(revision) = self.text_revision {
            self.find = Some((revision, query.to_string(), hits.clone()));
        }
        hits
    }
}

fn hash_text(text: &str, extra: u64) -> u64 {
    let mut hash = 0xcbf29ce484222325u64 ^ extra;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn editor_font(state: &State, zoom: f32) -> Font {
    let family = match state.settings.editor_font_family.as_str() {
        "serif" => Family::Serif,
        "mono" => Family::Mono,
        _ => Family::Sans,
    };
    Font::new(family, state.settings.editor_font_size as f32 * zoom)
}

/// The cache key for one laid-out editor paragraph. The family and
/// weight are in the key: without them, switching the editor font
/// from serif to sans at the same size kept drawing the cached serif
/// layouts until the cache happened to clear.
fn row_key(text: &str, width: f32, font: Font) -> u64 {
    let extra = (width.to_bits() as u64)
        ^ (font.size.to_bits() as u64).rotate_left(21)
        ^ (font.family as u64) << 8
        ^ (font.weight as u64) << 16;
    hash_text(text, extra)
}

/// One single-line layout, from the cache when there is one. The
/// direction is decided by the text, as everywhere else.
fn label_layout(
    draw: &Draw,
    cache: Option<&mut EditorCache>,
    text: &str,
    font: Font,
) -> Option<Rc<Layout>> {
    let Some(cache) = cache else {
        return draw
            .text
            .layout(text, font, 0.0, Wrap::Off, Direction::of(text))
            .ok()
            .map(Rc::new);
    };
    let key = hash_text(
        text,
        (font.size.to_bits() as u64).rotate_left(21)
            ^ (font.family as u64) << 8
            ^ (font.weight as u64) << 16,
    );
    if !cache.labels.contains_key(&key) {
        if cache.labels.len() > 6000 {
            cache.labels.clear();
        }
        let layout = draw
            .text
            .layout(text, font, 0.0, Wrap::Off, Direction::of(text))
            .ok()?;
        cache.labels.insert(key, Rc::new(layout));
    }
    cache.labels.get(&key).cloned()
}

/// Draw one line of text with its baseline on `baseline`, starting at
/// `x`, clipped to `clip`. Returns the width drawn. This is how
/// gutter numbers, tag chips, list markers and table cells stay on
/// the same baseline as the text beside them: `Draw::label` centres
/// each font's line box in a rect instead, which leaves a mono number
/// and a sans word on different baselines in the same row.
fn draw_baseline_label(
    draw: &mut Draw,
    cache: Option<&mut EditorCache>,
    x: f32,
    baseline: f32,
    clip: Rect,
    text: &str,
    font: Font,
    rgb: Rgb,
) -> f32 {
    let Some(layout) = label_layout(draw, cache, text, font) else {
        return 0.0;
    };
    let (width, _) = layout.size();
    let layout_baseline = layout.lines().first().map_or(0.0, |line| line.baseline);
    let y = baseline_aligned_top(baseline, layout_baseline);
    // Right-to-left text wider than its clip keeps its start at
    // the clip's right edge, as `Draw::label` does; drawn at `x`
    // it would clip the start away and show only the end.
    let x = if Direction::of(text) == Direction::RightToLeft && width > clip.width {
        clip.right() - width
    } else {
        x
    };
    draw.painter.clip(clip);
    if let Ok(brush) = draw.painter.brush(color(rgb)) {
        let context = draw.painter.context();
        layout.draw(context, x, y, &brush);
    }
    draw.painter.unclip();
    width
}

/// Draw the whole editor column. Returns the pane rectangles for clicking.
///
/// The column is a solved stack: banners (height from measured text),
/// the clustered command bar, tags, the formatting toolbar, the find
/// bar, then the panes taking what remains. When height runs short the
/// optional tags row collapses first, then toolbar wrap rows; the pane
/// keeps a minimum and never goes negative.
pub fn draw_editor(
    draw: &mut Draw,
    state: &State,
    column: Rect,
    hits: &mut Vec<(Rect, Hit)>,
    cache: &mut EditorCache,
    caret_on: bool,
    spell_ranges: &[(usize, usize)],
    composition: Option<(&str, usize)>,
) {
    // The edit pane records the caret afresh below; in preview (or
    // with no note) there is none to report to the IME. The text
    // revision likewise belongs to this frame's note only: left over
    // from the last one it would key the caches to the wrong text.
    cache.caret_rect = None;
    cache.text_revision = None;
    draw.painter.clip(column);
    let pad = draw.z(12.0);
    let width = (column.width - pad * 2.0).max(0.0);
    let left = column.left() + pad;
    // The header panel's top aligns with the sidebar panel's
    // (both 12 points below the title bar).
    let mut y = column.top() + draw.z(12.0);
    // Banners, at most three at once: a stack of recovered-draft
    // or save-failed banners must never push the header and panes
    // off the column. Dismissing one reveals the next.
    for (index, banner) in state.banners.iter().take(3).enumerate() {
        y = draw_banner(draw, banner, index, left, y, width, column, hits);
    }
    let Some(note) = state.selected_note() else {
        draw_no_note(draw, column, hits);
        draw.painter.unclip();
        return;
    };
    let in_trash = state.scope.read_only();
    let session = state.sessions.get(&note.key());
    let content: &str = session.map_or(note.content.as_str(), |s| s.buffer.text());
    cache.text_revision = session.map(|s| s.buffer.revision());
    let tags = cache.stats(content).tags.clone();

    // Solve the stack before drawing any of it.
    let header_h = draw.z(48.0);
    let gap = draw.z(10.0);
    let tags_h = if tags.is_empty() { 0.0 } else { draw.z(30.0) };
    let tool_rows = toolbar_rows(draw, width);
    let find_h = if state.find_open {
        find_bar_height(draw, width)
    } else {
        0.0
    };
    let pane_min = draw.z(120.0);
    let fixed = |tags_h: f32, rows: usize| {
        header_h
            + gap
            + tags_h
            + toolbar_height(draw, rows)
            + gap
            + if find_h > 0.0 { find_h + gap } else { 0.0 }
            + draw.z(12.0)
    };
    let available = (column.bottom() - y).max(0.0);
    // Optional rows collapse first when height is short.
    let mut show_tags = tags_h > 0.0;
    if fixed(tags_h, tool_rows) + pane_min > available {
        show_tags = false;
    }
    let mut rows = tool_rows;
    while rows > 1 && fixed(if show_tags { tags_h } else { 0.0 }, rows) + pane_min > available {
        rows -= 1;
    }

    // Command bar.
    let header = Rect::new(left, y, width, header_h);
    draw.panel(header);
    draw_command_bar(draw, cache, state, header, hits, in_trash, session);
    y = header.bottom() + gap;
    if show_tags {
        draw_tags(
            draw,
            cache,
            &tags,
            Rect::new(left, y, width, draw.z(22.0)),
            hits,
        );
        y += tags_h;
    }
    // Formatting toolbar: always present so the panes never jump between
    // Edit/Split/Preview; disabled and faded when not editing.
    let editing = state.settings.view_mode != "preview" && !in_trash;
    let bar = Rect::new(left, y, width, toolbar_height(draw, rows));
    // The toolbar reflects the caret: buttons for the formatting
    // the caret (or the whole selection) already has are lit.
    let active = match (editing, session) {
        (true, Some(session)) => {
            let key = (
                session.buffer.revision(),
                session.buffer.anchor(),
                session.buffer.caret(),
            );
            match cache.toolbar_active {
                Some((rev, anchor, caret, states)) if (rev, anchor, caret) == key => states,
                _ => {
                    // The caret-line fast path: a plain line with
                    // no fence anywhere answers from its own line
                    // instead of re-parsing the whole note. It
                    // falls back to the full parse itself whenever
                    // the answer could differ; the differential
                    // test pins the two against each other.
                    let states =
                        crate::model::format::active_states_at(session.buffer.text(), key.1, key.2);
                    cache.toolbar_active = Some((key.0, key.1, key.2, states));
                    states
                }
            }
        }
        _ => [false; 18],
    };
    cache.toolbar_hidden = draw_toolbar(draw, bar, rows, editing, &active, hits);
    y = bar.bottom() + gap;
    if state.find_open {
        let bar = Rect::new(left, y, width, find_h);
        draw.panel(bar);
        draw_find_bar(
            draw,
            cache,
            state,
            bar,
            hits,
            content,
            caret_on,
            composition,
        );
        y = bar.bottom() + gap;
    }
    // Panes take the rest, solved with a floor of zero.
    let panes = Rect::new(
        left,
        y.min(column.bottom()),
        width,
        (column.bottom() - y - draw.z(12.0)).max(0.0),
    );
    // No fade on note switch or view switch: the first frame of the
    // new note is already complete at full strength. Fading the
    // panes in from 25% opacity read as the screen flashing.
    // The composition belongs to whichever field has the keyboard:
    // the find bar above took it when a find field is focused, so
    // the pane draws it only for the editor itself.
    let composition = if state.focus == Focus::Editor {
        composition
    } else {
        None
    };
    match state.settings.view_mode.as_str() {
        "preview" => draw_preview_pane(draw, state, panes, hits, cache, content),
        "split" => {
            let split_gap = draw.z(12.0);
            let half = ((panes.width - split_gap) / 2.0).max(0.0);
            let edit = Rect::new(panes.left(), panes.top(), half, panes.height);
            let preview = Rect::new(
                panes.left() + half + split_gap,
                panes.top(),
                (panes.width - half - split_gap).max(0.0),
                panes.height,
            );
            draw_edit_pane(
                draw,
                state,
                edit,
                hits,
                cache,
                caret_on,
                spell_ranges,
                content,
                composition,
            );
            draw_preview_pane(draw, state, preview, hits, cache, content);
        }
        _ => draw_edit_pane(
            draw,
            state,
            panes,
            hits,
            cache,
            caret_on,
            spell_ranges,
            content,
            composition,
        ),
    }
    draw.painter.unclip();
}

/// One banner: buttons sized by their labels, text taking the remaining
/// width, height from the measured wrapped text. When the buttons would
/// starve the text they stack under it instead of overlapping.
fn draw_banner(
    draw: &mut Draw,
    banner: &Banner,
    index: usize,
    left: f32,
    y: f32,
    width: f32,
    column: Rect,
    hits: &mut Vec<(Rect, Hit)>,
) -> f32 {
    let t = draw.theme;
    let (text, buttons) = banner_text(banner);
    let font = draw.font(12.0);
    let btn_h = draw.z(28.0);
    let btn_gap = draw.z(8.0);
    let widths: Vec<f32> = buttons
        .iter()
        .map(|label| draw.measure(label, draw.font_weight(12.0, Weight::Semibold)) + draw.z(28.0))
        .collect();
    let buttons_w: f32 =
        widths.iter().sum::<f32>() + btn_gap * widths.len().saturating_sub(1) as f32;
    let pad = draw.z(14.0);
    let side_text_w = width - pad * 2.0 - buttons_w - draw.z(16.0);
    let stacked = side_text_w < draw.z(160.0);
    let text_w = if stacked {
        (width - pad * 2.0).max(0.0)
    } else {
        side_text_w.max(0.0)
    };
    let text_h = draw.measure_paragraph(&text, font, text_w);
    let content_h = if stacked {
        text_h + draw.z(10.0) + btn_h
    } else {
        text_h.max(btn_h)
    };
    let cap = (column.height * 0.4).max(draw.z(48.0));
    let height = (content_h + draw.z(16.0)).clamp(draw.z(44.0), cap);
    let rect = Rect::new(left, y, width, height);
    draw.surface_scaled(
        rect,
        &Style::dialog(
            color(t.glass_strong),
            color(t.danger.fade(0.3)),
            color(t.glass_highlight),
            color(t.shadow),
        ),
    );
    draw.painter.clip(rect);
    let text_rect = Rect::new(
        rect.left() + pad,
        rect.top() + draw.z(8.0),
        text_w,
        (rect.height - draw.z(16.0)).max(0.0),
    );
    draw.paragraph(text_rect, &text, font, t.text);
    // Buttons: right-aligned on the text row, or a row under the text.
    let avail_btn = (rect.width - pad * 2.0).max(0.0);
    let scale = if buttons_w > avail_btn && buttons_w > 0.0 {
        avail_btn / buttons_w
    } else {
        1.0
    };
    let mut bx = rect.right() - pad;
    let by = if stacked {
        rect.bottom() - draw.z(8.0) - btn_h
    } else {
        rect.top() + (rect.height - btn_h) / 2.0
    };
    for (bi, label) in buttons.iter().enumerate().rev() {
        let bw = widths[bi] * scale;
        bx -= bw;
        let btn = Rect::new(bx.max(rect.left() + pad), by, bw, btn_h);
        let _ = draw.button(
            btn,
            label,
            if bi == 0 {
                ButtonKind::Accent
            } else {
                ButtonKind::Ghost
            },
            true,
        );
        hits.push((btn.intersect(rect), Hit::BannerButton(index, bi)));
        bx -= btn_gap;
    }
    draw.painter.unclip();
    rect.bottom() + draw.z(10.0)
}

/// The command bar: one clustered bar, groups by job left to right with
/// separators — context (folder + pin), view (Edit/Split/Preview pill +
/// focus), edit (undo, redo, find), note actions (previous versions,
/// export, trash apart), and the overflow button pinned last because it
/// is where collapsed actions land. Nothing is spread across dead space
/// and no lone control sits at the far right.
///
/// Collapse order (`layout::command_bar`, shrink first, then collapse):
/// actions shrink/drop into the overflow first, then edit, then the
/// folder label shrinks inside context, and the view switch — highest
/// priority — never collapses. The overflow button itself never
/// collapses; it is the collapse target.
fn draw_command_bar(
    draw: &mut Draw,
    cache: &mut EditorCache,
    state: &State,
    header: Rect,
    hits: &mut Vec<(Rect, Hit)>,
    in_trash: bool,
    session: Option<&NoteSession>,
) {
    let t = draw.theme;
    let Some(note) = state.selected_note() else {
        return;
    };
    let btn = draw.z(32.0);
    let in_gap = draw.z(6.0);
    let bar = Rect::new(
        header.left() + draw.z(12.0),
        header.top() + (header.height - btn) / 2.0,
        (header.width - draw.z(24.0)).max(0.0),
        btn,
    );
    // Full and minimum widths per group, in bar order.
    let groups = [
        // Context: folder picker (label shrinks) + pin.
        Group {
            full_w: draw.z(150.0) + in_gap + btn,
            min_w: draw.z(64.0) + in_gap + btn,
            priority: 3,
        },
        // View: pill (segments go icon-only) + focus toggle. The minimum
        // is small enough that the view switch and the overflow button
        // both survive at 640 wide, zoom 150.
        Group {
            full_w: draw.z(228.0) + in_gap + btn,
            min_w: draw.z(84.0),
            priority: 4,
        },
        // Edit: undo, redo, find.
        Group {
            full_w: 3.0 * btn + 2.0 * in_gap,
            min_w: 2.0 * btn + in_gap,
            priority: 2,
        },
        // Note actions: versions, export, trash (apart). Buttons that no
        // longer fit live in the overflow menu.
        Group {
            full_w: 3.0 * btn + in_gap + draw.z(12.0),
            min_w: btn,
            priority: 1,
        },
        // Overflow: pinned, never collapses.
        Group {
            full_w: btn,
            min_w: btn,
            priority: 5,
        },
    ];
    let rects = layout::command_bar(bar, &groups, draw.z(12.0));
    // Record what does not fit, for the overflow menu. A group at
    // width 0 collapsed whole; inside a live group, slots past its
    // right edge are hidden.
    {
        let slot =
            |group: Rect, offset: f32| group.width <= 0.0 || offset + btn > group.width + 0.5;
        cache.collapsed = Collapsed {
            folder_pick: rects[0].width <= 0.0,
            pin: slot(rects[0], (rects[0].width - in_gap - btn).max(0.0) + in_gap),
            focus: rects[1].width < draw.z(228.0) + in_gap + btn - draw.z(6.0),
            undo: slot(rects[2], 0.0),
            redo: slot(rects[2], btn + in_gap),
            find: slot(rects[2], 2.0 * (btn + in_gap)),
            versions: slot(rects[3], 0.0),
            export: slot(rects[3], btn + in_gap),
            trash: slot(rects[3], 2.0 * btn + in_gap + draw.z(12.0)),
        };
    }
    // Separators centred in the gap between neighbouring live groups.
    let live: Vec<Rect> = rects.iter().copied().filter(|r| r.width > 0.0).collect();
    for pair in live.windows(2) {
        let x = (pair[0].right() + pair[1].left()) / 2.0;
        draw.divider_v(x, bar.top() + draw.z(8.0), draw.z(16.0));
    }
    let icon_at = |draw: &mut Draw,
                   hits: &mut Vec<(Rect, Hit)>,
                   group: Rect,
                   offset: f32,
                   icon: Icon,
                   hit: Hit,
                   active: bool,
                   enabled: bool| {
        let rect = Rect::new(group.left() + offset, group.top(), btn, btn);
        if rect.right() <= group.right() + 0.5 {
            draw.icon_button(rect, icon, active, enabled);
            if enabled {
                hits.push((rect, hit));
            }
        }
    };

    // Context group.
    let group = rects[0];
    if group.width > 0.0 {
        let folder_w = (group.width - in_gap - btn).max(0.0);
        let folder_btn = Rect::new(group.left(), group.top(), folder_w, btn);
        let folder_label = if note.folder.is_empty() {
            "No folder".to_string()
        } else {
            note.folder.clone()
        };
        let h = draw.hover("folder-pick", folder_btn, !in_trash);
        if h > 0.01 {
            let _ = draw.painter.fill_rounded(
                folder_btn,
                draw.z(9.0),
                color(dim(t.raised.mix(t.text, 0.06), h)),
            );
            let (ring_rect, ring_radius) = inner_stroke(folder_btn, draw.z(9.0), 1.0);
            let _ = draw.painter.stroke_rounded(
                ring_rect,
                ring_radius,
                1.0,
                color(dim(t.glass_border, h)),
            );
        }
        let fg = if in_trash { t.muted } else { t.accent_text };
        draw.icon(
            Icon::FolderInput,
            Rect::new(
                folder_btn.left() + draw.z(8.0),
                folder_btn.top() + draw.z(8.0),
                draw.z(16.0),
                draw.z(16.0),
            ),
            fg,
        );
        let chevron = folder_w >= draw.z(96.0);
        let label_w = (folder_w - draw.z(30.0) - if chevron { draw.z(20.0) } else { 0.0 }).max(0.0);
        draw_baseline_label(
            draw,
            Some(cache),
            folder_btn.left() + draw.z(30.0),
            folder_btn.top() + folder_btn.height / 2.0 + draw.z(12.0) * 0.69 / 2.0,
            Rect::new(
                folder_btn.left() + draw.z(30.0),
                folder_btn.top(),
                label_w,
                folder_btn.height,
            ),
            &folder_label,
            draw.font(12.0),
            if in_trash { t.muted } else { t.text },
        );
        if chevron {
            draw.icon(
                Icon::ChevronDown,
                Rect::new(
                    folder_btn.right() - draw.z(20.0),
                    folder_btn.top() + draw.z(9.0),
                    draw.z(14.0),
                    draw.z(14.0),
                ),
                t.muted,
            );
        }

        if !in_trash {
            hits.push((folder_btn, Hit::FolderPick));
        }
        icon_at(
            draw,
            hits,
            group,
            folder_w + in_gap,
            if note.pinned { Icon::Pin } else { Icon::PinOff },
            Hit::PinToggle,
            note.pinned,
            !in_trash,
        );
    }

    // View group: pill, then the focus toggle when it still fits (it
    // drops into the overflow menu before the pill starves).
    let group = rects[1];
    if group.width > 0.0 {
        let focus_w = if group.width >= draw.z(228.0) + in_gap + btn - draw.z(6.0) {
            in_gap + btn
        } else {
            0.0
        };
        let pill_w = (group.width - focus_w).max(0.0);
        let pill = Rect::new(group.left(), group.top(), pill_w, btn);
        draw.surface_scaled(
            pill,
            &Style::pill(
                color(t.glass),
                color(t.glass_border),
                color(t.glass_highlight),
                color(t.shadow),
            ),
        );
        let seg_w = ((pill_w - draw.z(6.0)) / 3.0).max(0.0);
        let modes = [
            ("Edit", "edit", Icon::Edit3),
            ("Split", "split", Icon::Columns),
            ("Preview", "preview", Icon::Eye),
        ];
        let current = modes
            .iter()
            .position(|(_, mode, _)| state.settings.view_mode == *mode)
            .unwrap_or(0);
        // One highlight that slides between the segments.
        let slide = draw.spring(
            crate::app::motion::key_of("view-pill", 0u8),
            current as f32,
            crate::app::motion::half::SLIDE,
        );
        let (z3, z6) = (draw.z(3.0), draw.z(6.0));
        let seg_at = |i: f32| {
            Rect::new(
                pill.left() + z3 + i * seg_w,
                pill.top() + z3,
                seg_w,
                pill.height - z6,
            )
        };
        let highlight = seg_at(slide);
        let mut style = Style::accent(
            color(t.accent),
            color(t.accent2),
            color(t.accent.fade(0.7)),
            color(dim(t.accent, 0.25)),
            highlight.height / 2.0,
        );
        if let Some(shadow) = style.shadows.first_mut() {
            shadow.dy = draw.z(2.0);
            shadow.blur = draw.z(8.0);
        }
        draw.surface(highlight, &style);
        for (i, (label, mode, icon)) in modes.into_iter().enumerate() {
            let seg = seg_at(i as f32);
            // How much of the highlight sits under this segment, 0..=1.
            let under = (1.0 - (slide - i as f32).abs()).clamp(0.0, 1.0);
            let h = draw.hover("view-seg", seg, true);
            let fg = blend(blend(t.muted, t.text, h), t.on_accent, under);
            if seg_w >= draw.z(64.0) {
                let font = draw.font_weight(11.0, Weight::Semibold);
                let text_w = draw.measure(label, font);
                let group = draw.z(14.0) + draw.z(6.0) + text_w;
                let x = seg.left() + ((seg.width - group) / 2.0).max(draw.z(6.0));
                draw.icon(
                    icon,
                    Rect::new(
                        x,
                        seg.top() + (seg.height - draw.z(14.0)) / 2.0,
                        draw.z(14.0),
                        draw.z(14.0),
                    ),
                    fg,
                );
                draw_baseline_label(
                    draw,
                    Some(cache),
                    x + draw.z(20.0),
                    seg.top() + seg.height / 2.0 + draw.z(11.0) * 0.69 / 2.0,
                    Rect::new(
                        x + draw.z(20.0),
                        seg.top(),
                        text_w.min((seg.right() - x - draw.z(20.0)).max(0.0)),
                        seg.height,
                    ),
                    label,
                    font,
                    fg,
                );
            } else {
                // Icon-only segments when the pill has shrunk.
                draw.icon(
                    icon,
                    Rect::new(
                        seg.left() + (seg.width - draw.z(14.0)) / 2.0,
                        seg.top() + (seg.height - draw.z(14.0)) / 2.0,
                        draw.z(14.0),
                        draw.z(14.0),
                    ),
                    fg,
                );
            }
            hits.push((seg, Hit::ViewMode(mode)));
        }
        if focus_w > 0.0 {
            icon_at(
                draw,
                hits,
                group,
                pill_w + in_gap,
                if state.focus_mode {
                    Icon::Minimize
                } else {
                    Icon::Maximize
                },
                Hit::FocusMode,
                state.focus_mode,
                true,
            );
        }
    }

    // Edit group: undo, redo, find at fixed offsets; a button that no
    // longer fits is dropped (its shortcut still works) rather than
    // squeezing its neighbours.
    let group = rects[2];
    if group.width > 0.0 {
        let can_undo = session.is_some_and(|s| s.history.can_undo());
        let can_redo = session.is_some_and(|s| s.history.can_redo());
        icon_at(
            draw,
            hits,
            group,
            0.0,
            Icon::Undo2,
            Hit::Undo,
            false,
            can_undo && !in_trash,
        );
        icon_at(
            draw,
            hits,
            group,
            btn + in_gap,
            Icon::Redo2,
            Hit::Redo,
            false,
            can_redo && !in_trash,
        );
        icon_at(
            draw,
            hits,
            group,
            2.0 * (btn + in_gap),
            Icon::Search,
            Hit::FindOpen,
            state.find_open,
            true,
        );
    }

    // Note actions: versions, export, then trash apart from the frequent
    // actions, danger-ghost. Dropped buttons stay in the overflow menu.
    let group = rects[3];
    if group.width > 0.0 {
        icon_at(
            draw,
            hits,
            group,
            0.0,
            Icon::History,
            Hit::Versions,
            false,
            true,
        );
        // Export stays in place but faded in Trash, where it does not
        // apply, so the group's buttons never jump.
        let export_rect = Rect::new(group.left() + btn + in_gap, group.top(), btn, btn);
        if export_rect.right() <= group.right() + 0.5 {
            draw.icon_button(export_rect, Icon::Download, false, !in_trash);
            if !in_trash {
                hits.push((export_rect, Hit::ExportNote));
            }
        }
        let trash_rect = Rect::new(
            group.left() + 2.0 * btn + in_gap + draw.z(12.0),
            group.top(),
            btn,
            btn,
        );
        if trash_rect.right() <= group.right() + 0.5 {
            // In the Archive this button unarchives; the icon says so.
            if state.scope == Scope::Archive {
                draw.icon_button(trash_rect, Icon::Archive, false, true);
            } else {
                draw.icon_button_tinted(trash_rect, Icon::Trash2, false, true, Some(t.danger));
            }
            hits.push((trash_rect, Hit::TrashNote));
        }
    }

    // Overflow, pinned at the end of the cluster.
    let group = rects[4];
    if group.width > 0.0 {
        icon_at(
            draw,
            hits,
            group,
            0.0,
            Icon::MoreHorizontal,
            Hit::MoreMenu,
            false,
            true,
        );
    }
}

/// Tags row: chips measured and clipped to the row, with a `+N` chip for
/// the tags that do not fit instead of painting past the edge.
fn draw_tags(
    draw: &mut Draw,
    cache: &mut EditorCache,
    tags: &[String],
    row: Rect,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let t = draw.theme;
    // One baseline for the heading and the chips: the row's centre
    // plus half a cap height, so the sans heading and the mono chips
    // sit on the same line instead of each centring its own line box.
    let baseline = row.top() + row.height / 2.0 + draw.z(11.0) * 0.69 / 2.0;
    draw_baseline_label(
        draw,
        Some(cache),
        row.left(),
        baseline,
        Rect::new(row.left(), row.top(), draw.z(36.0), row.height),
        "Tags",
        draw.font(11.0),
        t.muted,
    );
    let avail_left = row.left() + draw.z(40.0);
    let avail = (row.right() - avail_left).max(0.0);
    let gap = draw.z(6.0);
    let chip_w = |draw: &mut Draw, label: &str| draw.measure(label, draw.mono(11.0)) + draw.z(20.0);
    let mut placed: Vec<(String, f32, Option<String>)> = Vec::new();
    let mut used = 0.0;
    for tag in tags {
        let label = format!("#{tag}");
        let w = chip_w(draw, &label);
        let need = if placed.is_empty() { w } else { gap + w };
        if used + need > avail {
            break;
        }
        used += need;
        placed.push((label, w, Some(tag.clone())));
    }
    let hidden = tags.len() - placed.len();
    let mut plus: Option<(String, f32, Option<String>)> = None;
    if hidden > 0 {
        let mut n = hidden;
        loop {
            let label = format!("+{n}");
            let w = chip_w(draw, &label);
            let need = if placed.is_empty() { w } else { gap + w };
            if used + need <= avail {
                plus = Some((label, w, None));
                break;
            }
            // Make room by unplacing the last chip; it joins the count.
            match placed.pop() {
                Some((_, w, _)) => {
                    used -= if placed.is_empty() { w } else { gap + w };
                    n += 1;
                }
                None => break,
            }
        }
    }
    if placed.is_empty() && plus.is_none() && avail > draw.z(40.0) {
        if let Some(tag) = tags.first() {
            placed.push((format!("#{tag}"), avail, Some(tag.clone())));
        }
    }
    draw.painter.clip(row);
    let mut tx = avail_left;
    let chips = placed.iter().chain(plus.iter());
    for (label, w, tag) in chips {
        let chip = Rect::new(tx, row.top(), *w, row.height);
        let hover = if tag.is_some() {
            draw.hover("tag-chip", chip, true)
        } else {
            0.0
        };
        draw.surface(
            chip,
            &Style::chip(
                color(blend(t.glass, t.accent.fade(0.18), hover)),
                color(blend(t.glass_border, t.accent.fade(0.5), hover)),
            ),
        );
        if let Some(tag) = tag {
            hits.push((chip, Hit::Tag(tag.clone())));
        }
        draw_baseline_label(
            draw,
            Some(cache),
            chip.left() + draw.z(10.0),
            baseline,
            Rect::new(
                chip.left() + draw.z(10.0),
                chip.top(),
                (w - draw.z(20.0)).max(0.0),
                chip.height,
            ),
            label,
            draw.mono(11.0),
            t.accent_text,
        );
        tx += w + gap;
    }
    draw.painter.unclip();
}

/// Plain-words name and shortcut for each toolbar slot (None = the
/// separator slots), for tooltips and the overflow menu.
pub const TOOL_LABELS: &[Option<(&str, &str)>] = &[
    Some(("Bold", "Ctrl+B")),
    Some(("Italic", "Ctrl+I")),
    Some(("Strikethrough", "Ctrl+Shift+X")),
    Some(("Inline code", "")),
    None,
    Some(("Heading 1", "Ctrl+1")),
    Some(("Heading 2", "Ctrl+2")),
    Some(("Heading 3", "Ctrl+3")),
    None,
    Some(("Bulleted list", "")),
    Some(("Numbered list", "")),
    Some(("Task list", "")),
    Some(("Quote", "")),
    Some(("Code block", "")),
    None,
    Some(("Link", "Ctrl+K")),
    Some(("Image", "")),
    Some(("Divider line", "")),
];

const TOOLS: &[Option<Icon>] = &[
    Some(Icon::Bold),
    Some(Icon::Italic),
    Some(Icon::Strikethrough),
    Some(Icon::Code),
    None,
    Some(Icon::Heading1),
    Some(Icon::Heading2),
    Some(Icon::Heading3),
    None,
    Some(Icon::List),
    Some(Icon::ListOrdered),
    Some(Icon::ListChecks),
    Some(Icon::Quote),
    Some(Icon::SquareCode),
    None,
    Some(Icon::Link2),
    Some(Icon::Image),
    Some(Icon::Minus),
];

/// Rows the formatting toolbar needs at this width: left-clustered,
/// wrapping by solved rows instead of running off the panel.
fn toolbar_rows(draw: &Draw, width: f32) -> usize {
    let inner = (width - draw.z(20.0)).max(0.0);
    let mut rows = 1usize;
    let mut x = 0.0;
    for tool in TOOLS {
        let w = match tool {
            None => draw.z(14.0),
            Some(_) => draw.z(32.0),
        };
        if x > 0.0 && x + w > inner {
            rows += 1;
            x = 0.0;
            if tool.is_none() {
                continue; // no separator at a row start
            }
        }
        x += w;
    }
    rows
}

fn toolbar_height(draw: &Draw, rows: usize) -> f32 {
    draw.z(12.0) + rows as f32 * draw.z(28.0) + rows.saturating_sub(1) as f32 * draw.z(4.0)
}

/// Draw the formatting toolbar in at most `max_rows` rows. Tools
/// that do not fit are returned (and an overflow button is drawn in
/// the last slot) so they stay reachable in a menu instead of
/// silently dropping at small widths or zoom 150.
fn draw_toolbar(
    draw: &mut Draw,
    bar: Rect,
    max_rows: usize,
    editing: bool,
    active: &[bool; 18],
    hits: &mut Vec<(Rect, Hit)>,
) -> Vec<usize> {
    draw.panel(bar);
    draw.painter.clip(bar);
    let inner_right = bar.right() - draw.z(10.0);
    // First pass: which tools fit, reserving the last slot for the
    // overflow button when any tool would be left out.
    let fits = |reserve: bool| -> Vec<usize> {
        let mut shown = Vec::new();
        let mut tx = bar.left() + draw.z(10.0);
        let mut row = 0usize;
        for (i, tool) in TOOLS.iter().enumerate() {
            let w = match tool {
                None => draw.z(14.0),
                Some(_) => draw.z(32.0),
            };
            let limit = if reserve && row + 1 >= max_rows {
                inner_right - draw.z(32.0)
            } else {
                inner_right
            };
            if tx > bar.left() + draw.z(10.0) && tx + w > limit {
                row += 1;
                if row >= max_rows {
                    break;
                }
                tx = bar.left() + draw.z(10.0);
                if tool.is_none() {
                    continue;
                }
            }
            if tool.is_some() {
                shown.push(i);
            }
            tx += w;
        }
        shown
    };
    let all_tools: Vec<usize> = TOOLS
        .iter()
        .enumerate()
        .filter(|(_, tool)| tool.is_some())
        .map(|(i, _)| i)
        .collect();
    let mut shown = fits(false);
    let mut hidden: Vec<usize> = all_tools
        .iter()
        .copied()
        .filter(|i| !shown.contains(i))
        .collect();
    if !hidden.is_empty() {
        shown = fits(true);
        hidden = all_tools
            .iter()
            .copied()
            .filter(|i| !shown.contains(i))
            .collect();
    }
    let mut tx = bar.left() + draw.z(10.0);
    let mut ty = bar.top() + draw.z(6.0);
    let mut row = 0usize;
    for (i, tool) in TOOLS.iter().enumerate() {
        if tool.is_some() && !shown.contains(&i) {
            continue;
        }
        let w = match tool {
            None => draw.z(14.0),
            Some(_) => draw.z(32.0),
        };
        let limit = if !hidden.is_empty() && row + 1 >= max_rows {
            inner_right - draw.z(32.0)
        } else {
            inner_right
        };
        if tx > bar.left() + draw.z(10.0) && tx + w > limit {
            row += 1;
            if row >= max_rows {
                break;
            }
            tx = bar.left() + draw.z(10.0);
            ty += draw.z(32.0);
            if tool.is_none() {
                continue;
            }
        }
        match tool {
            None => {
                draw.divider_v(tx + draw.z(5.0), ty + draw.z(6.0), draw.z(16.0));
                tx += draw.z(14.0);
            }
            Some(icon) => {
                let btn = Rect::new(tx, ty, draw.z(28.0), draw.z(28.0));
                draw.icon_button(btn, *icon, active[i], editing);
                if editing {
                    hits.push((btn, Hit::Toolbar(i)));
                }
                tx += draw.z(32.0);
            }
        }
    }
    if !hidden.is_empty() {
        let btn = Rect::new(
            (inner_right - draw.z(28.0)).max(bar.left() + draw.z(10.0)),
            bar.top() + draw.z(6.0) + (max_rows.saturating_sub(1)) as f32 * draw.z(32.0),
            draw.z(28.0),
            draw.z(28.0),
        );
        draw.icon_button(btn, Icon::MoreHorizontal, false, editing);
        if editing {
            hits.push((btn, Hit::ToolbarOverflow));
        }
    }
    draw.painter.unclip();
    hidden
}

fn banner_text(banner: &Banner) -> (String, Vec<&'static str>) {
    match banner {
        Banner::Health(problems) => (
            format!("Data folder problem: {}", problems.join(" ")),
            vec!["Retry"],
        ),
        Banner::Draft {
            title,
            changed_on_disk,
            recovered_orphan,
            ..
        } => {
            let mut text = if *recovered_orphan {
                format!(
                    "Unsaved text was recovered, but Folio could not tell which note it belonged to: “{title}”. Restore keeps it as a new note."
                )
            } else {
                format!("Unsaved text from a previous session for “{title}” was recovered.")
            };
            if *changed_on_disk && !*recovered_orphan {
                text.push_str(" The file also changed on disk since then.");
            }
            (text, vec!["Restore", "Dismiss"])
        }
        Banner::LoadFailed(error) => (format!("Couldn't load notes — {error}"), vec!["Retry"]),
        Banner::Update { version } => (
            format!("Folio {version} is available. See what's new and install it from About."),
            vec!["View", "Later"],
        ),
        Banner::SaveFailed { title, error, .. } => (
            format!("Couldn't save “{title}” — {error} Your text is kept in the app."),
            vec!["Retry", "Dismiss"],
        ),
    }
}

fn draw_no_note(draw: &mut Draw, column: Rect, hits: &mut Vec<(Rect, Hit)>) {
    let t = draw.theme;
    let text = "Select a note from the left sidebar or click below to start writing. Your first line becomes the note. Everything is autosaved.";
    // One centred block solved from the column: tile, title, measured
    // text, button. Clipped to the column so a short window can never
    // paint it outside.
    let block_w = (column.width - draw.z(48.0)).clamp(0.0, draw.z(420.0));
    let text_h = draw.measure_paragraph(text, draw.font(12.0), block_w);
    let tile_side = draw.z(64.0);
    let block_h = tile_side
        + draw.z(18.0)
        + draw.z(24.0)
        + draw.z(8.0)
        + text_h
        + draw.z(16.0)
        + draw.z(38.0);
    let block = Rect::new(
        column.left() + (column.width - block_w) / 2.0,
        (column.top() + (column.height - block_h) / 2.0).max(column.top() + draw.z(12.0)),
        block_w,
        block_h,
    );
    draw.painter.clip(column);
    let cx = block.left() + block.width / 2.0;
    let tile = Rect::new(cx - tile_side / 2.0, block.top(), tile_side, tile_side);
    draw.surface(tile, &Style::chip(color(t.glass), color(t.glass_border)));
    draw.icon(
        Icon::Sparkles,
        Rect::new(
            tile.left() + draw.z(16.0),
            tile.top() + draw.z(16.0),
            draw.z(32.0),
            draw.z(32.0),
        ),
        t.accent_text,
    );
    let title = "No Note Selected";
    let title_font = draw.font_weight(16.0, Weight::Bold);
    let title_w = draw.measure(title, title_font).min(block.width);
    draw_baseline_label(
        draw,
        None,
        cx - title_w / 2.0,
        tile.bottom() + draw.z(18.0) + draw.z(12.0) + draw.z(16.0) * 0.69 / 2.0,
        Rect::new(
            cx - title_w / 2.0,
            tile.bottom() + draw.z(18.0),
            title_w,
            draw.z(24.0),
        ),
        title,
        title_font,
        t.text,
    );
    let text_rect = Rect::new(
        block.left(),
        tile.bottom() + draw.z(50.0),
        block.width,
        text_h,
    );
    draw.paragraph_centred(text_rect, text, draw.font(12.0), t.muted);
    let btn_w = (draw.measure("Write a note", draw.font_weight(12.0, Weight::Semibold))
        + draw.z(48.0))
    .min(block.width.max(draw.z(120.0)));
    let btn = Rect::new(
        cx - btn_w / 2.0,
        text_rect.bottom() + draw.z(16.0),
        btn_w,
        draw.z(38.0),
    );
    let _ = draw.button(btn, "Write a note", ButtonKind::Accent, true);
    let hit_rect = btn.intersect(column);
    if !hit_rect.is_empty() {
        hits.push((hit_rect, Hit::NewNote));
    }
    draw.painter.unclip();
}

/// Height the find bar needs at this width. The replace buttons stack
/// under their field when the field would be starved, so the bar grows
/// instead of overlapping.
fn find_bar_height(draw: &Draw, width: f32) -> f32 {
    if width < draw.z(340.0) {
        draw.z(122.0)
    } else {
        draw.z(84.0)
    }
}

/// One find/replace field. The placeholder, the typed text and the
/// caret share one baseline; only the placeholder shifts right, by
/// the caret and its gap, so the caret stands clear before it as in
/// the editor and the dialog fields. The caret is the editor's bar
/// centred on the boundary after the last
/// character. The fields are append-only, so the caret is always at
/// the end; text wider than the field shifts left so that end (and
/// the caret) stays visible instead of being clipped away. The old
/// field drew no caret at all — only the border ring said it had the
/// keyboard.
/// What a find field shows: the typed text with the IME composition
/// after it, the caret's byte place in that string, and the
/// composition's byte range to underline. The composition window is
/// suppressed for the whole window, so a field that does not draw
/// the composition itself leaves CJK typing invisible until it
/// commits. Only the focused field composes.
#[cfg(test)]
fn field_display(
    text: &str,
    placeholder: &str,
    focused: bool,
    composition: Option<(&str, usize)>,
) -> (String, Option<usize>, Option<(usize, usize)>) {
    let composition = composition.filter(|(comp, _)| focused && !comp.is_empty());
    match composition {
        Some((comp, cursor)) => {
            let caret = text.len() + buffer::snap(comp, cursor);
            (
                format!("{text}{comp}"),
                Some(caret),
                Some((text.len(), text.len() + comp.len())),
            )
        }
        None if text.is_empty() => (placeholder.to_string(), None, None),
        None => (text.to_string(), Some(text.len()), None),
    }
}

fn find_field(
    draw: &mut Draw,
    rect: Rect,
    text: &str,
    edit: crate::ui::core::FieldEdit,
    placeholder: &str,
    focused: bool,
    caret_on: bool,
    composition: Option<(&str, usize)>,
) {
    let t = draw.theme;
    let _ = draw
        .painter
        .fill_rounded(rect, draw.z(10.0), color(t.bg.fade(0.4)));
    let f = draw.spring(
        crate::app::motion::key("find-ring", rect),
        if focused { 1.0 } else { 0.0 },
        crate::app::motion::half::SLIDE,
    );
    // Quiet border only; the caret carries the focus, no outline.
    let border = blend(t.glass_border, blend(t.border_strong, t.ring, 0.55), f);
    let (ring_rect, ring_radius) = inner_stroke(rect, draw.z(10.0), 1.0);
    let _ = draw
        .painter
        .stroke_rounded(ring_rect, ring_radius, 1.0, color(border));
    let inner = Rect::new(
        rect.left() + draw.z(10.0),
        rect.top(),
        (rect.width - draw.z(20.0)).max(0.0),
        rect.height,
    );
    field_text(
        draw,
        inner,
        text,
        edit,
        placeholder,
        draw.font(12.0),
        focused,
        caret_on,
        composition,
    );
}

fn draw_find_bar(
    draw: &mut Draw,
    cache: &mut EditorCache,
    state: &State,
    bar: Rect,
    hits: &mut Vec<(Rect, Hit)>,
    content: &str,
    caret_on: bool,
    composition: Option<(&str, usize)>,
) {
    let t = draw.theme;
    let matches = cache.find_hits(content, &state.find_query);
    let total = matches.ranges.len();
    let current = if total == 0 {
        0
    } else {
        state.find_current.min(total - 1) + 1
    };
    let counter = format!(
        "{current} / {total}{}",
        if matches.truncated { "+" } else { "" }
    );
    draw.painter.clip(bar);
    let pad = draw.z(12.0);
    let row_h = draw.z(30.0);
    let btn = draw.z(30.0);
    let btn_gap = draw.z(4.0);
    let inner_w = (bar.width - pad * 2.0).max(0.0);
    // Row 1: icon, field (remainder), counter, prev/next/close fixed.
    // When narrow the counter hides first, then the icon; the field
    // keeps a minimum and buttons drop lowest-priority first.
    let row1_y = bar.top() + draw.z(8.0);
    let counter_w = draw.measure(&counter, draw.mono(11.0));
    let buttons_w = 3.0 * btn + 2.0 * btn_gap;
    let field_min = draw.z(64.0);
    let show_counter =
        inner_w >= draw.z(22.0) + field_min + draw.z(10.0) + counter_w + draw.z(10.0) + buttons_w;
    let show_icon = inner_w >= draw.z(22.0) + field_min + buttons_w;
    let icon_w = if show_icon { draw.z(22.0) } else { 0.0 };
    let counter_slot = if show_counter {
        counter_w + draw.z(20.0)
    } else {
        0.0
    };
    let field_w = (inner_w - icon_w - counter_slot - buttons_w).max(field_min.min(inner_w));
    if show_icon {
        draw.icon(
            Icon::Search,
            Rect::new(
                bar.left() + pad,
                row1_y + (row_h - draw.z(14.0)) / 2.0,
                draw.z(14.0),
                draw.z(14.0),
            ),
            t.muted,
        );
    }
    let field = Rect::new(bar.left() + pad + icon_w, row1_y, field_w, row_h);
    find_field(
        draw,
        field,
        &state.find_query.clone(),
        state.find_edit,
        "Find in note…",
        state.focus == Focus::Find,
        caret_on,
        composition,
    );
    hits.push((field, Hit::FindField));
    if show_counter {
        draw_baseline_label(
            draw,
            Some(cache),
            field.right() + draw.z(10.0),
            row1_y + row_h / 2.0 + draw.z(11.0) * 0.69 / 2.0,
            Rect::new(field.right() + draw.z(10.0), row1_y, counter_w, row_h),
            &counter,
            draw.mono(11.0),
            t.muted,
        );
    }
    // Buttons right-aligned in priority order: close, next, prev. Each
    // is drawn only while it fits right of the field.
    let mut bx = bar.right() - pad;
    for (icon, hit) in [
        (Icon::X, Hit::FindClose),
        (Icon::ChevronDown, Hit::FindNext),
        (Icon::ChevronUp, Hit::FindPrev),
    ] {
        let rect = Rect::new(bx - btn, row1_y, btn, btn);
        if rect.left() < field.right() + draw.z(4.0) {
            break;
        }
        draw.icon_button(rect, icon, false, true);
        hits.push((rect, hit));
        bx -= btn + btn_gap;
    }
    // Row 2: replace field (remainder) and its two buttons sized by
    // label; stacked under the field when narrow.
    let stacked = bar.width < draw.z(340.0);
    let row2_y = bar.top() + draw.z(46.0);
    let replace_w =
        draw.measure("Replace", draw.font_weight(12.0, Weight::Semibold)) + draw.z(28.0);
    let replace_all_w =
        draw.measure("Replace All", draw.font_weight(12.0, Weight::Semibold)) + draw.z(28.0);
    if stacked {
        let field2 = Rect::new(
            bar.left() + pad + icon_w,
            row2_y,
            (inner_w - icon_w).max(0.0),
            row_h,
        );
        if show_icon {
            draw.icon(
                Icon::Replace,
                Rect::new(
                    bar.left() + pad,
                    row2_y + (row_h - draw.z(14.0)) / 2.0,
                    draw.z(14.0),
                    draw.z(14.0),
                ),
                t.muted,
            );
        }
        find_field(
            draw,
            field2,
            &state.replace_text.clone(),
            state.replace_edit,
            "Replace with…",
            state.focus == Focus::Replace,
            caret_on,
            composition,
        );
        hits.push((field2, Hit::ReplaceField));
        let by = row2_y + row_h + draw.z(8.0);
        let mut bx = bar.right() - pad;
        for (label, hit, w) in [
            ("Replace All", Hit::ReplaceAll, replace_all_w),
            ("Replace", Hit::ReplaceOne, replace_w),
        ] {
            let w = w.min(inner_w);
            bx -= w;
            let rect = Rect::new(bx.max(bar.left() + pad), by, w, row_h);
            let _ = draw.button(rect, label, ButtonKind::Ghost, true);
            hits.push((rect.intersect(bar), hit));
            bx -= draw.z(8.0);
        }
    } else {
        if show_icon {
            draw.icon(
                Icon::Replace,
                Rect::new(
                    bar.left() + pad,
                    row2_y + (row_h - draw.z(14.0)) / 2.0,
                    draw.z(14.0),
                    draw.z(14.0),
                ),
                t.muted,
            );
        }
        let buttons_w = replace_w + draw.z(8.0) + replace_all_w;
        let field2 = Rect::new(
            bar.left() + pad + icon_w,
            row2_y,
            (inner_w - icon_w - draw.z(10.0) - buttons_w).max(0.0),
            row_h,
        );
        find_field(
            draw,
            field2,
            &state.replace_text.clone(),
            state.replace_edit,
            "Replace with…",
            state.focus == Focus::Replace,
            caret_on,
            composition,
        );
        hits.push((field2, Hit::ReplaceField));
        let mut bx = bar.right() - pad;
        for (label, hit, w) in [
            ("Replace All", Hit::ReplaceAll, replace_all_w),
            ("Replace", Hit::ReplaceOne, replace_w),
        ] {
            bx -= w;
            let rect = Rect::new(bx, row2_y, w, row_h);
            let _ = draw.button(rect, label, ButtonKind::Ghost, true);
            hits.push((rect, hit));
            bx -= draw.z(8.0);
        }
    }
    draw.painter.unclip();
}

/// One laid-out editor line, ready to paint and hit-test.
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub top: f32,
    pub height: f32,
    /// The row's layout, held here as well as in the cache: a cache
    /// clear part-way through laying out the visible rows (it clears
    /// whole past 6000 entries) must not leave the rows laid out
    /// before it with nothing to paint.
    pub layout: Option<Rc<Layout>>,
}

/// Lay out the visible editor rows for `content` in a pane of `width`.
/// Returns rows and the total estimated height.
pub fn editor_rows(
    draw: &Draw,
    cache: &mut EditorCache,
    content: &str,
    width: f32,
    font: Font,
    scroll: f32,
    viewport: f32,
) -> (Vec<Row>, f32) {
    let line_height = line_height(font.size);
    // Line starts and height estimates once per (revision, width,
    // font): scanning the whole text for them every frame taxed
    // typing and scrolling in long notes. Without a revision (a note
    // not open for editing) the plan is rebuilt, as before.
    let revision = cache.text_revision;
    let plan_fresh = revision.is_some_and(|rev| {
        cache.rows_plan.as_ref().is_some_and(|(r, w, f, _)| {
            *r == rev && *w == width.to_bits() && *f == font.size.to_bits()
        })
    });
    if !plan_fresh {
        let starts = buffer::line_starts(content);
        let mut plan = Vec::with_capacity(starts.len());
        for (line, &start) in starts.iter().enumerate() {
            let mut end = starts.get(line + 1).map_or(content.len(), |next| next - 1);
            // A Windows line ending (CR LF) ends the row at the CR:
            // DirectWrite would break a second time on it and draw
            // every line double.
            if end > start && content.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            let est_h =
                estimated_line_rows(&content[start..end], width, font.size) as f32 * line_height;
            plan.push((start, end, est_h));
        }
        cache.rows_plan = Some((
            revision.unwrap_or(0),
            width.to_bits(),
            font.size.to_bits(),
            plan,
        ));
    }
    // Taken out for the walk (the line-layout cache is borrowed
    // inside it) and put back after: no per-frame clone.
    let plan = cache.rows_plan.take();
    let mut rows = Vec::new();
    let mut y = 0.0f32;
    for (line, &(start, end, est_h)) in plan
        .as_ref()
        .map_or(&[][..], |(_, _, _, plan)| plan.as_slice())
        .iter()
        .enumerate()
    {
        let text = &content[start..end];
        let visible = y + est_h >= scroll - viewport && y <= scroll + viewport * 2.0;
        if visible {
            let key = row_key(text, width, font);
            if !cache.lines.contains_key(&key) {
                if cache.lines.len() > 6000 {
                    cache.lines.clear();
                }
                if let Ok(layout) = draw.text.layout_styled(
                    text,
                    font,
                    width,
                    Wrap::AtWords,
                    Direction::of(text),
                    Some(line_height),
                    &[],
                ) {
                    cache.lines.insert(key, Rc::new(layout));
                }
            }
            let layout = cache.lines.get(&key).cloned();
            let exact_h = layout
                .as_ref()
                .map_or(est_h, |l| l.size().1.max(line_height));
            rows.push(Row {
                line,
                start,
                end,
                top: y,
                height: exact_h,
                layout,
            });
            y += exact_h;
        } else {
            y += est_h;
        }
    }
    cache.rows_plan = plan;
    (rows, y)
}

fn draw_edit_pane(
    draw: &mut Draw,
    state: &State,
    pane: Rect,
    hits: &mut Vec<(Rect, Hit)>,
    cache: &mut EditorCache,
    caret_on: bool,
    spell_ranges: &[(usize, usize)],
    content: &str,
    composition: Option<(&str, usize)>,
) {
    let t = draw.theme;
    draw.panel(pane);
    hits.push((pane, Hit::EditorArea));
    let Some(note) = state.selected_note() else {
        return;
    };
    let session = state.sessions.get(&note.key());
    let in_trash = state.scope.read_only();
    // Banners inside the pane top for trash / load error / transcode.
    let mut top = pane.top();
    if in_trash {
        top = pane_banner(
            draw,
            pane,
            top,
            if state.scope == Scope::Archive {
                "This note is archived — unarchive it to edit."
            } else {
                "This note is in Trash — it is read-only here."
            },
            t.danger,
        );
    } else if let Some(error) = session.and_then(|s| s.load_error.clone()) {
        let text = match error.as_str() {
            "too_large" => {
                "This note is too large to open here — it is read-only so the file on disk stays untouched."
            }
            "duplicate_name" => {
                "Another note has this name — this copy is read-only so the file on disk stays untouched."
            }
            "invalid_name" => "This file name can't be used on Windows. Repair renames it safely.",
            _ => {
                "This note could not be read — it is read-only here so the file on disk stays untouched."
            }
        };
        top = pane_banner(draw, pane, top, text, t.danger);
    } else if session.is_some_and(|s| s.needs_transcode) {
        let text = "This file uses an older text format. It becomes a standard text file the next time it saves.";
        let inset = draw.z(32.0).min(pane.width / 4.0);
        let w = (pane.width - inset * 2.0).max(0.0);
        let h = draw.measure_paragraph(text, draw.font(11.0), w);
        draw.paragraph(
            Rect::new(pane.left() + inset, top + draw.z(6.0), w, h),
            text,
            draw.font(11.0),
            t.muted,
        );
        top += h + draw.z(12.0);
    }
    if let Some(session) = session {
        match &session.save {
            SaveState::Conflict => {
                top = pane_banner(
                    draw,
                    pane,
                    top,
                    "This note changed outside Folio. Your edits here are not saved yet. Use the menu to reload, overwrite, or save a copy.",
                    t.warn,
                );
            }
            SaveState::Orphan => {
                top = pane_banner(
                    draw,
                    pane,
                    top,
                    "This note was deleted outside Folio while you were editing it. Your text is still here.",
                    t.warn,
                );
            }
            _ => {}
        }
    }
    let footer_h = draw.z(28.0).min(pane.height.max(0.0));
    let body_top = top.min((pane.bottom() - footer_h).max(pane.top()));
    let body = Rect::new(
        pane.left(),
        body_top,
        pane.width,
        (pane.bottom() - footer_h - body_top).max(0.0),
    );
    // Side padding shrinks with the pane so split halves stay usable.
    let side_pad = (body.width / 8.0).clamp(draw.z(12.0), draw.z(32.0));
    // The gutter is exactly as wide as the largest line number needs,
    // with balanced air both sides. It replaces the left side padding
    // instead of adding to it, so toggling numbers moves the text by
    // the number column only, not by a fixed slab plus padding.
    let gutter_w = if state.settings.line_numbers {
        let lines = cache.stats(content).lines;
        let widest = "8".repeat(line_number_digits(lines));
        gutter_width(draw.measure(&widest, draw.mono(11.0)), draw.zoom).min(body.width * 0.3)
    } else {
        0.0
    };
    let left_inset = if gutter_w > 0.0 { gutter_w } else { side_pad };
    let text_rect = Rect::new(
        body.left() + left_inset,
        body.top() + draw.z(24.0).min(body.height / 4.0),
        (body.width - left_inset - side_pad).max(0.0),
        (body.height - draw.z(40.0)).max(0.0),
    );
    let font = editor_font(state, draw.zoom);
    let scroll = session.map_or(0.0, |s| s.editor_scroll);
    let (rows, total_h) = editor_rows(
        draw,
        cache,
        content,
        text_rect.width,
        font,
        scroll,
        text_rect.height,
    );
    cache.text_rect = text_rect;
    cache.editor_total = total_h;
    cache.scroll = scroll;
    cache.content_len = content.len();
    cache.rows = rows
        .iter()
        .map(|r| (r.start, r.end, r.top, r.height))
        .collect();
    draw.painter.clip(body);
    // No gutter slab and no divider: numbers sit on the editor
    // surface itself, like a standard editor.
    let selection = session.map(|s| s.buffer.selection()).unwrap_or((0, 0));
    let caret = session.map_or(0, |s| s.buffer.caret());
    let find_hits = if state.find_open {
        cache.find_hits(content, &state.find_query)
    } else {
        cache.find_hits(content, "")
    };
    let find_matches: &[(usize, usize)] = &find_hits.ranges;
    if content.is_empty() && !in_trash {
        // The placeholder is the first line of typed text that has not
        // been typed yet: same editor font (family, size, weight),
        // same line spacing, same baseline. It used to be a UI-font
        // label centred in a fixed 24-point rect, so it sat points
        // above where typing would land, in the wrong typeface when
        // the editor font was serif or mono, and semibold when the UI
        // was. Only its left edge moves, right by the caret and the
        // same gap the fields leave, so the caret stands clear before
        // the F instead of on it; typed text keeps the origin.
        // Drawn before the rows so the caret paints over it.
        let placeholder_x = placeholder_left(text_rect.left(), draw.zoom);
        if let Ok(layout) = draw.text.layout_styled(
            "First line is your note… Just start typing.",
            font,
            (text_rect.width - (placeholder_x - text_rect.left())).max(0.0),
            Wrap::AtWords,
            Direction::LeftToRight,
            Some(line_height(font.size)),
            &[],
        ) {
            if let Ok(brush) = draw.painter.brush(color(t.faint)) {
                let context = draw.painter.context();
                layout.draw(context, placeholder_x, text_rect.top(), &brush);
            }
        }
    }
    // Selection and find tints at the strongest alpha that keeps
    // the words at 4.5:1 on the pane surface, per palette.
    let selection_fill = crate::model::theme::highlight_fill(t.accent, 0.45, t.glass_solid, t.text);
    let find_current_fill =
        crate::model::theme::highlight_fill(t.accent, 0.65, t.glass_solid, t.text);
    let find_fill = crate::model::theme::highlight_fill(t.warn, 0.35, t.glass_solid, t.text);
    for row in &rows {
        let row_top = text_rect.top() + row.top - scroll;
        if row_top + row.height < body.top() || row_top > body.bottom() {
            continue;
        }
        let text = &content[row.start..row.end];
        let Some(layout) = &row.layout else {
            continue;
        };
        // Selection and find highlights behind the text.
        let mut cursor = Utf16Cursor::default();
        for (range, fill) in highlight_ranges(row, selection, find_matches, state.find_current) {
            let start16 = cursor.units_at(text, range.0 - row.start);
            let len16 = cursor
                .units_at(text, range.1 - row.start)
                .saturating_sub(start16);
            if let Ok(rects) = layout.rectangles(start16, len16) {
                for r in rects {
                    let rect = Rect::new(
                        text_rect.left() + r.left,
                        row_top + r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                    );
                    let (fill, current) = match fill.a {
                        1 => (selection_fill, false),
                        3 => (find_current_fill, true),
                        _ => (find_fill, false),
                    };
                    let _ = draw.painter.fill_rounded(rect, draw.z(2.0), color(fill));
                    if current {
                        // Where the alpha cap levels the current
                        // match with the rest, a ring still marks it.
                        let (ring_rect, ring_radius) = inner_stroke(rect, draw.z(2.0), 1.0);
                        let _ =
                            draw.painter
                                .stroke_rounded(ring_rect, ring_radius, 1.0, color(t.ring));
                    }
                }
            }
        }
        if let Ok(brush) = draw.painter.brush(color(t.text)) {
            let context = draw.painter.context();
            layout.draw(context, text_rect.left(), row_top, &brush);
        }
        // Spell underlines. Ranges are in order; only the row's
        // share is walked.
        if state.settings.spell_check && !in_trash {
            let mut cursor = Utf16Cursor::default();
            let first = spell_ranges.partition_point(|&(_, e)| e <= row.start);
            for &(s, e) in spell_ranges.iter().skip(first) {
                if s >= row.end {
                    break;
                }
                let s = s.max(row.start);
                let e = e.min(row.end);
                if e <= s {
                    continue;
                }
                let start16 = cursor.units_at(text, s - row.start);
                let len16 = cursor.units_at(text, e - row.start).saturating_sub(start16);
                if let Ok(rects) = layout.rectangles(start16, len16) {
                    for r in rects {
                        // Hung from the line's baseline, not the line
                        // box's bottom, so it stays the same distance
                        // under the words at any font size and zoom.
                        let baseline = row_top + r.top + baseline_offset(font.size);
                        draw_squiggle(
                            draw,
                            text_rect.left() + r.left,
                            baseline,
                            r.right - r.left,
                            font.size,
                            t.danger,
                        );
                    }
                }
            }
        }
        if gutter_w > 0.0 {
            // One number per logical line, on its first visual row
            // (wrapped rows below it stay blank). The number's
            // baseline is that row's text baseline. Right-aligned on
            // one column; the caret's line is accent, the rest faint.
            let number = (row.line + 1).to_string();
            let current =
                state.focus == Focus::Editor && !in_trash && caret >= row.start && caret <= row.end;
            let number_font = if current {
                draw.mono(11.0).heavy(Weight::Semibold)
            } else {
                draw.mono(11.0)
            };
            let w = draw.measure(&number, number_font);
            let baseline = row_top + baseline_offset(font.size);
            draw_baseline_label(
                draw,
                Some(cache),
                gutter_number_left(body.left(), gutter_w, w, draw.zoom),
                baseline,
                Rect::new(body.left(), row_top, gutter_w, line_height(font.size)),
                &number,
                number_font,
                if current { t.accent_text } else { t.faint },
            );
        }
        // Caret. Its rect is recorded every frame, blink or not, so
        // the IME candidate window can be told where it stands.
        if state.focus == Focus::Editor
            && !in_trash
            && caret >= row.start
            && caret <= row.end
            && session.is_some_and(|s| !s.read_only())
        {
            let pos16 = buffer::byte_to_utf16(text, caret - row.start) as u32;
            if let Ok(c) = layout.caret(pos16) {
                // Centred on the advance boundary, in the bearing gap
                // between glyphs, and spanning the font box hung from
                // the line's baseline — not a fixed 2-point bar as
                // tall as the 1.7 em line box, which painted over the
                // first letter's stem and hung below the descenders.
                let metrics = draw
                    .text
                    .font_metrics(font)
                    .unwrap_or_else(|| FontMetrics::fallback(font.size));
                let boundary_x = text_rect.left() + c.x;
                let baseline_y = row_top + c.baseline;
                let bar = caret_bar(boundary_x, baseline_y, font.size, metrics, draw.zoom);
                let rect = Rect::new(bar.left, bar.top, bar.width, bar.height);
                cache.caret_rect = Some(rect);
                match composition {
                    Some((comp_text, comp_cursor)) if !comp_text.is_empty() => {
                        // The IME composition, drawn inline at the
                        // caret and underlined, with its own caret.
                        // It paints over the text after the caret
                        // (the note itself is untouched until the
                        // composition commits).
                        let width = draw_composition(
                            draw,
                            comp_text,
                            comp_cursor,
                            boundary_x,
                            baseline_y,
                            font,
                            metrics,
                            (text_rect.right() - boundary_x).max(0.0),
                        );
                        cache.caret_rect = Some(Rect::new(
                            boundary_x,
                            bar.top,
                            width.max(bar.width),
                            bar.height,
                        ));
                    }
                    _ if caret_on => {
                        let _ = draw.painter.fill(rect, color(t.accent_text));
                    }
                    _ => {}
                }
            }
        }
    }
    draw.painter.unclip();
    scroll_bar(draw, body, scroll, total_h + draw.z(64.0));
    hits.push((body, Hit::ScrollEditor));
    let counts = {
        let stats = cache.stats(content);
        (stats.words, stats.characters, stats.read_minutes)
    };
    draw_footer(draw, state, pane, content, counts, in_trash, cache);
}

/// Draw the IME composition string inline at the caret: the editor
/// font on the caret line's baseline, underlined, with the
/// composition's own caret inside it. A pane-coloured backing masks
/// the note text it covers; the note is not changed until the
/// composition commits. Returns the width drawn.
fn draw_composition(
    draw: &mut Draw,
    text: &str,
    cursor: usize,
    x: f32,
    baseline_y: f32,
    font: Font,
    metrics: FontMetrics,
    max_width: f32,
) -> f32 {
    let t = draw.theme;
    let Ok(layout) = draw.text.layout_styled(
        text,
        font,
        0.0,
        Wrap::Off,
        Direction::of(text),
        Some(line_height(font.size)),
        &[],
    ) else {
        return 0.0;
    };
    let width = layout.size().0;
    let top = baseline_y - baseline_offset(font.size);
    let backing = Rect::new(x, top, width.min(max_width), line_height(font.size));
    let _ = draw.painter.fill(backing, color(t.glass_solid));
    if let Ok(brush) = draw.painter.brush(color(t.text)) {
        let context = draw.painter.context();
        layout.draw(context, x, top, &brush);
    }
    let underline = Rect::new(
        x,
        baseline_y + draw.z(2.0),
        width.min(max_width),
        draw.z(1.0),
    );
    let _ = draw.painter.fill(underline, color(t.accent_text));
    let cursor = cursor.min(text.len());
    let cursor16 = buffer::byte_to_utf16(text, cursor) as u32;
    if let Ok(c) = layout.caret(cursor16) {
        let bar = caret_bar(x + c.x, baseline_y, font.size, metrics, draw.zoom);
        let _ = draw.painter.fill(
            Rect::new(bar.left, bar.top, bar.width, bar.height),
            color(t.accent_text),
        );
    }
    width
}

/// The ranges to paint behind one row: the selection (kind 1), the
/// find matches (kind 2), and the current match (kind 3, painted
/// stronger — the counter says which of the matches is current, and
/// the paint has to agree or there is no way to see it). Matches are
/// in order, so the row's share is found by binary search instead of
/// walking every match (up to the 5000 cap) for every visible row.
fn highlight_ranges(
    row: &Row,
    selection: (usize, usize),
    find: &[(usize, usize)],
    current: usize,
) -> Vec<((usize, usize), Rgb)> {
    let mut out = Vec::new();
    if selection.0 < selection.1 && selection.1 > row.start && selection.0 < row.end {
        out.push((
            (selection.0.max(row.start), selection.1.min(row.end)),
            Rgb {
                r: 0,
                g: 0,
                b: 0,
                a: 1,
            },
        ));
    }
    let first = find.partition_point(|&(_, e)| e <= row.start);
    for (index, &(s, e)) in find.iter().enumerate().skip(first) {
        if s >= row.end {
            break;
        }
        if e > s {
            out.push((
                (s.max(row.start), e.min(row.end)),
                Rgb {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: if index == current { 3 } else { 2 },
                },
            ));
        }
    }
    out
}

/// Byte offsets to UTF-16 units for a run of ranges in order, without
/// recounting the line from its start for every range: a huge line
/// with thousands of find matches or spell ranges in it was counted
/// once per range per frame. A position behind the cursor restarts
/// the count, so out-of-order ranges still answer rightly.
#[derive(Default)]
struct Utf16Cursor {
    byte: usize,
    units: usize,
}

impl Utf16Cursor {
    fn units_at(&mut self, text: &str, byte: usize) -> u32 {
        let byte = buffer::snap(text, byte);
        if byte < self.byte {
            self.byte = 0;
            self.units = 0;
        }
        self.units += text[self.byte..byte]
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();
        self.byte = byte;
        self.units as u32
    }
}

fn pane_banner(draw: &mut Draw, pane: Rect, top: f32, text: &str, accent: Rgb) -> f32 {
    let t = draw.theme;
    let inset = draw.z(12.0).min(pane.width / 4.0);
    let width = (pane.width - inset * 2.0).max(0.0);
    let text_w = (width - draw.z(28.0)).max(0.0);
    let text_h = draw.measure_paragraph(text, draw.font(12.0), text_w);
    let height = (text_h + draw.z(16.0)).max(draw.z(38.0));
    let rect = Rect::new(pane.left() + inset, top + draw.z(10.0), width, height);
    draw.surface_scaled(
        rect,
        &Style::dialog(
            color(t.glass_strong),
            color(accent.fade(0.35)),
            color(t.glass_highlight),
            color(t.shadow),
        ),
    );
    draw.paragraph(
        Rect::new(
            rect.left() + draw.z(14.0),
            rect.top() + draw.z(8.0),
            text_w,
            (rect.height - draw.z(16.0)).max(0.0),
        ),
        text,
        draw.font(12.0),
        t.text,
    );
    rect.bottom() + draw.z(6.0)
}

/// A spell squiggle under a word on `baseline`, scaled with the
/// editor font so it keeps the same shape at any size and zoom.
fn draw_squiggle(draw: &mut Draw, x: f32, baseline: f32, width: f32, font_size: f32, rgb: Rgb) {
    let (top, bottom) = squiggle_span(baseline, font_size);
    let step = squiggle_step(font_size);
    let thickness = (font_size * 0.08).clamp(1.0, 2.0);
    let mut cx = x;
    let mut up = true;
    while cx < x + width {
        let nx = (cx + step).min(x + width);
        let _ = draw.painter.line(
            crate::ui::geom::Point::new(cx, if up { bottom } else { top }),
            crate::ui::geom::Point::new(nx, if up { top } else { bottom }),
            thickness,
            color(rgb),
        );
        cx = nx;
        up = !up;
    }
}

pub fn scroll_bar(draw: &mut Draw, area: Rect, scroll: f32, total: f32) {
    let region = Scroll::new(area, total, scroll);
    if !region.scrolls() {
        return;
    }
    let lane = layout::space::SCROLL_LANE * draw.zoom;
    let thumb = region.thumb(lane, draw.z(30.0));
    draw.scrollbar(area, thumb);
}

fn draw_footer(
    draw: &mut Draw,
    state: &State,
    pane: Rect,
    content: &str,
    counts: (usize, usize, usize),
    in_trash: bool,
    cache: &mut EditorCache,
) {
    let (words, characters, read_minutes) = counts;
    let t = draw.theme;
    let footer_h = draw.z(28.0).min(pane.height.max(0.0));
    let footer = Rect::new(pane.left(), pane.bottom() - footer_h, pane.width, footer_h);
    draw.painter.clip(pane);
    let _ = draw.painter.fill(
        Rect::new(footer.left(), footer.top(), footer.width, 1.0),
        color(t.border),
    );
    let Some(note) = state.selected_note() else {
        draw.painter.unclip();
        return;
    };
    let session = state.sessions.get(&note.key());
    // Truthful save state: Saving… while dirty or saving, Autosaved
    // only once the text on screen is the text on disk, the exact
    // reason when a save failed, nothing in Trash/Archive.
    let kind = match session.map(|s| &s.save) {
        Some(SaveState::Saving) => crate::ui::core::SaveKind::Saving,
        Some(SaveState::Failed(_)) => crate::ui::core::SaveKind::Failed,
        Some(SaveState::Conflict) => crate::ui::core::SaveKind::Conflict,
        Some(SaveState::Orphan) => crate::ui::core::SaveKind::Orphan,
        _ => crate::ui::core::SaveKind::Saved,
    };
    let dirty = session.is_some_and(|s| s.dirty());
    let (save_text, save_color) = match crate::ui::core::save_label(kind, dirty, in_trash) {
        crate::ui::core::SaveLabel::Autosaved => ("Autosaved".to_string(), t.ok),
        crate::ui::core::SaveLabel::Saving => ("Saving…".to_string(), t.accent_text),
        crate::ui::core::SaveLabel::Failed => {
            let reason = match session.map(|s| &s.save) {
                Some(SaveState::Failed(reason)) => reason.clone(),
                _ => String::new(),
            };
            (format!("Couldn't save — {reason}"), t.danger)
        }
        crate::ui::core::SaveLabel::Conflict => ("Not saved — file changed".to_string(), t.warn),
        crate::ui::core::SaveLabel::Orphan => ("Not saved — file deleted".to_string(), t.warn),
        crate::ui::core::SaveLabel::Hidden => (String::new(), t.faint),
    };
    let caret = session.map_or(0, |s| s.buffer.caret());
    // Line/column cached per (revision, caret): counting newlines to
    // the caret every frame taxed typing in long notes.
    let revision = cache.text_revision.unwrap_or(0);
    let (line, col) = match cache.line_col {
        Some((rev, at, line, col)) if rev == revision && at == caret && revision != 0 => {
            (line, col)
        }
        _ => {
            let (line, col) = crate::model::caret::line_col(content, caret);
            cache.line_col = Some((revision, caret, line, col));
            (line, col)
        }
    };
    let font_label = match state.settings.editor_font_family.as_str() {
        "serif" => "Serif",
        "mono" => "Mono",
        _ => "System",
    };
    // Left group: save state, caret, words, chars, reading time.
    // Right group: font, format. Hide order when narrow: format first,
    // then reading time, chars, words, font; save state and caret last.
    // An item is shown whole or not at all — never cut mid-number.
    let items: [(String, crate::model::theme::Rgb, u8, bool); 7] = [
        (save_text, save_color, 7, false),
        (format!("Ln {line}, Col {col}"), t.muted, 6, false),
        (
            format!("{words} {}", if words == 1 { "word" } else { "words" }),
            t.faint,
            4,
            false,
        ),
        (
            format!(
                "{characters} {}",
                if characters == 1 { "char" } else { "chars" }
            ),
            t.faint,
            3,
            false,
        ),
        (format!("{read_minutes} min read"), t.faint, 2, false),
        (font_label.to_string(), t.faint, 5, true),
        (
            if state.scope == Scope::Archive {
                "Archived".to_string()
            } else if in_trash {
                "Read-only".to_string()
            } else {
                "Markdown".to_string()
            },
            t.faint,
            1,
            true,
        ),
    ];
    let font = draw.mono(10.0);
    let widths: Vec<f32> = items
        .iter()
        .map(|(text, ..)| draw.measure(text, font))
        .collect();
    let gap = draw.z(16.0);
    let edge = draw.z(16.0);
    let available = (footer.width - edge * 2.0).max(0.0);
    let status: Vec<StatusItem> = items
        .iter()
        .zip(&widths)
        .map(|((text, .., priority, _), width)| StatusItem {
            // An empty item (the hidden save label) takes no
            // width and no gap.
            width: if text.is_empty() { 0.0 } else { *width },
            priority: if text.is_empty() { 0 } else { *priority },
        })
        .collect();
    let visible = layout::status_visible(&status, available, gap);
    let mut x = footer.left() + edge;
    for (i, (text, rgb, _, right)) in items.iter().enumerate() {
        if *right || !visible[i] || text.is_empty() {
            continue;
        }
        draw.label(
            Rect::new(x, footer.top(), widths[i], footer.height),
            text,
            font,
            *rgb,
        );
        x += widths[i] + gap;
    }
    let mut x = footer.right() - edge;
    for (i, (text, rgb, _, right)) in items.iter().enumerate().rev() {
        if !*right || !visible[i] {
            continue;
        }
        x -= widths[i];
        draw.label(
            Rect::new(x, footer.top(), widths[i], footer.height),
            text,
            font,
            *rgb,
        );
        x -= gap;
    }
    draw.painter.unclip();
}

fn draw_preview_pane(
    draw: &mut Draw,
    state: &State,
    pane: Rect,
    hits: &mut Vec<(Rect, Hit)>,
    cache: &mut EditorCache,
    content: &str,
) {
    let t = draw.theme;
    cache.preview_rect = pane;
    draw.panel(pane);
    hits.push((pane, Hit::PreviewArea));
    let side_pad = (pane.width / 8.0).clamp(draw.z(12.0), draw.z(32.0));
    let top_pad = draw.z(24.0).min(pane.height / 4.0);
    let body = Rect::new(
        pane.left() + side_pad,
        pane.top() + top_pad,
        (pane.width - side_pad * 2.0).max(0.0),
        (pane.height - top_pad * 2.0).max(0.0),
    );
    let base = state.settings.editor_font_size as f32 * draw.zoom;
    if content.trim().is_empty() {
        // On the first preview line's baseline, at the body's origin,
        // where the first paragraph will appear.
        cache.preview_blocks.clear();
        cache.preview_total = 0.0;
        draw.painter.clip(pane);
        draw_baseline_label(
            draw,
            Some(cache),
            body.left(),
            body.top() + baseline_offset(base),
            body,
            "No content yet",
            draw.font(13.0),
            t.muted,
        );
        draw.painter.unclip();
        return;
    }
    // The parsed preview is keyed by the content revision, never by
    // comparing the whole text each frame. While typing in split
    // view the re-parse is debounced: the document on screen stays
    // for a beat (at most PREVIEW_MAX_STALE_MS), so a keystroke does
    // not re-parse and re-measure the whole note. A different note
    // parses at once. The frame loop keeps asking while a re-parse
    // is pending (see `preview_pending` in app::mod).
    let note_key = state
        .selected
        .as_ref()
        .map(|(folder, name)| format!("{folder}\n{name}"))
        .unwrap_or_default();
    let revision = cache.text_revision.unwrap_or(0);
    let now = std::time::Instant::now();
    let mut preview = match cache.preview.take() {
        Some(old) if old.note_key == note_key && old.revision == revision && revision != 0 => old,
        Some(old)
            if old.note_key == note_key
                && !crate::ui::core::preview_due(
                    cache
                        .last_edit
                        .map_or(u64::MAX, |at| now.duration_since(at).as_millis() as u64),
                    now.duration_since(old.shown_at).as_millis() as u64,
                ) =>
        {
            old
        }
        _ => {
            // A new document: block-address height caches must not
            // outlive the blocks they name.
            cache.block_heights.clear();
            cache.table_heights.clear();
            PreviewState {
                note_key,
                revision,
                document: crate::model::markdown::parse(content),
                heights: None,
                shown_at: now,
            }
        }
    };
    let document = &preview.document;
    let mut heights = preview.heights.take();
    // Block heights for this width and size, measured once. They
    // travel with the parsed document, so a text change drops them
    // with it; a width, font size or zoom change remeasures.
    let heights_key = (body.width.to_bits(), base.to_bits(), draw.zoom.to_bits());
    let heights = match heights.take() {
        Some((w, b, z, heights))
            if (w, b, z) == heights_key && heights.len() == document.blocks.len() =>
        {
            heights
        }
        _ => document
            .blocks
            .iter()
            .map(|block| block_height(draw, cache, block, body.width, base))
            .collect(),
    };
    let session = state
        .selected_note()
        .and_then(|n| state.sessions.get(&n.key()));
    let scroll = session.map_or(0.0, |s| s.preview_scroll);
    draw.painter.clip(pane);
    let mut y = body.top() - scroll;
    // Where each block stands, for split-view scroll sync. This was
    // never recorded, so the sync in app::mod could never run.
    let mut placed: Vec<(usize, f32, f32)> = Vec::with_capacity(document.blocks.len());
    for (block, &height) in document.blocks.iter().zip(&heights) {
        placed.push((block.source_line, y + scroll - body.top(), height));
        if y + height >= pane.top() && y <= pane.bottom() {
            draw_block(
                draw,
                state,
                block,
                Rect::new(body.left(), y, body.width, height),
                base,
                hits,
                cache,
                false,
            );
        }
        y += height;
    }
    preview.heights = Some((heights_key.0, heights_key.1, heights_key.2, heights));
    cache.preview = Some(preview);
    cache.preview_blocks = placed;
    draw.painter.unclip();
    let total = y + scroll - body.top() + top_pad * 2.0;
    cache.preview_total = total;
    scroll_bar(draw, pane, scroll, total);
    hits.push((pane, Hit::ScrollPreview));
}

fn block_font(block: &Block, base: f32) -> Font {
    match block.kind {
        BlockKind::Heading => {
            let size = match block.level {
                1 => 28.0,
                2 => 22.0,
                3 => 18.0,
                4 => 16.0,
                _ => 14.0,
            };
            Font::new(Family::Sans, size * base / 14.0).heavy(Weight::Bold)
        }
        BlockKind::CodeBlock => Font::new(Family::Mono, base * 0.92),
        _ => Font::new(Family::Sans, base),
    }
}

/// The text a block lays out. A code block's text lives in `code`,
/// not in spans — joining the spans gave an empty card. One trailing
/// break is the fence's, not a blank last line of code.
fn block_text(block: &Block) -> String {
    if block.kind == BlockKind::CodeBlock {
        let code = block.code.strip_suffix('\n').unwrap_or(&block.code);
        return code.strip_suffix('\r').unwrap_or(code).to_string();
    }
    // An inline image shows its alt text in the flow; a lone
    // image block is drawn as a picture instead.
    block
        .spans
        .iter()
        .map(|s| match &s.image {
            Some(image) if s.text.is_empty() => image.alt.as_str(),
            _ => s.text.as_str(),
        })
        .collect()
}

/// Body text colour in the preview: the text colour, not muted.
/// Styled runs already painted in the text colour, so plain words
/// sat washed out beside their own bold words. A quote keeps muted.
fn body_rgb(theme: &crate::model::theme::Theme, in_quote: bool) -> Rgb {
    if in_quote { theme.muted } else { theme.text }
}

/// The line spacing a block is drawn with. Measuring a block with a
/// different spacing than it is drawn with leaves dead space under
/// it — headings were measured at 1.7 em and drawn at 1.3 em, which
/// also left the level-1 rule floating far below the words.
fn block_line_spacing(block: &Block, font: Font) -> f32 {
    match block.kind {
        BlockKind::Heading => font.size * 1.3,
        BlockKind::CodeBlock => font.size * 1.6,
        _ => line_height(font.size),
    }
}

/// A preview block layout from the cache, keyed by its text, font,
/// width, spacing and run styles. Visible blocks used to be laid
/// out again every frame; now a block lays out once per shape.
fn cached_layout(
    draw: &Draw,
    cache: &mut EditorCache,
    text: &str,
    font: Font,
    width: f32,
    wrap: Wrap,
    direction: Direction,
    spacing: f32,
    styles: &[RunStyle],
) -> Option<Rc<Layout>> {
    let mut key = crate::model::fnv::fnv1a(text.as_bytes());
    let family = match font.family {
        Family::Sans => 0u8,
        Family::Serif => 1,
        Family::Mono => 2,
    };
    let weight = match font.weight {
        Weight::Regular => 0u8,
        Weight::Semibold => 1,
        Weight::Bold => 2,
    };
    key = crate::model::fnv::fnv1a_mix(
        key,
        &[
            family,
            weight,
            matches!(wrap, Wrap::Off) as u8,
            matches!(direction, Direction::RightToLeft) as u8,
        ],
    );
    for value in [font.size, width, spacing] {
        key = crate::model::fnv::fnv1a_mix(key, &value.to_bits().to_le_bytes());
    }
    for style in styles {
        key = crate::model::fnv::fnv1a_mix(key, &style.start.to_le_bytes());
        key = crate::model::fnv::fnv1a_mix(key, &style.len.to_le_bytes());
        let flags = [
            style.italic as u8,
            style.underline as u8,
            style.strike as u8,
            match style.weight {
                None => 0,
                Some(Weight::Regular) => 1,
                Some(Weight::Semibold) => 2,
                Some(Weight::Bold) => 3,
            },
            match style.family {
                None => 0,
                Some(Family::Sans) => 1,
                Some(Family::Serif) => 2,
                Some(Family::Mono) => 3,
            },
        ];
        key = crate::model::fnv::fnv1a_mix(key, &flags);
        if let Some(size) = style.size {
            key = crate::model::fnv::fnv1a_mix(key, &size.to_bits().to_le_bytes());
        }
        if let Some(rgb) = style.color {
            key = crate::model::fnv::fnv1a_mix(key, &[rgb.r, rgb.g, rgb.b, rgb.a]);
        }
    }
    if let Some(layout) = cache.block_layouts.get(&key) {
        return Some(layout.clone());
    }
    if cache.block_layouts.len() > 2048 {
        cache.block_layouts.clear();
    }
    let layout = draw
        .text
        .layout_styled(text, font, width, wrap, direction, Some(spacing), styles)
        .ok()?;
    let layout = Rc::new(layout);
    cache.block_layouts.insert(key, layout.clone());
    Some(layout)
}

/// The height of a block's own spans laid out at `width`, with no
/// bottom margin. Zero when the block has no span text — a quote or
/// a loose list item carries its words in child paragraphs, and
/// measuring its own empty spans gave it one empty line.
fn spans_height(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    width: f32,
    base: f32,
) -> f32 {
    let text = block_text(block);
    if text.is_empty() {
        return 0.0;
    }
    let font = block_font(block, base);
    let spacing = block_line_spacing(block, font);
    let styles = run_styles(block, draw.theme, base);
    let layout = cached_layout(
        draw,
        cache,
        &text,
        font,
        width,
        Wrap::AtWords,
        Direction::of(&text),
        spacing,
        &styles,
    );
    layout.map_or(spacing, |l| l.size().1)
}

/// One table cell laid out in its column: wrapped at the column's
/// inner width, so a `<br>` break or a long word takes the lines it
/// needs instead of clipping at the cell edge.
fn cell_layout(
    draw: &Draw,
    cache: &mut EditorCache,
    cell: &Block,
    inner_w: f32,
    base: f32,
) -> Option<Rc<Layout>> {
    let text = block_text(cell);
    let styles = run_styles(cell, draw.theme, base);
    cached_layout(
        draw,
        cache,
        &text,
        Font::new(Family::Sans, base),
        inner_w.max(0.0),
        Wrap::AtWords,
        Direction::of(&text),
        base * 1.4,
        &styles,
    )
}

/// A table row's height from its tallest cell: the old fixed row
/// height, or the cell's lines plus padding when they need more.
fn table_row_height(tallest_cell: f32, base: f32) -> f32 {
    (base * 2.2).max(tallest_cell + base * 0.8)
}

fn table_columns(block: &Block) -> usize {
    block
        .children
        .iter()
        .map(|row| row.children.len())
        .max()
        .unwrap_or(1)
        .max(1)
}

/// Each table row's height at `width`, measured the way the cells
/// are drawn.
fn table_row_heights(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    width: f32,
    base: f32,
) -> Vec<f32> {
    let key = (
        block as *const Block as usize,
        width.to_bits(),
        base.to_bits(),
    );
    if let Some(heights) = cache.table_heights.get(&key) {
        return heights.clone();
    }
    let col_w = width / table_columns(block) as f32;
    let inner_w = (col_w - draw.z(24.0)).max(0.0);
    let heights: Vec<f32> = block
        .children
        .iter()
        .map(|row| {
            let tallest = row
                .children
                .iter()
                .filter_map(|cell| cell_layout(draw, cache, cell, inner_w, base))
                .map(|layout| layout.size().1)
                .fold(0.0f32, f32::max);
            table_row_height(tallest, base)
        })
        .collect();
    if cache.table_heights.len() > 256 {
        cache.table_heights.clear();
    }
    cache.table_heights.insert(key, heights.clone());
    heights
}

/// A block's height, memoised per (block, width, base) for the
/// life of the parsed document. Children of lists, items and quotes
/// used to be re-measured on every frame they were drawn.
fn block_height(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    width: f32,
    base: f32,
) -> f32 {
    let key = (
        block as *const Block as usize,
        width.to_bits(),
        base.to_bits(),
    );
    if let Some(height) = cache.block_heights.get(&key) {
        return *height;
    }
    let height = block_height_inner(draw, cache, block, width, base);
    if cache.block_heights.len() > 8192 {
        cache.block_heights.clear();
    }
    cache.block_heights.insert(key, height);
    height
}

fn block_height_inner(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    width: f32,
    base: f32,
) -> f32 {
    match block.kind {
        BlockKind::Rule => draw.z(49.0),
        BlockKind::Paragraph if is_image_block(block) => draw.z(220.0),
        BlockKind::Table => {
            table_row_heights(draw, cache, block, width, base)
                .iter()
                .sum::<f32>()
                + draw.z(12.0)
        }
        BlockKind::List => {
            // Drawn starting 6 points down, each child carrying its
            // own 12-point bottom margin: the list's height is the
            // children's plus that 6, no more.
            block
                .children
                .iter()
                .map(|child| block_height(draw, cache, child, width - draw.z(24.0), base))
                .sum::<f32>()
                + draw.z(6.0)
        }
        BlockKind::BlockQuote => {
            // The words are in the child blocks; the quote's own
            // spans (raw HTML) come first when it has any.
            let inner_w = (width - draw.z(19.0)).max(0.0);
            let own = spans_height(draw, cache, block, inner_w, base);
            let children: f32 = block
                .children
                .iter()
                .map(|child| block_height(draw, cache, child, inner_w, base))
                .sum();
            let total = if own > 0.0 && children > 0.0 {
                own + draw.z(12.0) + children
            } else {
                own + children
            };
            if total > 0.0 {
                total
            } else {
                line_height(base) + draw.z(12.0)
            }
        }
        BlockKind::Item => {
            // A tight item's words are its own spans; a loose item's
            // are child paragraphs, and either may carry a nested
            // list or quote after them.
            let own = spans_height(draw, cache, block, width, base);
            let children: f32 = block
                .children
                .iter()
                .map(|child| block_height(draw, cache, child, width, base))
                .sum();
            match (own > 0.0, children > 0.0) {
                (true, true) => own + children,
                (true, false) => own + draw.z(12.0),
                (false, true) => children,
                (false, false) => line_height(base) + draw.z(12.0),
            }
        }
        BlockKind::CodeBlock => {
            // Measured the way it is drawn: unwrapped, at code
            // spacing, with the card's top and bottom padding inside
            // the height. It used to be measured wrapped at paragraph
            // spacing with no padding, so a one-line block's card was
            // shorter than the text drawn into it and clipped it, and
            // a long line reserved height for wraps that never happen.
            let font = block_font(block, base);
            let text = block_text(block);
            let layout = cached_layout(
                draw,
                cache,
                &text,
                font,
                width,
                Wrap::Off,
                Direction::LeftToRight,
                block_line_spacing(block, font),
                &[],
            );
            let h = layout.map_or(block_line_spacing(block, font), |l| l.size().1);
            h + draw.z(28.0) + draw.z(12.0)
        }
        _ if !block.children.is_empty() && block_text(block).is_empty() => block
            .children
            .iter()
            .map(|child| block_height(draw, cache, child, width, base))
            .sum(),
        _ => {
            let h = spans_height(draw, cache, block, width, base);
            let h = if h > 0.0 {
                h
            } else {
                block_line_spacing(block, block_font(block, base))
            };
            h + draw.z(12.0)
        }
    }
}

fn run_styles(block: &Block, theme: &crate::model::theme::Theme, base: f32) -> Vec<RunStyle> {
    let mut styles = Vec::new();
    let mut pos = 0u32;
    for span in &block.spans {
        let shown = match &span.image {
            Some(image) if span.text.is_empty() => image.alt.as_str(),
            _ => span.text.as_str(),
        };
        let len = shown.encode_utf16().count() as u32;
        if len > 0
            && (span.bold
                || span.italic
                || span.strike
                || span.code
                || span.link.is_some()
                || span.image.is_some())
        {
            styles.push(RunStyle {
                start: pos,
                len,
                weight: if span.bold { Some(Weight::Bold) } else { None },
                italic: span.italic || span.image.is_some(),
                size: if span.code { Some(base * 0.81) } else { None },
                family: if span.code { Some(Family::Mono) } else { None },
                // Only links carry their own colour. A bold or code
                // run painted in the text colour over a muted quote
                // (or any body colour but the text colour) stood
                // darker than the plain words around it.
                color: if span.link.is_some() {
                    Some(color(theme.accent_text))
                } else if span.image.is_some() {
                    Some(color(theme.muted))
                } else {
                    None
                },
                underline: span.link.is_some(),
                strike: span.strike,
            });
        }
        pos += len;
    }
    styles
}

/// Draw a block's children stacked from `top` inside `rect`'s
/// width, each at the height `block_height` measured for it.
/// Returns where the next thing goes.
fn draw_children(
    draw: &mut Draw,
    state: &State,
    block: &Block,
    left: f32,
    mut top: f32,
    width: f32,
    base: f32,
    hits: &mut Vec<(Rect, Hit)>,
    cache: &mut EditorCache,
    in_quote: bool,
) -> f32 {
    for child in &block.children {
        let h = block_height(draw, cache, child, width, base);
        draw_block(
            draw,
            state,
            child,
            Rect::new(left, top, width, h),
            base,
            hits,
            cache,
            in_quote,
        );
        top += h;
    }
    top
}

fn draw_block(
    draw: &mut Draw,
    state: &State,
    block: &Block,
    rect: Rect,
    base: f32,
    hits: &mut Vec<(Rect, Hit)>,
    cache: &mut EditorCache,
    in_quote: bool,
) {
    let t = draw.theme;
    match block.kind {
        BlockKind::Rule => {
            let _ = draw.painter.fill(
                Rect::new(rect.left(), rect.top() + draw.z(24.0), rect.width, 1.0),
                color(t.glass_border),
            );
        }
        BlockKind::Heading => {
            let font = block_font(block, base);
            let text = block_text(block);
            let styles = run_styles(block, t, base);
            if let Some(layout) = cached_layout(
                draw,
                cache,
                &text,
                font,
                rect.width,
                Wrap::AtWords,
                Direction::of(&text),
                block_line_spacing(block, font),
                &styles,
            ) {
                if let Ok(brush) = draw.painter.brush(color(t.text)) {
                    layout.draw(draw.painter.context(), rect.left(), rect.top(), &brush);
                }
            }
            if block.level == 1 {
                let _ = draw.painter.fill(
                    Rect::new(rect.left(), rect.bottom() - draw.z(8.0), rect.width, 1.0),
                    color(t.border),
                );
            }
        }
        BlockKind::CodeBlock => {
            let bg = Rect::new(
                rect.left(),
                rect.top(),
                rect.width,
                rect.height - draw.z(12.0),
            );
            draw.surface_scaled(
                bg,
                &Style::card(
                    color(t.code_bg),
                    color(t.card_border),
                    color(t.glass_highlight),
                ),
            );
            let text = block_text(block);
            let font = block_font(block, base);
            let mut styles = Vec::new();
            let mut cursor = Utf16Cursor::default();
            // Highlighting cached per (text, language): it ran again
            // on every frame the block was visible.
            let hl_key = crate::model::fnv::fnv1a_mix(
                crate::model::fnv::fnv1a(text.as_bytes()),
                block.code_lang.as_bytes(),
            );
            let roles = match cache.highlights.get(&hl_key) {
                Some(roles) => roles.clone(),
                None => {
                    let roles = crate::model::highlight::highlight(&text, &block.code_lang);
                    if cache.highlights.len() > 512 {
                        cache.highlights.clear();
                    }
                    cache.highlights.insert(hl_key, roles.clone());
                    roles
                }
            };
            for (s, e, role) in roles {
                let rgb = match role {
                    crate::model::highlight::Role::Keyword => t.code_keyword,
                    crate::model::highlight::Role::String => t.code_string,
                    crate::model::highlight::Role::Number => t.code_number,
                    crate::model::highlight::Role::Comment => t.code_comment,
                    crate::model::highlight::Role::Function => t.code_function,
                };
                let start = cursor.units_at(&text, s);
                styles.push(RunStyle {
                    start,
                    len: cursor.units_at(&text, e).saturating_sub(start),
                    weight: None,
                    italic: false,
                    size: None,
                    family: None,
                    color: Some(color(rgb)),
                    underline: false,
                    strike: false,
                });
            }
            if let Some(layout) = cached_layout(
                draw,
                cache,
                &text,
                font,
                rect.width - draw.z(36.0),
                Wrap::Off,
                Direction::LeftToRight,
                block_line_spacing(block, font),
                &styles,
            ) {
                if let Ok(brush) = draw.painter.brush(color(t.text)) {
                    draw.painter.clip(bg);
                    layout.draw(
                        draw.painter.context(),
                        rect.left() + draw.z(18.0),
                        rect.top() + draw.z(14.0),
                        &brush,
                    );
                    draw.painter.unclip();
                }
            }
        }
        BlockKind::BlockQuote => {
            let _ = draw.painter.fill(
                Rect::new(
                    rect.left(),
                    rect.top(),
                    draw.z(3.0),
                    rect.height - draw.z(12.0),
                ),
                color(t.ring),
            );
            let inner = Rect::new(
                rect.left() + draw.z(19.0),
                rect.top(),
                (rect.width - draw.z(19.0)).max(0.0),
                rect.height,
            );
            // The words are in the child blocks (a paragraph, a
            // list, another quote); the quote's own spans are only
            // raw-HTML text. Drawing the spans alone left every
            // markdown quote empty.
            let mut y = inner.top();
            if !block_text(block).is_empty() {
                let own = spans_height(draw, cache, block, inner.width, base);
                draw_spans(
                    draw,
                    cache,
                    block,
                    Rect::new(inner.left(), y, inner.width, own),
                    base,
                    t.muted,
                    true,
                );
                y += own;
                if !block.children.is_empty() {
                    y += draw.z(12.0);
                }
            }
            draw_children(
                draw,
                state,
                block,
                inner.left(),
                y,
                inner.width,
                base,
                hits,
                cache,
                true,
            );
        }
        BlockKind::List => {
            let mut y = rect.top() + draw.z(6.0);
            for (i, child) in block.children.iter().enumerate() {
                let h = block_height(draw, cache, child, rect.width - draw.z(24.0), base);
                let marker = if let Some(task) = child.task {
                    // Centred on the item's first-line cap height and
                    // scaled with the text, not fixed at the line top.
                    let cap = draw
                        .text
                        .font_metrics(Font::new(Family::Sans, base))
                        .map_or(0.0, |m| m.cap_height);
                    let (box_top, side) = task_checkbox(y, base, cap);
                    let box_rect = Rect::new(rect.left() + draw.z(2.0), box_top, side, side);
                    if task.checked {
                        let _ = draw
                            .painter
                            .fill_rounded(box_rect, side / 4.0, color(t.accent));
                        draw.icon(
                            Icon::Check,
                            Rect::new(
                                box_rect.left() + side / 8.0,
                                box_rect.top() + side / 8.0,
                                side * 0.75,
                                side * 0.75,
                            ),
                            t.on_accent,
                        );
                    } else {
                        let _ =
                            draw.painter
                                .stroke_rounded(box_rect, side / 4.0, 1.5, color(t.muted));
                    }
                    let clipped = box_rect.intersect(cache.preview_rect);
                    if clipped.width > 0.0 && clipped.height > 0.0 {
                        hits.push((clipped, Hit::Toolbar(1000 + task.index)));
                    }
                    String::new()
                } else if let Some(start) = block.ordered_start {
                    format!("{}.", start.saturating_add(i as u64))
                } else {
                    "•".to_string()
                };
                if !marker.is_empty() {
                    // The marker's baseline is the item's first-line
                    // baseline; centring its line box in the row left
                    // bullets and numbers floating above the words.
                    // A wide marker (a long ordered number at a
                    // large font) ends at the same column instead
                    // of clipping inside a fixed 22-point box.
                    let marker_font =
                        draw.font_weight(state.settings.editor_font_size as f32, Weight::Semibold);
                    let marker_w = draw.measure(&marker, marker_font);
                    let marker_x = rect.left() + (draw.z(22.0) - marker_w).min(0.0);
                    draw_baseline_label(
                        draw,
                        Some(cache),
                        marker_x,
                        y + baseline_offset(base),
                        Rect::new(marker_x, y, marker_w.max(draw.z(22.0)), line_height(base)),
                        &marker,
                        marker_font,
                        t.accent_text,
                    );
                }
                draw_block(
                    draw,
                    state,
                    child,
                    Rect::new(rect.left() + draw.z(24.0), y, rect.width - draw.z(24.0), h),
                    base,
                    hits,
                    cache,
                    in_quote,
                );
                y += h;
            }
        }
        BlockKind::Table => {
            draw_table(draw, cache, block, rect, base, in_quote);
        }
        BlockKind::Paragraph if is_image_block(block) => {
            draw_image(draw, state, block, rect, base, cache);
        }
        BlockKind::Item => {
            // Tight item: its own spans. Loose item: child
            // paragraphs. Either may carry nested blocks after.
            let mut y = rect.top();
            if !block_text(block).is_empty() {
                let own = spans_height(draw, cache, block, rect.width, base);
                draw_spans(
                    draw,
                    cache,
                    block,
                    Rect::new(rect.left(), y, rect.width, own),
                    base,
                    body_rgb(t, in_quote),
                    in_quote,
                );
                y += own;
            }
            draw_children(
                draw,
                state,
                block,
                rect.left(),
                y,
                rect.width,
                base,
                hits,
                cache,
                in_quote,
            );
        }
        _ if !block.children.is_empty() && block_text(block).is_empty() => {
            draw_children(
                draw,
                state,
                block,
                rect.left(),
                rect.top(),
                rect.width,
                base,
                hits,
                cache,
                in_quote,
            );
        }
        _ => {
            draw_spans(
                draw,
                cache,
                block,
                rect,
                base,
                body_rgb(t, in_quote),
                in_quote,
            );
        }
    }
}

fn draw_spans(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    rect: Rect,
    base: f32,
    rgb: Rgb,
    italic: bool,
) {
    let font = Font::new(Family::Sans, base);
    let text = block_text(block);
    let mut styles = run_styles(block, draw.theme, base);
    if italic {
        styles.push(RunStyle {
            start: 0,
            len: text.encode_utf16().count() as u32,
            weight: None,
            italic: true,
            size: None,
            family: None,
            color: None,
            underline: false,
            strike: false,
        });
    }
    if let Some(layout) = cached_layout(
        draw,
        cache,
        &text,
        font,
        rect.width,
        Wrap::AtWords,
        Direction::of(&text),
        line_height(base),
        &styles,
    ) {
        if let Ok(brush) = draw.painter.brush(color(rgb)) {
            layout.draw(draw.painter.context(), rect.left(), rect.top(), &brush);
        }
    }
}

fn draw_table(
    draw: &mut Draw,
    cache: &mut EditorCache,
    block: &Block,
    rect: Rect,
    base: f32,
    in_quote: bool,
) {
    let t = draw.theme;
    let rows = &block.children;
    if rows.is_empty() {
        return;
    }
    let cols = table_columns(block);
    let col_w = rect.width / cols as f32;
    let inner_w = (col_w - draw.z(24.0)).max(0.0);
    // Row heights from the cells as drawn: a `<br>` break or a long
    // cell wraps to more lines and the row grows, instead of the
    // second line clipping under a fixed row height.
    let heights = table_row_heights(draw, cache, block, rect.width, base);
    let mut y = rect.top();
    for (ri, row) in rows.iter().enumerate() {
        let row_h = heights.get(ri).copied().unwrap_or(base * 2.2);
        if ri == 0 {
            let _ = draw
                .painter
                .fill(Rect::new(rect.left(), y, rect.width, row_h), color(t.glass));
        }
        for ci in 0..cols {
            let cell_rect = Rect::new(rect.left() + ci as f32 * col_w, y, col_w, row_h);
            // Centred on the cell edge, not inner: neighbouring
            // cells share the edge, and two inner strokes would
            // draw every internal border twice as thick as the
            // outer one.
            let _ = draw
                .painter
                .stroke_rounded(cell_rect, 0.0, 1.0, color(t.glass_border));
            let Some(cell) = row.children.get(ci) else {
                continue;
            };
            let Some(layout) = cell_layout(draw, cache, cell, inner_w, base) else {
                continue;
            };
            // The column alignment the markdown asked for, per line
            // inside the cell's inner width.
            let align = cell
                .align
                .first()
                .copied()
                .filter(|a| *a != Align::None)
                .or_else(|| block.align.get(ci).copied())
                .unwrap_or(Align::None);
            match align {
                Align::Center => layout.centre_lines(),
                Align::Right => layout.align_trailing(),
                _ => {}
            }
            let rgb = if ri == 0 {
                t.text
            } else {
                body_rgb(t, in_quote)
            };
            draw.painter.clip(cell_rect);
            if let Ok(brush) = draw.painter.brush(color(rgb)) {
                let context = draw.painter.context();
                layout.draw(
                    context,
                    cell_rect.left() + draw.z(12.0),
                    cell_rect.top() + base * 0.4,
                    &brush,
                );
            }
            draw.painter.unclip();
        }
        y += row_h;
    }
}

fn draw_image(
    draw: &mut Draw,
    state: &State,
    block: &Block,
    rect: Rect,
    base: f32,
    cache: &mut EditorCache,
) {
    let t = draw.theme;
    let span: Option<&Span> = block.spans.first();
    let image = span.and_then(|s| s.image.clone());
    let alt = image.as_ref().map_or("", |i| i.alt.as_str()).to_string();
    let src = image.map(|i| i.src).unwrap_or_default();
    let folder = state
        .selected
        .as_ref()
        .map(|(folder, _)| folder.as_str())
        .unwrap_or("");
    let key = format!("{folder}\n{src}");
    if !cache.images.contains_key(&key) {
        // A failed load retries after a few seconds, not every
        // frame: a broken link used to touch the filesystem (and
        // decode) on every repaint.
        let epoch = *cache.epoch.get_or_insert_with(std::time::Instant::now);
        let now_ms = epoch.elapsed().as_millis() as u64;
        if cache.image_failures.should_try(&key, now_ms) {
            if cache.images.len() >= 64 {
                cache.images.clear();
            }
            match crate::app::load_preview_image(state, &src) {
                Some(loaded) => {
                    cache.image_failures.mark_ok(&key);
                    cache.images.insert(key.clone(), loaded);
                }
                None => cache.image_failures.mark_failed(&key, now_ms),
            }
        }
    }
    let picture = cache.images.get_mut(&key);
    match picture {
        Some(picture) => {
            let (w, h) = picture.size();
            // Fitted inside the block keeping its shape; capping the
            // height after scaling by width stretched tall images.
            let (dest_w, dest_h) = fit_within(
                w as f32,
                h as f32,
                rect.width,
                (rect.height - draw.z(12.0)).max(0.0),
            );
            let dest = Rect::new(rect.left(), rect.top(), dest_w, dest_h);
            picture.draw(draw.painter.context(), dest);
            let (ring_rect, ring_radius) = inner_stroke(dest, draw.z(14.0), 1.0);
            let _ = draw
                .painter
                .stroke_rounded(ring_rect, ring_radius, 1.0, color(t.glass_border));
        }
        _ => {
            if !alt.is_empty() {
                draw_baseline_label(
                    draw,
                    Some(cache),
                    rect.left(),
                    rect.top() + baseline_offset(base),
                    Rect::new(rect.left(), rect.top(), rect.width, line_height(base)),
                    &alt,
                    draw.font(12.0),
                    t.muted,
                );
            }
        }
    }
}

fn is_image_block(block: &Block) -> bool {
    block.spans.len() == 1 && block.spans[0].image.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(start: usize, end: usize) -> Row {
        Row {
            line: 0,
            start,
            end,
            top: 0.0,
            height: 10.0,
            layout: None,
        }
    }

    #[test]
    fn the_current_find_match_paints_stronger_than_the_rest() {
        let find = [(0, 2), (10, 12), (20, 22), (30, 32)];
        let ranges = highlight_ranges(&row(10, 25), (0, 0), &find, 2);
        assert_eq!(
            ranges,
            vec![
                (
                    (10, 12),
                    Rgb {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 2
                    }
                ),
                (
                    (20, 22),
                    Rgb {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 3
                    }
                ),
            ],
            "only the row's matches, the current one marked"
        );
        // A current index past the matches marks nothing.
        let ranges = highlight_ranges(&row(0, 40), (1, 3), &find, 99);
        assert!(ranges.iter().all(|(_, fill)| fill.a != 3));
        assert_eq!(ranges[0].1.a, 1, "the selection still leads");
    }

    #[test]
    fn utf16_cursor_counts_once_and_restarts_backwards() {
        let text = "aé𐍈b";
        let mut cursor = Utf16Cursor::default();
        assert_eq!(cursor.units_at(text, 1), 1);
        assert_eq!(cursor.units_at(text, 3), 2);
        assert_eq!(cursor.units_at(text, 7), 4);
        assert_eq!(cursor.units_at(text, 8), 5);
        assert_eq!(cursor.units_at(text, 1), 1, "backwards restarts");
        assert_eq!(cursor.units_at(text, 2), 1, "inside é snaps down");
    }

    #[test]
    fn stats_do_not_leak_into_an_empty_note() {
        let mut cache = EditorCache {
            text_revision: Some(7),
            ..EditorCache::default()
        };
        assert_eq!(cache.stats("one two").words, 2);
        // The same counts keyed by revision are reused.
        assert_eq!(cache.stats("one two").words, 2);
        // A note with no session (no revision) and no text must not
        // inherit the counted note's numbers through an empty-string
        // sentinel.
        cache.text_revision = None;
        let stats = cache.stats("");
        assert_eq!(stats.words, 0);
        assert_eq!(stats.characters, 0);
        assert!(stats.tags.is_empty());
    }

    #[test]
    fn a_find_field_shows_its_composition() {
        let (shown, caret, comp) = field_display("ab", "Find…", true, Some(("中文", 3)));
        assert_eq!(shown, "ab中文");
        assert_eq!(caret, Some(5));
        assert_eq!(comp, Some((2, 8)));
        // An unfocused field does not compose, and an empty focused
        // field with no composition shows the placeholder.
        assert_eq!(
            field_display("ab", "Find…", false, Some(("中文", 3))).0,
            "ab"
        );
        let (shown, caret, comp) = field_display("", "Find…", true, None);
        assert_eq!(shown, "Find…");
        assert_eq!(caret, None);
        assert_eq!(comp, None);
        // Composing into an empty field replaces the placeholder.
        assert_eq!(field_display("", "Find…", true, Some(("中", 3))).0, "中");
    }

    #[test]
    fn preview_text_comes_from_where_the_parser_put_it() {
        // Code: in `code`, spans empty, one trailing break dropped.
        let doc = crate::model::markdown::parse("```\none\ntwo\n```");
        assert_eq!(block_text(&doc.blocks[0]), "one\ntwo");
        // Quote: the words are in the child paragraph.
        let doc = crate::model::markdown::parse("> one\n> two");
        let quote = &doc.blocks[0];
        assert_eq!(quote.kind, BlockKind::BlockQuote);
        assert_eq!(block_text(&quote.children[0]), "one\ntwo");
        // Loose list: the item's words are in a child paragraph.
        let doc = crate::model::markdown::parse("- one\n\n- two");
        let item = &doc.blocks[0].children[0];
        assert_eq!(item.kind, BlockKind::Item);
        assert!(
            item.children.iter().any(|child| block_text(child) == "one"),
            "loose item carries its text in a child: {item:?}"
        );
        // Tight list: the item's own spans.
        let doc = crate::model::markdown::parse("- one\n- two");
        assert_eq!(block_text(&doc.blocks[0].children[0]), "one");
        // A table cell break is a newline the cell layout breaks on.
        let doc = crate::model::markdown::parse("| A |\n| --- |\n| one<br>two |");
        let cell = &doc.blocks[0].children[1].children[0];
        assert_eq!(block_text(cell), "one\ntwo");
    }

    #[test]
    fn a_table_row_grows_for_a_multi_line_cell() {
        // One line at the old fixed height; two lines of 1.4em
        // spacing plus padding need more.
        assert_eq!(table_row_height(14.0 * 1.4, 14.0), 14.0 * 2.2);
        assert_eq!(
            table_row_height(2.0 * 14.0 * 1.4, 14.0),
            2.0 * 14.0 * 1.4 + 14.0 * 0.8
        );
    }

    #[test]
    fn preview_body_is_the_text_colour_outside_a_quote() {
        let theme = crate::model::theme::Theme::derive(
            crate::model::theme::palette("royal"),
            crate::model::theme::Mode::Light,
            70,
        );
        assert_eq!(body_rgb(&theme, false), theme.text);
        assert_eq!(body_rgb(&theme, true), theme.muted);
        assert_ne!(theme.text, theme.muted);
    }
}
