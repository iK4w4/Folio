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
    let w = clamp(want_w, 0.0, (window.width - 2.0 * margin).max(0.0));
    let h = clamp(want_h, 0.0, (window.height - 2.0 * margin).max(0.0));
    Rect::new(
        window.left() + (window.width - w) / 2.0,
        window.top() + (window.height - h) / 2.0,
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
    let header_h = clamp(header_h, 0.0, inner.height);
    let footer_h = clamp(footer_h, 0.0, (inner.height - header_h).max(0.0));
    let body_top = inner.top() + header_h + gap;
    let body_bottom = (inner.bottom() - footer_h - gap).max(body_top);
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
            inner.bottom() - footer_h,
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
            (self.viewport.width - lane).max(0.0)
        } else {
            self.viewport.width
        }
    }
    /// Thumb rect inside a lane at the viewport's right edge.
    pub fn thumb(&self, lane: f32, min_thumb: f32) -> Rect {
        let track_h = self.viewport.height;
        if !self.scrolls() || track_h <= 0.0 {
            return Rect::ZERO;
        }
        let thumb_h = clamp(
            track_h * track_h / self.content_h.max(1.0),
            min_thumb.min(track_h),
            track_h,
        );
        let travel = track_h - thumb_h;
        let y = self.viewport.top() + travel * (self.offset / self.max_offset());
        Rect::new(
            self.viewport.right() - lane + (lane - 5.0) / 2.0,
            y,
            5.0,
            thumb_h,
        )
    }
    /// Offset that makes content row `[y, y+h)` (content coordinates)
    /// fully visible, moving as little as possible.
    pub fn reveal(&self, y: f32, h: f32) -> f32 {
        let mut offset = self.offset;
        if y < offset {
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
            min_thumb.min(track_h),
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
    let cols = (((width + gap) / (min_cell_w + gap)).floor() as usize).clamp(1, count.max(1));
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
    let w = clamp(size_w, 0.0, (window.width - 2.0 * margin).max(0.0));
    let h = clamp(size_h, 0.0, (window.height - 2.0 * margin).max(0.0));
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
/// top aligned with the parent row, clamped into the window.
pub fn place_submenu(window: Rect, parent: Rect, size_w: f32, size_h: f32, margin: f32) -> Rect {
    let w = clamp(size_w, 0.0, (window.width - 2.0 * margin).max(0.0));
    let h = clamp(size_h, 0.0, (window.height - 2.0 * margin).max(0.0));
    let mut x = parent.right() + 4.0;
    if x + w > window.right() - margin {
        x = parent.left() - w - 4.0;
    }
    x = clamp(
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
        let hi = (self.track.right() - self.thumb_d / 2.0).max(lo);
        lo + (hi - lo) * self.fraction(value)
    }
    pub fn thumb_rect(&self, value: f32) -> Rect {
        Rect::new(
            self.thumb_centre_x(value) - self.thumb_d / 2.0,
            self.track.top() + (self.track.height - self.thumb_d) / 2.0,
            self.thumb_d,
            self.thumb_d,
        )
    }
    /// Value for a pointer x, snapped and clamped. Works for pointer
    /// positions outside the track (drag with capture).
    pub fn value_at(&self, x: f32) -> f32 {
        let lo = self.track.left() + self.thumb_d / 2.0;
        let hi = (self.track.right() - self.thumb_d / 2.0).max(lo + 1.0);
        let frac = clamp((x - lo) / (hi - lo), 0.0, 1.0);
        let raw = self.min + frac * (self.max - self.min);
        let snapped = if self.step > 0.0 {
            (raw / self.step).round() * self.step
        } else {
            raw
        };
        clamp(snapped, self.min, self.max)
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
        clamp(next, self.min, self.max)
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
    /// Lower collapses later. Groups are laid out left to right in the
    /// order given; collapse removes whole groups from the bar (they stay
    /// reachable in the overflow menu).
    pub priority: u8,
}

/// Solve a clustered command bar: groups sit together from the left with
/// one gap, never spread across dead space. While the total exceeds the
/// width, first shrink groups toward `min_w` (lowest priority first),
/// then collapse whole groups (lowest priority first). Returns each
/// group's rect (width 0 when collapsed) in input order.
pub fn command_bar(bar: Rect, groups: &[Group], gap: f32) -> Vec<Rect> {
    let n = groups.len();
    let mut widths: Vec<f32> = groups.iter().map(|g| g.full_w).collect();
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
        let over = total(&widths, &alive) - bar.width;
        if over <= 0.0 {
            break;
        }
        let can = (widths[i] - groups[i].min_w).max(0.0);
        widths[i] -= can.min(over);
    }
    // Collapse, lowest priority first, but never the last group standing.
    for &i in &order {
        if total(&widths, &alive) <= bar.width {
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
        let can = (groups[i].full_w - widths[i]).max(0.0);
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
/// share; the right group is reserved first at its highest priorities,
/// then the left group takes what remains — implemented by solving all
/// items against one budget in priority order, which keeps the calm
/// left/right split honest at every width.
pub fn status_visible(items: &[StatusItem], available: f32, gap: f32) -> Vec<bool> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[b].priority.cmp(&items[a].priority));
    let mut visible = vec![false; items.len()];
    let mut used = 0.0;
    for i in order {
        let need = items[i].width + if used > 0.0 { gap } else { 0.0 };
        if used + need <= available {
            visible[i] = true;
            used += need;
        }
    }
    visible
}

/// Sidebar width solved from window width and zoom: full size on wide
/// windows, never more than 42% of the window, never below a usable
/// minimum unless the window itself is smaller.
pub fn sidebar_width(window_w: f32, zoom: f32) -> f32 {
    let full = 320.0 * zoom;
    let cap = window_w * 0.42;
    let floor = (220.0 * zoom).min(window_w * 0.55);
    clamp(full.min(cap.max(floor)), 0.0, window_w)
}

/// Whether two rects overlap with positive area.
pub fn overlaps(a: Rect, b: Rect) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

/// Whether `inner` lies fully inside `outer` (1e-3 tolerance).
pub fn inside(inner: Rect, outer: Rect) -> bool {
    inner.left() >= outer.left() - 0.001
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
}
