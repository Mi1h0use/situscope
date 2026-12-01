//! CPU rasteriser for display lists.

use std::collections::HashMap;

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::display_list::{Color, DisplayList, Item};
use crate::fonts::{fonts, Face};

struct Glyph {
    width: usize,
    height: usize,
    /// Offset of the bitmap's left edge from the pen position.
    left: i32,
    /// Offset of the bitmap's top edge below the baseline (negative is above).
    top: i32,
    advance: f32,
    /// Coverage per pixel and colour channel (ClearType-style subpixel).
    coverage: Vec<[u8; 3]>,
}

pub struct Rasterizer {
    glyphs: HashMap<(Face, char, u32), Glyph>,
    scale: swash::scale::ScaleContext,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    pub fn new() -> Self {
        Self {
            glyphs: HashMap::new(),
            scale: swash::scale::ScaleContext::new(),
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
                    pen_style,
                } => {
                    if *width <= 1.5 {
                        let pattern = gdi_pattern(*pen_style);
                        for [x1, y1, x2, y2] in segments {
                            let a = [x1.round() as i32, y1.round() as i32];
                            let b = [x2.round() as i32, y2.round() as i32];
                            gdi_line_styled(&mut pixmap, a, b, *color, pattern);
                        }
                    } else {
                        let mut pb = PathBuilder::new();
                        for [x1, y1, x2, y2] in segments {
                            pb.move_to(*x1, *y1);
                            pb.line_to(*x2, *y2);
                        }
                        if let Some(path) = pb.finish() {
                            stroke_aliased(&mut pixmap, &path, *color, *width);
                        }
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
                        let mut paint = paint(*color);
                        paint.anti_alias = false;
                        pixmap.fill_path(
                            &path,
                            &paint,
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
                    face,
                    color,
                } => {
                    self.draw_text(&mut pixmap, *x, *y, text, *size, *face, *color);
                }
                Item::Pen {
                    points,
                    closed,
                    color,
                } => {
                    let mut pts: Vec<[i32; 2]> = points.clone();
                    if *closed && pts.len() > 2 {
                        pts.push(pts[0]);
                    }
                    for w in pts.windows(2) {
                        gdi_line(&mut pixmap, w[0], w[1], *color);
                    }
                }
                Item::Rect {
                    rect: [l, t, r, b],
                    color,
                    filled,
                } => {
                    if *filled {
                        fill_pixels(&mut pixmap, *l, *t, *r, *b, *color);
                    } else if r > l && b > t {
                        fill_pixels(&mut pixmap, *l, *t, *r, t + 1, *color);
                        fill_pixels(&mut pixmap, *l, b - 1, *r, *b, *color);
                        fill_pixels(&mut pixmap, *l, *t, l + 1, *b, *color);
                        fill_pixels(&mut pixmap, r - 1, *t, *r, *b, *color);
                    }
                }
                Item::Ellipse {
                    rect: [l, t, r, b],
                    color,
                    filled,
                } => gdi_ellipse(&mut pixmap, [*l, *t, *r, *b], *color, *filled),
                Item::PenFill { points, color } => {
                    let mut pb = PathBuilder::new();
                    for (i, [x, y]) in points.iter().enumerate() {
                        let (x, y) = (*x as f32 + 0.5, *y as f32 + 0.5);
                        if i == 0 {
                            pb.move_to(x, y);
                        } else {
                            pb.line_to(x, y);
                        }
                    }
                    pb.close();
                    if let Some(path) = pb.finish() {
                        let mut paint = paint(*color);
                        paint.anti_alias = false;
                        pixmap.fill_path(
                            &path,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
        Some(pixmap)
    }

    fn glyph(&mut self, face: Face, c: char, size: f32) -> &Glyph {
        let scale = &mut self.scale;
        self.glyphs
            .entry((face, c, size.to_bits()))
            .or_insert_with(|| render_glyph(scale, face, c, size))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        face: Face,
        color: Color,
    ) {
        if !(size >= 1.0 && x.is_finite() && y.is_finite()) {
            return;
        }
        let baseline = (y + fonts().ascent(face, size)).round() as i32;
        let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
        let mut pen = x.round();

        for c in text.chars() {
            let glyph = self.glyph(face, c, size);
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
            let passes = if face == Face::EuroScopeBold { 2 } else { 1 };
            for pass in 0..passes {
                let gx = gx + pass;
                for row in 0.max(-gy)..gh.min(ph - gy) {
                    for col in 0.max(-gx)..gw.min(pw - gx) {
                        let cov = coverage[(row * gw + col) as usize];
                        if cov == [0, 0, 0] {
                            continue;
                        }
                        let i = (((gy + row) * pw + gx + col) * 4) as usize;
                        // The scope background is opaque, so plain src-over
                        // per channel is exact and alpha stays 255.
                        for k in 0..3 {
                            let a = cov[k] as u32;
                            let dst = pixels[i + k] as u32;
                            pixels[i + k] =
                                ((color[k] as u32 * a + dst * (255 - a) + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
    }
}

/// Renders one glyph hinted, with subpixel coverage as ClearType does.
fn render_glyph(scale: &mut swash::scale::ScaleContext, face: Face, c: char, size: f32) -> Glyph {
    use swash::scale::{Render, Source};
    use swash::zeno::Format;
    let f = fonts();
    let advance = f.advance(face, size, c);
    let empty = Glyph {
        width: 0,
        height: 0,
        left: 0,
        top: 0,
        advance,
        coverage: Vec::new(),
    };
    let Some(font) = swash::FontRef::from_index(f.loaded(face).data, 0) else {
        return empty;
    };
    let id = font.charmap().map(c);
    let mut scaler = scale
        .builder(font)
        .size(f.em(face, size))
        .hint(true)
        .build();
    let Some(image) = Render::new(&[Source::Outline])
        .format(Format::Subpixel)
        .render(&mut scaler, id)
    else {
        return empty;
    };
    let p = image.placement;
    let coverage = image
        .data
        .chunks_exact(4)
        .map(|px| [px[0], px[1], px[2]])
        .collect();
    Glyph {
        width: p.width as usize,
        height: p.height as usize,
        left: p.left,
        top: -p.top,
        advance,
        coverage,
    }
}

/// Sets one pixel, if it is on the pixmap.
fn put(pixmap: &mut Pixmap, x: i32, y: i32, color: Color) {
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    if x < 0 || y < 0 || x >= w || y >= h {
        return;
    }
    let i = ((y * w + x) * 4) as usize;
    let px = &mut pixmap.data_mut()[i..i + 4];
    px.copy_from_slice(&[color[0], color[1], color[2], 255]);
}

/// Fills the pixels with `l <= x < r` and `t <= y < b`.
fn fill_pixels(pixmap: &mut Pixmap, l: i32, t: i32, r: i32, b: i32, color: Color) {
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    for y in t.max(0)..b.min(h) {
        for x in l.max(0)..r.min(w) {
            put(pixmap, x, y, color);
        }
    }
}

/// On/off run lengths in pixels of GDI's cosmetic pen styles; empty for a
/// solid pen.
fn gdi_pattern(pen_style: u8) -> &'static [u32] {
    match pen_style {
        1 => &[18, 6],
        2 => &[3, 3],
        3 => &[9, 6, 3, 6],
        4 => &[9, 3, 3, 3, 3, 3],
        _ => &[],
    }
}

/// [`gdi_line`] with a dash pattern. Each line starts the pattern afresh.
fn gdi_line_styled(pixmap: &mut Pixmap, a: [i32; 2], b: [i32; 2], color: Color, pattern: &[u32]) {
    if pattern.is_empty() {
        gdi_line(pixmap, a, b, color);
        return;
    }
    let period: u32 = pattern.iter().sum();
    let mut step = 0u32;
    walk_line(a, b, |x, y| {
        let mut t = step % period;
        let mut on = true;
        for run in pattern {
            if t < *run {
                break;
            }
            t -= run;
            on = !on;
        }
        if on {
            put(pixmap, x, y, color);
        }
        step += 1;
    });
}

/// GDI `LineTo` with a one-pixel pen: Bresenham, end point excluded.
fn gdi_line(pixmap: &mut Pixmap, a: [i32; 2], b: [i32; 2], color: Color) {
    walk_line(a, b, |x, y| put(pixmap, x, y, color));
}

/// Visits the pixels of a line, end point excluded, skipping the parts off
/// a 32768-pixel square.
fn walk_line([x0, y0]: [i32; 2], [x1, y1]: [i32; 2], mut visit: impl FnMut(i32, i32)) {
    // Lines far off screen would take forever to walk; such lines are
    // clipped by the caller's culling in practice, so skip them here.
    let limit = 1 << 15;
    if [x0, y0, x1, y1].iter().any(|v| v.abs() > limit) {
        return;
    }
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y, mut err) = (x0, y0, dx + dy);
    while (x, y) != (x1, y1) {
        visit(x, y);
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// GDI `Ellipse` in the box `l <= x < r`, `t <= y < b`.
fn gdi_ellipse(pixmap: &mut Pixmap, [l, t, r, b]: [i32; 4], color: Color, filled: bool) {
    let (w, h) = (r - l, b - t);
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return;
    }
    let (cx, cy) = ((l + r - 1) as f64 / 2.0, (t + b - 1) as f64 / 2.0);
    let (rx, ry) = ((w - 1) as f64 / 2.0 + 0.5, (h - 1) as f64 / 2.0 + 0.5);
    let inside = |x: i32, y: i32| {
        let (u, v) = ((x as f64 - cx) / rx, (y as f64 - cy) / ry);
        u * u + v * v <= 1.0
    };
    for y in t..b {
        for x in l..r {
            if !inside(x, y) {
                continue;
            }
            // Outline: a pixel inside with a 4-neighbour outside.
            let edge =
                !inside(x - 1, y) || !inside(x + 1, y) || !inside(x, y - 1) || !inside(x, y + 1);
            if filled || edge {
                put(pixmap, x, y, color);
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

fn stroke_aliased(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: Color, width: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut paint = paint(color);
    paint.anti_alias = false;
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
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
                    segments: vec![[0.0, 10.0, 100.0, 10.0]],
                    color: [255, 0, 0],
                    width: 1.0,
                    pen_style: 0,
                },
                Item::Lines {
                    segments: vec![[0.0, 20.0, 12.0, 20.0]],
                    color: [0, 255, 0],
                    width: 1.0,
                    pen_style: 2,
                },
                Item::Text {
                    x: 5.0,
                    y: 30.0,
                    text: "ACA123 ^".into(),
                    size: 14.0,
                    face: Face::EuroScope,
                    color: [255, 255, 255],
                },
                // Entirely or partly off-screen items must not panic.
                Item::Text {
                    x: -500.0,
                    y: -500.0,
                    text: "X".into(),
                    size: 14.0,
                    face: Face::EuroScope,
                    color: [1, 1, 1],
                },
                Item::Text {
                    x: 95.0,
                    y: 55.0,
                    text: "EDGE".into(),
                    size: 14.0,
                    face: Face::Segoe,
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
        // Dotted pen: three on, three off.
        let dots: Vec<u8> = (0..12).map(|x| px(x, 20)[1]).collect();
        assert_eq!(dots, [255, 255, 255, 20, 20, 20, 255, 255, 255, 20, 20, 20]);
        let lit = (30..48)
            .flat_map(|y| (5..75).map(move |x| (x, y)))
            .filter(|&(x, y)| px(x, y)[0] > 200)
            .count();
        assert!(lit > 40, "text should light up pixels, got {lit}");
        assert!(r.render(&list, 0, 10).is_none());
    }

    #[test]
    fn gdi_primitives_exclude_right_and_bottom() {
        let mut r = Rasterizer::new();
        let list = DisplayList {
            background: [0, 0, 0],
            items: vec![
                Item::Pen {
                    points: vec![[2, 2], [6, 2]],
                    closed: false,
                    color: [255, 0, 0],
                },
                Item::Rect {
                    rect: [10, 10, 14, 13],
                    color: [0, 255, 0],
                    filled: false,
                },
                Item::Ellipse {
                    rect: [20, 20, 22, 22],
                    color: [0, 0, 255],
                    filled: false,
                },
            ],
        };
        let p = r.render(&list, 30, 30).unwrap();
        let red = |x, y| p.pixel(x, y).unwrap().red();
        assert_eq!(
            (2..8).map(|x| red(x, 2)).collect::<Vec<_>>(),
            [255, 255, 255, 255, 0, 0]
        );
        let green = |x, y| p.pixel(x, y).unwrap().green();
        assert_eq!(green(10, 10), 255);
        assert_eq!(green(13, 12), 255);
        assert_eq!(green(14, 12), 0, "right edge excluded");
        assert_eq!(green(12, 11), 0, "outline only");
        let blue = |x, y| p.pixel(x, y).unwrap().blue();
        assert_eq!([blue(20, 20), blue(21, 21), blue(22, 22)], [255, 255, 0]);
    }
}
