//! The icons of the window, as lucide drew them in 1.1.0.
//!
//! Each icon is a list of paths in lucide's 24x24 view box: straight lines and
//! cubic Beziers, stroked 2 units wide with round caps and joins, plus the few
//! solid parts (the dots of the palette icon). [`IconSet`] turns each path
//! into a Direct2D geometry once and reuses it at every size, by drawing under
//! a scale transform - so a 14 px toolbar icon and a 24 px one share the same
//! geometry and differ only in the transform and the effective stroke width.
//!
//! The path data itself is generated into `icons_data.rs` from the pinned
//! lucide package (`tools/gen_icons.py`); this module is the part that knows
//! how to paint it.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_WINDING,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Factory, ID2D1GeometrySink, ID2D1PathGeometry,
    ID2D1StrokeStyle,
};
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use crate::sys::draw::{Color, Painter};
use crate::ui::geom::{Point, Rect};
use crate::ui::icons_data;

/// The width and height of the view box every icon is drawn in.
pub const VIEW_BOX: f32 = 24.0;

/// The width of lucide's stroke, in view-box units (CSS `stroke-width: 2`).
pub const STROKE_WIDTH: f32 = 2.0;

/// One move, one line, one cubic, or the end of a closed path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(Point),
    Line(Point),
    /// Two control points and the end point.
    Cubic([Point; 3]),
    Close,
}

/// One path of an icon, and whether it is stroked or filled.
#[derive(Debug)]
pub struct IconPart {
    pub filled: bool,
    pub segments: &'static [Seg],
}

/// One icon's name and its paths.
#[derive(Debug)]
pub struct IconDef {
    pub name: &'static str,
    pub parts: &'static [IconPart],
}

macro_rules! icons {
    ($($variant:ident),* $(,)?) => {
        /// Every icon 1.1.0 uses. The order matches `icons_data::ALL`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($variant),*
        }

        impl Icon {
            /// Every icon, for tests and for drawing a whole sheet.
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),*];
        }
    };
}

icons! {
    X, Send, HardDrive, Zap, Lock, Trash2, Edit3, Info, Pin, PinOff, FolderInput,
    Copy, Files, Download, RotateCcw, Edit2, Undo2, Redo2, Eye, Columns, Check,
    Loader2, Sparkles, Scissors, ClipboardPaste, Maximize, Minimize, Upload,
    AlertTriangle, MoreHorizontal, Bold, Italic, Strikethrough, Heading1,
    Heading2, Heading3, List, ListOrdered, ListChecks, Quote, Code, SquareCode,
    Link2, Image, Minus, History, Search, ChevronUp, ChevronDown, Replace,
    RefreshCw, FileWarning, Folder, FolderPlus, Inbox, Archive, Plus, Keyboard,
    FileText, SearchX, Wrench, Moon, Sun, ZoomIn, CheckCircle2, Palette,
    FolderOpen, Type, Square, Settings, HelpCircle, ArrowUpDown,
}

impl Icon {
    /// The path data for this icon.
    pub fn data(self) -> &'static IconDef {
        icons_data::ALL[self as usize]
    }

    /// The lucide name, as the source package spells it.
    pub fn name(self) -> &'static str {
        self.data().name
    }
}

/// A path built once and drawn at any size.
struct IconShape {
    filled: bool,
    geometry: ID2D1PathGeometry,
}

/// Builds and caches icon geometry, and paints icons through a [`Painter`].
/// One set belongs to one window's drawing device.
pub struct IconSet {
    factory: ID2D1Factory,
    stroke: ID2D1StrokeStyle,
    shapes: HashMap<Icon, Vec<IconShape>>,
}

impl IconSet {
    /// A set that builds its geometry with the factory `painter` draws
    /// through (a second factory would reject the device's geometry).
    pub fn new(painter: &Painter) -> Result<IconSet> {
        let factory = unsafe { painter.context().GetFactory() }?;
        let properties = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let stroke = unsafe { factory.CreateStrokeStyle(&properties, None) }?;
        Ok(IconSet {
            factory,
            stroke,
            shapes: HashMap::new(),
        })
    }

    /// Draws `icon` in `rect` in `color`, upright.
    pub fn draw(
        &mut self,
        painter: &mut Painter,
        icon: Icon,
        rect: Rect,
        color: Color,
    ) -> Result<()> {
        self.draw_turned(painter, icon, rect, color, 0.0)
    }

    /// Draws `icon` in `rect`, turned `degrees` clockwise about its centre
    /// (the title bar's restore glyph is the copy icon turned half round).
    pub fn draw_turned(
        &mut self,
        painter: &mut Painter,
        icon: Icon,
        rect: Rect,
        color: Color,
        degrees: f32,
    ) -> Result<()> {
        if rect.is_empty() || rect.width.min(rect.height) < 1.0 {
            return Ok(());
        }
        if !self.shapes.contains_key(&icon) {
            self.shapes.insert(icon, self.build(icon)?);
        }
        let shapes = &self.shapes[&icon];
        let brush = painter.brush(color)?;
        let context = painter.context();
        let (sin, cos) = degrees.to_radians().sin_cos();
        let scale = rect.width.min(rect.height) / VIEW_BOX;
        let centre = rect.centre();
        let half = VIEW_BOX / 2.0;
        // The icon's own transform is composed with whatever transform the
        // caller had (window scale and zoom), and that transform is put
        // back after: resetting to identity would unscale the whole frame.
        let mut previous = Matrix3x2::identity();
        unsafe { context.GetTransform(&mut previous) };
        let own = Matrix3x2 {
            m11: scale * cos,
            m12: scale * sin,
            m21: -scale * sin,
            m22: scale * cos,
            m31: centre.x - (scale * cos * half - scale * sin * half),
            m32: centre.y - (scale * sin * half + scale * cos * half),
        };
        let transform = own * previous;
        unsafe { context.SetTransform(&transform) };
        for shape in shapes {
            if shape.filled {
                unsafe { context.FillGeometry(&shape.geometry, &brush, None) };
            } else {
                unsafe {
                    context.DrawGeometry(&shape.geometry, &brush, STROKE_WIDTH, Some(&self.stroke))
                };
            }
        }
        unsafe { context.SetTransform(&previous) };
        Ok(())
    }

    fn build(&self, icon: Icon) -> Result<Vec<IconShape>> {
        icon.data()
            .parts
            .iter()
            .map(|part| {
                let geometry = unsafe { self.factory.CreatePathGeometry() }?;
                self.fill_geometry(&geometry, part)?;
                Ok(IconShape {
                    filled: part.filled,
                    geometry,
                })
            })
            .collect()
    }

    fn fill_geometry(&self, geometry: &ID2D1PathGeometry, part: &IconPart) -> Result<()> {
        let sink: ID2D1GeometrySink = unsafe { geometry.Open() }?;
        let begin = if part.filled {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        let mut open = false;
        unsafe {
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            for segment in part.segments {
                match *segment {
                    Seg::Move(point) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(vector(point), begin);
                        open = true;
                    }
                    Seg::Line(point) => sink.AddLine(vector(point)),
                    Seg::Cubic([one, two, three]) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: vector(one),
                        point2: vector(two),
                        point3: vector(three),
                    }),
                    Seg::Close => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        }
        unsafe { sink.Close() }?;
        Ok(())
    }
}

fn vector(point: Point) -> Vector2 {
    Vector2 {
        x: point.x,
        y: point.y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_its_own_path_data() {
        assert_eq!(Icon::ALL.len(), icons_data::ALL.len());
        for icon in Icon::ALL {
            assert_eq!(icon.data().name, format!("{icon:?}"));
            assert!(
                !icon.data().parts.is_empty(),
                "{} has no parts",
                icon.name()
            );
        }
    }

    #[test]
    fn every_path_starts_at_a_point_and_stays_in_the_view_box() {
        for icon in Icon::ALL {
            for part in icon.data().parts {
                let first = part.segments.first().expect("a part without segments");
                assert!(
                    matches!(first, Seg::Move(_)),
                    "{} does not start with a move",
                    icon.name()
                );
                for segment in part.segments {
                    let points: &[Point] = match segment {
                        Seg::Move(point) | Seg::Line(point) => std::slice::from_ref(point),
                        Seg::Cubic(points) => points,
                        Seg::Close => &[],
                    };
                    for point in points {
                        assert!(point.x.is_finite() && point.y.is_finite());
                        assert!(
                            (-2.0..=26.0).contains(&point.x) && (-2.0..=26.0).contains(&point.y),
                            "{} leaves the view box at {point:?}",
                            icon.name()
                        );
                    }
                }
            }
        }
    }
}
