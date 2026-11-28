//! Backend-independent drawing commands, in screen pixels, painted in order.

pub type Color = [u8; 3];

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Unconnected line segments `[x1, y1, x2, y2]` sharing one style.
    Lines {
        segments: Vec<[f32; 4]>,
        color: Color,
        width: f32,
    },
    /// A circle; `stroke` is the outline width, or `None` for a filled disc.
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        color: Color,
        stroke: Option<f32>,
    },
    /// A filled polygon through `points`.
    Fill { points: Vec<[f32; 2]>, color: Color },
    /// A closed outline through `points`.
    Polygon {
        points: Vec<[f32; 2]>,
        color: Color,
        width: f32,
    },
    /// Text with `(x, y)` at the top-left corner of the first line box.
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: Color,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayList {
    pub background: Color,
    pub items: Vec<Item>,
}

impl DisplayList {
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|i| match i {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }
}
