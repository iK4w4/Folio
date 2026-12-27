//! Dialogs and menus drawn over the window: Preferences, About, keyboard
//! shortcuts, the quick switcher, confirmations, previous versions, and
//! every popup menu. They frost what is behind them when the app hands
//! over a backdrop; without one they fall back to the solid strong glass.
//!
//! Every rect is solved from the space available (see `src/ui/layout.rs`):
//! a dialog is a pinned header, a clipped body
//! that scrolls, and a pinned footer. Content never paints outside its
//! card, and every control records the viewport it was drawn in, so a
//! half-scrolled control is clickable only where visible while its
//! full rect stays known for keyboard-focus reveal.

use crate::app::draw::{
    ButtonKind, Draw, blend, centred_in, color, dim, field_text, icon_label_group, inner_stroke,
};
use crate::app::render::Hit;
use crate::app::state::*;
use crate::model::settings::{PRESETS, active_preset};
use crate::model::theme::{PALETTES, palette};
use crate::sys::blur::Frost;
use crate::sys::text::{Family, Font, Weight};
use crate::ui::geom::{Point, Rect};
use crate::ui::icons::Icon;
use crate::ui::layout::{self, Scroll, Slider, space};
use crate::ui::layout::{
    check_row_geometry, focus_ring, slider_row_geometry, slider_track_from_hit,
    versions_row_geometry,
};
use crate::ui::paint::Style;

/// What a dialog control does when clicked. The app stores the last frame's
/// list beside the hit regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlgAct {
    Close,
    Confirm,
    Cancel,
    /// A text field was clicked: focus it, never close the dialog.
    Field,
    Page(usize),
    Palette(&'static str),
    Preset(usize),
    Mode(bool),
    Toggle(ToggleKind),
    EditorFont(&'static str),
    BackupRestore,
    BackupCopy,
    ExportFiles,
    ImportFolder,
    ExportHtml,
    SettingsExport,
    SettingsImport,
    SettingsReset,
    OpenDataFolder,
    OpenNotesFolder,
    OpenShortcuts,
    OpenPreferences,
    Support,
    Github,
    QuickPick(usize),
    VersionRestore(usize),
    UpdateCheck,
    UpdateInstall,
    UpdateCancel,
    UpdateViewRelease,
    SliderZoom,
    SliderGlass,
    SliderSize,
}

/// The three on/off settings. A typed kind, not a name string: the old
/// string names ("uiBold") did not match the handler's ("ui_bold"), so
/// every checkbox was dead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleKind {
    UiBold,
    SpellCheck,
    LineNumbers,
    UpdateCheck,
}

/// A scrollable region the app can wheel, drag, and keyboard-scroll.
/// `viewport` is the clipped area on screen, `max` the largest offset.
/// The scrollbar lane is `space::SCROLL_LANE` points and the thumb's
/// minimum height is 30 points (both before zoom), so the app can
/// rebuild the same `layout::Scroll` for thumb dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollView {
    pub viewport: Rect,
    pub max: f32,
    pub submenu: bool,
}

pub struct Glass<'a> {
    pub frost: Option<&'a mut Frost>,
}

/// The version shown in About.
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// Section label height plus the gap under it, in logical points.
const SECTION_H: f32 = 26.0;
/// Smallest scrollbar thumb, logical points.
const MIN_THUMB: f32 = 30.0;

fn card(draw: &mut Draw, glass: &mut Glass, rect: Rect, scale: f32) {
    let t = draw.theme;
    if let Some(frost) = glass.frost.as_deref_mut() {
        let _ = frost.frost(draw.painter.context(), rect, draw.z(18.0), scale);
    }
    draw.surface_scaled(
        rect,
        &Style::dialog(
            color(t.glass_strong),
            color(t.glass_border),
            color(t.glass_highlight),
            color(t.shadow),
        ),
    );
}

/// The shade over the window behind a dialog, fading in with it.
fn scrim(draw: &mut Draw, window: Rect, appear: f32) {
    let alpha = (112.0 * appear.clamp(0.0, 1.0)).round() as u8;
    let _ = draw.painter.fill(
        window,
        color(crate::model::theme::Rgb {
            r: 0,
            g: 0,
            b: 0,
            a: alpha,
        }),
    );
}

/// One dialog control from the last frame: its full rect, the
/// viewport it was drawn in, and what it does. The full rect is kept
/// unclipped so keyboard-focus reveal can tell a scrolled-out
/// control from a visible one (a clipped rect always looks visible,
/// so reveal never scrolled); clicks test the visible part only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DlgHit {
    pub rect: Rect,
    pub clip: Rect,
    pub act: DlgAct,
}

impl DlgHit {
    /// The part of the control on screen.
    pub fn visible(&self) -> Rect {
        self.rect.intersect(self.clip)
    }

    /// Whether a click at `point` lands on the visible part.
    pub fn contains_visible(&self, point: Point) -> bool {
        self.visible().contains(point)
    }
}

/// Record a control with the viewport it was drawn in. A control
/// scrolled fully out of view keeps its slot (keyboard focus order
/// stays stable) with an empty visible part nothing can click.
fn push(acts: &mut Vec<DlgHit>, rect: Rect, act: DlgAct, clip: Rect) {
    acts.push(DlgHit { rect, clip, act });
}

/// The scrollbar for a scroll region: a faint lane and a pill thumb,
/// drawn after the content so it sits on top of the clip edge.
fn scrollbar(draw: &mut Draw, scroll: &Scroll) {
    if !scroll.scrolls() {
        return;
    }
    let lane = draw.z(space::SCROLL_LANE);
    let thumb = scroll.thumb(lane, draw.z(MIN_THUMB));
    draw.scrollbar(scroll.viewport, thumb);
}

fn view_of(scroll: &Scroll, submenu: bool) -> ScrollView {
    ScrollView {
        viewport: scroll.viewport,
        max: scroll.max_offset(),
        submenu,
    }
}

/// Height wrapped 11-point text needs at `width`.
fn para_h(draw: &mut Draw, text: &str, width: f32) -> f32 {
    draw.measure_paragraph(text, draw.font(11.0), width)
}

/// Header geometry: (title rect, subtitle rect, close rect). The
/// title rect is as tall as the close button, so the title and the
/// close icon share one middle; the subtitle sits under that line,
/// ending at the header band's bottom when the band is 48 tall.
fn header_geometry(band: Rect, zoom: f32, subtitle: bool) -> (Rect, Rect, Rect) {
    let z = |v: f32| v * zoom;
    let text_w = (band.width - z(44.0)).max(0.0);
    // With no subtitle the title and close centre in the band
    // instead of sitting 2 points high in a 36-point band.
    let top = if subtitle {
        band.top()
    } else {
        band.top() + (band.height - z(32.0)).max(0.0) / 2.0
    };
    (
        Rect::new(band.left(), top, text_w, z(32.0)),
        Rect::new(band.left(), band.top() + z(30.0), text_w, z(18.0)),
        Rect::new(band.right() - z(32.0), top, z(32.0), z(32.0)),
    )
}

/// Palette-cell geometry: (colour bar, name rect, check rect). The
/// bar and the name share a left edge; the name and the check share
/// a middle; pads match (10) on both sides.
fn palette_geometry(cell: Rect, zoom: f32) -> (Rect, Rect, Rect) {
    let z = |v: f32| v * zoom;
    (
        Rect::new(
            cell.left() + z(10.0),
            cell.top() + z(8.0),
            (cell.width - z(20.0)).max(0.0),
            z(14.0),
        ),
        Rect::new(
            cell.left() + z(10.0),
            cell.top() + z(26.0),
            (cell.width - z(36.0)).max(0.0),
            z(18.0),
        ),
        Rect::new(
            cell.right() - z(24.0),
            cell.top() + z(28.0),
            z(14.0),
            z(14.0),
        ),
    )
}

/// Pinned dialog header: title, optional subtitle, close button.
fn header(
    draw: &mut Draw,
    band: Rect,
    card_rect: Rect,
    title: &str,
    subtitle: Option<&str>,
    acts: &mut Vec<DlgHit>,
) {
    let t = draw.theme;
    let (title_rect, subtitle_rect, close) = header_geometry(band, draw.zoom, subtitle.is_some());
    draw.label(
        title_rect,
        title,
        draw.font_weight(16.0, Weight::Bold),
        t.text,
    );
    if let Some(subtitle) = subtitle {
        draw.label(subtitle_rect, subtitle, draw.font(12.0), t.muted);
    }
    draw.icon_button(close, Icon::X, false, true);
    push(acts, close, DlgAct::Close, card_rect);
}

/// A section label at content position (`x`, `y`); the caller advances
/// by `SECTION_H` points.
fn section(draw: &mut Draw, x: f32, y: f32, width: f32, title: &str) {
    draw.label(
        Rect::new(x, y, width, draw.z(18.0)),
        title,
        draw.font_weight(11.0, Weight::Semibold),
        draw.theme.muted,
    );
}

/// A selectable button with a clear chosen state: accent fill when
/// chosen, glass with a hover lift otherwise. Icon and label are
/// centred as one group, so they can never collide.
fn choice_button(
    draw: &mut Draw,
    rect: Rect,
    clip: Rect,
    label: &str,
    font: Font,
    icon: Option<Icon>,
    active: bool,
    act: DlgAct,
    acts: &mut Vec<DlgHit>,
) {
    let visible = rect.intersect(clip);
    let h = draw.hover("choice", visible, !visible.is_empty());
    let p = draw.press("choice-press", visible, !visible.is_empty());
    let on = draw.spring(
        crate::app::motion::key("choice-on", rect),
        if active { 1.0 } else { 0.0 },
        crate::app::motion::half::SLIDE,
    );
    let fg = draw.choice_surface(rect, on, h, p);
    let text_w = draw.measure(label, font);
    // Icon and label move together under a press, as a text
    // button's label does.
    let pressed = rect.offset(0.0, p * draw.z(0.5));
    if let Some(icon) = icon {
        let (icon_rect, label_rect) = icon_label_group(pressed, draw.z(16.0), draw.z(8.0), text_w);
        draw.icon(icon, icon_rect, fg);
        draw.label(label_rect, label, font, fg);
    } else {
        let w = text_w.min(rect.width);
        draw.label(centred_in(pressed, w, rect.height), label, font, fg);
    }
    push(acts, rect, act, clip);
}

/// A labelled slider: name and value on one line (the value is measured
/// first, so the name can never run under it), the track under it with
/// the thumb travelling inside the track, and the end labels aligned
/// to the track ends. The hit rect is a full 32-point target, taller
/// than the painted track. Returns the height used, in points.
fn slider_row(
    draw: &mut Draw,
    x: f32,
    y: f32,
    width: f32,
    clip: Rect,
    label: &str,
    value_text: &str,
    slider: Slider,
    value: f32,
    ends: (&str, &str),
    act: DlgAct,
    acts: &mut Vec<DlgHit>,
) -> f32 {
    let t = draw.theme;
    let value_w = draw.measure(value_text, draw.mono(11.0));
    let lo_w = draw.measure(ends.0, draw.font(10.0));
    let hi_w = draw.measure(ends.1, draw.font(10.0));
    // One geometry for labels, track and hit rect (layout core), so
    // the keyboard ring around the track can never reach the labels.
    let geometry = slider_row_geometry(x, y, width, value_w, lo_w, hi_w, draw.zoom);
    draw.label(geometry.label, label, draw.font(12.0), t.text);
    draw.label(geometry.value, value_text, draw.mono(11.0), t.muted);
    let track = geometry.track;
    let slider = Slider { track, ..slider };
    let bar = Rect::new(
        track.left(),
        track.top() + (track.height - draw.z(6.0)) / 2.0,
        track.width,
        draw.z(6.0),
    );
    let _ = draw
        .painter
        .fill_rounded(bar, draw.z(3.0), color(t.text.fade(0.14)));
    let filled = slider.filled_rect(bar, value);
    let _ = draw
        .painter
        .fill_gradient_135(filled, draw.z(3.0), color(t.accent), color(t.accent2));
    let thumb = slider.thumb_rect(value);
    let hit = geometry.hit;
    let visible = hit.intersect(clip);
    let h = draw.hover("slider", visible, !visible.is_empty());
    let grab = draw.press("slider-grab", visible, !visible.is_empty());
    if h > 0.01 {
        // A soft halo grows round the knob under the pointer.
        let halo = thumb.inflate(draw.z(3.0 + 3.0 * grab));
        let _ =
            draw.painter
                .fill_rounded(halo, halo.height / 2.0, color(dim(t.accent.fade(0.18), h)));
    }
    let _ = draw.painter.fill_rounded(
        thumb.offset(0.0, draw.z(1.0)),
        thumb.height / 2.0,
        color(crate::model::theme::BLACK.fade(0.22)),
    );
    let _ = draw
        .painter
        .fill_rounded(thumb, thumb.height / 2.0, color(t.accent));
    let (ring, ring_radius) = inner_stroke(thumb, thumb.height / 2.0, draw.z(2.0));
    let _ =
        draw.painter
            .stroke_rounded(ring, ring_radius, draw.z(2.0), color(t.on_accent.fade(0.9)));
    // End labels sit under the track ends, clear of the ring.
    draw.label(geometry.low, ends.0, draw.font(10.0), t.faint);
    draw.label(geometry.high, ends.1, draw.font(10.0), t.faint);
    push(acts, hit, act, clip);
    geometry.height
}

/// Build the `Slider` for a row starting at (`x`, `y`): label line,
/// then the track. The track's left and width match the hit rect's, so
/// the app can rebuild the same slider from the recorded hit rect.
fn slider_at(draw: &Draw, x: f32, y: f32, width: f32, min: f32, max: f32) -> Slider {
    Slider {
        track: Rect::new(x, y + draw.z(26.0), width, draw.z(18.0)),
        thumb_d: draw.z(18.0),
        min,
        max,
        step: 1.0,
    }
}

/// An on/off setting row with a plain-words description. The whole row
/// is the target; hover lifts it, the box shows the state.
fn check_row(
    draw: &mut Draw,
    x: f32,
    y: f32,
    width: f32,
    clip: Rect,
    label: &str,
    desc: &str,
    checked: bool,
    act: DlgAct,
    acts: &mut Vec<DlgHit>,
) -> f32 {
    let t = draw.theme;
    let row = Rect::new(x, y, width, draw.z(52.0));
    let visible = row.intersect(clip);
    let h = draw.hover("check-row", visible, !visible.is_empty());
    let fill = blend(t.raised, t.raised.mix(t.accent, 0.08), h);
    draw.surface_scaled(
        row,
        &Style::setting_row(
            color(fill),
            color(blend(
                t.border_strong,
                t.border_strong.mix(t.accent, 0.4),
                h,
            )),
            color(t.glass_highlight),
        ),
    );
    let (label_rect, desc_rect, track) = check_row_geometry(row, draw.zoom);
    draw.label(label_rect, label, draw.font(12.0), t.text);
    draw.label(desc_rect, desc, draw.font(11.0), t.muted);
    // A switch rather than a box: the knob slides and the track fills
    // with the accent as it turns on.
    let on = draw.spring(
        crate::app::motion::key_of("switch", label),
        if checked { 1.0 } else { 0.0 },
        crate::app::motion::half::SLIDE,
    );
    let track_fill = blend(t.text.fade(0.16), t.accent, on);
    let _ = draw
        .painter
        .fill_rounded(track, track.height / 2.0, color(track_fill));
    let (track_border, track_radius) = inner_stroke(track, track.height / 2.0, 1.0);
    let _ = draw.painter.stroke_rounded(
        track_border,
        track_radius,
        1.0,
        color(blend(t.text.fade(0.22), t.accent.fade(0.0), on)),
    );
    let knob_d = draw.z(16.0);
    let travel = track.width - knob_d - draw.z(6.0);
    let knob = Rect::new(
        track.left() + draw.z(3.0) + travel * on,
        track.top() + (track.height - knob_d) / 2.0,
        knob_d,
        knob_d,
    );
    let _ = draw.painter.fill_rounded(
        knob.offset(0.0, draw.z(1.0)),
        knob_d / 2.0,
        color(crate::model::theme::BLACK.fade(0.18)),
    );
    let _ = draw.painter.fill_rounded(
        knob,
        knob_d / 2.0,
        color(blend(crate::model::theme::WHITE, t.on_accent, on)),
    );
    push(acts, row, act, clip);
    draw.z(52.0)
}

/// A text field: recessed fill, quiet border, optional leading icon,
/// placeholder when empty. The caller records the `Field` act.
fn text_field(
    draw: &mut Draw,
    rect: Rect,
    text: &str,
    edit: crate::ui::core::FieldEdit,
    placeholder: &str,
    icon: Option<Icon>,
) {
    let t = draw.theme;
    let _ = draw
        .painter
        .fill_rounded(rect, draw.z(12.0), color(t.bg.fade(0.4)));
    // A quiet border, not an outline: the caret says where typing
    // goes, as in a standard text field.
    let (ring_rect, ring_radius) = inner_stroke(rect, draw.z(12.0), 1.0);
    let _ = draw.painter.stroke_rounded(
        ring_rect,
        ring_radius,
        1.0,
        color(blend(t.border_strong, t.ring, 0.55)),
    );
    let mut x = rect.left() + draw.z(12.0);
    if let Some(icon) = icon {
        draw.icon(
            icon,
            centred_in(
                Rect::new(x, rect.top(), draw.z(16.0), rect.height),
                draw.z(16.0),
                draw.z(16.0),
            ),
            t.accent_text,
        );
        x += draw.z(26.0);
    }
    // The field always has the keyboard while its dialog is open,
    // so it always shows its caret and selection, like every field.
    field_text(
        draw,
        Rect::new(
            x,
            rect.top(),
            (rect.right() - x - draw.z(12.0)).max(0.0),
            rect.height,
        ),
        text,
        edit,
        placeholder,
        draw.font(12.0),
        true,
        draw.caret_on,
        None,
    );
}

/// The exact control a keyboard focus ring hugs, and its corner
/// radius in logical points. Never the row around it: a slider rings
/// its track (not the label/value/end labels), a check row rings its
/// switch (not its text), a versions row rings its Restore button.
/// Text fields and quick-switcher rows get no ring: the caret and
/// the active-row fill already say where you are.
fn focus_control(hit: &DlgHit, zoom: f32) -> Option<(Rect, f32)> {
    let control = match hit.act {
        DlgAct::Field | DlgAct::QuickPick(_) => return None,
        DlgAct::SliderZoom | DlgAct::SliderGlass | DlgAct::SliderSize => {
            (slider_track_from_hit(hit.rect, zoom), 9.0)
        }
        DlgAct::Toggle(_) => (check_row_geometry(hit.rect, zoom).2, 11.0),
        DlgAct::Palette(_) | DlgAct::Preset(_) => (hit.rect, 14.0),
        DlgAct::Mode(_) => (hit.rect, 9.0),
        DlgAct::Close => (hit.rect, 9.0),
        _ => (hit.rect, 10.0),
    };
    Some(control)
}

/// Draw the open dialog. Returns its scrollable body, if it has one, so
/// the app can route the wheel and thumb drags to it. `focus` is the
/// keyboard-focused index into `acts` when focus is visible (the
/// caller applies focus-visible: mouse use passes `None`); the ring
/// hugs that control only, clipped to where it was drawn.
pub fn draw_dialog(
    draw: &mut Draw,
    state: &State,
    notes_folder: &std::path::Path,
    window: Rect,
    glass: &mut Glass,
    hits: &mut Vec<(Rect, Hit)>,
    acts: &mut Vec<DlgHit>,
    focus: Option<usize>,
    appear: f32,
) -> Option<ScrollView> {
    let _ = hits;
    let dialog = state.dialog.as_ref()?;
    scrim(draw, window, appear);
    // The card fades in while it grows from 96% and settles 12 points up.
    // Hover and hits follow the same map: the mouse is read in the
    // unscaled coordinates being painted, and the recorded rects are
    // scaled back onto the paint, so a click mid-animation lands on
    // the control under the pointer, not beside it.
    let animating = appear < 0.999;
    let centre = window.centre();
    let scale = 0.96 + 0.04 * appear;
    let dy = (1.0 - appear) * draw.z(12.0);
    let mouse = draw.mouse;
    let acts_before = acts.len();
    let previous = if animating {
        draw.painter.push_opacity(appear);
        draw.mouse = mouse.unscaled_about(centre, scale, dy);
        Some(draw.painter.push_zoom(centre, scale, dy))
    } else {
        None
    };
    let view = match dialog {
        Dialog::Preferences { page } => preferences(draw, state, window, glass, acts, *page),
        Dialog::About => about(draw, state, notes_folder, window, glass, acts),
        Dialog::Shortcuts => shortcuts(draw, state, window, glass, acts),
        Dialog::QuickSwitcher { query, active } => {
            quick(draw, state, window, glass, acts, query, *active)
        }
        Dialog::Confirm(confirm) => confirm_dialog(draw, state, window, glass, acts, confirm),
        Dialog::Notice { title, message } => {
            notice(draw, state, window, glass, acts, title, message)
        }
        Dialog::Versions { .. } => versions(draw, state, window, glass, acts),
        Dialog::FolderForm { error } => {
            folder_form(draw, state, window, glass, acts, error.as_deref())
        }
    };
    if let Some(index) = focus
        && let Some(hit) = acts.get(index)
        && let Some((control, radius)) = focus_control(hit, draw.zoom)
        && !control.intersect(hit.clip).is_empty()
    {
        // Clipped to the control's viewport, so a half-scrolled
        // control's ring never paints over the header or footer.
        // Three points of slack so the ring's own edge is not cut
        // where the control sits flush with the viewport edge.
        draw.painter.clip(hit.clip.inflate(draw.z(3.0)));
        let _ = draw.painter.stroke_rounded(
            focus_ring(control, draw.zoom),
            draw.z(radius + 2.0),
            draw.z(2.0),
            color(draw.theme.ring),
        );
        draw.painter.unclip();
    }
    if let Some(previous) = previous {
        draw.painter.set_transform(&previous);
        draw.painter.pop_layer();
        draw.mouse = mouse;
        for hit in &mut acts[acts_before..] {
            hit.rect = hit.rect.scaled_about(centre, scale, dy);
            hit.clip = hit.clip.scaled_about(centre, scale, dy);
        }
    }
    view.map(|mut view| {
        if animating {
            view.viewport = view.viewport.scaled_about(centre, scale, dy);
        }
        view
    })
}

/// The Preferences side-nav row step and height: four rows must
/// fit the body, so at a short window and zoom 150 the step
/// shrinks instead of painting the last rows over the footer.
fn preferences_nav(body_height: f32, zoom: f32) -> (f32, f32) {
    let step = (42.0 * zoom).min(body_height.max(0.0) / 4.0);
    (step, (step - 4.0 * zoom).max(0.0))
}

/// Preferences section-card padding and the title block inside a
/// card (18-point label plus the gap under it), logical points.
const CARD_PAD: f32 = 14.0;
const CARD_HEAD: f32 = 28.0;
/// Gap between section cards on a Preferences page.
const CARD_GAP: f32 = 16.0;

/// One Preferences section card: quiet raised surface, title inside
/// at the top. Content starts at `y + CARD_PAD + CARD_HEAD`.
fn pref_card(draw: &mut Draw, x: f32, y: f32, width: f32, height: f32, title: &str) {
    let t = draw.theme;
    let rect = Rect::new(x, y, width, height);
    draw.surface_scaled(
        rect,
        &Style::setting_row(
            color(t.raised.fade(0.55)),
            color(t.border_strong),
            color(t.glass_highlight),
        ),
    );
    draw.label(
        Rect::new(
            x + draw.z(CARD_PAD),
            y + draw.z(CARD_PAD),
            (width - draw.z(CARD_PAD * 2.0)).max(0.0),
            draw.z(18.0),
        ),
        title,
        draw.font_weight(11.0, Weight::Semibold),
        t.muted,
    );
}

/// A left-aligned action button for the Backup page grids: icon and
/// label share a left edge across the grid, unlike centred choice
/// buttons whose labels wander with their length.
fn action_button(
    draw: &mut Draw,
    rect: Rect,
    clip: Rect,
    label: &str,
    icon: Icon,
    act: DlgAct,
    acts: &mut Vec<DlgHit>,
) {
    let visible = rect.intersect(clip);
    let h = draw.hover("action", visible, !visible.is_empty());
    let p = draw.press("action-press", visible, !visible.is_empty());
    let fg = draw.choice_surface(rect, 0.0, h, p);
    let pressed = rect.offset(0.0, p * draw.z(0.5));
    let icon_rect = Rect::new(
        pressed.left() + draw.z(14.0),
        pressed.top() + (pressed.height - draw.z(16.0)) / 2.0,
        draw.z(16.0),
        draw.z(16.0),
    );
    draw.icon(icon, icon_rect, fg);
    draw.label(
        Rect::new(
            icon_rect.right() + draw.z(10.0),
            pressed.top(),
            (pressed.right() - icon_rect.right() - draw.z(24.0)).max(0.0),
            pressed.height,
        ),
        label,
        draw.font_weight(12.0, Weight::Semibold),
        fg,
    );
    push(acts, rect, act, clip);
}

/// One Preferences nav row: icon plus label, accent-tinted pill and
/// a left accent bar when chosen. `labelled` is false only in the
/// narrow top row when a cell cannot hold its word.
fn pref_nav_row(draw: &mut Draw, row: Rect, name: &str, icon: Icon, chosen: bool, labelled: bool) {
    let t = draw.theme;
    let h = draw.hover("pref-nav", row, true);
    let on = draw.spring(
        crate::app::motion::key_of("pref-nav-on", name),
        if chosen { 1.0 } else { 0.0 },
        crate::app::motion::half::SLIDE,
    );
    let fill = blend(t.raised.fade(0.6 * f64::from(h)), t.accent.fade(0.16), on);
    if fill.a > 0 {
        let _ = draw.painter.fill_rounded(row, draw.z(10.0), color(fill));
    }
    if on > 0.01 {
        let (ring_rect, ring_radius) = inner_stroke(row, draw.z(10.0), 1.0);
        let _ = draw.painter.stroke_rounded(
            ring_rect,
            ring_radius,
            1.0,
            color(t.accent.fade(0.45 * f64::from(on))),
        );
        let bar = Rect::new(
            row.left() + draw.z(4.0),
            row.top() + draw.z(9.0),
            draw.z(3.0),
            (row.height - draw.z(18.0)).max(0.0),
        );
        let _ = draw
            .painter
            .fill_rounded(bar, draw.z(1.5), color(t.ring.fade(f64::from(on))));
    }
    let fg = blend(t.text, t.accent_text, on);
    let icon_rect = if labelled {
        Rect::new(
            row.left() + draw.z(14.0),
            row.top() + (row.height - draw.z(16.0)) / 2.0,
            draw.z(16.0),
            draw.z(16.0),
        )
    } else {
        centred_in(row, draw.z(16.0), draw.z(16.0))
    };
    draw.icon(icon, icon_rect, fg);
    if labelled {
        draw.label(
            Rect::new(
                icon_rect.right() + draw.z(10.0),
                row.top(),
                (row.right() - icon_rect.right() - draw.z(20.0)).max(0.0),
                row.height,
            ),
            name,
            draw.font_weight(12.0, Weight::Semibold),
            fg,
        );
    }
}

fn preferences(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    page: usize,
) -> Option<ScrollView> {
    let t = draw.theme;
    let rect = layout::centred(window, draw.z(720.0), draw.z(600.0), draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    let bands = layout::bands(inner, draw.z(48.0), draw.z(38.0), draw.z(12.0));
    header(
        draw,
        bands.header,
        rect,
        "Preferences",
        Some("Color theme, mode, zoom, glass, editor, and backup"),
        acts,
    );
    // Category nav: a pinned rail beside the page, or a top row of
    // four when the window is too narrow for a rail plus content.
    let body = bands.body;
    let pages = [
        ("Appearance", Icon::Palette),
        ("Display", Icon::Eye),
        ("Editor", Icon::Type),
        ("Backup", Icon::HardDrive),
    ];
    let narrow = body.width < draw.z(540.0);
    let page_view = if narrow {
        let nav_h = draw.z(38.0).min(body.height.max(0.0));
        let cell_w = ((body.width - draw.z(24.0)) / 4.0).max(0.0);
        // Labels show only when the widest name fits its cell
        // (icon, gaps and pads take 50 points of it); a fixed
        // 96-point threshold clipped "Appearance".
        let widest = pages
            .iter()
            .map(|(name, _)| draw.measure(name, draw.font_weight(12.0, Weight::Semibold)))
            .fold(0.0f32, f32::max);
        let labelled = cell_w >= widest + draw.z(50.0);
        for (i, (name, icon)) in pages.iter().enumerate() {
            let row = Rect::new(
                body.left() + i as f32 * (cell_w + draw.z(8.0)),
                body.top(),
                cell_w,
                nav_h,
            );
            pref_nav_row(draw, row, name, *icon, i == page, labelled);
            push(acts, row, DlgAct::Page(i), rect);
        }
        Rect::new(
            body.left(),
            body.top() + nav_h + draw.z(12.0),
            body.width,
            (body.height - nav_h - draw.z(12.0)).max(0.0),
        )
    } else {
        let nav_w =
            layout::clamp(body.width * 0.24, draw.z(120.0), draw.z(156.0)).min(body.width.max(0.0));
        let (nav_step, nav_row_h) = preferences_nav(body.height, draw.zoom);
        let mut nav_y = body.top();
        for (i, (name, icon)) in pages.iter().enumerate() {
            let row = Rect::new(body.left(), nav_y, nav_w, nav_row_h);
            pref_nav_row(draw, row, name, *icon, i == page, true);
            push(acts, row, DlgAct::Page(i), rect);
            nav_y += nav_step;
        }
        Rect::new(
            body.left() + nav_w + draw.z(20.0),
            body.top(),
            (body.width - nav_w - draw.z(20.0)).max(0.0),
            body.height,
        )
    };
    // Two passes: full width first; if the page is taller than the
    // viewport, the scrollbar lane comes out of the content width.
    let lane = draw.z(space::SCROLL_LANE);
    let mut plan = pref_plan(draw, page, page_view.width, state);
    let mut content_w = page_view.width;
    if plan.total > page_view.height {
        content_w = (page_view.width - lane).max(0.0);
        plan = pref_plan(draw, page, content_w, state);
    }
    let scroll = Scroll::new(page_view, plan.total, state.dialog_scroll);
    draw.painter.clip(page_view);
    let origin_y = page_view.top() - scroll.offset;
    match page {
        0 => pref_appearance(draw, state, page_view, origin_y, content_w, &plan, acts),
        1 => pref_display(draw, state, page_view, origin_y, content_w, &plan, acts),
        2 => pref_editor(draw, state, page_view, origin_y, content_w, &plan, acts),
        _ => pref_backup(draw, state, page_view, origin_y, content_w, &plan, acts),
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    // Done pinned in the footer, clear of the scrolling page. The
    // hint says why there is no Save button: every change applies
    // and saves as it is made.
    draw.label(
        Rect::new(
            bands.footer.left(),
            bands.footer.top(),
            (bands.footer.width - draw.z(112.0)).max(0.0),
            bands.footer.height,
        ),
        "Changes apply and save right away.",
        draw.font(11.0),
        t.muted,
    );
    let done = Rect::new(
        bands.footer.right() - draw.z(96.0),
        bands.footer.top(),
        draw.z(96.0),
        bands.footer.height,
    );
    let _ = draw.button(done, "Done", ButtonKind::Accent, true);
    push(acts, done, DlgAct::Close, rect);
    Some(view_of(&scroll, false))
}

/// Measured heights for one Preferences page at a content width, so the
/// scroll offset is solved before anything is painted.
struct PrefPlan {
    total: f32,
    /// Paragraph heights the page needs, in draw order.
    paras: Vec<f32>,
    /// The palette/mode/font grid, where the page has one.
    grid: Option<layout::Grid>,
    grid2: Option<layout::Grid>,
}

const APPEARANCE_INTRO: &str = "Seventeen palettes. Pick one — it colors the whole app.";
const PRESETS_INTRO: &str = "One tap sets palette, mode, zoom, glass and editor together. Tweak anything after and the look is Custom.";
const ZOOM_NOTE: &str = "Bigger text and controls across the whole app.";
const GLASS_NOTE: &str =
    "How frosted the glass panels look. The preview updates live across the whole app.";
const BACKUP_TEXT: &str = "Folio keeps a copy of every note in one file, All Notes.txt, beside the program, and keeps the copy before it too. If notes ever go missing, they can be brought back from that file without overwriting anything that is still here.";

fn pref_plan(draw: &mut Draw, page: usize, width: f32, state: &State) -> PrefPlan {
    let zoom = draw.zoom;
    let z = |v: f32| v * zoom;
    // Content inside a card is narrower than the page by its pads.
    let inner = (width - z(CARD_PAD * 2.0)).max(0.0);
    let card = |content: f32| z(CARD_PAD + CARD_HEAD) + content + z(CARD_PAD);
    match page {
        0 => {
            let presets_intro = para_h(draw, PRESETS_INTRO, inner);
            let presets = layout::grid(inner, PRESETS.len(), z(148.0), z(68.0), z(8.0));
            let intro = para_h(draw, APPEARANCE_INTRO, inner);
            let grid = layout::grid(inner, PALETTES.len(), z(104.0), z(46.0), z(8.0));
            let total = card(presets_intro + z(12.0) + presets.content_h)
                + z(CARD_GAP)
                + card(intro + z(12.0) + grid.content_h)
                + z(CARD_GAP)
                + card(z(40.0));
            PrefPlan {
                total,
                paras: vec![presets_intro, intro],
                grid: Some(presets),
                grid2: Some(grid),
            }
        }
        1 => {
            let zoom_note = para_h(draw, ZOOM_NOTE, inner);
            let glass_note = para_h(draw, GLASS_NOTE, inner);
            let total =
                card(z(66.0) + z(8.0) + zoom_note + z(16.0) + z(66.0) + z(8.0) + glass_note)
                    + z(CARD_GAP)
                    + z(SECTION_H)
                    + z(52.0);
            PrefPlan {
                total,
                paras: vec![zoom_note, glass_note],
                grid: None,
                grid2: None,
            }
        }
        2 => {
            let fonts = layout::grid(inner, 3, z(96.0), z(44.0), z(8.0));
            let total = card(z(66.0))
                + z(CARD_GAP)
                + card(fonts.content_h + z(12.0) + z(56.0))
                + z(CARD_GAP)
                + z(SECTION_H)
                + z(52.0)
                + z(8.0)
                + z(52.0);
            PrefPlan {
                total,
                paras: Vec::new(),
                grid: Some(fonts),
                grid2: None,
            }
        }
        _ => {
            let text = para_h(draw, BACKUP_TEXT, inner);
            let actions = layout::grid(inner, 6, z(190.0), z(40.0), z(8.0));
            let settings = layout::grid(inner, 3, z(150.0), z(40.0), z(8.0));
            let total = card(text + z(14.0) + actions.content_h)
                + z(CARD_GAP)
                + card(settings.content_h)
                + z(CARD_GAP)
                + card(z(52.0) + z(12.0) + update_controls_height(draw, state, inner))
                + z(CARD_GAP)
                + z(44.0);
            PrefPlan {
                total,
                paras: vec![text],
                grid: Some(actions),
                grid2: Some(settings),
            }
        }
    }
}

fn pref_appearance(
    draw: &mut Draw,
    state: &State,
    view: Rect,
    y: f32,
    width: f32,
    plan: &PrefPlan,
    acts: &mut Vec<DlgHit>,
) {
    let t = draw.theme;
    let x = view.left();
    let inner_x = x + draw.z(CARD_PAD);
    let inner_w = (width - draw.z(CARD_PAD * 2.0)).max(0.0);
    // Presets first: compact cards, one tap for the whole look.
    // The card header says which preset is live, or Custom when the
    // current settings match none of them.
    let presets_grid = plan.grid.expect("presets grid");
    let presets_h = draw.z(CARD_PAD + CARD_HEAD)
        + plan.paras[0]
        + draw.z(12.0)
        + presets_grid.content_h
        + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, presets_h, "PRESETS");
    let active = active_preset(&state.settings);
    let status = match active {
        Some(preset) => preset.name,
        None => "Custom",
    };
    let status_font = draw.font_weight(11.0, Weight::Semibold);
    let status_w = draw.measure(status, status_font);
    draw.label(
        Rect::new(
            x + width - draw.z(CARD_PAD) - status_w,
            y + draw.z(CARD_PAD),
            status_w,
            draw.z(18.0),
        ),
        status,
        status_font,
        t.accent_text,
    );
    let mut py = y + draw.z(CARD_PAD + CARD_HEAD);
    draw.paragraph(
        Rect::new(inner_x, py, inner_w, plan.paras[0]),
        PRESETS_INTRO,
        draw.font(11.0),
        t.muted,
    );
    py += plan.paras[0] + draw.z(12.0);
    for (i, preset) in PRESETS.iter().enumerate() {
        let cell = presets_grid.cell(inner_x, py, i);
        let chosen = active.map(|p| p.id) == Some(preset.id);
        let visible = cell.intersect(view);
        let hover = draw.hover("preset", visible, !visible.is_empty());
        let on = draw.spring(
            crate::app::motion::key_of("preset-on", preset.id),
            if chosen { 1.0 } else { 0.0 },
            crate::app::motion::half::SLIDE,
        );
        let fill = blend(
            blend(t.glass_solid, t.glass_solid.mix(t.accent, 0.08), hover),
            t.raised,
            on,
        );
        draw.surface_scaled(
            cell,
            &Style::setting_row(
                color(fill),
                color(blend(t.border_strong, t.accent.fade(0.55), on)),
                color(t.glass_highlight),
            ),
        );
        // Preview swatch: the preset palette's own colours.
        let bar = Rect::new(
            cell.left() + draw.z(10.0),
            cell.top() + draw.z(8.0),
            (cell.width - draw.z(20.0)).max(0.0),
            draw.z(8.0),
        );
        let slot_w = bar.width / 6.0;
        for (j, slot) in palette(preset.palette).slots.iter().enumerate() {
            let seg = Rect::new(
                bar.left() + j as f32 * slot_w + draw.z(1.0),
                bar.top(),
                (slot_w - draw.z(2.0)).max(0.0),
                bar.height,
            );
            let _ = draw.painter.fill_rounded(seg, draw.z(3.0), color(*slot));
        }
        draw.label(
            Rect::new(
                cell.left() + draw.z(10.0),
                cell.top() + draw.z(20.0),
                (cell.width - draw.z(36.0)).max(0.0),
                draw.z(16.0),
            ),
            preset.name,
            draw.font_weight(12.0, Weight::Semibold),
            blend(t.text, t.accent_text, on),
        );
        if chosen {
            draw.icon(
                Icon::Check,
                Rect::new(
                    cell.right() - draw.z(26.0),
                    cell.top() + draw.z(20.0),
                    draw.z(16.0),
                    draw.z(16.0),
                ),
                t.accent_text,
            );
        }
        draw.paragraph(
            Rect::new(
                cell.left() + draw.z(10.0),
                cell.top() + draw.z(38.0),
                (cell.width - draw.z(20.0)).max(0.0),
                draw.z(28.0),
            ),
            preset.description,
            draw.font(10.0),
            t.muted,
        );
        push(acts, cell, DlgAct::Preset(i), view);
    }
    let y = y + presets_h + draw.z(CARD_GAP);
    let grid = plan.grid2.expect("appearance grid");
    let card_h = draw.z(CARD_PAD + CARD_HEAD)
        + plan.paras[1]
        + draw.z(12.0)
        + grid.content_h
        + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, card_h, "COLOR THEME");
    let mut cy = y + draw.z(CARD_PAD + CARD_HEAD);
    draw.paragraph(
        Rect::new(inner_x, cy, inner_w, plan.paras[1]),
        APPEARANCE_INTRO,
        draw.font(11.0),
        t.muted,
    );
    cy += plan.paras[1] + draw.z(12.0);
    for (i, palette) in PALETTES.iter().enumerate() {
        let cell = grid.cell(inner_x, cy, i);
        let chosen = state.settings.palette == palette.id;
        let visible = cell.intersect(view);
        let hover = draw.hover("palette", visible, !visible.is_empty());
        let on = draw.spring(
            crate::app::motion::key_of("palette-on", palette.id),
            if chosen { 1.0 } else { 0.0 },
            crate::app::motion::half::SLIDE,
        );
        let fill = blend(
            blend(t.glass_solid, t.glass_solid.mix(t.accent, 0.08), hover),
            t.raised,
            on,
        );
        draw.surface_scaled(
            cell,
            &Style::setting_row(
                color(fill),
                color(blend(t.border_strong, t.accent.fade(0.55), on)),
                color(t.glass_highlight),
            ),
        );
        let (bar, name_rect, check_rect) = palette_geometry(cell, draw.zoom);
        let slot_w = bar.width / 6.0;
        for (j, slot) in palette.slots.iter().enumerate() {
            let seg = Rect::new(
                bar.left() + j as f32 * slot_w + draw.z(1.0),
                bar.top(),
                (slot_w - draw.z(2.0)).max(0.0),
                bar.height,
            );
            let _ = draw.painter.fill_rounded(seg, draw.z(4.0), color(*slot));
        }
        draw.label(name_rect, palette.name, draw.font(11.0), t.text);
        if chosen {
            draw.icon(Icon::Check, check_rect, t.accent_text);
        }
        push(acts, cell, DlgAct::Palette(palette.id), view);
    }
    // Mode as one segmented control in its own card: a track with
    // the chosen half filled, standard for a two-way choice.
    let y = y + card_h + draw.z(CARD_GAP);
    let mode_h = draw.z(CARD_PAD + CARD_HEAD + 40.0 + CARD_PAD);
    pref_card(draw, x, y, width, mode_h, "MODE");
    let track = Rect::new(
        inner_x,
        y + draw.z(CARD_PAD + CARD_HEAD),
        inner_w,
        draw.z(40.0),
    );
    let _ = draw
        .painter
        .fill_rounded(track, draw.z(12.0), color(t.text.fade(0.08)));
    let (track_ring, track_radius) = inner_stroke(track, draw.z(12.0), 1.0);
    let _ = draw
        .painter
        .stroke_rounded(track_ring, track_radius, 1.0, color(t.border_strong));
    let dark = state.settings.theme != "light";
    let half_w = ((track.width - draw.z(8.0)) / 2.0).max(0.0);
    for (i, (label, icon, is_dark)) in [
        ("Dark (Default)", Icon::Moon, true),
        ("Light", Icon::Sun, false),
    ]
    .into_iter()
    .enumerate()
    {
        let seg = Rect::new(
            track.left() + draw.z(4.0) + i as f32 * half_w,
            track.top() + draw.z(4.0),
            half_w,
            draw.z(32.0),
        );
        let chosen = dark == is_dark;
        let visible = seg.intersect(view);
        let h = draw.hover("mode-seg", visible, !visible.is_empty());
        let on = draw.spring(
            crate::app::motion::key_of("mode-on", label),
            if chosen { 1.0 } else { 0.0 },
            crate::app::motion::half::SLIDE,
        );
        let fill = blend(t.raised.fade(0.5 * f64::from(h)), t.accent, on);
        if fill.a > 0 {
            let _ = draw.painter.fill_rounded(seg, draw.z(9.0), color(fill));
        }
        let fg = blend(t.text, t.on_accent, on);
        let font = draw.font_weight(12.0, Weight::Semibold);
        let text_w = draw.measure(label, font);
        let (icon_rect, label_rect) = icon_label_group(seg, draw.z(16.0), draw.z(8.0), text_w);
        draw.icon(icon, icon_rect, fg);
        draw.label(label_rect, label, font, fg);
        push(acts, seg, DlgAct::Mode(is_dark), view);
    }
}

fn pref_display(
    draw: &mut Draw,
    state: &State,
    view: Rect,
    y: f32,
    width: f32,
    plan: &PrefPlan,
    acts: &mut Vec<DlgHit>,
) {
    let s = &state.settings;
    let x = view.left();
    let inner_x = x + draw.z(CARD_PAD);
    let inner_w = (width - draw.z(CARD_PAD * 2.0)).max(0.0);
    let card_h = draw.z(CARD_PAD + CARD_HEAD + 66.0 + 8.0)
        + plan.paras[0]
        + draw.z(16.0 + 66.0 + 8.0)
        + plan.paras[1]
        + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, card_h, "SIZE AND GLASS");
    let mut cy = y + draw.z(CARD_PAD + CARD_HEAD);
    cy += slider_row(
        draw,
        inner_x,
        cy,
        inner_w,
        view,
        "Interface Zoom",
        &format!("{}%", s.zoom),
        slider_at(draw, inner_x, cy, inner_w, 90.0, 150.0),
        s.zoom as f32,
        ("90% (Compact)", "150% (Comfortable)"),
        DlgAct::SliderZoom,
        acts,
    );
    cy += draw.z(8.0);
    draw.paragraph(
        Rect::new(inner_x, cy, inner_w, plan.paras[0]),
        ZOOM_NOTE,
        draw.font(11.0),
        draw.theme.muted,
    );
    cy += plan.paras[0] + draw.z(16.0);
    let word = match s.glassiness {
        0..=20 => "Solid",
        21..=55 => "Soft frost",
        56..=85 => "Frosted",
        _ => "Full frost",
    };
    cy += slider_row(
        draw,
        inner_x,
        cy,
        inner_w,
        view,
        "Glassiness",
        &format!("{}% · {}", s.glassiness, word),
        slider_at(draw, inner_x, cy, inner_w, 0.0, 100.0),
        s.glassiness as f32,
        ("0% (Solid)", "100% (Full frost)"),
        DlgAct::SliderGlass,
        acts,
    );
    cy += draw.z(8.0);
    draw.paragraph(
        Rect::new(inner_x, cy, inner_w, plan.paras[1]),
        GLASS_NOTE,
        draw.font(11.0),
        draw.theme.muted,
    );
    let y = y + card_h + draw.z(CARD_GAP);
    section(draw, x, y, width, "INTERFACE TEXT");
    check_row(
        draw,
        x,
        y + draw.z(SECTION_H),
        width,
        view,
        "Bold interface text",
        "Make menus and buttons bolder.",
        s.ui_bold,
        DlgAct::Toggle(ToggleKind::UiBold),
        acts,
    );
}

fn pref_editor(
    draw: &mut Draw,
    state: &State,
    view: Rect,
    y: f32,
    width: f32,
    plan: &PrefPlan,
    acts: &mut Vec<DlgHit>,
) {
    let s = &state.settings;
    let x = view.left();
    let inner_x = x + draw.z(CARD_PAD);
    let inner_w = (width - draw.z(CARD_PAD * 2.0)).max(0.0);
    let size_h = draw.z(CARD_PAD + CARD_HEAD + 66.0 + CARD_PAD);
    pref_card(draw, x, y, width, size_h, "TEXT SIZE");
    slider_row(
        draw,
        inner_x,
        y + draw.z(CARD_PAD + CARD_HEAD),
        inner_w,
        view,
        "Editor text size",
        &format!("{}px", s.editor_font_size),
        slider_at(
            draw,
            inner_x,
            y + draw.z(CARD_PAD + CARD_HEAD),
            inner_w,
            12.0,
            26.0,
        ),
        s.editor_font_size as f32,
        ("12px", "26px"),
        DlgAct::SliderSize,
        acts,
    );
    let y = y + size_h + draw.z(CARD_GAP);
    let fonts = plan.grid.expect("font grid");
    let font_h = draw.z(CARD_PAD + CARD_HEAD) + fonts.content_h + draw.z(12.0 + 56.0 + CARD_PAD);
    pref_card(draw, x, y, width, font_h, "FONT");
    let fy = y + draw.z(CARD_PAD + CARD_HEAD);
    for (i, (label, id, family)) in [
        ("System", "system", Family::Sans),
        ("Serif", "serif", Family::Serif),
        ("Monospace", "mono", Family::Mono),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = fonts.cell(inner_x, fy, i);
        choice_button(
            draw,
            cell,
            view,
            label,
            Font::new(family, draw.z(13.0)),
            None,
            s.editor_font_family == id,
            DlgAct::EditorFont(id),
            acts,
        );
    }
    // Live preview at the chosen font and size, inside the card.
    let preview = Rect::new(
        inner_x,
        fy + fonts.content_h + draw.z(12.0),
        inner_w,
        draw.z(56.0),
    );
    draw.surface_scaled(
        preview,
        &Style::setting_row(
            color(draw.theme.glass_solid),
            color(draw.theme.border_strong),
            color(draw.theme.glass_highlight),
        ),
    );
    let family = match s.editor_font_family.as_str() {
        "serif" => Family::Serif,
        "mono" => Family::Mono,
        _ => Family::Sans,
    };
    draw.label(
        Rect::new(
            preview.left() + draw.z(16.0),
            preview.top(),
            (preview.width - draw.z(32.0)).max(0.0),
            preview.height,
        ),
        "A quiet place for your notes.",
        Font::new(family, draw.z(s.editor_font_size as f32)),
        draw.theme.text,
    );
    let y = y + font_h + draw.z(CARD_GAP);
    section(draw, x, y, width, "HELPERS");
    let mut cy = y + draw.z(SECTION_H);
    cy += check_row(
        draw,
        x,
        cy,
        width,
        view,
        "Spell check",
        "Underline words that may be spelled wrong.",
        s.spell_check,
        DlgAct::Toggle(ToggleKind::SpellCheck),
        acts,
    );
    cy += draw.z(8.0);
    check_row(
        draw,
        x,
        cy,
        width,
        view,
        "Line numbers",
        "Show a number beside each line in the editor.",
        s.line_numbers,
        DlgAct::Toggle(ToggleKind::LineNumbers),
        acts,
    );
}

fn pref_backup(
    draw: &mut Draw,
    state: &State,
    view: Rect,
    y: f32,
    width: f32,
    plan: &PrefPlan,
    acts: &mut Vec<DlgHit>,
) {
    let x = view.left();
    let inner_x = x + draw.z(CARD_PAD);
    let inner_w = (width - draw.z(CARD_PAD * 2.0)).max(0.0);
    let actions = plan.grid.expect("backup actions grid");
    let card_h = draw.z(CARD_PAD + CARD_HEAD)
        + plan.paras[0]
        + draw.z(14.0)
        + actions.content_h
        + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, card_h, "BACKUP COPY");
    let mut cy = y + draw.z(CARD_PAD + CARD_HEAD);
    draw.paragraph(
        Rect::new(inner_x, cy, inner_w, plan.paras[0]),
        BACKUP_TEXT,
        draw.font(11.0),
        draw.theme.muted,
    );
    cy += plan.paras[0] + draw.z(14.0);
    let buttons = [
        (
            "Restore Missing from Backup",
            Icon::RotateCcw,
            DlgAct::BackupRestore,
        ),
        ("Save a backup copy", Icon::Copy, DlgAct::BackupCopy),
        ("Export notes as files", Icon::Download, DlgAct::ExportFiles),
        ("Export notes as HTML", Icon::Upload, DlgAct::ExportHtml),
        ("Import folder…", Icon::FolderInput, DlgAct::ImportFolder),
        ("Open data folder", Icon::FolderOpen, DlgAct::OpenDataFolder),
    ];
    for (i, (label, icon, act)) in buttons.into_iter().enumerate() {
        let cell = actions.cell(inner_x, cy, i);
        action_button(draw, cell, view, label, icon, act, acts);
    }
    let y = y + card_h + draw.z(CARD_GAP);
    let settings = plan.grid2.expect("settings grid");
    let settings_h = draw.z(CARD_PAD + CARD_HEAD) + settings.content_h + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, settings_h, "SETTINGS");
    let sy = y + draw.z(CARD_PAD + CARD_HEAD);
    let settings_buttons = [
        ("Export settings…", Icon::Upload, DlgAct::SettingsExport),
        ("Import settings…", Icon::Download, DlgAct::SettingsImport),
        ("Reset settings…", Icon::RotateCcw, DlgAct::SettingsReset),
    ];
    for (i, (label, icon, act)) in settings_buttons.into_iter().enumerate() {
        let cell = settings.cell(inner_x, sy, i);
        action_button(draw, cell, view, label, icon, act, acts);
    }
    let y = y + settings_h + draw.z(CARD_GAP);
    let updates_h = draw.z(CARD_PAD + CARD_HEAD)
        + draw.z(52.0)
        + draw.z(12.0)
        + update_controls_height(draw, state, inner_w)
        + draw.z(CARD_PAD);
    pref_card(draw, x, y, width, updates_h, "UPDATES");
    let uy = y + draw.z(CARD_PAD + CARD_HEAD);
    check_row(
        draw,
        inner_x,
        uy,
        inner_w,
        view,
        "Check for updates",
        "On start, ask GitHub for a newer Folio.",
        state.settings.update_check,
        DlgAct::Toggle(ToggleKind::UpdateCheck),
        acts,
    );
    update_controls(draw, state, inner_x, uy + draw.z(64.0), inner_w, view, acts);
    let y = y + updates_h + draw.z(CARD_GAP);
    action_button(
        draw,
        Rect::new(x, y, width, draw.z(44.0)),
        view,
        "Support: @AskKawaBot",
        Icon::Send,
        DlgAct::Support,
        acts,
    );
}

/// Whether the update block shows a separate View release
/// button beside the primary one.
fn update_has_view(state: &State) -> bool {
    use crate::model::update::UpdateStatus;
    state.update.release().is_some()
        && !matches!(&state.update, UpdateStatus::Available(r) if r.asset.is_none())
}

/// Height the update block needs at `width`, for the callers'
/// plans: one row wide, stacked when narrow.
fn update_controls_height(draw: &Draw, state: &State, width: f32) -> f32 {
    layout::update_controls(width, draw.zoom, update_has_view(state)).height
}

/// Update status line plus its buttons, shared by About and
/// Preferences: Check / Install / Cancel by state, View release
/// whenever a newer release is known. Returns the height used.
fn update_controls(
    draw: &mut Draw,
    state: &State,
    x: f32,
    y: f32,
    width: f32,
    clip: Rect,
    acts: &mut Vec<DlgHit>,
) -> f32 {
    use crate::model::update::UpdateStatus;
    let t = draw.theme;
    let (primary, act) = match &state.update {
        UpdateStatus::Checking => ("Checking…".to_string(), DlgAct::UpdateCheck),
        // No exe asset on the release: nothing to self-install,
        // so the button goes to the release page instead of
        // failing an install that cannot start.
        UpdateStatus::Available(r) if r.asset.is_none() => {
            ("View release".to_string(), DlgAct::UpdateViewRelease)
        }
        // Winget owns this copy: no in-app swap inside its folder.
        // The button explains the winget command instead.
        UpdateStatus::Available(_) if crate::model::update::winget_managed() => {
            ("Update with winget".to_string(), DlgAct::UpdateInstall)
        }
        UpdateStatus::Available(r) => (
            format!("Install Folio {}", r.version),
            DlgAct::UpdateInstall,
        ),
        UpdateStatus::Downloading { .. }
        | UpdateStatus::Verifying { .. }
        | UpdateStatus::Installing { .. } => ("Cancel".to_string(), DlgAct::UpdateCancel),
        _ => ("Check for updates".to_string(), DlgAct::UpdateCheck),
    };
    let geometry = layout::update_controls(width, draw.zoom, update_has_view(state));
    let at = |rect: Rect| rect.offset(x, y);
    let btn = at(geometry.primary);
    let _ = draw.button(
        btn,
        &primary,
        ButtonKind::Accent,
        !state.update.busy() || act == DlgAct::UpdateCancel,
    );
    push(acts, btn, act, clip);
    if let Some(view) = geometry.view {
        let view = at(view);
        let _ = draw.button(view, "View release", ButtonKind::Ghost, true);
        push(acts, view, DlgAct::UpdateViewRelease, clip);
    }
    // Centred on the buttons' middle by its optical centre, not
    // hung from a fixed offset that sat it high.
    draw.paragraph_mid(
        at(geometry.label),
        &state.update.label(),
        draw.font(12.0),
        t.text,
    );
    geometry.height
}

const ABOUT_INTRO: &str =
    "Fast, portable notes for Windows — plain .md files, Folio themes, frosted glass.";
const ABOUT_LINES: [(Icon, &str); 3] = [
    (
        Icon::HardDrive,
        "You own your notes: plain files in the Notes folder beside the program.",
    ),
    (
        Icon::Lock,
        "Private by default. No accounts; the only network use is the update check you can turn off.",
    ),
    (
        Icon::Zap,
        "Instant typing, undo that lasts, and a backup copy of every note.",
    ),
];

/// Live library numbers for About, from the pools already loaded in
/// state. Summing `size_bytes` is arithmetic over memory, never a
/// disk scan, so it is safe on every frame the dialog is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LibraryStats {
    notes: usize,
    folders: usize,
    trash: usize,
    bytes: u64,
}

fn library_stats(state: &State) -> LibraryStats {
    let bytes = state
        .notes
        .iter()
        .chain(&state.archive)
        .chain(&state.trash)
        .map(|note| note.size_bytes)
        .sum();
    LibraryStats {
        notes: state.notes.len(),
        folders: state.folders.len(),
        trash: state.trash.len(),
        bytes,
    }
}

/// A byte count in plain units: `0 B`, `812 B`, `4.2 KB`, `18 MB`.
fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Shorten a path from the middle, keeping its start (the drive and
/// first folders) and its end (the folder itself): both ends are
/// what a person recognises. Character-based, so a multi-byte name
/// is never cut in half.
fn truncate_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep = max_chars - 1; // one char for the ellipsis
    let head = keep / 2;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// Stat cells across the library card: four in a row when they fit,
/// two by two when the card is narrow. Returns (columns, rows).
fn stat_grid(width: f32, zoom: f32) -> (usize, usize) {
    if width >= 340.0 * zoom {
        (4, 1)
    } else {
        (2, 2)
    }
}

fn about(
    draw: &mut Draw,
    state: &State,
    notes_folder: &std::path::Path,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
) -> Option<ScrollView> {
    let t = draw.theme;
    let stats = library_stats(state);
    let path_text = notes_folder.display().to_string();
    // Measure the whole body first, at the width the card will
    // have, so the card is exactly as tall as its content: no dead
    // gap under the last line, and scrolling only when the window
    // itself is too short for the content.
    let card_w = draw.z(480.0).min((window.width - draw.z(32.0)).max(0.0));
    let notes_text = state
        .update
        .release()
        .map(|r| crate::model::update::notes_plain(&r.notes))
        .filter(|n| !n.is_empty());
    let plan = |draw: &mut Draw, width: f32| {
        let text_w = (width - draw.z(72.0)).max(0.0);
        let notes_h = notes_text
            .as_deref()
            .map(|n| draw.measure_paragraph(n, draw.font(11.0), width) + draw.z(12.0))
            .unwrap_or(0.0);
        let intro_h = draw.measure_paragraph(ABOUT_INTRO, draw.font(12.0), text_w);
        let identity_h = (draw.z(24.0) + draw.z(20.0) + intro_h).max(draw.z(56.0));
        let (_, stat_rows) = stat_grid(width, draw.zoom);
        let stat_h = stat_rows as f32 * draw.z(56.0);
        let mut lines_h = 0.0;
        let mut line_hs = Vec::new();
        for (_, line) in ABOUT_LINES {
            let h = draw
                .measure_paragraph(line, draw.font(12.0), (width - draw.z(24.0)).max(0.0))
                .max(draw.z(18.0));
            line_hs.push(h);
            lines_h += h + draw.z(10.0);
        }
        let total = identity_h
            + draw.z(14.0)
            + draw.z(36.0) // Telegram / GitHub
            + draw.z(18.0)
            + draw.z(SECTION_H)
            + stat_h
            + draw.z(12.0)
            + draw.z(52.0) // notes folder row
            + draw.z(18.0)
            + draw.z(36.0) // quick actions
            + draw.z(18.0)
            + draw.z(SECTION_H) // updates
            + update_controls_height(draw, state, width)
            + notes_h
            + draw.z(18.0)
            + lines_h
            - draw.z(10.0);
        (total, identity_h, intro_h, stat_h, line_hs, notes_h)
    };
    let lane = draw.z(space::SCROLL_LANE);
    let body_w = (card_w - draw.z(48.0)).max(0.0);
    let mut width = body_w;
    let mut measured = plan(draw, width);
    // Header, footer, their gaps and the card inset around the body.
    let chrome = draw.z(48.0) + draw.z(36.0) + draw.z(12.0) + draw.z(12.0) + draw.z(38.0);
    let want_h = measured.0 + chrome;
    let card_h = want_h.min((window.height - draw.z(32.0)).max(0.0));
    if want_h > card_h {
        // The body will scroll: measure again without the lane.
        width = (body_w - lane).max(0.0);
        measured = plan(draw, width);
    }
    let (total, identity_h, intro_h, stat_h, line_hs, notes_h) = measured;
    let rect = layout::centred(window, card_w, card_h, draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    let bands = layout::bands(inner, draw.z(36.0), draw.z(38.0), draw.z(12.0));
    header(draw, bands.header, rect, "About Folio", None, acts);
    let body = bands.body;
    let scroll = Scroll::new(body, total, state.dialog_scroll);
    draw.painter.clip(body);
    let x = body.left();
    let mut y = body.top() - scroll.offset;
    // Identity: the real icon, the name with its version chip, who
    // made it, and one line saying what it is.
    let logo = draw.logo(Rect::new(x, y, draw.z(56.0), draw.z(56.0)));
    let tx = logo.right() + draw.z(16.0);
    let text_w = (width - draw.z(72.0)).max(0.0);
    let name_w = draw.measure("Folio", draw.font_weight(18.0, Weight::Bold));
    draw.label(
        Rect::new(tx, y, text_w, draw.z(24.0)),
        "Folio",
        draw.font_weight(18.0, Weight::Bold),
        t.text,
    );
    let chip_w = draw.measure(VERSION, draw.mono(11.0)) + draw.z(16.0);
    let chip = Rect::new(
        (tx + name_w + draw.z(10.0)).min(x + width - chip_w),
        y + draw.z(2.0),
        chip_w,
        draw.z(20.0),
    );
    draw.surface_scaled(chip, &Style::chip(color(t.glass), color(t.glass_border)));
    let version_w = draw.measure(VERSION, draw.mono(11.0));
    draw.label(
        centred_in(chip, version_w.min(chip.width), chip.height),
        VERSION,
        draw.mono(11.0),
        t.muted,
    );
    draw.label(
        Rect::new(tx, y + draw.z(24.0), text_w, draw.z(20.0)),
        "Made by iK4w4",
        draw.font(12.0),
        t.accent_text,
    );
    draw.paragraph(
        Rect::new(tx, y + draw.z(44.0), text_w, intro_h),
        ABOUT_INTRO,
        draw.font(12.0),
        t.muted,
    );
    y += identity_h + draw.z(14.0);
    // One support control, one source control. No duplicate in the
    // footer: support is this Telegram button, named with its bot.
    let half = (width - draw.z(10.0)) / 2.0;
    let font = draw.font_weight(12.0, Weight::Semibold);
    choice_button(
        draw,
        Rect::new(x, y, half, draw.z(36.0)),
        body,
        "Telegram · @AskKawaBot",
        font,
        Some(Icon::Send),
        false,
        DlgAct::Support,
        acts,
    );
    choice_button(
        draw,
        Rect::new(x + half + draw.z(10.0), y, half, draw.z(36.0)),
        body,
        "GitHub",
        font,
        None,
        false,
        DlgAct::Github,
        acts,
    );
    y += draw.z(36.0) + draw.z(18.0);
    // The library as it stands right now, from loaded state.
    section(draw, x, y, width, "YOUR LIBRARY");
    y += draw.z(SECTION_H);
    let stat_card = Rect::new(x, y, width, stat_h);
    draw.surface_scaled(
        stat_card,
        &Style::setting_row(
            color(t.raised),
            color(t.border_strong),
            color(t.glass_highlight),
        ),
    );
    let cells: [(String, &str); 4] = [
        (stats.notes.to_string(), "Notes"),
        (stats.folders.to_string(), "Folders"),
        (stats.trash.to_string(), "In Trash"),
        (format_bytes(stats.bytes), "On disk"),
    ];
    let (cols, _) = stat_grid(width, draw.zoom);
    let cell_w = width / cols as f32;
    for (i, (value, label)) in cells.iter().enumerate() {
        let cx = x + (i % cols) as f32 * cell_w;
        let cy = y + (i / cols) as f32 * draw.z(56.0);
        let value_w = draw.measure(value, draw.font_weight(16.0, Weight::Bold));
        draw.label(
            centred_in(
                Rect::new(cx, cy + draw.z(8.0), cell_w, draw.z(22.0)),
                value_w.min(cell_w),
                draw.z(22.0),
            ),
            value,
            draw.font_weight(16.0, Weight::Bold),
            t.text,
        );
        let label_w = draw.measure(label, draw.font(11.0));
        draw.label(
            centred_in(
                Rect::new(cx, cy + draw.z(32.0), cell_w, draw.z(16.0)),
                label_w.min(cell_w),
                draw.z(16.0),
            ),
            label,
            draw.font(11.0),
            t.muted,
        );
    }
    y += stat_h + draw.z(12.0);
    // Where the notes live, with the way to open that folder.
    let row = Rect::new(x, y, width, draw.z(52.0));
    draw.surface_scaled(
        row,
        &Style::setting_row(
            color(t.raised),
            color(t.border_strong),
            color(t.glass_highlight),
        ),
    );
    draw.icon(
        Icon::FolderOpen,
        Rect::new(
            x + draw.z(14.0),
            y + draw.z(18.0),
            draw.z(16.0),
            draw.z(16.0),
        ),
        t.accent_text,
    );
    let open_w = draw.z(76.0);
    let open = Rect::new(
        row.right() - draw.z(10.0) - open_w,
        y + draw.z(10.0),
        open_w,
        draw.z(32.0),
    );
    let path_x = x + draw.z(40.0);
    let path_w = (open.left() - draw.z(10.0) - path_x).max(0.0);
    draw.label(
        Rect::new(path_x, y + draw.z(8.0), path_w, draw.z(18.0)),
        "Notes folder",
        draw.font(12.0),
        t.text,
    );
    // Truncate from the middle until the measured path fits.
    let mut shown = path_text.clone();
    while draw.measure(&shown, draw.mono(11.0)) > path_w && shown.chars().count() > 9 {
        let next = shown.chars().count() - 4;
        shown = truncate_middle(&path_text, next);
    }
    draw.label(
        Rect::new(path_x, y + draw.z(27.0), path_w, draw.z(16.0)),
        &shown,
        draw.mono(11.0),
        t.muted,
    );
    let _ = draw.button(open, "Open", ButtonKind::Ghost, true);
    push(acts, open, DlgAct::OpenNotesFolder, body);
    y += draw.z(52.0) + draw.z(18.0);
    // Quick actions that actually go somewhere. Repair is per-note
    // (a name Windows cannot use), so it is not faked here.
    choice_button(
        draw,
        Rect::new(x, y, half, draw.z(36.0)),
        body,
        "Keyboard Shortcuts",
        font,
        Some(Icon::Keyboard),
        false,
        DlgAct::OpenShortcuts,
        acts,
    );
    choice_button(
        draw,
        Rect::new(x + half + draw.z(10.0), y, half, draw.z(36.0)),
        body,
        "Preferences",
        font,
        Some(Icon::Settings),
        false,
        DlgAct::OpenPreferences,
        acts,
    );
    y += draw.z(36.0) + draw.z(18.0);
    section(draw, x, y, width, "UPDATES");
    y += draw.z(SECTION_H);
    y += update_controls(draw, state, x, y, width, body, acts);
    if let Some(notes) = &notes_text {
        draw.paragraph(
            Rect::new(
                x,
                y + draw.z(12.0),
                width,
                (notes_h - draw.z(12.0)).max(0.0),
            ),
            notes,
            draw.font(11.0),
            t.muted,
        );
        y += notes_h;
    }
    y += draw.z(18.0);
    for ((icon, line), h) in ABOUT_LINES.into_iter().zip(line_hs) {
        draw.icon(
            icon,
            Rect::new(x, y + draw.z(1.0), draw.z(16.0), draw.z(16.0)),
            t.accent_text,
        );
        draw.paragraph(
            Rect::new(x + draw.z(24.0), y, (width - draw.z(24.0)).max(0.0), h),
            line,
            draw.font(12.0),
            t.text,
        );
        y += h + draw.z(10.0);
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    // Close only: support already has its one control above.
    let footer = bands.footer;
    let close_w = draw.z(96.0).min(footer.width.max(0.0));
    let close = Rect::new(
        footer.right() - close_w,
        footer.top(),
        close_w,
        footer.height,
    );
    let _ = draw.button(close, "Close", ButtonKind::Accent, true);
    push(acts, close, DlgAct::Close, rect);
    Some(view_of(&scroll, false))
}

fn shortcuts(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
) -> Option<ScrollView> {
    let t = draw.theme;
    let rect = layout::centred(window, draw.z(720.0), draw.z(560.0), draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    let bands = layout::bands(inner, draw.z(36.0), draw.z(38.0), draw.z(12.0));
    header(draw, bands.header, rect, "Keyboard Shortcuts", None, acts);
    let body = bands.body;
    // Groups in table order, each measured as header + rows.
    let mut groups: Vec<(&str, Vec<&Binding>)> = Vec::new();
    for binding in BINDINGS {
        match groups.last_mut() {
            Some((name, rows)) if *name == binding.group => rows.push(binding),
            _ => groups.push((binding.group, vec![binding])),
        }
    }
    let group_h = |draw: &Draw, rows: usize| draw.z(SECTION_H) + rows as f32 * draw.z(24.0);
    // Two columns when the body is wide enough for a readable column,
    // one scrolling column when narrow. Groups go to the shorter
    // column, so the columns end near level.
    let plan = |draw: &Draw, width: f32| {
        let two = width >= draw.z(544.0);
        let mut columns: Vec<Vec<usize>> = if two {
            vec![vec![], vec![]]
        } else {
            vec![vec![]]
        };
        let mut heights = vec![0.0f32; columns.len()];
        for (i, (_, rows)) in groups.iter().enumerate() {
            let col = if heights.len() == 2 && heights[1] < heights[0] {
                1
            } else {
                0
            };
            if !columns[col].is_empty() {
                heights[col] += draw.z(16.0);
            }
            heights[col] += group_h(draw, rows.len());
            columns[col].push(i);
        }
        let total = heights.into_iter().fold(0.0f32, f32::max);
        (total, columns)
    };
    let lane = draw.z(space::SCROLL_LANE);
    let mut width = body.width;
    let mut measured = plan(draw, width);
    if measured.0 > body.height {
        width = (body.width - lane).max(0.0);
        measured = plan(draw, width);
    }
    let (total, columns) = measured;
    let scroll = Scroll::new(body, total, state.dialog_scroll);
    let col_gap = draw.z(24.0);
    let col_w = if columns.len() == 2 {
        (width - col_gap) / 2.0
    } else {
        width
    };
    draw.painter.clip(body);
    for (col, group_ids) in columns.iter().enumerate() {
        let x = body.left() + col as f32 * (col_w + col_gap);
        let mut y = body.top() - scroll.offset;
        for &id in group_ids {
            let (name, rows) = &groups[id];
            section(draw, x, y, col_w, name);
            y += draw.z(SECTION_H);
            for binding in rows {
                let kw = draw.measure(binding.keys, draw.mono(10.0)) + draw.z(14.0);
                draw.label(
                    Rect::new(x, y, (col_w - kw - draw.z(12.0)).max(0.0), draw.z(20.0)),
                    binding.what,
                    draw.font(11.0),
                    t.text,
                );
                let chip = Rect::new(x + col_w - kw, y, kw, draw.z(20.0));
                draw.surface_scaled(chip, &Style::chip(color(t.glass), color(t.glass_border)));
                let keys_w = draw.measure(binding.keys, draw.mono(10.0));
                draw.label(
                    centred_in(chip, keys_w.min(chip.width), chip.height),
                    binding.keys,
                    draw.mono(10.0),
                    t.muted,
                );
                y += draw.z(24.0);
            }
            y += draw.z(16.0);
        }
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    let done = Rect::new(
        bands.footer.right() - draw.z(96.0),
        bands.footer.top(),
        draw.z(96.0),
        bands.footer.height,
    );
    let _ = draw.button(done, "Got it", ButtonKind::Accent, true);
    push(acts, done, DlgAct::Close, rect);
    Some(view_of(&scroll, false))
}

fn quick(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    query: &str,
    active: usize,
) -> Option<ScrollView> {
    let t = draw.theme;
    let command_mode = query.starts_with('>');
    let results = quick_rows(state, query);
    let active = active.min(results.len().saturating_sub(1));
    let margin = draw.z(16.0);
    let width = draw.z(512.0).min((window.width - 2.0 * margin).max(0.0));
    let row_h = draw.z(40.0);
    // Height solved from the rows shown (at most ten), capped so the
    // card always ends inside the window; extra rows scroll.
    let shown = results.len().clamp(1, 10) as f32;
    let pad = draw.z(16.0);
    let field_h = draw.z(28.0);
    let hint_h = draw.z(18.0);
    let want_h =
        pad + field_h + draw.z(12.0) + (shown * row_h - draw.z(4.0)) + draw.z(8.0) + hint_h + pad;
    let top = (window.top() + draw.z(64.0))
        .min((window.bottom() - margin - want_h).max(window.top() + margin));
    let height = want_h.min((window.bottom() - margin - top).max(0.0));
    let rect = Rect::new(
        window.left() + (window.width - width) / 2.0,
        top,
        width,
        height,
    );
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(pad);
    draw.icon(
        Icon::Search,
        Rect::new(
            inner.left(),
            inner.top() + draw.z(4.0),
            draw.z(20.0),
            draw.z(20.0),
        ),
        t.muted,
    );
    let field = Rect::new(
        inner.left() + draw.z(30.0),
        inner.top(),
        (inner.width - draw.z(30.0)).max(0.0),
        field_h,
    );
    // Same caret and selection as every field.
    field_text(
        draw,
        field,
        query,
        state.quick_edit,
        "Jump to a note, or type > for commands…",
        draw.font(16.0),
        true,
        draw.caret_on,
        None,
    );
    let divider_y = inner.top() + field_h + draw.z(6.0);
    let _ = draw.painter.fill(
        Rect::new(inner.left(), divider_y, inner.width, 1.0),
        color(t.border),
    );
    // The list viewport is whatever the capped card leaves between the
    // field and the hint; the active row is revealed inside it.
    let list = Rect::new(
        inner.left(),
        inner.top() + field_h + draw.z(12.0),
        inner.width,
        (inner.height - field_h - draw.z(12.0) - draw.z(8.0) - hint_h).max(0.0),
    );
    let content_h = if results.is_empty() {
        draw.z(24.0)
    } else {
        results.len() as f32 * row_h - draw.z(4.0)
    };
    let base = Scroll::new(list, content_h, 0.0);
    let offset = if results.is_empty() {
        0.0
    } else {
        base.reveal(active as f32 * row_h, draw.z(36.0))
    };
    let scroll = Scroll::new(list, content_h, offset);
    let lane = if scroll.scrolls() {
        draw.z(space::SCROLL_LANE)
    } else {
        0.0
    };
    draw.painter.clip(list);
    if results.is_empty() {
        draw.label(
            Rect::new(list.left(), list.top(), list.width, draw.z(24.0)),
            if command_mode {
                "No commands match."
            } else {
                "No notes match."
            },
            draw.font(12.0),
            t.muted,
        );
    }
    for (pos, &row_kind) in results.iter().enumerate() {
        let row = Rect::new(
            list.left(),
            list.top() + pos as f32 * row_h - scroll.offset,
            (list.width - lane).max(0.0),
            draw.z(36.0),
        );
        if row.bottom() < list.top() || row.top() > list.bottom() {
            push(acts, row, DlgAct::QuickPick(pos), list);
            continue;
        }
        if pos == active {
            // The active row is a selection: a soft fill, no outline.
            let _ = draw
                .painter
                .fill_rounded(row, draw.z(12.0), color(t.accent.fade(0.20)));
        } else if draw.hovered(row.intersect(list)) {
            let _ = draw
                .painter
                .fill_rounded(row, draw.z(12.0), color(t.raised.fade(0.6)));
        }
        match row_kind {
            QuickRow::Note(index) => {
                let note = &state.notes[index];
                draw.icon(
                    Icon::FileText,
                    Rect::new(
                        row.left() + draw.z(10.0),
                        row.top() + draw.z(10.0),
                        draw.z(16.0),
                        draw.z(16.0),
                    ),
                    t.muted,
                );
                let folder_w = if note.folder.is_empty() {
                    0.0
                } else {
                    draw.measure(&note.folder, draw.font(11.0)) + draw.z(24.0)
                };
                draw.label(
                    Rect::new(
                        row.left() + draw.z(36.0),
                        row.top(),
                        (row.width - draw.z(36.0) - folder_w).max(0.0),
                        row.height,
                    ),
                    &crate::app::actions::cached_title(state, note),
                    draw.font(12.0),
                    t.text,
                );
                if !note.folder.is_empty() {
                    let w = folder_w - draw.z(24.0);
                    draw.label(
                        Rect::new(row.right() - w - draw.z(12.0), row.top(), w, row.height),
                        &note.folder,
                        draw.font(11.0),
                        t.faint,
                    );
                }
            }
            QuickRow::Command(id) => {
                let spec = crate::ui::core::COMMANDS
                    .iter()
                    .find(|command| command.id == id);
                if let Some(spec) = spec {
                    draw.icon(
                        Icon::Zap,
                        Rect::new(
                            row.left() + draw.z(10.0),
                            row.top() + draw.z(10.0),
                            draw.z(16.0),
                            draw.z(16.0),
                        ),
                        t.accent_text,
                    );
                    let hint_w = if spec.hint.is_empty() {
                        0.0
                    } else {
                        draw.measure(spec.hint, draw.mono(10.0)) + draw.z(24.0)
                    };
                    draw.label(
                        Rect::new(
                            row.left() + draw.z(36.0),
                            row.top(),
                            (row.width - draw.z(36.0) - hint_w).max(0.0),
                            row.height,
                        ),
                        spec.label,
                        draw.font(12.0),
                        t.text,
                    );
                    if !spec.hint.is_empty() {
                        let w = hint_w - draw.z(24.0);
                        draw.label(
                            Rect::new(row.right() - w - draw.z(12.0), row.top(), w, row.height),
                            spec.hint,
                            draw.mono(10.0),
                            t.faint,
                        );
                    }
                }
            }
        }
        push(acts, row, DlgAct::QuickPick(pos), list);
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    // Hint pinned inside the card, under the list.
    let hint = Rect::new(inner.left(), inner.bottom() - hint_h, inner.width, hint_h);
    draw.label(
        hint,
        if command_mode {
            "↑↓ to choose · Enter to run · Esc to close"
        } else {
            "↑↓ to choose · Enter to open · > for commands"
        },
        draw.font(11.0),
        t.faint,
    );
    if results.len() > 10 && !command_mode {
        let count = format!("{} notes", results.len());
        let w = draw.measure(&count, draw.font(11.0));
        draw.label(
            Rect::new(hint.right() - w, hint.top(), w, hint_h),
            &count,
            draw.font(11.0),
            t.faint,
        );
    }
    // The switcher scrolls by its active row, not dialog_scroll.
    None
}

/// One row of the quick switcher: a note, or a command when the
/// query starts with `>` (the standard command-palette prefix).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickRow {
    Note(usize),
    Command(&'static str),
}

/// The rows for a query. Command mode lists commands with their
/// shortcuts; note mode ranks notes.
pub fn quick_rows(state: &State, query: &str) -> Vec<QuickRow> {
    if let Some(command_query) = query.strip_prefix('>') {
        return crate::ui::core::filter_commands(command_query.trim())
            .into_iter()
            .map(|command| QuickRow::Command(command.id))
            .collect();
    }
    quick_results(state, query)
        .into_iter()
        .map(QuickRow::Note)
        .collect()
}

/// Quick switcher ranking: fuzzy subsequence on the title or folder
/// words, newest first for an empty query. Cached per (query, notes
/// revision): ranking every note with a fresh title scan on every
/// frame taxed the switcher as the library grew.
pub fn quick_results(state: &State, query: &str) -> Vec<usize> {
    let revision = state.notes_revision;
    state
        .quick_cache
        .borrow_mut()
        .get(query, revision, || {
            let mut scored: Vec<(usize, f64)> = state
                .notes
                .iter()
                .enumerate()
                .filter_map(|(i, note)| {
                    if query.trim().is_empty() {
                        Some((i, note.modified.0 as f64))
                    } else {
                        let title = crate::app::actions::cached_title(state, note);
                        crate::model::search::fuzzy_score(&title, &note.folder, query)
                            .map(|score| (i, score))
                    }
                })
                .collect();
            scored.sort_by(|a, b| {
                b.1.partial_cmp(&a.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(state.notes[b.0].modified.cmp(&state.notes[a.0].modified))
            });
            scored.into_iter().map(|(i, _)| i).collect()
        })
        .to_vec()
}

/// Shared card for confirmations and notices: icon chip and title in
/// the header, the measured message (and optional field) in a body
/// that scrolls when the window is short, buttons pinned in the
/// footer so they can never overlap the field.
fn message_dialog(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    title: &str,
    message: &str,
    icon: Icon,
    danger: bool,
    input: Option<&str>,
    buttons: &[(&str, ButtonKind, DlgAct)],
) -> Option<ScrollView> {
    let t = draw.theme;
    let width = draw.z(400.0).min((window.width - draw.z(32.0)).max(0.0));
    let inner_w = (width - draw.z(48.0)).max(0.0);
    let title_h = draw
        .measure_paragraph(
            title,
            draw.font_weight(14.0, Weight::Bold),
            (inner_w - draw.z(54.0)).max(0.0),
        )
        .max(draw.z(24.0));
    let header_h = title_h.max(draw.z(40.0));
    let message_h = draw.measure_paragraph(message, draw.font(12.0), inner_w);
    let field_h = if input.is_some() { draw.z(50.0) } else { 0.0 };
    let body_h = message_h + field_h;
    let want_h = draw.z(24.0)
        + header_h
        + draw.z(12.0)
        + body_h
        + draw.z(16.0)
        + draw.z(38.0)
        + draw.z(24.0);
    let rect = layout::centred(window, width, want_h, draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    let bands = layout::bands(inner, header_h, draw.z(38.0), draw.z(12.0));
    let chip = Rect::new(
        bands.header.left(),
        bands.header.top(),
        draw.z(40.0),
        draw.z(40.0),
    );
    let (chip_fill, icon_color) = if danger {
        (t.danger.fade(0.15), t.danger)
    } else {
        (t.accent.fade(0.15), t.accent_text)
    };
    let _ = draw
        .painter
        .fill_rounded(chip, draw.z(12.0), color(chip_fill));
    draw.icon(
        icon,
        centred_in(chip, draw.z(18.0), draw.z(18.0)),
        icon_color,
    );
    draw.paragraph_mid(
        Rect::new(
            chip.right() + draw.z(14.0),
            bands.header.top(),
            (inner.width - draw.z(54.0)).max(0.0),
            header_h,
        ),
        title,
        draw.font_weight(14.0, Weight::Bold),
        t.text,
    );
    let body = bands.body;
    let lane = draw.z(space::SCROLL_LANE);
    let mut content_w = body.width;
    let mut content_h = body_h;
    if content_h > body.height {
        content_w = (body.width - lane).max(0.0);
        content_h = draw.measure_paragraph(message, draw.font(12.0), content_w) + field_h;
    }
    let scroll = Scroll::new(body, content_h, state.dialog_scroll);
    draw.painter.clip(body);
    let mut y = body.top() - scroll.offset;
    let shown_h = draw.measure_paragraph(message, draw.font(12.0), content_w);
    draw.paragraph(
        Rect::new(body.left(), y, content_w, shown_h),
        message,
        draw.font(12.0),
        t.muted,
    );
    y += shown_h;
    if let Some(input) = input {
        y += draw.z(12.0);
        let field = Rect::new(body.left(), y, content_w, draw.z(38.0));
        text_field(
            draw,
            field,
            input,
            state.confirm_edit,
            "Enter new folder name...",
            None,
        );
        push(acts, field, DlgAct::Field, body);
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    // Buttons pinned right in the footer, shrinking together when narrow.
    let footer = bands.footer;
    let count = buttons.len() as f32;
    let btn_w = draw
        .z(104.0)
        .min(((footer.width - draw.z(12.0) * (count - 1.0)) / count).max(0.0));
    let mut x = footer.right() - btn_w * count - draw.z(12.0) * (count - 1.0);
    for (label, kind, act) in buttons {
        let btn = Rect::new(x, footer.top(), btn_w, footer.height);
        let _ = draw.button(btn, label, *kind, true);
        push(acts, btn, *act, rect);
        x += btn_w + draw.z(12.0);
    }
    Some(view_of(&scroll, false))
}

fn confirm_dialog(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    confirm: &Confirm,
) -> Option<ScrollView> {
    let icon = if confirm.danger {
        Icon::Trash2
    } else if confirm.input.is_some() {
        Icon::Edit2
    } else {
        Icon::Info
    };
    message_dialog(
        draw,
        state,
        window,
        glass,
        acts,
        &confirm.title,
        &confirm.message,
        icon,
        confirm.danger,
        confirm.input.as_deref(),
        &[
            ("Cancel", ButtonKind::Ghost, DlgAct::Cancel),
            (
                confirm_button_label(&confirm.action),
                if confirm.danger {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Accent
                },
                DlgAct::Confirm,
            ),
        ],
    )
}

fn notice(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    title: &str,
    message: &str,
) -> Option<ScrollView> {
    message_dialog(
        draw,
        state,
        window,
        glass,
        acts,
        title,
        message,
        Icon::Info,
        false,
        None,
        &[("OK", ButtonKind::Accent, DlgAct::Close)],
    )
}

fn folder_form(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
    error: Option<&str>,
) -> Option<ScrollView> {
    let t = draw.theme;
    let width = draw.z(400.0).min((window.width - draw.z(32.0)).max(0.0));
    let inner_w = (width - draw.z(48.0)).max(0.0);
    let error_h = error.map_or(0.0, |e| draw.z(8.0) + para_h(draw, e, inner_w));
    let want_h = draw.z(24.0)
        + draw.z(36.0)
        + draw.z(12.0)
        + draw.z(38.0)
        + error_h
        + draw.z(16.0)
        + draw.z(38.0)
        + draw.z(24.0);
    let rect = layout::centred(window, width, want_h, draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    let bands = layout::bands(inner, draw.z(36.0), draw.z(38.0), draw.z(12.0));
    header(draw, bands.header, rect, "New folder", None, acts);
    let body = bands.body;
    let content_h = draw.z(38.0) + error_h;
    let scroll = Scroll::new(body, content_h, state.dialog_scroll);
    let lane = if scroll.scrolls() {
        draw.z(space::SCROLL_LANE)
    } else {
        0.0
    };
    let content_w = (body.width - lane).max(0.0);
    draw.painter.clip(body);
    let y = body.top() - scroll.offset;
    let field = Rect::new(body.left(), y, content_w, draw.z(38.0));
    text_field(
        draw,
        field,
        &state.folder_name.clone(),
        state.folder_edit,
        "Folder name... (Enter to save)",
        Some(Icon::FolderPlus),
    );
    push(acts, field, DlgAct::Field, body);
    if let Some(error) = error {
        let error_h = para_h(draw, error, content_w);
        draw.paragraph(
            Rect::new(
                body.left(),
                field.bottom() + draw.z(8.0),
                content_w,
                error_h,
            ),
            error,
            draw.font(11.0),
            t.danger,
        );
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    let footer = bands.footer;
    let btn_w = draw
        .z(104.0)
        .min(((footer.width - draw.z(12.0)) / 2.0).max(0.0));
    let cancel = Rect::new(
        footer.right() - btn_w * 2.0 - draw.z(12.0),
        footer.top(),
        btn_w,
        footer.height,
    );
    let _ = draw.button(cancel, "Cancel", ButtonKind::Ghost, true);
    push(acts, cancel, DlgAct::Cancel, rect);
    let go = Rect::new(footer.right() - btn_w, footer.top(), btn_w, footer.height);
    let _ = draw.button(
        go,
        "Create Folder",
        ButtonKind::Accent,
        !state.folder_name.trim().is_empty(),
    );
    push(acts, go, DlgAct::Confirm, rect);
    Some(view_of(&scroll, false))
}

fn versions(
    draw: &mut Draw,
    state: &State,
    window: Rect,
    glass: &mut Glass,
    acts: &mut Vec<DlgHit>,
) -> Option<ScrollView> {
    let t = draw.theme;
    let rect = layout::centred(window, draw.z(460.0), draw.z(480.0), draw.z(16.0));
    card(draw, glass, rect, 1.25);
    let inner = rect.inset(draw.z(24.0));
    // Footer note measured first; the footer grows to hold it whole.
    let note = "Restoring replaces the current text — you can undo it with Ctrl+Z.";
    let close_w = draw.z(84.0);
    let note_w = (inner.width - close_w - draw.z(12.0)).max(0.0);
    let note_h = para_h(draw, note, note_w);
    let footer_h = draw.z(38.0).max(note_h);
    let bands = layout::bands(inner, draw.z(36.0), footer_h, draw.z(12.0));
    header(draw, bands.header, rect, "Previous versions", None, acts);
    let body = bands.body;
    let list = &state.versions_list;
    let empty_text =
        "No previous versions yet. Folio keeps a snapshot each time a note is saved over.";
    let row_h = draw.z(44.0);
    let gap = draw.z(8.0);
    let plan = |draw: &mut Draw, width: f32| {
        if list.is_empty() {
            draw.measure_paragraph(empty_text, draw.font(12.0), width)
        } else {
            list.len() as f32 * row_h + (list.len() - 1) as f32 * gap
        }
    };
    let lane = draw.z(space::SCROLL_LANE);
    let mut width = body.width;
    let mut content_h = plan(draw, width);
    if content_h > body.height {
        width = (body.width - lane).max(0.0);
        content_h = plan(draw, width);
    }
    let scroll = Scroll::new(body, content_h, state.dialog_scroll);
    draw.painter.clip(body);
    let mut y = body.top() - scroll.offset;
    if list.is_empty() {
        draw.paragraph(
            Rect::new(body.left(), y, width, content_h),
            empty_text,
            draw.font(12.0),
            t.muted,
        );
    }
    for (i, (_, label, size)) in list.iter().enumerate() {
        let row = Rect::new(body.left(), y, width, row_h);
        if row.bottom() >= body.top() && row.top() <= body.bottom() {
            draw.surface_scaled(
                row,
                &Style::setting_row(
                    color(t.raised),
                    color(t.border_strong),
                    color(t.glass_highlight),
                ),
            );
            let size_w = draw.measure(size, draw.mono(10.0));
            let (label_rect, size_rect, btn) = versions_row_geometry(row, size_w, draw.zoom);
            draw.label(label_rect, label, draw.font(12.0), t.text);
            draw.label(size_rect, size, draw.mono(10.0), t.faint);
            let _ = draw.button(btn, "Restore", ButtonKind::Ghost, true);
        }
        let btn = versions_row_geometry(row, 0.0, draw.zoom).2;
        push(acts, btn, DlgAct::VersionRestore(i), body);
        y += row_h + gap;
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    let footer = bands.footer;
    draw.paragraph_mid(
        Rect::new(footer.left(), footer.top(), note_w, footer.height),
        note,
        draw.font(11.0),
        t.faint,
    );
    let close = Rect::new(
        footer.right() - close_w,
        footer.top() + (footer.height - draw.z(38.0)) / 2.0,
        close_w,
        draw.z(38.0),
    );
    let _ = draw.button(close, "Close", ButtonKind::Ghost, true);
    push(acts, close, DlgAct::Close, rect);
    Some(view_of(&scroll, false))
}

/// Desired menu height before the window caps it.
fn menu_height(draw: &Draw, menu: &Menu) -> f32 {
    // Rows are 32 tall on a 34 step: 6 points of pad above the
    // first row and below the last, not 6 and 8.
    menu.items.len() as f32 * draw.z(34.0) + draw.z(10.0)
}

/// Draw a popup menu and its submenu, placed inside the window. The
/// root flips above its anchor when it would overflow the bottom, the
/// submenu flips to the parent's left when it would overflow the
/// right, and a menu taller than the window caps its height and
/// scrolls with the active item revealed. Returns one scroll view per
/// menu drawn, root first, so the app can route wheel and thumb drags.
pub fn draw_menu(
    draw: &mut Draw,
    menu: &Menu,
    window: Rect,
    glass: &mut Glass,
    hits: &mut Vec<(Rect, Hit)>,
    appear: f32,
) -> Vec<ScrollView> {
    let anchor = Rect::new(menu.x, menu.y, menu.width, 0.0);
    let rect = layout::place_popup(
        window,
        anchor,
        menu.width,
        menu_height(draw, menu),
        draw.z(8.0),
    );
    // The menu unfolds from the edge nearest its anchor: it fades in and
    // grows from 97%, pinned at that edge. Hover and hits follow the
    // same map as the paint (see draw_dialog).
    let animating = appear < 0.999;
    let pin_y = if rect.top() >= anchor.top() {
        rect.top()
    } else {
        rect.bottom()
    };
    let pin = Point::new(rect.left() + rect.width / 2.0, pin_y);
    let scale = 0.97 + 0.03 * appear;
    let mouse = draw.mouse;
    let hits_before = hits.len();
    let previous = if animating {
        draw.painter.push_opacity(appear);
        draw.mouse = mouse.unscaled_about(pin, scale, 0.0);
        Some(draw.painter.push_zoom(pin, scale, 0.0))
    } else {
        None
    };
    let mut views = Vec::new();
    draw_menu_at(draw, menu, window, glass, hits, rect, false, &mut views);
    if let Some(previous) = previous {
        draw.painter.set_transform(&previous);
        draw.painter.pop_layer();
        draw.mouse = mouse;
        for (rect, _) in &mut hits[hits_before..] {
            *rect = rect.scaled_about(pin, scale, 0.0);
        }
        for view in &mut views {
            view.viewport = view.viewport.scaled_about(pin, scale, 0.0);
        }
    }
    views
}

fn draw_menu_at(
    draw: &mut Draw,
    menu: &Menu,
    window: Rect,
    glass: &mut Glass,
    hits: &mut Vec<(Rect, Hit)>,
    rect: Rect,
    is_submenu: bool,
    views: &mut Vec<ScrollView>,
) {
    let t = draw.theme;
    let row_h = draw.z(34.0);
    let pad = draw.z(6.0);
    if let Some(frost) = glass.frost.as_deref_mut() {
        let _ = frost.frost(draw.painter.context(), rect, draw.z(14.0), 1.5);
    }
    draw.surface_scaled(
        rect,
        &Style::menu(
            color(t.glass_strong),
            color(t.glass_border),
            color(t.glass_highlight),
            color(t.shadow),
        ),
    );
    // Items live in a clipped viewport inside the card; when they are
    // taller than it, the lane comes out of the row width and the
    // active item is revealed.
    let viewport = Rect::new(
        rect.left(),
        rect.top() + pad,
        rect.width,
        (rect.height - pad * 2.0).max(0.0),
    );
    let content_h = (menu.items.len() as f32 * row_h - draw.z(2.0)).max(0.0);
    let base = Scroll::new(viewport, content_h, menu.scroll);
    let offset = match menu.active {
        Some(active) if active < menu.items.len() => base.reveal(active as f32 * row_h, row_h),
        _ => base.offset,
    };
    let scroll = Scroll::new(viewport, content_h, offset);
    let lane = if scroll.scrolls() {
        draw.z(space::SCROLL_LANE)
    } else {
        0.0
    };
    let mut submenu_row: Option<Rect> = None;
    draw.painter.clip(viewport);
    for (i, item) in menu.items.iter().enumerate() {
        let row = Rect::new(
            rect.left() + pad,
            viewport.top() + i as f32 * row_h - scroll.offset,
            (rect.width - pad * 2.0 - lane).max(0.0),
            row_h - draw.z(2.0),
        );
        // Only a visible row can anchor the submenu; a scrolled-out
        // row would park it beside empty space.
        if item.action == MenuAction::Submenu
            && submenu_row.is_none()
            && !row.intersect(viewport).is_empty()
        {
            submenu_row = Some(row);
        }
        if item.label == "-" {
            if row.bottom() >= viewport.top() && row.top() <= viewport.bottom() {
                let _ = draw.painter.fill(
                    Rect::new(
                        row.left() + draw.z(6.0),
                        row.centre().y - 0.5,
                        (row.width - draw.z(12.0)).max(0.0),
                        1.0,
                    ),
                    color(t.border),
                );
            }
            // The separator still owns its row: clicking it does
            // nothing (menu_pick refuses "-"), instead of falling
            // through and closing the menu.
            let visible = row.intersect(viewport);
            if !visible.is_empty() {
                let hit = if is_submenu {
                    Hit::MenuSubItem(i)
                } else {
                    Hit::MenuItem(i)
                };
                hits.push((visible, hit));
            }
            continue;
        }
        let visible = row.intersect(viewport);
        if !visible.is_empty() {
            let keyboard = menu.active == Some(i) && !item.disabled;
            let h = draw.hover("menu-row", visible, !item.disabled);
            let lit = if keyboard { 1.0 } else { h };
            if lit > 0.01 {
                let fill = if item.danger {
                    t.danger.fade(0.12)
                } else {
                    t.accent.fade(0.14)
                };
                let _ = draw
                    .painter
                    .fill_rounded(row, draw.z(8.0), color(dim(fill, lit)));
            }
            let fg = if item.disabled {
                t.faint
            } else if item.danger {
                t.danger
            } else {
                t.text
            };
            if let Some(icon) = item.icon {
                draw.icon(
                    icon,
                    Rect::new(
                        row.left() + draw.z(10.0),
                        row.top() + draw.z(8.0),
                        draw.z(16.0),
                        draw.z(16.0),
                    ),
                    fg,
                );
            }
            // Right-hand marks, laid out from the right edge so the
            // label width is what remains: submenu arrow outermost,
            // then the check or the shortcut hint.
            let mut right = row.right() - draw.z(12.0);
            if item.action == MenuAction::Submenu {
                draw.label(
                    Rect::new(right - draw.z(12.0), row.top(), draw.z(12.0), row.height),
                    "›",
                    draw.font_weight(16.0, Weight::Semibold),
                    t.muted,
                );
                right -= draw.z(20.0);
            }
            if item.checked {
                draw.icon(
                    Icon::Check,
                    Rect::new(
                        right - draw.z(14.0),
                        row.top() + draw.z(9.0),
                        draw.z(14.0),
                        draw.z(14.0),
                    ),
                    t.accent_text,
                );
                right -= draw.z(22.0);
            } else if let Some(hint) = &item.hint {
                let w = draw.measure(hint, draw.mono(10.0));
                draw.label(
                    Rect::new(right - w, row.top(), w, row.height),
                    hint,
                    draw.mono(10.0),
                    t.faint,
                );
                right -= w + draw.z(8.0);
            }
            draw.label(
                Rect::new(
                    row.left() + draw.z(36.0),
                    row.top(),
                    (right - row.left() - draw.z(36.0)).max(0.0),
                    row.height,
                ),
                &item.label,
                draw.font(12.0),
                fg,
            );
        }
        if !visible.is_empty() {
            let hit = if is_submenu {
                Hit::MenuSubItem(i)
            } else {
                Hit::MenuItem(i)
            };
            hits.push((visible, hit));
        }
    }
    draw.painter.unclip();
    scrollbar(draw, &scroll);
    views.push(view_of(&scroll, is_submenu));
    // The submenu is drawn here, once, flipped to the parent's left
    // when the right side has no room.
    if let Some(submenu) = &menu.submenu {
        // Against the card's edges, at the row's height: the row is
        // inset by the padding and scrollbar lane, so placing
        // against the row overlapped the card.
        let parent = submenu_row.map_or(rect, |row| layout::submenu_parent(rect, row));
        let sub_rect = layout::place_submenu(
            window,
            parent,
            submenu.width,
            menu_height(draw, submenu),
            draw.z(8.0),
        );
        draw_menu_at(draw, submenu, window, glass, hits, sub_rect, true, views);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZOOMS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn a_scrolled_out_act_keeps_its_rect_but_not_its_clicks() {
        let clip = Rect::new(0.0, 100.0, 400.0, 200.0);
        // Fully below the viewport: reveal sees the real top, a
        // click there hits nothing.
        let below = DlgHit {
            rect: Rect::new(10.0, 500.0, 200.0, 40.0),
            clip,
            act: DlgAct::Close,
        };
        assert_eq!(below.rect.top(), 500.0);
        assert!(below.visible().is_empty());
        assert!(!below.contains_visible(Point::new(50.0, 520.0)));
        // Half-scrolled: only the visible half clicks.
        let half = DlgHit {
            rect: Rect::new(10.0, 280.0, 200.0, 40.0),
            clip,
            act: DlgAct::Close,
        };
        assert_eq!(half.visible().height, 20.0);
        assert!(half.contains_visible(Point::new(50.0, 290.0)));
        assert!(!half.contains_visible(Point::new(50.0, 310.0)));
    }

    #[test]
    fn header_title_and_close_share_a_middle() {
        for zoom in ZOOMS {
            let band = Rect::new(24.0, 24.0, 672.0 * zoom, 48.0 * zoom);
            let (title, subtitle, close) = header_geometry(band, zoom, true);
            assert!(near(title.centre().y, close.centre().y), "z{zoom}");
            assert!(near(title.left(), band.left()));
            assert!(near(close.right(), band.right()));
            // Subtitle ends at the band's bottom, clear of the close.
            assert!(near(subtitle.bottom(), band.bottom()), "z{zoom}");
            assert!(subtitle.right() < close.left());
            // No subtitle: title and close centre in the band.
            let band = Rect::new(24.0, 24.0, 432.0 * zoom, 36.0 * zoom);
            let (title, _, close) = header_geometry(band, zoom, false);
            assert!(near(title.centre().y, band.centre().y), "z{zoom}");
            assert!(near(close.centre().y, band.centre().y), "z{zoom}");
        }
    }

    #[test]
    fn check_row_text_block_and_switch_share_a_middle() {
        for zoom in ZOOMS {
            let row = Rect::new(0.0, 0.0, 460.0 * zoom, 52.0 * zoom);
            let (label, desc, track) = check_row_geometry(row, zoom);
            let block_centre = (label.top() + desc.bottom()) / 2.0;
            assert!(near(block_centre, row.centre().y), "z{zoom}");
            assert!(near(track.centre().y, row.centre().y), "z{zoom}");
            // Pads match; text never reaches the switch.
            assert!(near(label.left() - row.left(), row.right() - track.right()));
            assert!(label.right() < track.left());
            assert!(near(label.left(), desc.left()));
        }
    }

    #[test]
    fn palette_cell_bar_name_and_check_line_up() {
        for zoom in ZOOMS {
            let cell = Rect::new(10.0, 20.0, 140.0 * zoom, 48.0 * zoom);
            let (bar, name, check) = palette_geometry(cell, zoom);
            assert!(near(bar.left(), name.left()), "z{zoom}");
            assert!(near(name.centre().y, check.centre().y), "z{zoom}");
            assert!(near(bar.left() - cell.left(), cell.right() - bar.right()));
            assert!(near(
                name.left() - cell.left(),
                cell.right() - check.right()
            ));
            assert!(name.right() <= check.left());
        }
    }

    #[test]
    fn versions_row_pads_and_gaps_match() {
        for zoom in ZOOMS {
            let row = Rect::new(0.0, 0.0, 412.0 * zoom, 44.0 * zoom);
            let size_w = 42.0 * zoom;
            let (label, size, btn) = versions_row_geometry(row, size_w, zoom);
            assert!(near(label.left() - row.left(), row.right() - btn.right()));
            assert!(near(size.left() - label.right(), 12.0 * zoom), "z{zoom}");
            assert!(near(btn.left() - size.right(), 12.0 * zoom), "z{zoom}");
            assert!(near(btn.centre().y, row.centre().y));
            assert!(near(label.centre().y, size.centre().y));
        }
    }

    #[test]
    fn slider_track_thumb_and_ends_line_up() {
        for zoom in ZOOMS {
            // slider_at's track, rebuilt from the same numbers.
            let track = Rect::new(0.0, 26.0 * zoom, 460.0 * zoom, 18.0 * zoom);
            let slider = Slider {
                track,
                thumb_d: 18.0 * zoom,
                min: 90.0,
                max: 150.0,
                step: 1.0,
            };
            for value in [90.0, 120.0, 150.0] {
                let thumb = slider.thumb_rect(value);
                assert!(near(thumb.centre().y, track.centre().y), "z{zoom}");
                assert!(thumb.left() >= track.left() - 0.001);
                assert!(thumb.right() <= track.right() + 0.001);
            }
            // Label line, track and end labels stack with equal
            // 8-point gaps and end exactly at the row height (66).
            assert!(near(track.top() - 18.0 * zoom, 8.0 * zoom));
            assert!(near(52.0 * zoom - track.bottom(), 8.0 * zoom));
            assert!(near(52.0 * zoom + 14.0 * zoom, 66.0 * zoom));
        }
    }

    #[test]
    fn preferences_nav_fits_a_short_body_at_every_zoom() {
        for zoom in ZOOMS {
            // A tall body keeps the full step.
            let (step, row) = preferences_nav(600.0 * zoom, zoom);
            assert!(near(step, 42.0 * zoom), "z{zoom}");
            assert!(near(row, 38.0 * zoom), "z{zoom}");
            // The shortest window (440 points) at this zoom: the
            // four rows end inside the body, never over the footer.
            let body = 179.0 * zoom / 1.5;
            let (step, row) = preferences_nav(body, zoom);
            assert!(step * 4.0 <= body + 0.001, "z{zoom}");
            assert!(row < step && row >= 0.0, "z{zoom}");
        }
    }
    #[test]
    fn about_bytes_read_in_plain_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(812), "812 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(4_300), "4.2 KB");
        assert_eq!(format_bytes(18 * 1024 * 1024), "18.0 MB");
        assert_eq!(format_bytes(250 * 1024 * 1024), "250 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn about_path_truncates_from_the_middle() {
        let path = r"C:\Users\someone\Documents\Folio\Notes";
        assert_eq!(truncate_middle(path, 100), path);
        let short = truncate_middle(path, 21);
        assert_eq!(short.chars().count(), 21);
        assert!(short.starts_with(r"C:\Users\s"), "{short}");
        assert!(short.ends_with(r"olio\Notes"), "{short}");
        assert!(short.contains('…'));
        // Multi-byte names are cut on character boundaries.
        let fa = truncate_middle("یادداشت‌های من/پوشه/Notes", 11);
        assert_eq!(fa.chars().count(), 11);
    }

    #[test]
    fn about_stats_grid_fits_the_card_width() {
        for zoom in ZOOMS {
            assert_eq!(stat_grid(432.0 * zoom, zoom), (4, 1), "z{zoom}");
            assert_eq!(stat_grid(300.0 * zoom, zoom), (2, 2), "z{zoom}");
            assert_eq!(stat_grid(0.0, zoom), (2, 2), "z{zoom}");
        }
    }
}
