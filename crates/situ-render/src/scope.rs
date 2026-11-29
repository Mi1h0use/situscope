//! Builds the display list for one scope window.

use std::collections::BTreeMap;

use situ_core::asr::{Asr, Element};
use situ_core::ese::FreeText;
use situ_core::geo::{LatLon, Projection, View};
use situ_core::sector::{LineKind, SectorData};
use situ_core::store::TrafficStore;
use situ_core::symbology::{
    ElementStyle, SymbolCmd, Symbology, SYMBOL_AIRPORT, SYMBOL_FIX, SYMBOL_NDB, SYMBOL_VOR,
};

use crate::display_list::{Color, DisplayList, Face, Item};

/// How the map is drawn: EuroScope symbology settings, or neutral defaults
/// without them. Sizes are in EuroScope pixels and get multiplied by `scale`
/// so the picture keeps its proportions on high-density screens.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub scale: f32,
    pub symbology: Symbology,
    /// Rings drawn when there is no sector file.
    pub range_ring: Color,
    /// Without a display definition, point names appear above this zoom.
    pub fix_names_min_px_per_nm: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            scale: 1.0,
            symbology: Symbology::default(),
            range_ring: [40, 44, 48],
            fix_names_min_px_per_nm: 6.0,
        }
    }
}

impl Style {
    pub fn apply_symbology(&mut self, symbology: &Symbology) {
        self.symbology = symbology.clone();
    }

    /// Style of a symbology element, or a neutral default.
    pub fn element(&self, group: &str, item: &str) -> ElementStyle {
        self.symbology
            .element(group, item)
            .unwrap_or_else(|| default_element(group, item))
    }

    /// The radar background: the inactive sector colour.
    pub fn background(&self) -> Color {
        self.symbology
            .color("Sector", "inactive sector background")
            .unwrap_or([0, 0, 0])
    }

    fn symbol(&self, n: u32) -> &[SymbolCmd] {
        self.symbology.symbol(n).unwrap_or(match n {
            SYMBOL_AIRPORT => &DEFAULT_AIRPORT,
            SYMBOL_NDB => &DEFAULT_NDB,
            SYMBOL_VOR => &DEFAULT_VOR,
            _ => &DEFAULT_FIX,
        })
    }
}

/// Used when no symbology file is loaded.
fn default_element(group: &str, item: &str) -> ElementStyle {
    let g = group.to_ascii_lowercase();
    let color = match (g.as_str(), item) {
        ("geo", _) => [70, 82, 92],
        (g, _) if g.contains("artcc") => [58, 96, 128],
        ("sids" | "stars", _) => [84, 84, 60],
        ("runways", _) => [200, 200, 200],
        ("airports", _) | ("other", _) => [120, 128, 136],
        _ => [96, 104, 112],
    };
    ElementStyle {
        color,
        size: if item == "name" || item == "freetext" {
            3.0
        } else {
            1.0
        },
        pen_style: 0,
        weight: 0,
        align: 7,
    }
}

const DEFAULT_FIX: [SymbolCmd; 5] = [
    SymbolCmd::MoveTo(0, -3),
    SymbolCmd::LineTo(3, 0),
    SymbolCmd::LineTo(0, 3),
    SymbolCmd::LineTo(-3, 0),
    SymbolCmd::LineTo(0, -3),
];
const DEFAULT_VOR: [SymbolCmd; 5] = [
    SymbolCmd::MoveTo(-3, -3),
    SymbolCmd::LineTo(3, -3),
    SymbolCmd::LineTo(3, 3),
    SymbolCmd::LineTo(-3, 3),
    SymbolCmd::LineTo(-3, -3),
];
const DEFAULT_NDB: [SymbolCmd; 4] = [
    SymbolCmd::MoveTo(0, -3),
    SymbolCmd::LineTo(0, 4),
    SymbolCmd::MoveTo(-3, 0),
    SymbolCmd::LineTo(4, 0),
];
const DEFAULT_AIRPORT: [SymbolCmd; 5] = [
    SymbolCmd::MoveTo(-2, -2),
    SymbolCmd::LineTo(2, -2),
    SymbolCmd::LineTo(2, 2),
    SymbolCmd::LineTo(-2, 2),
    SymbolCmd::LineTo(-2, -2),
];

struct Batch {
    color: Color,
    width: f32,
    pen_style: u8,
    /// Segments in projected nautical miles.
    segments: Vec<[f64; 4]>,
}

struct Point {
    name: String,
    x: f64,
    y: f64,
    symbol: bool,
    label: bool,
}

struct Fill {
    color: Color,
    /// Outline in projected nautical miles.
    points: Vec<(f64, f64)>,
}

/// Sector data projected once, so a frame only has to scale and translate.
pub struct PreparedSector {
    fills: Vec<Fill>,
    batches: Vec<Batch>,
    /// With a display definition every chosen name is drawn at any zoom.
    names_always: bool,
    /// Points per symbology group, e.g. `("Fixes", SYMBOL_FIX, points)`.
    points: Vec<(&'static str, u32, Vec<Point>)>,
    labels: Vec<(Point, Option<Color>)>,
}

impl PreparedSector {
    /// Everything in the sector file.
    pub fn new(sector: &SectorData, projection: &Projection, style: &Style) -> Self {
        Self::with_selection(sector, &[], None, projection, style)
    }

    /// Only what `asr` switches on, plus the free text it picks. Without an
    /// `asr` everything in the sector file is drawn and free text is left out.
    pub fn with_selection(
        sector: &SectorData,
        free_text: &[FreeText],
        asr: Option<&Asr>,
        projection: &Projection,
        style: &Style,
    ) -> Self {
        let shows = |element: Element, name: &str, component: &str| {
            asr.is_none_or(|a| a.shows(element, name, component))
        };

        // One batch per distinct colour and width keeps draw calls low even
        // for sector files with hundreds of thousands of segments.
        let mut batches: BTreeMap<(u8, Color, u8, u8), Vec<[f64; 4]>> = BTreeMap::new();
        let mut add = |order: u8, pen: ElementStyle, color: Color, a: LatLon, b: LatLon| {
            let (x1, y1) = projection.project(a);
            let (x2, y2) = projection.project(b);
            batches
                .entry((order, color, pen.pen_style, pen.weight))
                .or_default()
                .push([x1, y1, x2, y2]);
        };
        for group in &sector.lines {
            let (order, symbology_group, element) = match group.kind {
                LineKind::Geo => (0, "Geo", Element::Geo),
                LineKind::Sid => (1, "Sids", Element::Sid),
                LineKind::Star => (1, "Stars", Element::Star),
                LineKind::Artcc => (2, "ARTCC boundary", Element::Artcc),
                LineKind::ArtccHigh => (2, "ARTCC high boundary", Element::ArtccHigh),
                LineKind::ArtccLow => (2, "ARTCC low boundary", Element::ArtccLow),
            };
            if !shows(element, &group.name, "") {
                continue;
            }
            let pen = style.element(symbology_group, "line");
            for s in &group.segments {
                add(order, pen, s.color.unwrap_or(pen.color), s.a, s.b);
            }
        }
        let runway = style.element("Runways", "centerline");
        for r in &sector.runways {
            let name = format!("{} {}-{}", r.airport, r.ident_a, r.ident_b);
            if shows(Element::Runway, &name, "centerline") {
                add(3, runway, runway.color, r.a, r.b);
            }
        }

        let fills = sector
            .regions
            .iter()
            .filter(|r| r.points.len() >= 3 && shows(Element::Region, &r.name, "polygon"))
            .map(|r| Fill {
                color: r.color.unwrap_or([48, 52, 56]),
                points: r.points.iter().map(|p| projection.project(*p)).collect(),
            })
            .collect();

        let points = |list: &[situ_core::sector::NamedPoint], element: Element| -> Vec<Point> {
            list.iter()
                .filter_map(|p| {
                    let symbol = shows(element, &p.name, "symbol");
                    let label = shows(element, &p.name, "name");
                    (symbol || label).then(|| {
                        let (x, y) = projection.project(p.pos);
                        Point {
                            name: p.name.clone(),
                            x,
                            y,
                            symbol,
                            label,
                        }
                    })
                })
                .collect()
        };
        let text = |text: &str, pos: LatLon| {
            let (x, y) = projection.project(pos);
            Point {
                name: text.to_owned(),
                x,
                y,
                symbol: false,
                label: true,
            }
        };
        let mut labels: Vec<(Point, Option<Color>)> = sector
            .labels
            .iter()
            .map(|l| (text(&l.text, l.pos), l.color))
            .collect();
        if let Some(asr) = asr {
            labels.extend(
                free_text
                    .iter()
                    .filter(|t| {
                        let name = format!("{}\\{}", t.group, t.text);
                        asr.shows(Element::FreeText, &name, "freetext")
                    })
                    .map(|t| (text(&t.text, t.pos), None)),
            );
        }
        Self {
            fills,
            names_always: asr.is_some(),
            batches: batches
                .into_iter()
                .map(|((_, color, pen_style, weight), segments)| Batch {
                    color,
                    width: weight.max(1) as f32,
                    pen_style,
                    segments,
                })
                .collect(),
            points: vec![
                (
                    "Airports",
                    SYMBOL_AIRPORT,
                    points(&sector.airports, Element::Airport),
                ),
                ("Fixes", SYMBOL_FIX, points(&sector.fixes, Element::Fix)),
                ("VORs", SYMBOL_VOR, points(&sector.vors, Element::Vor)),
                ("NDBs", SYMBOL_NDB, points(&sector.ndbs, Element::Ndb)),
            ],
            labels,
        }
    }
}

/// Builds the map and the traffic with VATCANSitu defaults, for tests and
/// previews.
pub fn build(
    sector: Option<&PreparedSector>,
    store: &TrafficStore,
    projection: &Projection,
    view: &View,
    style: &Style,
) -> DisplayList {
    let mut list = build_map(sector, view, style);
    crate::situ::draw(
        &mut list,
        store,
        projection,
        view,
        style.scale,
        &crate::situ::SituState::default(),
        0,
    );
    list
}

/// The map: sector file, or range rings without one.
pub fn build_map(sector: Option<&PreparedSector>, view: &View, style: &Style) -> DisplayList {
    let mut list = DisplayList {
        background: style.background(),
        items: Vec::new(),
    };
    let bounds = Bounds::new(view, 64.0 * style.scale);
    match sector {
        Some(sector) => draw_sector(&mut list, sector, view, style, &bounds),
        None => draw_range_rings(&mut list, view, style),
    }
    list
}

fn draw_sector(
    list: &mut DisplayList,
    sector: &PreparedSector,
    view: &View,
    style: &Style,
    bounds: &Bounds,
) {
    let s = style.scale;
    for fill in &sector.fills {
        let points: Vec<[f32; 2]> = fill
            .points
            .iter()
            .map(|&(x, y)| {
                let (sx, sy) = view.to_screen(x, y);
                [sx, sy]
            })
            .collect();
        // Skipped when wholly off screen; the rasteriser clips the rest.
        let on_screen = points.iter().any(|p| bounds.contains(p[0], p[1]))
            || points.iter().any(|p| p[0] < bounds.x0) && points.iter().any(|p| p[0] > bounds.x1)
            || points.iter().any(|p| p[1] < bounds.y0) && points.iter().any(|p| p[1] > bounds.y1);
        if on_screen && points.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            list.items.push(Item::Fill {
                points,
                color: fill.color,
            });
        }
    }
    for batch in &sector.batches {
        let segments: Vec<[f32; 4]> = batch
            .segments
            .iter()
            .filter_map(|seg| {
                let (x1, y1) = view.to_screen(seg[0], seg[1]);
                let (x2, y2) = view.to_screen(seg[2], seg[3]);
                bounds.clip([x1, y1, x2, y2])
            })
            .collect();
        if !segments.is_empty() {
            list.items.push(Item::Lines {
                segments,
                color: batch.color,
                width: batch.width * s,
                pen_style: batch.pen_style,
            });
        }
    }

    let show_names = sector.names_always || view.px_per_nm >= style.fix_names_min_px_per_nm;
    for (group, symbol_number, points) in &sector.points {
        let symbol = style.element(group, "symbol");
        let name = style.element(group, "name");
        let cmds = style.symbol(*symbol_number);
        for p in points {
            let (x, y) = view.to_screen(p.x, p.y);
            if !bounds.contains(x, y) {
                continue;
            }
            let at = (x.round() as i32, y.round() as i32);
            if p.symbol {
                draw_symbol(list, cmds, at, symbol.size * s, symbol.color);
            }
            if p.label && (show_names || *group == "Airports") {
                let cell = name.text_cell() * s;
                let (x, y) = place_text(&p.name, at, cell, &name, symbol.size * s);
                list.items.push(Item::Text {
                    x,
                    y,
                    text: p.name.clone(),
                    size: cell,
                    face: Face::EuroScope,
                    color: name.color,
                });
            }
        }
    }
    if show_names {
        let text = style.element("Other", "freetext");
        let cell = text.text_cell() * s;
        for (p, color) in &sector.labels {
            let (x, y) = view.to_screen(p.x, p.y);
            if bounds.contains(x, y) {
                let at = (x.round() as i32, y.round() as i32);
                let (x, y) = place_text(&p.name, at, cell, &text, 0.0);
                list.items.push(Item::Text {
                    x,
                    y,
                    text: p.name.clone(),
                    size: cell,
                    face: Face::EuroScope,
                    color: color.unwrap_or(text.color),
                });
            }
        }
    }
}

/// Top-left corner of a label at point `at`, following the element's
/// alignment. Text beside a symbol keeps `clearance` pixels from its centre
/// (inferred from captures: names start just past the symbol).
fn place_text(
    text: &str,
    at: (i32, i32),
    cell: f32,
    style: &ElementStyle,
    clearance: f32,
) -> (f32, f32) {
    let width = crate::fonts::fonts().width(Face::EuroScope, cell, text);
    let (fx, fy) = style.text_anchor();
    let gap = if clearance > 0.0 {
        5.0 * clearance
    } else {
        0.0
    };
    let dx = if fx == 0.0 {
        gap
    } else if fx == -1.0 {
        -gap
    } else {
        0.0
    };
    (
        (at.0 as f32 + fx * width + dx).round(),
        (at.1 as f32 + fy * cell).round(),
    )
}

/// Draws a symbology symbol centred at `at`, scaled by `scale`.
fn draw_symbol(
    list: &mut DisplayList,
    cmds: &[SymbolCmd],
    at: (i32, i32),
    scale: f32,
    color: Color,
) {
    let k = |v: i32| (v as f32 * scale).round() as i32;
    let mut path: Vec<[i32; 2]> = Vec::new();
    let flush = |path: &mut Vec<[i32; 2]>, list: &mut DisplayList| {
        if path.len() > 1 {
            list.items.push(Item::Pen {
                points: std::mem::take(path),
                closed: false,
                color,
            });
        }
        path.clear();
    };
    for cmd in cmds {
        match *cmd {
            SymbolCmd::MoveTo(x, y) => {
                flush(&mut path, list);
                path.push([at.0 + k(x), at.1 + k(y)]);
            }
            SymbolCmd::LineTo(x, y) => {
                if path.is_empty() {
                    path.push([at.0, at.1]);
                }
                path.push([at.0 + k(x), at.1 + k(y)]);
            }
            SymbolCmd::SetPixel(x, y) => {
                let (px, py) = (at.0 + k(x), at.1 + k(y));
                let size = k(1).max(1);
                list.items.push(Item::Rect {
                    rect: [px, py, px + size, py + size],
                    color,
                    filled: true,
                });
            }
        }
    }
    flush(&mut path, list);
}

/// Without sector data, rings around the projection centre give some sense
/// of scale and position.
fn draw_range_rings(list: &mut DisplayList, view: &View, style: &Style) {
    let (cx, cy) = view.to_screen(0.0, 0.0);
    let reach = (view.width.hypot(view.height)
        + (cx as f64 - view.width / 2.0).hypot(cy as f64 - view.height / 2.0))
        as f32;
    for nm in [10.0, 25.0, 50.0, 100.0, 150.0, 200.0, 300.0] {
        let radius = (nm * view.px_per_nm) as f32;
        if radius < 20.0 * style.scale || radius > reach {
            continue;
        }
        list.items.push(Item::Circle {
            cx,
            cy,
            radius,
            color: style.range_ring,
            stroke: Some(style.scale),
        });
    }
}

/// The screen rectangle grown by a margin, for culling and clipping.
struct Bounds {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Bounds {
    fn new(view: &View, margin: f32) -> Self {
        Self {
            x0: -margin,
            y0: -margin,
            x1: view.width as f32 + margin,
            y1: view.height as f32 + margin,
        }
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    /// Liang–Barsky clip. Besides culling, this keeps coordinates small:
    /// zoomed far in, a boundary segment can be millions of pixels long.
    fn clip(&self, seg: [f32; 4]) -> Option<[f32; 4]> {
        let [x1, y1, x2, y2] = seg;
        if !(x1.is_finite() && y1.is_finite() && x2.is_finite() && y2.is_finite()) {
            return None;
        }
        let (dx, dy) = (x2 - x1, y2 - y1);
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, q) in [
            (-dx, x1 - self.x0),
            (dx, self.x1 - x1),
            (-dy, y1 - self.y0),
            (dy, self.y1 - y1),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
                if t0 > t1 {
                    return None;
                }
            }
        }
        Some([x1 + t0 * dx, y1 + t0 * dy, x1 + t1 * dx, y1 + t1 * dy])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CENTER: LatLon = LatLon::new(45.0, -73.0);

    #[test]
    fn sector_lines_are_clipped_to_the_screen() {
        let sector = SectorData::parse(
            "[GEO]\nN040.00.00.000 W073.00.00.000 N050.00.00.000 W073.00.00.000\n\
             N060.00.00.000 W073.00.00.000 N061.00.00.000 W073.00.00.000\n",
        );
        let projection = Projection::new(CENTER);
        let style = Style::default();
        let prepared = PreparedSector::new(&sector, &projection, &style);
        let view = View::new(800.0, 600.0, 50.0);
        let list = build(
            Some(&prepared),
            &TrafficStore::new(),
            &projection,
            &view,
            &style,
        );
        let Item::Lines { segments, .. } = &list.items[0] else {
            panic!("{:?}", list.items)
        };
        // The far-north segment is culled, the long one is cut to the margin.
        assert_eq!(segments.len(), 1);
        let [_, y1, _, y2] = segments[0];
        assert!(y1.max(y2) <= 664.0 && y1.min(y2) >= -64.0, "{segments:?}");
    }

    #[test]
    fn display_definition_selects_what_is_drawn() {
        let sector = SectorData::parse(
            "[FIXES]\nAAAAA N045.01.00.000 W073.00.00.000\nBBBBB N045.02.00.000 W073.00.00.000\n\
             [GEO]\nSHOWN  N045.00.00.000 W073.01.00.000 N045.01.00.000 W073.01.00.000\n\
             HIDDEN N045.00.00.000 W073.02.00.000 N045.01.00.000 W073.02.00.000\n\
             [REGIONS]\nREGIONNAME APRON\n255 N045.00.00.000 W073.00.00.000\n\
             N045.00.30.000 W073.00.00.000\nN045.00.30.000 W073.00.30.000\n\
             REGIONNAME OTHER\n255 N045.00.00.000 W073.00.00.000\n\
             N045.00.30.000 W073.00.00.000\nN045.00.30.000 W073.00.30.000\n",
        );
        let free_text = [
            FreeText {
                group: "gates".into(),
                text: "11B".into(),
                pos: CENTER,
            },
            FreeText {
                group: "gates".into(),
                text: "12".into(),
                pos: CENTER,
            },
        ];
        let asr = Asr::parse(
            "Fixes:AAAAA:name\nFixes:BBBBB:symbol\nGeo:SHOWN:\n\
             Regions:APRON:polygon\nFree Text:gates\\11B:freetext\n",
        );
        let projection = Projection::new(CENTER);
        let style = Style::default();
        let prepared =
            PreparedSector::with_selection(&sector, &free_text, Some(&asr), &projection, &style);
        // Zoomed out far enough that names would be hidden without a definition.
        let view = View::new(800.0, 600.0, 1.0);
        let list = build(
            Some(&prepared),
            &TrafficStore::new(),
            &projection,
            &view,
            &style,
        );
        let fills = list
            .items
            .iter()
            .filter(|i| matches!(i, Item::Fill { .. }))
            .count();
        let segments: usize = list
            .items
            .iter()
            .map(|i| match i {
                Item::Lines { segments, .. } => segments.len(),
                _ => 0,
            })
            .sum();
        // One fix symbol, for BBBBB.
        let symbols = list
            .items
            .iter()
            .filter(|i| matches!(i, Item::Pen { .. }))
            .count();
        assert_eq!((fills, segments, symbols), (1, 1, 1));
        assert_eq!(list.texts().collect::<Vec<_>>(), ["AAAAA", "11B"]);
    }
}
