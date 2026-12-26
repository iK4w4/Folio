//! Pure layout mathematics: constraint solving for dialogs, grids, scroll
//! regions, menus, the command bar and the status bar.
//!
//! Rules:
//! - Every rect is solved from the space actually available; nothing is
//!   placed by a fixed coordinate that content can outgrow.
//! - A dialog is header (pinned) + body (clipped, scrolls) + footer
//!   (pinned). Content taller than the body scrolls; it never paints
//!   outside the card and never under the footer.
//! - Interactive rects never overlap and never leave their parent.
//! - Groups cluster by job with one spacing scale (4/8/12/16/24); when
//!   space runs out, lower-priority items collapse first, in a written
//!   order, instead of squeezing everything.
//!
//! No Windows types here, so every rule is unit-tested on any host.

use crate::ui::geom::Rect;

/// The one spacing scale, in logical points before zoom.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    /// Smallest comfortable pointer target height.
    pub const TARGET: f32 = 32.0;
    /// Scrollbar lane reserved inside a scroll viewport.
    pub const SCROLL_LANE: f32 = 12.0;
}

pub fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi.max(lo))
}

/// A rect of the desired size, centred in `window`, never larger than the
/// window minus `margin` on each side, never negative.
pub fn centred(window: Rect, want_w: f32, want_h: f32, margin: f32) -> Rect {
    let margin = margin.max(0.0);
    let window_w = window.width.max(0.0);
    let window_h = window.height.max(0.0);
    let w = clamp(want_w, 0.0, (window_w - 2.0 * margin).max(0.0));
    let h = clamp(want_h, 0.0, (window_h - 2.0 * margin).max(0.0));
    Rect::new(
        window.left() + (window_w - w) / 2.0,
        window.top() + (window_h - h) / 2.0,
        w,
        h,
    )
}

/// Header / body / footer bands inside `inner`. Header and footer keep
/// their heights; the body takes what remains (never negative).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    pub header: Rect,
    pub body: Rect,
    pub footer: Rect,
}

pub fn bands(inner: Rect, header_h: f32, footer_h: f32, gap: f32) -> Bands {
    let inner_h = inner.height.max(0.0);
    let header_h = clamp(header_h, 0.0, inner_h);
    let footer_h = clamp(footer_h, 0.0, (inner_h - header_h).max(0.0));
    // A gap exists only beside a band that exists, and the body stays
    // inside `inner` even when header + footer + gaps outgrow it (the
    // body collapses to nothing instead of sliding under the footer or
    // past the card's bottom edge).
    let gap = gap.max(0.0);
    let top_gap = if header_h > 0.0 { gap } else { 0.0 };
    let bottom_gap = if footer_h > 0.0 { gap } else { 0.0 };
    let footer_top = inner.top() + inner_h - footer_h;
    let body_top = (inner.top() + header_h + top_gap).min(footer_top);
    let body_bottom = (footer_top - bottom_gap).max(body_top).min(footer_top);
    Bands {
        header: Rect::new(inner.left(), inner.top(), inner.width, header_h),
        body: Rect::new(
            inner.left(),
            body_top,
            inner.width,
            (body_bottom - body_top).max(0.0),
        ),
        footer: Rect::new(
            inner.left(),
            inner.top() + inner_h - footer_h,
            inner.width,
            footer_h,
        ),
    }
}

/// A vertical scroll region: a viewport, a content height, and a clamped
/// offset. The thumb is proportional, with a minimum size, and its travel
/// maps linearly onto the offset range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroll {
    pub viewport: Rect,
    pub content_h: f32,
    pub offset: f32,
}

impl Scroll {
    pub fn new(viewport: Rect, content_h: f32, offset: f32) -> Scroll {
        let mut s = Scroll {
            viewport,
            content_h: content_h.max(0.0),
            offset: 0.0,
        };
        s.offset = s.clamp_offset(offset);
        s
    }
    pub fn max_offset(&self) -> f32 {
        (self.content_h - self.viewport.height).max(0.0)
    }
    pub fn clamp_offset(&self, offset: f32) -> f32 {
        clamp(offset, 0.0, self.max_offset())
    }
    pub fn scrolls(&self) -> bool {
        self.max_offset() > 0.5
    }
    /// Content width after reserving the scrollbar lane when scrolling.
    pub fn content_width(&self, lane: f32) -> f32 {
        if self.scrolls() {
            (self.viewport.width - lane.max(0.0)).max(0.0)
        } else {
            self.viewport.width.max(0.0)
        }
    }
    /// Thumb rect inside a lane at the viewport's right edge. The thumb
    /// is 7 points wide in a 12-point lane at zoom 1 and scales with the
    /// lane the caller passes (`12 * zoom`): a fixed width left it skinny
    /// and off-centre-looking at zoom 150 and fat at zoom 90.
    pub fn thumb(&self, lane: f32, min_thumb: f32) -> Rect {
        let track_h = self.viewport.height;
        if !self.scrolls() || track_h <= 0.0 {
            return Rect::ZERO;
        }
        let thumb_h = clamp(
            track_h * track_h / self.content_h.max(1.0),
            min_thumb.max(0.0).min(track_h),
            track_h,
        );
        let travel = track_h - thumb_h;
        let y = self.viewport.top() + travel * (self.offset / self.max_offset());
        let lane = lane.max(0.0);
        let thumb_w = (lane * 7.0 / space::SCROLL_LANE).min(lane);
        Rect::new(
            self.viewport.right() - lane + (lane - thumb_w) / 2.0,
            y,
            thumb_w,
            thumb_h,
        )
    }
    /// Offset that makes content row `[y, y+h)` (content coordinates)
    /// fully visible, moving as little as possible. A row taller than
    /// the viewport can never be fully visible; it aligns to its top,
    /// so revealing it again from there stays put instead of bouncing
    /// between its top and bottom on every frame.
    pub fn reveal(&self, y: f32, h: f32) -> f32 {
        let h = h.max(0.0);
        let mut offset = self.offset;
        if h >= self.viewport.height || y < offset {
            offset = y;
        } else if y + h > offset + self.viewport.height {
            offset = y + h - self.viewport.height;
        }
        self.clamp_offset(offset)
    }
    /// Offset from a thumb drag: pointer `dy` from drag start.
    pub fn drag_offset(&self, start_offset: f32, dy: f32, min_thumb: f32) -> f32 {
        let track_h = self.viewport.height;
        let thumb_h = clamp(
            track_h * track_h / self.content_h.max(1.0),
            min_thumb.max(0.0).min(track_h),
            track_h,
        );
        let travel = (track_h - thumb_h).max(1.0);
        self.clamp_offset(start_offset + dy * self.max_offset() / travel)
    }
}

/// Grid solving: as many columns of at least `min_cell_w` as fit, cells
/// share the remaining width equally.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub gap: f32,
    pub content_h: f32,
}

pub fn grid(width: f32, count: usize, min_cell_w: f32, cell_h: f32, gap: f32) -> Grid {
    let width = width.max(0.0);
    let gap = gap.max(0.0);
    let cell_h = cell_h.max(0.0);
    // The epsilon keeps an exact fit exact: the width arrives through a
    // chain of subtractions (dialog inset, nav, lane), so a width that
    // should hold three cells can land a hair under the threshold and
    // drop a whole column over a hundredth of a point.
    let cols = (((width + gap) / (min_cell_w.max(0.0) + gap).max(f32::EPSILON) + 0.001).floor()
        as usize)
        .clamp(1, count.max(1));
    let cell_w = ((width - gap * (cols - 1) as f32) / cols as f32).max(0.0);
    let rows = count.div_ceil(cols);
    let content_h = if rows == 0 {
        0.0
    } else {
        rows as f32 * cell_h + (rows - 1) as f32 * gap
    };
    Grid {
        cols,
        rows,
        cell_w,
        cell_h,
        gap,
        content_h,
    }
}

impl Grid {
    pub fn cell(&self, origin_x: f32, origin_y: f32, index: usize) -> Rect {
        let col = index % self.cols;
        let row = index / self.cols;
        Rect::new(
            origin_x + col as f32 * (self.cell_w + self.gap),
            origin_y + row as f32 * (self.cell_h + self.gap),
            self.cell_w,
            self.cell_h,
        )
    }
}

/// Stack rows of given heights with one gap; returns each row's y offset
/// (relative) and the total content height.
pub fn stack(heights: &[f32], gap: f32) -> (Vec<f32>, f32) {
    let gap = gap.max(0.0);
    let mut ys = Vec::with_capacity(heights.len());
    let mut y = 0.0;
    for (i, h) in heights.iter().enumerate() {
        if i > 0 {
            y += gap;
        }
        ys.push(y);
        y += h.max(0.0);
    }
    (ys, y)
}

/// Place a popup of `size` anchored at `anchor` inside `window`: flip to
/// the other side of the anchor when it would overflow, then clamp inside
/// with `margin`. Height is capped to the window; the caller scrolls.
pub fn place_popup(window: Rect, anchor: Rect, size_w: f32, size_h: f32, margin: f32) -> Rect {
    let margin = margin.max(0.0);
    let w = clamp(size_w, 0.0, (window.width.max(0.0) - 2.0 * margin).max(0.0));
    let h = clamp(
        size_h,
        0.0,
        (window.height.max(0.0) - 2.0 * margin).max(0.0),
    );
    let mut x = anchor.left();
    if x + w > window.right() - margin {
        x = anchor.right() - w;
    }
    let mut y = anchor.bottom();
    if y + h > window.bottom() - margin {
        y = anchor.top() - h;
    }
    x = clamp(
        x,
        window.left() + margin,
        (window.right() - margin - w).max(window.left() + margin),
    );
    y = clamp(
        y,
        window.top() + margin,
        (window.bottom() - margin - h).max(window.top() + margin),
    );
    Rect::new(x, y, w, h)
}

/// Submenu placement: right of the parent when it fits, left otherwise,
/// top aligned with the parent row, clamped into the window. The gap
/// beside the parent is half the margin: callers pass `8 * zoom` as the
/// margin, so the gap is the 4-point space step at every zoom instead
/// of a fixed 4 that shrinks beside everything else at zoom 150.
pub fn place_submenu(window: Rect, parent: Rect, size_w: f32, size_h: f32, margin: f32) -> Rect {
    let margin = margin.max(0.0);
    let gap = margin / 2.0;
    // The width caps to the larger side's space beside the
    // parent, not just to the window: at zoom 150 in a minimum
    // window neither side holds a full-width submenu, and the
    // old window cap clamped it back over the parent menu.
    let right_space = (window.right() - margin - parent.right() - gap).max(0.0);
    let left_space = (parent.left() - gap - window.left() - margin).max(0.0);
    let w = clamp(
        size_w,
        0.0,
        right_space
            .max(left_space)
            .min((window.width.max(0.0) - 2.0 * margin).max(0.0)),
    );
    let h = clamp(
        size_h,
        0.0,
        (window.height.max(0.0) - 2.0 * margin).max(0.0),
    );
    let x = if right_space >= w || right_space >= left_space {
        parent.right() + gap
    } else {
        parent.left() - w - gap
    };
    let x = clamp(
        x,
        window.left() + margin,
        (window.right() - margin - w).max(window.left() + margin),
    );
    let y = clamp(
        parent.top(),
        window.top() + margin,
        (window.bottom() - margin - h).max(window.top() + margin),
    );
    Rect::new(x, y, w, h)
}

/// The parent rect a submenu is placed against: the menu card's
/// left and right edges (so the gap beside the card is real on both
/// sides), at the submenu row's top. The row itself is inset from
/// the card by the menu padding and the scrollbar lane, so placing
/// against the row overlapped the card by that much.
pub fn submenu_parent(card: Rect, row: Rect) -> Rect {
    Rect::new(card.left(), row.top(), card.width, row.height)
}

/// The update status line and its buttons, relative to the
/// block's top-left: label, primary button, optional View
/// release button, and the block height. Side by side while the
/// label keeps a readable width; stacked (label, then buttons)
/// when it would be squeezed, with the View button capped to
/// the space beside the primary and dropped to its own row
/// rather than crushing either label.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpdateControls {
    pub label: Rect,
    pub primary: Rect,
    pub view: Option<Rect>,
    pub height: f32,
}

pub fn update_controls(width: f32, zoom: f32, has_view: bool) -> UpdateControls {
    let z = |v: f32| v * zoom;
    let width = width.max(0.0);
    let btn_w = z(170.0).min(width);
    let view_w = if has_view { z(110.0) } else { 0.0 };
    let label_w = width - btn_w - view_w - if has_view { z(20.0) } else { z(12.0) };
    if label_w >= z(150.0) {
        let primary = Rect::new(width - btn_w, 0.0, btn_w, z(36.0));
        let view =
            has_view.then(|| Rect::new(primary.left() - z(8.0) - view_w, 0.0, view_w, z(36.0)));
        return UpdateControls {
            label: Rect::new(0.0, 0.0, label_w.max(0.0), z(36.0)),
            primary,
            view,
            height: z(36.0),
        };
    }
    // Stacked: the label takes the full width, buttons under it.
    let label = Rect::new(0.0, 0.0, width, z(36.0));
    let primary = Rect::new(width - btn_w, z(44.0), btn_w, z(36.0));
    let (view, height) = if !has_view {
        (None, z(80.0))
    } else {
        let beside = (primary.left() - z(8.0)).max(0.0);
        if beside >= z(64.0) {
            (
                Some(Rect::new(
                    primary.left() - z(8.0) - view_w.min(beside),
                    z(44.0),
                    view_w.min(beside),
                    z(36.0),
                )),
                z(80.0),
            )
        } else {
            (
                Some(Rect::new(0.0, z(88.0), view_w.min(width), z(36.0))),
                z(124.0),
            )
        }
    };
    UpdateControls {
        label,
        primary,
        view,
        height,
    }
}

/// Whether keyboard focus should be drawn. This is the standard
/// focus-visible rule: using the mouse hides the ring, using the
/// keyboard (Tab, arrows, Home/End, activation keys) shows it again.
/// Selection is separate and keeps its own chosen look either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusVisible {
    visible: bool,
}

impl FocusVisible {
    pub fn mouse(&mut self) {
        self.visible = false;
    }

    pub fn keyboard(&mut self) {
        self.visible = true;
    }

    pub fn is_visible(self) -> bool {
        self.visible
    }
}

/// The ring around one exact control, never around its row or labels.
/// Two points of air at every zoom is enough to read as a ring without
/// reaching neighbouring text.
pub fn focus_ring(control: Rect, zoom: f32) -> Rect {
    control.inflate(2.0 * zoom)
}

/// Slider-row geometry: label and value above the track, end labels
/// below it. The hit rect is taller than the painted track for the
/// pointer, but keyboard focus rings `track` only, so the ring stays
/// clear of every label.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderRowGeometry {
    pub label: Rect,
    pub value: Rect,
    pub track: Rect,
    pub hit: Rect,
    pub low: Rect,
    pub high: Rect,
    pub height: f32,
}

pub fn slider_row_geometry(
    x: f32,
    y: f32,
    width: f32,
    value_w: f32,
    low_w: f32,
    high_w: f32,
    zoom: f32,
) -> SliderRowGeometry {
    let z = |v: f32| v * zoom;
    let width = width.max(0.0);
    let track = Rect::new(x, y + z(26.0), width, z(18.0));
    let hit_h = track.height.max(z(space::TARGET));
    SliderRowGeometry {
        label: Rect::new(x, y, (width - value_w - z(12.0)).max(0.0), z(18.0)),
        value: Rect::new(x + width - value_w, y, value_w, z(18.0)),
        track,
        hit: Rect::new(
            track.left(),
            track.top() + (track.height - hit_h) / 2.0,
            track.width,
            hit_h,
        ),
        low: Rect::new(track.left(), y + z(52.0), low_w, z(14.0)),
        high: Rect::new(track.right() - high_w, y + z(52.0), high_w, z(14.0)),
        height: z(66.0),
    }
}

/// The painted slider track inside its taller pointer hit rect.
pub fn slider_track_from_hit(hit: Rect, zoom: f32) -> Rect {
    let height = (18.0 * zoom).min(hit.height.max(0.0));
    Rect::new(
        hit.left(),
        hit.top() + (hit.height - height) / 2.0,
        hit.width,
        height,
    )
}

/// Check-row geometry: (label rect, description rect, switch track).
/// The two text lines as one block and the switch all centre on the
/// row's middle; label and switch pads match (14). Keyboard focus
/// rings the switch only, never the row or its text.
pub fn check_row_geometry(row: Rect, zoom: f32) -> (Rect, Rect, Rect) {
    let z = |v: f32| v * zoom;
    let text_w = (row.width - z(76.0)).max(0.0);
    (
        Rect::new(row.left() + z(14.0), row.top() + z(8.5), text_w, z(18.0)),
        Rect::new(row.left() + z(14.0), row.top() + z(27.5), text_w, z(16.0)),
        Rect::new(
            row.right() - z(54.0),
            row.top() + (row.height - z(22.0)) / 2.0,
            z(40.0),
            z(22.0),
        ),
    )
}

/// Versions-row geometry: (label rect, size rect, button rect).
/// Label pad and button pad match (14); the gaps either side of
/// the size match (12). Keyboard focus rings the button only.
pub fn versions_row_geometry(row: Rect, size_w: f32, zoom: f32) -> (Rect, Rect, Rect) {
    let z = |v: f32| v * zoom;
    let btn_w = z(82.0);
    (
        Rect::new(
            row.left() + z(14.0),
            row.top(),
            (row.width - z(14.0) - size_w - z(12.0) - btn_w - z(26.0)).max(0.0),
            row.height,
        ),
        Rect::new(
            row.right() - btn_w - z(26.0) - size_w,
            row.top(),
            size_w,
            row.height,
        ),
        Rect::new(
            row.right() - btn_w - z(14.0),
            row.top() + z(6.0),
            btn_w,
            z(32.0),
        ),
    )
}

/// Slider mathematics. The thumb travels inside the track; its centre maps
/// linearly onto `[min, max]`; values snap to `step`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    pub track: Rect,
    pub thumb_d: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl Slider {
    pub fn fraction(&self, value: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        clamp((value - self.min) / (self.max - self.min), 0.0, 1.0)
    }
    pub fn thumb_centre_x(&self, value: f32) -> f32 {
        let lo = self.track.left() + self.thumb_d / 2.0;
        let hi = self.track.right() - self.thumb_d / 2.0;
        if hi <= lo {
            // The thumb is as wide as the track: it has nowhere to
            // travel, so it sits centred whatever the value.
            return self.track.centre().x;
        }
        lo + (hi - lo) * self.fraction(value)
    }
    /// `value` snapped onto the step grid that starts at `min` (not at
    /// zero: a 12..26 slider stepping by 5 stops at 12, 17, 22, 26 —
    /// snapping around zero would give 10, 15, 20, 25 and the thumb
    /// centre for `min` would not read back as `min`). The ends are
    /// always exact, even when `max` is off the grid.
    fn snapped(&self, value: f32) -> f32 {
        if value <= self.min {
            return self.min;
        }
        if value >= self.max {
            return self.max;
        }
        if self.step > 0.0 {
            let snapped = self.min + ((value - self.min) / self.step).round() * self.step;
            clamp(snapped, self.min, self.max)
        } else {
            value
        }
    }
    pub fn thumb_rect(&self, value: f32) -> Rect {
        Rect::new(
            self.thumb_centre_x(value) - self.thumb_d / 2.0,
            self.track.top() + (self.track.height - self.thumb_d) / 2.0,
            self.thumb_d,
            self.thumb_d,
        )
    }
    /// The filled part of the track bar at `value`: from the bar's
    /// left edge to the thumb's left edge. Filling to the thumb's
    /// centre left an accent sliver showing at the minimum and an
    /// unfilled stretch at the maximum; filling to the edge means
    /// nothing at the minimum, everything the thumb does not cover
    /// at the maximum.
    pub fn filled_rect(&self, bar: Rect, value: f32) -> Rect {
        let width = (self.thumb_rect(value).left() - bar.left()).clamp(0.0, bar.width.max(0.0));
        Rect::new(bar.left(), bar.top(), width, bar.height)
    }
    /// Value for a pointer x, snapped and clamped. Works for pointer
    /// positions outside the track (drag with capture).
    pub fn value_at(&self, x: f32) -> f32 {
        let lo = self.track.left() + self.thumb_d / 2.0;
        let hi = self.track.right() - self.thumb_d / 2.0;
        if hi <= lo {
            // No travel: the centred thumb's left half is the low end,
            // its right half the high end, its centre the middle. (The
            // old code invented one point of travel here, so pressing
            // the thumb's centre read as `min` even at `max`.)
            let centre = self.track.centre().x;
            return if x < centre {
                self.min
            } else if x > centre {
                self.max
            } else {
                self.snapped((self.min + self.max) / 2.0)
            };
        }
        let frac = clamp((x - lo) / (hi - lo), 0.0, 1.0);
        self.snapped(self.min + frac * (self.max - self.min))
    }
    /// Hit rect: the full track widened to a comfortable target height.
    pub fn hit_rect(&self, min_h: f32) -> Rect {
        let h = self.track.height.max(min_h);
        Rect::new(
            self.track.left(),
            self.track.top() + (self.track.height - h) / 2.0,
            self.track.width,
            h,
        )
    }
    /// Keyboard step: arrows move one step, PageUp/Down ten, Home/End ends.
    pub fn key_value(&self, value: f32, key: SliderKey) -> f32 {
        let step = if self.step > 0.0 { self.step } else { 1.0 };
        let next = match key {
            SliderKey::Left | SliderKey::Down => value - step,
            SliderKey::Right | SliderKey::Up => value + step,
            SliderKey::PageDown => value - step * 10.0,
            SliderKey::PageUp => value + step * 10.0,
            SliderKey::Home => self.min,
            SliderKey::End => self.max,
        };
        // Land on the same grid the pointer snaps to, so an off-grid
        // value (typed, restored, from an older setting) does not stay
        // off-grid forever under the arrows.
        self.snapped(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// One command-bar group: a job, its width at full size, and the width it
/// can shrink to before it must collapse into overflow.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub full_w: f32,
    pub min_w: f32,
    /// Higher survives longer: the lowest priority shrinks first and
    /// collapses first. Groups are laid out left to right in the order
    /// given; collapse removes whole groups from the bar (they stay
    /// reachable in the overflow menu).
    pub priority: u8,
}

/// Solve a clustered command bar: groups sit together from the left with
/// one gap, never spread across dead space. While the total exceeds the
/// width, first shrink groups toward `min_w` (lowest priority first),
/// then collapse whole groups (lowest priority first). Returns each
/// group's rect (width 0 when collapsed) in input order.
pub fn command_bar(bar: Rect, groups: &[Group], gap: f32) -> Vec<Rect> {
    let gap = gap.max(0.0);
    let n = groups.len();
    let mut widths: Vec<f32> = groups.iter().map(|g| g.full_w.max(0.0)).collect();
    let mut alive = vec![true; n];
    let total = |widths: &[f32], alive: &[bool]| -> f32 {
        let sum: f32 = widths
            .iter()
            .zip(alive)
            .filter(|(_, a)| **a)
            .map(|(w, _)| *w)
            .sum();
        let count = alive.iter().filter(|a| **a).count();
        if count == 0 {
            0.0
        } else {
            sum + gap * (count - 1) as f32
        }
    };
    // Shrink, lowest priority first.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| groups[i].priority);
    for &i in &order {
        // A hundredth of a point of slack: widths arrive through zoom
        // multiplications and subtractions, and an exact fit must not
        // shrink (or collapse) a group over float dust.
        let over = total(&widths, &alive) - bar.width;
        if over <= 0.01 {
            break;
        }
        let can = (widths[i] - groups[i].min_w.max(0.0)).max(0.0);
        widths[i] -= can.min(over);
    }
    // Collapse, lowest priority first, but never the last group standing.
    for &i in &order {
        if total(&widths, &alive) <= bar.width + 0.01 {
            break;
        }
        if alive.iter().filter(|a| **a).count() <= 1 {
            break;
        }
        alive[i] = false;
    }
    // Re-expand survivors toward full width with the freed space,
    // highest priority first, so collapse never leaves dead space
    // beside shrunken groups.
    let mut expand_order: Vec<usize> = (0..n).collect();
    expand_order.sort_by_key(|&i| std::cmp::Reverse(groups[i].priority));
    for &i in &expand_order {
        if !alive[i] {
            continue;
        }
        let spare = bar.width - total(&widths, &alive);
        if spare <= 0.0 {
            break;
        }
        let can = (groups[i].full_w.max(0.0) - widths[i]).max(0.0);
        widths[i] += can.min(spare);
    }
    // If even one group is too wide, it takes the whole bar.
    let mut rects = Vec::with_capacity(n);
    let mut x = bar.left();
    for i in 0..n {
        if !alive[i] {
            rects.push(Rect::new(x, bar.top(), 0.0, bar.height));
            continue;
        }
        let w = widths[i].min((bar.right() - x).max(0.0));
        rects.push(Rect::new(x, bar.top(), w, bar.height));
        x += w + gap;
    }
    rects
}

/// Status-bar items with hide priorities. Left group and right group are
/// solved separately; items that do not fit hide lowest-priority first.
/// Widths are measured text widths plus padding — text is never cut
/// mid-number; an item is shown whole or not at all.
#[derive(Clone, Copy, Debug)]
pub struct StatusItem {
    pub width: f32,
    pub priority: u8,
}

/// Returns visibility per item. `available` is the width both groups may
/// share; all items are solved against one budget in priority order,
/// which keeps the calm left/right split honest at every width.
///
/// The hide order is strict: once an item does not fit, every
/// lower-priority item hides too, even a narrow one that would fit the
/// leftover. Greedy packing let "Markdown" (lowest) reappear in the
/// slack while "words" (higher) was hidden, so narrowing the window
/// made items vanish and come back instead of leaving in order.
pub fn status_visible(items: &[StatusItem], available: f32, gap: f32) -> Vec<bool> {
    let gap = gap.max(0.0);
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[b].priority.cmp(&items[a].priority));
    let mut visible = vec![false; items.len()];
    let mut used = 0.0;
    for i in order {
        let need = items[i].width.max(0.0) + if used > 0.0 { gap } else { 0.0 };
        if used + need <= available + 0.01 {
            visible[i] = true;
            used += need;
        } else {
            break;
        }
    }
    visible
}

/// Sidebar width solved from window width and zoom: full size (320
/// points) on wide windows, capped at 42% of the window, but never
/// below a usable 220 points — at the smallest window and zoom 150 the
/// floor wins over the cap (330 of 640), which is the deliberate trade:
/// a sidebar too narrow to read helps nobody. The floor itself never
/// takes more than 55% of the window.
pub fn sidebar_width(window_w: f32, zoom: f32) -> f32 {
    let window_w = window_w.max(0.0);
    let zoom = zoom.max(0.0);
    let full = 320.0 * zoom;
    let cap = window_w * 0.42;
    let floor = (220.0 * zoom).min(window_w * 0.55);
    clamp(full.min(cap.max(floor)), 0.0, window_w)
}

/// Whether two rects overlap with positive area. A zero-size rect
/// overlaps nothing, even inside another rect; touching edges share
/// no area either.
pub fn overlaps(a: Rect, b: Rect) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && a.left() < b.right()
        && b.left() < a.right()
        && a.top() < b.bottom()
        && b.top() < a.bottom()
}

/// Whether `inner` lies fully inside `outer` (1e-3 tolerance).
pub fn inside(inner: Rect, outer: Rect) -> bool {
    inner.width >= 0.0
        && inner.height >= 0.0
        && inner.left() >= outer.left() - 0.001
        && inner.top() >= outer.top() - 0.001
        && inner.right() <= outer.right() + 0.001
        && inner.bottom() <= outer.bottom() + 0.001
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(f32, f32); 4] = [
        (640.0, 440.0),
        (960.0, 640.0),
        (1280.0, 800.0),
        (1920.0, 1080.0),
    ];
    const ZOOMS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

    #[test]
    fn dialogs_stay_inside_the_window_at_every_size_and_zoom() {
        for (w, h) in SIZES {
            for zoom in ZOOMS {
                let window = Rect::new(0.0, 0.0, w, h);
                for (want_w, want_h) in [(720.0, 600.0), (448.0, 420.0), (384.0, 240.0)] {
                    let rect = centred(window, want_w * zoom, want_h * zoom, 16.0 * zoom);
                    assert!(inside(rect, window), "{rect:?} in {window:?} z{zoom}");
                    let inner = rect.inset(24.0 * zoom);
                    let b = bands(inner, 48.0 * zoom, 38.0 * zoom, 12.0 * zoom);
                    assert!(inside(b.header, inner));
                    assert!(inside(b.body, inner));
                    assert!(inside(b.footer, inner));
                    assert!(!overlaps(b.header, b.body));
                    assert!(!overlaps(b.body, b.footer));
                    assert!(!overlaps(b.header, b.footer));
                    // Footer pinned to the bottom, header to the top.
                    assert!((b.footer.bottom() - inner.bottom()).abs() < 0.01);
                    assert!((b.header.top() - inner.top()).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn palette_grid_is_fully_reachable_and_never_overlaps() {
        for (w, h) in SIZES {
            for zoom in ZOOMS {
                let window = Rect::new(0.0, 0.0, w, h);
                let dialog = centred(window, 720.0 * zoom, 600.0 * zoom, 16.0 * zoom);
                let inner = dialog.inset(24.0 * zoom);
                let b = bands(inner, 48.0 * zoom, 38.0 * zoom, 12.0 * zoom);
                let nav_w = 132.0 * zoom;
                let page = Rect::new(
                    b.body.left() + nav_w + 20.0 * zoom,
                    b.body.top(),
                    (b.body.width - nav_w - 20.0 * zoom).max(0.0),
                    b.body.height,
                );
                let scroll = Scroll::new(page, 10_000.0, 0.0);
                let content_w = scroll.content_width(space::SCROLL_LANE * zoom);
                let g = grid(content_w, 16, 118.0 * zoom, 48.0 * zoom, 8.0 * zoom);
                assert!(g.cols >= 1 && g.rows * g.cols >= 16);
                // Content: section + intro + grid + mode section.
                let content_h = 22.0 * zoom
                    + 34.0 * zoom
                    + g.content_h
                    + 16.0 * zoom
                    + 22.0 * zoom
                    + 38.0 * zoom;
                let scroll = Scroll::new(page, content_h, 0.0);
                // Every card reachable: last card bottom == content end,
                // and max offset brings it into the viewport.
                let last = g.cell(page.left(), 56.0 * zoom, 15);
                assert!(last.bottom() <= content_h);
                let end = Scroll::new(page, content_h, scroll.max_offset());
                assert!(content_h - end.offset <= page.height + 0.01);
                // No two cards overlap; all inside the content width.
                for i in 0..16 {
                    let cell = g.cell(page.left(), 0.0, i);
                    assert!(cell.right() <= page.left() + content_w + 0.01);
                    for j in i + 1..16 {
                        assert!(!overlaps(cell, g.cell(page.left(), 0.0, j)));
                    }
                }
                // At the standard size the whole page fits without
                // scrolling: 960x640 at zoom 100.
                if (w, h, zoom) == (960.0, 640.0, 1.0) {
                    assert!(
                        content_h <= page.height,
                        "content {content_h} page {}",
                        page.height
                    );
                }
            }
        }
    }

    #[test]
    fn scroll_thumb_and_drag_math_is_exact() {
        let viewport = Rect::new(0.0, 0.0, 300.0, 200.0);
        let s = Scroll::new(viewport, 1000.0, 0.0);
        assert_eq!(s.max_offset(), 800.0);
        assert_eq!(s.thumb(12.0, 30.0).top(), 0.0);
        let end = Scroll::new(viewport, 1000.0, 9999.0);
        assert_eq!(end.offset, 800.0);
        assert!((end.thumb(12.0, 30.0).bottom() - 200.0).abs() < 0.01);
        // Dragging the thumb its full travel reaches the end exactly.
        let thumb_h = s.thumb(12.0, 30.0).height;
        assert!((s.drag_offset(0.0, 200.0 - thumb_h, 30.0) - 800.0).abs() < 0.01);
        assert_eq!(s.drag_offset(400.0, -9999.0, 30.0), 0.0);
        // Reveal moves the least amount.
        assert_eq!(s.reveal(0.0, 40.0), 0.0);
        assert_eq!(s.reveal(500.0, 40.0), 340.0);
        assert_eq!(Scroll::new(viewport, 100.0, 50.0).offset, 0.0);
    }

    #[test]
    fn popups_and_submenus_stay_in_the_window() {
        for (w, h) in SIZES {
            for zoom in ZOOMS {
                let window = Rect::new(0.0, 0.0, w, h);
                for anchor in [
                    Rect::new(0.0, 0.0, 10.0, 10.0),
                    Rect::new(w - 10.0, h - 10.0, 10.0, 10.0),
                    Rect::new(w / 2.0, h - 40.0, 32.0, 32.0),
                    Rect::new(w - 40.0, h / 2.0, 32.0, 32.0),
                ] {
                    let menu = place_popup(window, anchor, 240.0 * zoom, 400.0 * zoom, 8.0);
                    assert!(inside(menu, window), "{menu:?} {window:?}");
                    let sub = place_submenu(window, menu, 220.0 * zoom, 600.0 * zoom, 8.0);
                    assert!(inside(sub, window), "{sub:?} {window:?}");
                }
            }
        }
    }

    #[test]
    fn slider_math_is_exact_at_the_ends_and_outside() {
        let slider = Slider {
            track: Rect::new(100.0, 0.0, 300.0, 22.0),
            thumb_d: 18.0,
            min: 90.0,
            max: 150.0,
            step: 1.0,
        };
        // Thumb fully inside the track at both ends.
        assert!(inside(slider.thumb_rect(90.0), slider.track));
        assert!(inside(slider.thumb_rect(150.0), slider.track));
        assert_eq!(slider.value_at(-500.0), 90.0);
        assert_eq!(slider.value_at(9999.0), 150.0);
        assert_eq!(slider.value_at(slider.thumb_centre_x(120.0)), 120.0);
        assert_eq!(slider.key_value(141.0, SliderKey::Right), 142.0);
        assert_eq!(slider.key_value(141.0, SliderKey::PageUp), 150.0);
        assert_eq!(slider.key_value(141.0, SliderKey::Home), 90.0);
        assert!(slider.hit_rect(32.0).height >= 32.0);
    }

    #[test]
    fn command_bar_clusters_and_collapses_by_priority() {
        // Context, view, edit, actions — priorities: view highest.
        let groups = [
            Group {
                full_w: 190.0,
                min_w: 110.0,
                priority: 3,
            },
            Group {
                full_w: 228.0,
                min_w: 132.0,
                priority: 4,
            },
            Group {
                full_w: 110.0,
                min_w: 110.0,
                priority: 2,
            },
            Group {
                full_w: 150.0,
                min_w: 40.0,
                priority: 1,
            },
        ];
        for (w, _) in SIZES {
            for zoom in ZOOMS {
                let bar = Rect::new(0.0, 0.0, (w - 340.0 * zoom).max(200.0), 40.0 * zoom);
                let scaled: Vec<Group> = groups
                    .iter()
                    .map(|g| Group {
                        full_w: g.full_w * zoom,
                        min_w: g.min_w * zoom,
                        priority: g.priority,
                    })
                    .collect();
                let rects = command_bar(bar, &scaled, 12.0 * zoom);
                let shown: Vec<Rect> = rects.iter().copied().filter(|r| r.width > 0.0).collect();
                for r in &shown {
                    assert!(inside(*r, bar), "{r:?} in {bar:?} z{zoom}");
                }
                for i in 0..shown.len() {
                    for j in i + 1..shown.len() {
                        assert!(!overlaps(shown[i], shown[j]));
                    }
                }
                // Clustered: first group starts at the bar's left edge and
                // gaps between shown groups are exactly the one gap.
                if let Some(first) = shown.first() {
                    assert!((first.left() - bar.left()).abs() < 0.01);
                }
                // The view switch (priority 4) never collapses.
                assert!(rects[1].width > 0.0);
            }
        }
        // Wide bar: everything at full width, clustered left, dead space
        // only after the last group.
        let bar = Rect::new(0.0, 0.0, 1400.0, 40.0);
        let rects = command_bar(bar, &groups, 12.0);
        assert_eq!(rects[0].width, 190.0);
        assert!(rects[3].right() < 760.0);
    }

    #[test]
    fn status_items_hide_by_priority_never_truncate() {
        // save, caret, words, chars, read, font, format
        let items = [
            StatusItem {
                width: 90.0,
                priority: 7,
            },
            StatusItem {
                width: 90.0,
                priority: 6,
            },
            StatusItem {
                width: 80.0,
                priority: 4,
            },
            StatusItem {
                width: 80.0,
                priority: 3,
            },
            StatusItem {
                width: 70.0,
                priority: 2,
            },
            StatusItem {
                width: 60.0,
                priority: 5,
            },
            StatusItem {
                width: 70.0,
                priority: 1,
            },
        ];
        for (w, _) in SIZES {
            for zoom in ZOOMS {
                let scaled: Vec<StatusItem> = items
                    .iter()
                    .map(|i| StatusItem {
                        width: i.width * zoom,
                        priority: i.priority,
                    })
                    .collect();
                let available = (w - 360.0 * zoom).max(120.0);
                let visible = status_visible(&scaled, available, 16.0 * zoom);
                let used: f32 = scaled
                    .iter()
                    .zip(&visible)
                    .filter(|(_, v)| **v)
                    .map(|(i, _)| i.width + 16.0 * zoom)
                    .sum();
                assert!(used <= available + 16.0 * zoom);
                // Save state and caret are the last to hide.
                if available >= 200.0 * zoom {
                    assert!(visible[0] && visible[1]);
                }
                // Format hides before words.
                if !visible[2] {
                    assert!(!visible[6]);
                }
            }
        }
    }

    #[test]
    fn sidebar_never_starves_the_editor() {
        for (w, _) in SIZES {
            for zoom in ZOOMS {
                let side = sidebar_width(w, zoom);
                assert!(side <= w * 0.56, "side {side} window {w} z{zoom}");
                assert!(w - side >= w * 0.44);
            }
        }
        assert_eq!(sidebar_width(1920.0, 1.0), 320.0);
    }

    #[test]
    fn sidebar_width_is_monotonic_in_window_and_zoom() {
        // No steps: widening the window or raising zoom never shrinks
        // the sidebar, so a resize drag cannot make it jump backwards.
        for zoom in ZOOMS {
            let mut previous = 0.0;
            for w in (320..=1920).step_by(8) {
                let side = sidebar_width(w as f32, zoom);
                assert!(
                    side >= previous - 0.001,
                    "w{w} z{zoom}: {side} < {previous}"
                );
                assert!(side <= w as f32);
                previous = side;
            }
        }
        for (w, _) in SIZES {
            let mut previous = 0.0;
            for zoom_pct in 90..=150 {
                let side = sidebar_width(w, zoom_pct as f32 / 100.0);
                assert!(side >= previous - 0.001, "w{w} z{zoom_pct}");
                previous = side;
            }
        }
        // The documented floor-over-cap case.
        assert_eq!(sidebar_width(640.0, 1.5), 330.0);
        assert_eq!(sidebar_width(640.0, 1.0), 640.0 * 0.42);
    }

    #[test]
    fn bands_stay_inside_even_when_they_outgrow_the_card() {
        for zoom in ZOOMS {
            for inner_h in [0.0, 10.0, 40.0, 86.0, 98.0, 120.0, 400.0] {
                let inner = Rect::new(24.0 * zoom, 24.0 * zoom, 300.0 * zoom, inner_h * zoom);
                let b = bands(inner, 48.0 * zoom, 38.0 * zoom, 12.0 * zoom);
                assert!(inside(b.header, inner), "header {b:?} z{zoom}");
                assert!(inside(b.body, inner), "body {b:?} z{zoom}");
                assert!(inside(b.footer, inner), "footer {b:?} z{zoom}");
                assert!(!overlaps(b.header, b.body));
                assert!(!overlaps(b.body, b.footer));
            }
            // No header: the body starts at the top, no phantom gap.
            let inner = Rect::new(0.0, 0.0, 300.0, 200.0 * zoom);
            let b = bands(inner, 0.0, 38.0 * zoom, 12.0 * zoom);
            assert_eq!(b.body.top(), inner.top());
            let b = bands(inner, 48.0 * zoom, 0.0, 12.0 * zoom);
            assert_eq!(b.body.bottom(), inner.bottom());
        }
    }

    #[test]
    fn scroll_thumb_scales_with_the_lane_and_stays_centred_in_it() {
        for zoom in ZOOMS {
            let viewport = Rect::new(0.0, 0.0, 300.0 * zoom, 200.0 * zoom);
            let lane = space::SCROLL_LANE * zoom;
            for offset in [0.0, 400.0 * zoom, 800.0 * zoom] {
                let s = Scroll::new(viewport, 1000.0 * zoom, offset);
                let thumb = s.thumb(lane, 30.0 * zoom);
                assert!(
                    (thumb.width - 7.0 * zoom).abs() < 0.001,
                    "thumb {} at z{zoom}",
                    thumb.width
                );
                // Centred in the lane: equal clear space both sides.
                let left_clear = thumb.left() - (viewport.right() - lane);
                let right_clear = viewport.right() - thumb.right();
                assert!((left_clear - right_clear).abs() < 0.001);
                assert!(inside(thumb, viewport));
            }
            // Drag mapping is the inverse of thumb placement at the ends
            // and the middle.
            // End alignment: at max offset the thumb's bottom is the
            // viewport's bottom; at zero its top is the top. A huge
            // content height still gets the minimum thumb.
            let end = Scroll::new(viewport, 1000.0 * zoom, 800.0 * zoom);
            assert!((end.thumb(lane, 30.0 * zoom).bottom() - viewport.bottom()).abs() < 0.001);
            let huge = Scroll::new(viewport, 1_000_000.0 * zoom, 0.0);
            assert!((huge.thumb(lane, 30.0 * zoom).height - 30.0 * zoom).abs() < 0.001);
            let s = Scroll::new(viewport, 1000.0 * zoom, 0.0);
            let travel = viewport.height - s.thumb(lane, 30.0 * zoom).height;
            assert!((s.drag_offset(0.0, travel / 2.0, 30.0 * zoom) - 400.0 * zoom).abs() < 0.01);
        }
    }

    #[test]
    fn reveal_of_a_taller_than_viewport_row_is_stable() {
        for zoom in ZOOMS {
            let viewport = Rect::new(0.0, 0.0, 300.0, 100.0 * zoom);
            let s = Scroll::new(viewport, 1000.0 * zoom, 0.0);
            let once = s.reveal(200.0 * zoom, 160.0 * zoom);
            assert_eq!(once, 200.0 * zoom);
            let again =
                Scroll::new(viewport, 1000.0 * zoom, once).reveal(200.0 * zoom, 160.0 * zoom);
            assert_eq!(again, once, "reveal bounced at z{zoom}");
            // A normal row already visible does not move.
            let s = Scroll::new(viewport, 1000.0 * zoom, 200.0 * zoom);
            assert_eq!(s.reveal(220.0 * zoom, 30.0 * zoom), 200.0 * zoom);
            // Flush bottom/top alignment for rows just out of view.
            assert_eq!(
                s.reveal(290.0 * zoom, 30.0 * zoom),
                320.0 * zoom - 100.0 * zoom
            );
            assert_eq!(s.reveal(190.0 * zoom, 30.0 * zoom), 190.0 * zoom);
        }
    }

    #[test]
    fn slider_snaps_from_min_and_reads_back_at_the_ends() {
        for zoom in ZOOMS {
            // min off the zero grid, max off the step grid.
            let slider = Slider {
                track: Rect::new(100.0 * zoom, 0.0, 300.0 * zoom, 22.0 * zoom),
                thumb_d: 18.0 * zoom,
                min: 12.0,
                max: 26.0,
                step: 5.0,
            };
            assert_eq!(slider.value_at(slider.thumb_centre_x(12.0)), 12.0);
            assert_eq!(slider.value_at(slider.thumb_centre_x(26.0)), 26.0);
            assert_eq!(slider.value_at(slider.thumb_centre_x(17.0)), 17.0);
            assert_eq!(slider.value_at(slider.thumb_centre_x(22.0)), 22.0);
            // Keyboard lands on the same grid from an off-grid value.
            assert_eq!(slider.key_value(13.0, SliderKey::Right), 17.0);
            assert_eq!(slider.key_value(25.0, SliderKey::Right), 26.0);
            assert_eq!(slider.key_value(13.0, SliderKey::Left), 12.0);
            // Thumb fully inside the track at both ends, centre exact.
            assert!(inside(slider.thumb_rect(12.0), slider.track));
            assert!(inside(slider.thumb_rect(26.0), slider.track));
            assert_eq!(slider.thumb_rect(12.0).left(), slider.track.left());
            assert_eq!(slider.thumb_rect(26.0).right(), slider.track.right());
        }
        // Degenerate track no wider than the thumb.
        let slider = Slider {
            track: Rect::new(100.0, 0.0, 18.0, 22.0),
            thumb_d: 18.0,
            min: 90.0,
            max: 150.0,
            step: 1.0,
        };
        assert_eq!(slider.thumb_centre_x(90.0), 109.0);
        assert_eq!(slider.thumb_centre_x(150.0), 109.0);
        assert_eq!(slider.value_at(109.0), 120.0);
        assert_eq!(slider.value_at(100.0), 90.0);
        assert_eq!(slider.value_at(118.0), 150.0);
    }

    #[test]
    fn grid_exact_fit_keeps_its_columns_and_cells_tile_the_width() {
        for zoom in ZOOMS {
            let min_w = 118.0 * zoom;
            let gap = 8.0 * zoom;
            for cols in 1..=5usize {
                let exact = cols as f32 * min_w + (cols - 1) as f32 * gap;
                // A hair under exact (subtraction dust) keeps the column.
                let g = grid(exact - 0.005, 16, min_w, 48.0 * zoom, gap);
                assert_eq!(g.cols, cols, "z{zoom} cols{cols}");
                // Last cell's right edge is the width; gaps are exact.
                let last = g.cell(0.0, 0.0, cols - 1);
                assert!((last.right() - (exact - 0.005)).abs() < 0.01);
                if cols > 1 {
                    let first = g.cell(0.0, 0.0, 0);
                    let second = g.cell(0.0, 0.0, 1);
                    assert!((second.left() - first.right() - gap).abs() < 0.001);
                    assert_eq!(first.width, second.width);
                }
            }
            // Rows tile the content height exactly.
            let g = grid(500.0 * zoom, 16, min_w, 48.0 * zoom, gap);
            let last = g.cell(0.0, 0.0, 15);
            assert!(last.bottom() <= g.content_h + 0.001);
            assert_eq!(
                g.content_h,
                g.rows as f32 * 48.0 * zoom + (g.rows - 1) as f32 * gap
            );
        }
    }

    #[test]
    fn submenu_gap_scales_with_zoom_and_edges_align() {
        for (w, h) in SIZES {
            for zoom in ZOOMS {
                let window = Rect::new(0.0, 0.0, w, h);
                let parent = Rect::new(100.0 * zoom, 100.0 * zoom, 200.0 * zoom, 32.0 * zoom);
                let sub = place_submenu(window, parent, 220.0 * zoom, 200.0 * zoom, 8.0 * zoom);
                if sub.left() > parent.right() {
                    assert!(
                        (sub.left() - parent.right() - 4.0 * zoom).abs() < 0.001,
                        "gap {} z{zoom}",
                        sub.left() - parent.right()
                    );
                    // Top-aligned unless the window's height
                    // clamps it up (small window, zoom 150).
                    assert!(sub.top() <= parent.top() + 0.001, "z{zoom}");
                }
                assert!(inside(sub, window));
                // Flipped to the left: same gap on the other side.
                let parent = Rect::new(w - 240.0 * zoom, 100.0 * zoom, 200.0 * zoom, 32.0 * zoom);
                let sub = place_submenu(window, parent, 220.0 * zoom, 200.0 * zoom, 8.0 * zoom);
                if sub.right() < parent.left() {
                    assert!((parent.left() - sub.right() - 4.0 * zoom).abs() < 0.001);
                }
                assert!(inside(sub, window));
            }
        }
    }

    #[test]
    fn submenu_clears_the_parent_card_on_both_sides() {
        for zoom in ZOOMS {
            let window = Rect::new(0.0, 0.0, 1280.0, 800.0);
            // A menu card whose row is inset by the 6-point padding
            // and a scrollbar lane, as draw_menu_at lays it out.
            let card = Rect::new(100.0 * zoom, 100.0 * zoom, 240.0 * zoom, 300.0 * zoom);
            let row = Rect::new(
                card.left() + 6.0 * zoom,
                card.top() + 40.0 * zoom,
                card.width - 12.0 * zoom - 12.0 * zoom,
                32.0 * zoom,
            );
            let sub = place_submenu(
                window,
                submenu_parent(card, row),
                220.0 * zoom,
                200.0 * zoom,
                8.0 * zoom,
            );
            assert!(
                (sub.left() - card.right() - 4.0 * zoom).abs() < 0.001,
                "gap {} z{zoom}",
                sub.left() - card.right()
            );
            assert_eq!(sub.top(), row.top());
            // Flipped: the card is at the window's right edge.
            let card = Rect::new(
                1280.0 - 248.0 * zoom,
                100.0 * zoom,
                240.0 * zoom,
                300.0 * zoom,
            );
            let row = Rect::new(
                card.left() + 6.0 * zoom,
                card.top() + 40.0 * zoom,
                card.width - 24.0 * zoom,
                32.0 * zoom,
            );
            let sub = place_submenu(
                window,
                submenu_parent(card, row),
                220.0 * zoom,
                200.0 * zoom,
                8.0 * zoom,
            );
            assert!(
                (card.left() - sub.right() - 4.0 * zoom).abs() < 0.001,
                "flip gap {} z{zoom}",
                card.left() - sub.right()
            );
        }
    }

    #[test]
    fn submenu_caps_to_the_larger_side_and_never_covers_the_parent() {
        // Minimum window at zoom 150: a 220-point submenu beside
        // a 240-point parent fits neither side at full width.
        for zoom in ZOOMS {
            let window = Rect::new(0.0, 0.0, 640.0, 440.0);
            for parent_x in [8.0 * zoom, 200.0, 640.0 - 248.0 * zoom] {
                let parent = Rect::new(parent_x, 100.0, 240.0 * zoom, 32.0 * zoom);
                let sub = place_submenu(window, parent, 220.0 * zoom, 200.0 * zoom, 8.0 * zoom);
                assert!(inside(sub, window), "z{zoom} {sub:?}");
                assert!(
                    !overlaps(sub, parent),
                    "z{zoom} submenu {sub:?} covers parent {parent:?}"
                );
            }
        }
    }

    #[test]
    fn update_controls_stack_instead_of_squeezing_the_label() {
        for zoom in ZOOMS {
            // Wide: one row, label readable, buttons right.
            let wide = update_controls(560.0 * zoom, zoom, true);
            assert_eq!(wide.height, 36.0 * zoom);
            assert!(wide.label.width >= 150.0 * zoom);
            assert!(!overlaps(wide.label, wide.view.unwrap()));
            assert!(!overlaps(wide.view.unwrap(), wide.primary));
            // Narrow: stacked, label full width, nothing overlaps,
            // everything inside the width.
            for width in [300.0 * zoom, 220.0 * zoom, 160.0 * zoom] {
                let c = update_controls(width, zoom, true);
                assert_eq!(c.label.width, width, "z{zoom} w{width}");
                assert!(c.height > 36.0 * zoom);
                for rect in [c.label, c.primary, c.view.unwrap()] {
                    assert!(
                        rect.left() >= 0.0 && rect.right() <= width + 0.001,
                        "{rect:?}"
                    );
                    assert!(rect.bottom() <= c.height + 0.001, "{rect:?}");
                }
                assert!(!overlaps(c.label, c.primary));
                assert!(!overlaps(c.primary, c.view.unwrap()));
            }
            // No View button: still stacks when narrow.
            let c = update_controls(240.0 * zoom, zoom, false);
            assert!(c.view.is_none());
            assert_eq!(c.label.width, 240.0 * zoom);
        }
    }

    #[test]
    fn slider_fill_meets_the_thumb_edge_at_the_ends() {
        for zoom in ZOOMS {
            let track = Rect::new(10.0 * zoom, 0.0, 460.0 * zoom, 18.0 * zoom);
            let slider = Slider {
                track,
                thumb_d: 18.0 * zoom,
                min: 90.0,
                max: 150.0,
                step: 1.0,
            };
            let bar = Rect::new(track.left(), 6.0 * zoom, track.width, 6.0 * zoom);
            // Minimum: no accent sliver. Maximum: filled right up to
            // the thumb, which covers the rest of the bar.
            assert_eq!(slider.filled_rect(bar, 90.0).width, 0.0, "z{zoom}");
            let full = slider.filled_rect(bar, 150.0);
            assert!((full.right() - slider.thumb_rect(150.0).left()).abs() < 0.001);
            assert!((slider.thumb_rect(150.0).right() - bar.right()).abs() < 0.001);
            let mid = slider.filled_rect(bar, 120.0);
            assert!((mid.right() - slider.thumb_rect(120.0).left()).abs() < 0.001);
            assert_eq!(mid.top(), bar.top());
            assert_eq!(mid.height, bar.height);
        }
    }

    #[test]
    fn popup_edges_align_with_the_anchor_when_unclamped() {
        for zoom in ZOOMS {
            let window = Rect::new(0.0, 0.0, 1280.0, 800.0);
            let anchor = Rect::new(200.0 * zoom, 100.0 * zoom, 180.0 * zoom, 0.0);
            let menu = place_popup(window, anchor, 240.0 * zoom, 300.0 * zoom, 8.0 * zoom);
            assert_eq!(menu.left(), anchor.left());
            assert_eq!(menu.top(), anchor.bottom());
            // Overflow right: right edges align. Overflow bottom: the
            // menu's bottom meets the anchor's top.
            let anchor = Rect::new(1100.0, 700.0, 100.0, 32.0);
            let menu = place_popup(window, anchor, 240.0 * zoom, 300.0 * zoom, 8.0 * zoom);
            assert!(inside(menu, window));
            if zoom == 1.0 {
                assert_eq!(menu.right(), anchor.right());
                assert_eq!(menu.bottom(), anchor.top());
            }
        }
    }

    #[test]
    fn command_bar_gaps_are_exact_and_collapse_is_monotonic() {
        let groups = [
            Group {
                full_w: 190.0,
                min_w: 110.0,
                priority: 3,
            },
            Group {
                full_w: 228.0,
                min_w: 132.0,
                priority: 4,
            },
            Group {
                full_w: 110.0,
                min_w: 110.0,
                priority: 2,
            },
            Group {
                full_w: 150.0,
                min_w: 40.0,
                priority: 1,
            },
            Group {
                full_w: 32.0,
                min_w: 32.0,
                priority: 5,
            },
        ];
        for zoom in ZOOMS {
            let scaled: Vec<Group> = groups
                .iter()
                .map(|g| Group {
                    full_w: g.full_w * zoom,
                    min_w: g.min_w * zoom,
                    priority: g.priority,
                })
                .collect();
            let mut previous_alive = usize::MAX;
            for bar_w in (200..=900).rev().step_by(7) {
                let bar = Rect::new(0.0, 0.0, bar_w as f32 * zoom, 40.0 * zoom);
                let rects = command_bar(bar, &scaled, 12.0 * zoom);
                let live: Vec<Rect> = rects.iter().copied().filter(|r| r.width > 0.0).collect();
                // Narrowing never resurrects a collapsed group.
                assert!(live.len() <= previous_alive, "bar {bar_w} z{zoom}");
                previous_alive = live.len();
                for pair in live.windows(2) {
                    assert!(
                        (pair[1].left() - pair[0].right() - 12.0 * zoom).abs() < 0.01,
                        "gap {} bar {bar_w} z{zoom}",
                        pair[1].left() - pair[0].right()
                    );
                }
                if let Some(last) = live.last() {
                    assert!(last.right() <= bar.right() + 0.01);
                }
                // Overflow (priority 5) and view (4) never collapse.
                assert!(rects[4].width > 0.0 && rects[1].width > 0.0);
            }
        }
    }

    #[test]
    fn status_hide_order_is_strictly_by_priority() {
        // The greedy-packing trap: a narrow low-priority item fits the
        // leftover after a wider higher-priority one hides.
        let items = [
            StatusItem {
                width: 60.0,
                priority: 3,
            },
            StatusItem {
                width: 50.0,
                priority: 2,
            },
            StatusItem {
                width: 40.0,
                priority: 1,
            },
        ];
        assert_eq!(status_visible(&items, 100.0, 0.0), [true, false, false]);
        assert_eq!(status_visible(&items, 110.0, 0.0), [true, true, false]);
        assert_eq!(status_visible(&items, 150.0, 0.0), [true, true, true]);
        // Monotonic at every width and zoom: a visible item implies
        // every higher-priority item is visible.
        let items = [
            StatusItem {
                width: 90.0,
                priority: 7,
            },
            StatusItem {
                width: 90.0,
                priority: 6,
            },
            StatusItem {
                width: 80.0,
                priority: 4,
            },
            StatusItem {
                width: 80.0,
                priority: 3,
            },
            StatusItem {
                width: 70.0,
                priority: 2,
            },
            StatusItem {
                width: 60.0,
                priority: 5,
            },
            StatusItem {
                width: 70.0,
                priority: 1,
            },
        ];
        for zoom in ZOOMS {
            let scaled: Vec<StatusItem> = items
                .iter()
                .map(|i| StatusItem {
                    width: i.width * zoom,
                    priority: i.priority,
                })
                .collect();
            for available in (0..=800).step_by(13) {
                let visible = status_visible(&scaled, available as f32 * zoom, 16.0 * zoom);
                for (i, item) in scaled.iter().enumerate() {
                    if visible[i] {
                        for (j, other) in scaled.iter().enumerate() {
                            if other.priority > item.priority {
                                assert!(visible[j], "z{zoom} avail {available}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn focus_ring_shows_for_keyboard_not_mouse() {
        let mut focus = FocusVisible::default();
        assert!(!focus.is_visible());
        // Tab / arrows show it; a mouse click hides it again; the
        // next arrow key (e.g. on a slider just clicked) shows it.
        focus.keyboard();
        assert!(focus.is_visible());
        focus.mouse();
        assert!(!focus.is_visible());
        focus.keyboard();
        assert!(focus.is_visible());
    }

    #[test]
    fn slider_focus_ring_clears_every_label_at_every_zoom() {
        for zoom in ZOOMS {
            let g = slider_row_geometry(
                100.0,
                200.0,
                460.0 * zoom,
                34.0 * zoom,
                28.0 * zoom,
                28.0 * zoom,
                zoom,
            );
            let ring = focus_ring(g.track, zoom);
            for label in [g.label, g.value, g.low, g.high] {
                assert!(
                    !overlaps(ring, label),
                    "z{zoom} ring {ring:?} label {label:?}"
                );
            }
            // Clear gaps, not just non-overlap: 4 points above and
            // below the ring before any label text.
            assert!(
                ring.top() - g.label.bottom() >= 4.0 * zoom - 0.001,
                "z{zoom}"
            );
            assert!(g.low.top() - ring.bottom() >= 4.0 * zoom - 0.001, "z{zoom}");
            // The pointer hit rect is taller than the ring: clicking
            // near the labels still grabs the slider, but the ring
            // never paints there. Rebuilding the track from the hit
            // rect (what the painter does) gives the same ring.
            assert!(g.hit.height > ring.height);
            assert_eq!(slider_track_from_hit(g.hit, zoom), g.track);
        }
    }

    #[test]
    fn check_and_versions_focus_rings_clear_their_text_at_every_zoom() {
        for zoom in ZOOMS {
            let row = Rect::new(0.0, 0.0, 460.0 * zoom, 52.0 * zoom);
            let (label, desc, switch) = check_row_geometry(row, zoom);
            let ring = focus_ring(switch, zoom);
            assert!(!overlaps(ring, label), "z{zoom}");
            assert!(!overlaps(ring, desc), "z{zoom}");
            assert!(ring.left() - label.right() >= 6.0 * zoom - 0.001, "z{zoom}");

            let row = Rect::new(0.0, 0.0, 412.0 * zoom, 44.0 * zoom);
            let (label, size, button) = versions_row_geometry(row, 42.0 * zoom, zoom);
            let ring = focus_ring(button, zoom);
            assert!(!overlaps(ring, label), "z{zoom}");
            assert!(!overlaps(ring, size), "z{zoom}");
        }
    }
}
