//! CPU rasteriser for display lists.

use std::collections::HashMap;

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::display_list::{Color, DisplayList, Item};

/// DejaVu Sans Mono, bundled so text looks identical on every platform.
static FONT: &[u8] = include_bytes!("../assets/DejaVuSansMono.ttf");

struct Glyph {
    width: usize,
    height: usize,
    /// Offset of the bitmap's left edge from the pen position.
    left: i32,
    /// Offset of the bitmap's top edge below the baseline (negative is above).
    top: i32,
    advance: f32,
    coverage: Vec<u8>,
}

pub struct Rasterizer {
    font: fontdue::Font,
    glyphs: HashMap<(char, u32), Glyph>,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    pub fn new() -> Self {
        let font = fontdue::Font::from_bytes(FONT, fontdue::FontSettings::default())
            .expect("bundled font is valid");
        Self {
            font,
            glyphs: HashMap::new(),
        }
    }

    /// Paints `list` into a new premultiplied RGBA pixmap.
    /// Returns `None` if either dimension is zero.
    pub fn render(&mut self, list: &DisplayList, width: u32, height: u32) -> Option<Pixmap> {
        let mut pixmap = Pixmap::new(width, height)?;
        let [r, g, b] = list.background;
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));

        for item in &list.items {
            match item {
                Item::Lines {
                    segments,
                    color,
                    width,
                } => {
                    let mut pb = PathBuilder::new();
                    for [x1, y1, x2, y2] in segments {
                        pb.move_to(*x1, *y1);
                        pb.line_to(*x2, *y2);
                    }
                    if let Some(path) = pb.finish() {
                        stroke(&mut pixmap, &path, *color, *width);
                    }
                }
                Item::Circle {
                    cx,
                    cy,
                    radius,
                    color,
                    stroke: outline,
                } => {
                    let Some(path) = PathBuilder::from_circle(*cx, *cy, *radius) else {
                        continue;
                    };
                    match outline {
                        Some(width) => stroke(&mut pixmap, &path, *color, *width),
                        None => pixmap.fill_path(
                            &path,
                            &paint(*color),
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        ),
                    }
                }
                Item::Fill { points, color } => {
                    let mut pb = PathBuilder::new();
                    for (i, [x, y]) in points.iter().enumerate() {
                        if i == 0 {
                            pb.move_to(*x, *y);
                        } else {
                            pb.line_to(*x, *y);
                        }
                    }
                    pb.close();
                    if let Some(path) = pb.finish() {
                        pixmap.fill_path(
                            &path,
                            &paint(*color),
                            FillRule::EvenOdd,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                Item::Polygon {
                    points,
                    color,
                    width,
                } => {
                    let mut pb = PathBuilder::new();
                    for (i, [x, y]) in points.iter().enumerate() {
                        if i == 0 {
                            pb.move_to(*x, *y);
                        } else {
                            pb.line_to(*x, *y);
                        }
                    }
                    pb.close();
                    if let Some(path) = pb.finish() {
                        stroke(&mut pixmap, &path, *color, *width);
                    }
                }
                Item::Text {
                    x,
                    y,
                    text,
                    size,
                    color,
                } => {
                    self.draw_text(&mut pixmap, *x, *y, text, *size, *color);
                }
            }
        }
        Some(pixmap)
    }

    /// Width in pixels of `text` at `size`.
    pub fn measure(&mut self, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.glyph(c, size).advance).sum()
    }

    fn glyph(&mut self, c: char, size: f32) -> &Glyph {
        let font = &self.font;
        self.glyphs.entry((c, size.to_bits())).or_insert_with(|| {
            let (m, coverage) = font.rasterize(c, size);
            Glyph {
                width: m.width,
                height: m.height,
                left: m.xmin,
                top: -(m.ymin + m.height as i32),
                advance: m.advance_width,
                coverage,
            }
        })
    }

    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        color: Color,
    ) {
        if !(size >= 1.0 && x.is_finite() && y.is_finite()) {
            return;
        }
        let ascent = self
            .font
            .horizontal_line_metrics(size)
            .map(|m| m.ascent)
            .unwrap_or(size * 0.8);
        let baseline = (y + ascent).round() as i32;
        let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
        let mut pen = x;

        for c in text.chars() {
            let glyph = self.glyph(c, size);
            let gx = pen.round() as i32 + glyph.left;
            let gy = baseline + glyph.top;
            pen += glyph.advance;
            if glyph.width == 0 || gx >= pw || gy >= ph {
                continue;
            }
            // Borrow of `self` ends with the copy of what the blit needs.
            let (gw, gh) = (glyph.width as i32, glyph.height as i32);
            if gx + gw <= 0 || gy + gh <= 0 {
                continue;
            }
            let coverage = &glyph.coverage;
            let pixels = pixmap.data_mut();
            for row in 0.max(-gy)..gh.min(ph - gy) {
                for col in 0.max(-gx)..gw.min(pw - gx) {
                    let a = coverage[(row * gw + col) as usize] as u32;
                    if a == 0 {
                        continue;
                    }
                    let i = (((gy + row) * pw + gx + col) * 4) as usize;
                    // The scope background is opaque, so plain src-over on
                    // RGB is exact and alpha stays 255.
                    for k in 0..3 {
                        let dst = pixels[i + k] as u32;
                        pixels[i + k] = ((color[k] as u32 * a + dst * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
        }
    }
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], 255);
    paint.anti_alias = true;
    paint
}

fn stroke(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: Color, width: f32) {
    let stroke = Stroke {
        width: width.max(0.5),
        line_cap: LineCap::Butt,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint(color), &stroke, Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paints_background_lines_and_text() {
        let mut r = Rasterizer::new();
        let list = DisplayList {
            background: [10, 20, 30],
            items: vec![
                Item::Lines {
                    segments: vec![[0.0, 10.5, 100.0, 10.5]],
                    color: [255, 0, 0],
                    width: 1.0,
                },
                Item::Text {
                    x: 5.0,
                    y: 30.0,
                    text: "ACA123 ↑".into(),
                    size: 14.0,
                    color: [255, 255, 255],
                },
                // Entirely or partly off-screen items must not panic.
                Item::Text {
                    x: -500.0,
                    y: -500.0,
                    text: "X".into(),
                    size: 14.0,
                    color: [1, 1, 1],
                },
                Item::Text {
                    x: 95.0,
                    y: 55.0,
                    text: "EDGE".into(),
                    size: 14.0,
                    color: [1, 1, 1],
                },
                Item::Circle {
                    cx: 50.0,
                    cy: 30.0,
                    radius: 0.0,
                    color: [1, 1, 1],
                    stroke: None,
                },
            ],
        };
        let p = r.render(&list, 100, 60).unwrap();
        let px = |x: u32, y: u32| {
            let c = p.pixel(x, y).unwrap();
            [c.red(), c.green(), c.blue(), c.alpha()]
        };
        assert_eq!(px(99, 0), [10, 20, 30, 255]);
        assert_eq!(px(50, 10), [255, 0, 0, 255]);
        let lit = (30..48)
            .flat_map(|y| (5..75).map(move |x| (x, y)))
            .filter(|&(x, y)| px(x, y)[0] > 200)
            .count();
        assert!(lit > 40, "text should light up pixels, got {lit}");
        assert!(r.render(&list, 0, 10).is_none());
    }

    #[test]
    fn monospace_measure() {
        let mut r = Rasterizer::new();
        let one = r.measure("A", 13.0);
        assert!(one > 5.0);
        assert!((r.measure("ACA123", 13.0) - 6.0 * one).abs() < 0.01);
    }
}
