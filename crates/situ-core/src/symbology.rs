//! Reader for EuroScope symbology settings: how each kind of map element is
//! drawn, and the pixel drawings of the map symbols.
//!
//! Element lines are `Group:Item:Colour:Size:Style:Weight:Align`. The colour
//! is a Windows COLORREF. The other fields are read as follows; the file
//! format is not documented, so these are inferred from the CZUL settings:
//! size is a scale for symbols and the font size for text, in quarters of a
//! pixel of cell height; style is a GDI pen style; weight is the pen width
//! in pixels, 0 meaning 1. Alignment, confirmed in EuroScope's symbology
//! dialog, is horizontal (left, center, right) x 6 + vertical (top, center,
//! bottom).

use std::collections::HashMap;
use std::path::Path;

use crate::sector::Rgb;
use crate::text::decode;

/// How one element is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementStyle {
    pub color: Rgb,
    pub size: f32,
    /// GDI pen style: 0 solid, 1 dash, 2 dot, 3 dash-dot, 4 dash-dot-dot.
    pub pen_style: u8,
    /// Pen width in pixels; 0 also means one pixel.
    pub weight: u8,
    pub align: u8,
}

impl ElementStyle {
    /// Text cell height in pixels for a text element.
    pub fn text_cell(&self) -> f32 {
        (self.size * 4.0).round()
    }

    /// Where text sits relative to its point, from the alignment field
    /// (horizontal x 6 + vertical, each 0, 1 or 2). Returns how far to move
    /// the text's top-left corner, as fractions of its width and height:
    /// Left Center gives (0, -0.5), the text right of the point and centred
    /// on it; Right Bottom gives (-1, -1), above and left of it.
    pub fn text_anchor(&self) -> (f32, f32) {
        let horizontal = (self.align / 6).min(2) as f32;
        let vertical = (self.align % 6).min(2) as f32;
        (-horizontal / 2.0, -vertical / 2.0)
    }
}

/// One step of a symbol drawing, in pixels from the symbol's centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolCmd {
    MoveTo(i32, i32),
    LineTo(i32, i32),
    SetPixel(i32, i32),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Symbology {
    elements: HashMap<(String, String), ElementStyle>,
    symbols: HashMap<u32, Vec<SymbolCmd>>,
}

/// Symbol numbers of the map points. The numbering is EuroScope's; which
/// number is which point is inferred from the shapes.
pub const SYMBOL_AIRPORT: u32 = 0;
pub const SYMBOL_NDB: u32 = 1;
pub const SYMBOL_VOR: u32 = 2;
pub const SYMBOL_FIX: u32 = 3;

impl Symbology {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Symbology::default();
        let mut symbol: Option<u32> = None;
        for line in text.lines() {
            let line = line.trim();
            if let Some(n) = line.strip_prefix("SYMBOL:") {
                symbol = n.trim().parse().ok();
                if let Some(n) = symbol {
                    out.symbols.entry(n).or_default();
                }
                continue;
            }
            if let Some(item) = line.strip_prefix("SYMBOLITEM:") {
                if let (Some(n), Some(cmd)) = (symbol, parse_symbol_item(item)) {
                    out.symbols.entry(n).or_default().push(cmd);
                }
                continue;
            }
            symbol = None;
            let fields: Vec<&str> = line.split(':').collect();
            if fields.len() < 3 {
                continue;
            }
            let Ok(c) = fields[2].trim().parse::<u32>() else {
                continue;
            };
            let num = |i: usize| fields.get(i).and_then(|v| v.trim().parse::<f32>().ok());
            out.elements.insert(
                (
                    fields[0].to_ascii_lowercase(),
                    fields[1].to_ascii_lowercase(),
                ),
                ElementStyle {
                    color: [
                        (c & 0xff) as u8,
                        ((c >> 8) & 0xff) as u8,
                        ((c >> 16) & 0xff) as u8,
                    ],
                    size: num(3).unwrap_or(1.0),
                    pen_style: num(4).unwrap_or(0.0) as u8,
                    weight: num(5).unwrap_or(0.0) as u8,
                    align: num(6).unwrap_or(7.0) as u8,
                },
            );
        }
        out
    }

    /// Style of e.g. `("Fixes", "name")`; names are not case sensitive.
    pub fn element(&self, group: &str, item: &str) -> Option<ElementStyle> {
        self.elements
            .get(&(group.to_ascii_lowercase(), item.to_ascii_lowercase()))
            .copied()
    }

    pub fn color(&self, group: &str, item: &str) -> Option<Rgb> {
        self.element(group, item).map(|e| e.color)
    }

    pub fn symbol(&self, n: u32) -> Option<&[SymbolCmd]> {
        self.symbols.get(&n).map(Vec::as_slice)
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }
}

fn parse_symbol_item(item: &str) -> Option<SymbolCmd> {
    let mut it = item.split_whitespace();
    let cmd = it.next()?;
    let x = it.next()?.parse().ok()?;
    let y = it.next()?.parse().ok()?;
    match cmd {
        "MOVETO" => Some(SymbolCmd::MoveTo(x, y)),
        "LINETO" => Some(SymbolCmd::LineTo(x, y)),
        "SETPIXEL" => Some(SymbolCmd::SetPixel(x, y)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_and_symbols() {
        let s = Symbology::parse(
            "SYMBOLOGY\nSYMBOLSIZE\n\
             Fixes:symbol:6391851:1.0:0:0:7\n\
             Fixes:name:6579300:3.2:0:0:1\n\
             Runways:extended centerline:3158064:3.5:2:0:7\n\
             SYMBOL:0\nSYMBOLITEM:MOVETO -1 -2\nSYMBOLITEM:LINETO 2 -2\n\
             SYMBOL:3\nSYMBOLITEM:SETPIXEL 0 -3\n\
             m_ClipArea:7\nEND\n",
        );
        assert_eq!(s.color("fixes", "Symbol"), Some([43, 136, 97]));
        let ext = s.element("Runways", "extended centerline").unwrap();
        assert_eq!((ext.color, ext.pen_style, ext.weight), ([48, 48, 48], 2, 0));
        assert_eq!(s.element("Fixes", "name").unwrap().text_cell(), 13.0);
        assert_eq!(
            s.symbol(0),
            Some(&[SymbolCmd::MoveTo(-1, -2), SymbolCmd::LineTo(2, -2)][..])
        );
        assert_eq!(s.symbol(3), Some(&[SymbolCmd::SetPixel(0, -3)][..]));
        assert_eq!(
            s.element("Fixes", "name").unwrap().text_anchor(),
            (0.0, -0.5)
        );
        assert_eq!(s.color("SYMBOL", "0"), None);
        assert_eq!(s.color("m_ClipArea", "7"), None);
    }
}
