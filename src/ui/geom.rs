//! Points, sizes and rectangles in Folio's own units. A unit is a point of
//! the screen (1/96 inch, one pixel at the usual 96 dpi); the drawing device
//! scales it when the screen is denser.
//!
//! These are plain numbers, with no Windows types in them, so layout maths
//! can be tested without a device. Text measurements come back from
//! DirectWrite in [`crate::sys::text::Rect`] (left, top, right, bottom); a
//! rectangle here is a position and a size.

/// A place on a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    /// The same point moved by (`dx`, `dy`).
    pub fn offset(self, dx: f32, dy: f32) -> Point {
        Point {
            x: self.x + dx,
            y: self.y + dy,
        }
    }

    /// Where this point lands when painted scaled by `scale` around
    /// `centre` and moved down by `dy` — the appear animation menus
    /// and dialogs use. Hit rectangles go through the same map, so
    /// what is clicked is what is seen while it animates.
    pub fn scaled_about(self, centre: Point, scale: f32, dy: f32) -> Point {
        Point {
            x: centre.x + (self.x - centre.x) * scale,
            y: centre.y + (self.y - centre.y) * scale + dy,
        }
    }

    /// The inverse of [`Point::scaled_about`]: a screen point in the
    /// unscaled coordinates the painter is drawing in, so hover
    /// tests agree with the scaled paint.
    pub fn unscaled_about(self, centre: Point, scale: f32, dy: f32) -> Point {
        if scale <= 0.0 || !scale.is_finite() {
            return self;
        }
        Point {
            x: centre.x + (self.x - centre.x) / scale,
            y: centre.y + (self.y - dy - centre.y) / scale,
        }
    }
}

/// A width and a height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Size = Size {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

/// A rectangle: where it starts, and how big it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_ltrb(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }

    pub fn left(self) -> f32 {
        self.x
    }

    pub fn top(self) -> f32 {
        self.y
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn size(self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    pub fn centre(self) -> Point {
        Point {
            x: self.x + self.width / 2.0,
            y: self.y + self.height / 2.0,
        }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// The rectangle moved by (`dx`, `dy`).
    pub fn offset(self, dx: f32, dy: f32) -> Rect {
        Rect {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    /// This rectangle as painted scaled by `scale` around `centre`
    /// and moved down by `dy` (see [`Point::scaled_about`]).
    pub fn scaled_about(self, centre: Point, scale: f32, dy: f32) -> Rect {
        let origin = Point::new(self.x, self.y).scaled_about(centre, scale, dy);
        Rect::new(origin.x, origin.y, self.width * scale, self.height * scale)
    }

    /// The rectangle grown by `by` on every side; a negative amount shrinks
    /// it, and it never grows smaller than nothing.
    pub fn inflate(self, by: f32) -> Rect {
        let width = (self.width + 2.0 * by).max(0.0);
        let height = (self.height + 2.0 * by).max(0.0);
        Rect {
            x: self.x + (self.width - width) / 2.0,
            y: self.y + (self.height - height) / 2.0,
            width,
            height,
        }
    }

    /// The rectangle shrunk by `by` on every side (a padding, in reverse).
    pub fn inset(self, by: f32) -> Rect {
        self.inflate(-by)
    }

    /// The part of both rectangles, which may be empty.
    pub fn intersect(self, other: Rect) -> Rect {
        let left = self.left().max(other.left());
        let top = self.top().max(other.top());
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            Rect::new(left, top, 0.0, 0.0)
        } else {
            Rect::from_ltrb(left, top, right, bottom)
        }
    }

    /// Whether a point is inside, counting the left and top edges but not the
    /// right and bottom ones, the way a row of pixels is counted.
    pub fn contains(self, point: Point) -> bool {
        point.x >= self.left()
            && point.x < self.right()
            && point.y >= self.top()
            && point.y < self.bottom()
    }

    /// This rectangle moved the least amount that puts it wholly inside
    /// `outer`; a rectangle larger than `outer` is pinned to its top-left
    /// (it cannot fit, but its origin stays where the eye expects it).
    pub fn clamped_inside(self, outer: Rect) -> Rect {
        let x = self
            .x
            .max(outer.left())
            .min((outer.right() - self.width).max(outer.left()));
        let y = self
            .y
            .max(outer.top())
            .min((outer.bottom() - self.height).max(outer.top()));
        Rect::new(x, y, self.width, self.height)
    }

    /// The edges rounded to whole device pixels at `scale` pixels per
    /// point. Left/right and top/bottom round independently, so two
    /// rectangles that share an edge still share it after snapping —
    /// rounding origins and sizes separately would open a one-pixel seam
    /// (or overlap) between neighbours at fractional scales.
    pub fn snapped_edges(self, scale: f32) -> Rect {
        if scale <= 0.0 || !scale.is_finite() {
            return self;
        }
        let left = snap(self.left(), scale);
        let top = snap(self.top(), scale);
        Rect::from_ltrb(
            left,
            top,
            snap(self.right(), scale).max(left),
            snap(self.bottom(), scale).max(top),
        )
    }
}

/// One coordinate rounded to the nearest device pixel at `scale` pixels
/// per point.
pub fn snap(value: f32, scale: f32) -> f32 {
    if scale <= 0.0 || !scale.is_finite() {
        return value;
    }
    (value * scale).round() / scale
}

/// The centre of the device pixel nearest `value`: where a one-pixel
/// hairline must sit to fill one pixel instead of smearing across two.
/// A line drawn exactly on a pixel boundary covers half of each neighbour.
pub fn hairline_centre(value: f32, scale: f32) -> f32 {
    if scale <= 0.0 || !scale.is_finite() {
        return value;
    }
    ((value * scale).floor() + 0.5) / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_knows_its_edges() {
        let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert_eq!(
            (rect.left(), rect.top(), rect.right(), rect.bottom()),
            (10.0, 20.0, 40.0, 60.0)
        );
        assert_eq!(rect.centre(), Point::new(25.0, 40.0));
        assert_eq!(rect.size(), Size::new(30.0, 40.0));
        assert_eq!(Rect::from_ltrb(10.0, 20.0, 40.0, 60.0), rect);
    }

    #[test]
    fn insetting_keeps_the_centre_and_stops_at_nothing() {
        let rect = Rect::new(0.0, 0.0, 100.0, 40.0);
        assert_eq!(rect.inset(10.0), Rect::new(10.0, 10.0, 80.0, 20.0));
        let nothing = rect.inset(60.0);
        assert_eq!(nothing.size(), Size::ZERO);
        assert_eq!(nothing.centre(), Point::new(50.0, 20.0));
        assert!(nothing.is_empty());
    }

    #[test]
    fn inflating_grows_back() {
        let rect = Rect::new(10.0, 10.0, 80.0, 20.0);
        assert_eq!(rect.inflate(10.0), Rect::new(0.0, 0.0, 100.0, 40.0));
        assert_eq!(rect.inflate(10.0).inset(10.0), rect);
    }

    #[test]
    fn the_shared_part_of_two_rectangles_is_their_overlap() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        let b = Rect::new(50.0, 40.0, 100.0, 20.0);
        assert_eq!(a.intersect(b), Rect::new(50.0, 40.0, 50.0, 20.0));
        assert!(a.intersect(Rect::new(200.0, 200.0, 10.0, 10.0)).is_empty());
    }

    #[test]
    fn a_point_is_inside_up_to_but_not_including_the_far_edges() {
        let rect = Rect::new(10.0, 10.0, 20.0, 20.0);
        assert!(rect.contains(Point::new(10.0, 10.0)));
        assert!(rect.contains(Point::new(29.9, 29.9)));
        assert!(!rect.contains(Point::new(30.0, 20.0)));
        assert!(!rect.contains(Point::new(20.0, 30.0)));
        assert!(!rect.contains(Point::new(9.9, 20.0)));
    }

    #[test]
    fn neighbours_sharing_an_edge_never_both_claim_it() {
        // Half-open contains: the shared edge belongs to the right/bottom
        // neighbour only, at every zoom-scaled position.
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let a = Rect::new(0.0, 0.0, 100.0 * zoom, 40.0 * zoom);
            let b = Rect::new(a.right(), 0.0, 50.0 * zoom, 40.0 * zoom);
            let below = Rect::new(0.0, a.bottom(), 100.0 * zoom, 20.0 * zoom);
            assert!(!a.contains(Point::new(a.right(), 1.0)));
            assert!(b.contains(Point::new(b.left(), 1.0)));
            assert!(!a.contains(Point::new(1.0, a.bottom())));
            assert!(below.contains(Point::new(1.0, below.top())));
            // Touching rectangles share no area.
            assert!(a.intersect(b).is_empty());
            assert!(a.intersect(below).is_empty());
        }
    }

    #[test]
    fn snapping_edges_keeps_neighbours_joined_at_fractional_scales() {
        // DPI scales (pixels per point), not app zoom: 100/125/150/175%.
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let a = Rect::new(10.3, 7.7, 100.4, 40.2);
            let b = Rect::new(a.right(), 7.7, 50.6, 40.2);
            let (a, b) = (a.snapped_edges(scale), b.snapped_edges(scale));
            assert_eq!(a.right(), b.left(), "seam at scale {scale}");
            assert_eq!(a.top(), b.top());
            // Every snapped edge is a whole device pixel.
            for edge in [a.left(), a.top(), a.right(), a.bottom()] {
                assert!((edge * scale - (edge * scale).round()).abs() < 1e-4);
            }
            // Snapping moves an edge by at most half a device pixel.
            assert!((a.left() - 10.3).abs() <= 0.5 / scale + 1e-4);
        }
        // A degenerate scale leaves the rectangle alone.
        let rect = Rect::new(1.5, 2.5, 3.5, 4.5);
        assert_eq!(rect.snapped_edges(0.0), rect);
        assert_eq!(rect.snapped_edges(f32::NAN), rect);
    }

    #[test]
    fn a_hairline_sits_in_the_middle_of_one_device_pixel() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for value in [0.0, 10.0, 10.3, 10.9, 333.33] {
                let centre = hairline_centre(value, scale);
                let device = centre * scale;
                assert!(
                    (device - device.floor() - 0.5).abs() < 1e-4,
                    "{value} at {scale} -> {centre}"
                );
                assert!((centre - value).abs() <= 0.5 / scale + 1e-4);
            }
        }
    }

    #[test]
    fn clamping_inside_moves_the_least_amount() {
        let outer = Rect::new(0.0, 0.0, 640.0, 440.0);
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let ghost = Rect::new(630.0, 430.0, 200.0 * zoom, 34.0 * zoom);
            let clamped = ghost.clamped_inside(outer);
            assert_eq!(clamped.right(), outer.right());
            assert_eq!(clamped.bottom(), outer.bottom());
            assert_eq!(clamped.size(), ghost.size());
            let inside = Rect::new(10.0, 10.0, 50.0 * zoom, 20.0 * zoom);
            assert_eq!(inside.clamped_inside(outer), inside);
        }
        // Larger than the outer rect: pinned to its top-left.
        let big = Rect::new(-5.0, -5.0, 800.0, 600.0).clamped_inside(outer);
        assert_eq!((big.left(), big.top()), (0.0, 0.0));
    }

    #[test]
    fn appear_scaling_maps_hits_onto_the_paint_and_back() {
        // Menus grow from 97% pinned at an edge, dialogs from 96%
        // settling down 12 points. A hit rect mapped through the
        // same scale must land exactly where the row is painted,
        // and the mouse mapped back must hover that row.
        for (scale, dy) in [(0.97, 0.0), (0.96, 12.0), (0.985, 6.0)] {
            let centre = Point::new(400.0, 300.0);
            let row = Rect::new(300.0, 420.0, 220.0, 34.0);
            let painted = row.scaled_about(centre, scale, dy);
            assert!((painted.width - row.width * scale).abs() < 0.001);
            assert!((painted.height - row.height * scale).abs() < 0.001);
            let painted_centre = painted.centre();
            assert!(painted.contains(painted_centre));
            let back = painted_centre.unscaled_about(centre, scale, dy);
            assert!((back.x - row.centre().x).abs() < 0.001);
            assert!((back.y - row.centre().y).abs() < 0.001);
            assert!(row.contains(back));
        }
        // Degenerate scale: the mouse stays where it is.
        let mouse = Point::new(10.0, 20.0);
        assert_eq!(mouse.unscaled_about(Point::ZERO, 0.0, 5.0), mouse);
    }

    #[test]
    fn offsetting_moves_without_resizing() {
        let rect = Rect::new(1.0, 2.0, 3.0, 4.0);
        let moved = rect.offset(10.0, -5.0);
        assert_eq!(moved, Rect::new(11.0, -3.0, 3.0, 4.0));
        assert_eq!(moved.size(), rect.size());
    }
}
