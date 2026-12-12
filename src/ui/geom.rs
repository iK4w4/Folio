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
    fn offsetting_moves_without_resizing() {
        let rect = Rect::new(1.0, 2.0, 3.0, 4.0);
        let moved = rect.offset(10.0, -5.0);
        assert_eq!(moved, Rect::new(11.0, -3.0, 3.0, 4.0));
        assert_eq!(moved.size(), rect.size());
    }
}
