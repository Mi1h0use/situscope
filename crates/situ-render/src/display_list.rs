//! Backend-independent drawing commands, in screen pixels, painted in order.
//!
//! Two families of items. The map uses smooth, anti-aliased shapes. The
//! VATCANSitu layer (targets, tags, menus) is drawn by GDI in EuroScope, so
//! its items reproduce GDI: integer pixel coordinates, one-pixel pens without
//! anti-aliasing, and rectangles and ellipses given by their bounding box with
//! the right and bottom edges excluded.

pub use crate::fonts::Face;

pub type Color = [u8; 3];

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Unconnected line segments `[x1, y1, x2, y2]` sharing one GDI pen:
    /// aliased, `width` pixels wide, with `pen_style` as in GDI (0 solid,
    /// 1 dash, 2 dot, 3 dash-dot, 4 dash-dot-dot; one-pixel pens only).
    Lines {
        segments: Vec<[f32; 4]>,
        color: Color,
        width: f32,
        pen_style: u8,
    },
    /// A circle; `stroke` is the outline width, or `None` for a filled disc.
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        color: Color,
        stroke: Option<f32>,
    },
    /// A filled polygon through `points`, aliased like a GDI polygon.
    Fill { points: Vec<[f32; 2]>, color: Color },
    /// A closed outline through `points`.
    Polygon {
        points: Vec<[f32; 2]>,
        color: Color,
        width: f32,
    },
    /// Text with `(x, y)` at the top-left corner of the cell. `size` is the
    /// cell height in pixels, as GDI's `lfHeight` gives it.
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        face: Face,
        color: Color,
    },
    /// GDI `MoveTo`/`LineTo` through pixel `points` with a one-pixel pen.
    /// `closed` joins the last point back to the first.
    Pen {
        points: Vec<[i32; 2]>,
        closed: bool,
        color: Color,
    },
    /// GDI `Rectangle(left, top, right, bottom)`: an outline, or a solid fill
    /// of the same pixels when `filled`.
    Rect {
        rect: [i32; 4],
        color: Color,
        filled: bool,
    },
    /// GDI `Ellipse(left, top, right, bottom)`.
    Ellipse {
        rect: [i32; 4],
        color: Color,
        filled: bool,
    },
    /// A filled polygon through pixel `points`, without anti-aliasing.
    PenFill { points: Vec<[i32; 2]>, color: Color },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayList {
    pub background: Color,
    pub items: Vec<Item>,
}

impl DisplayList {
    /// Moves everything down by `dy` whole pixels.
    pub fn shift_down(&mut self, dy: i32) {
        let f = dy as f32;
        for item in &mut self.items {
            match item {
                Item::Lines { segments, .. } => {
                    for s in segments {
                        s[1] += f;
                        s[3] += f;
                    }
                }
                Item::Circle { cy, .. } => *cy += f,
                Item::Fill { points, .. } | Item::Polygon { points, .. } => {
                    for p in points {
                        p[1] += f;
                    }
                }
                Item::Text { y, .. } => *y += f,
                Item::Pen { points, .. } | Item::PenFill { points, .. } => {
                    for p in points {
                        p[1] += dy;
                    }
                }
                Item::Rect { rect, .. } | Item::Ellipse { rect, .. } => {
                    rect[1] += dy;
                    rect[3] += dy;
                }
            }
        }
    }

    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|i| match i {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }
}
