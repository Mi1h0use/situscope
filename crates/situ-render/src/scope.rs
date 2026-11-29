//! Builds the display list for one scope window.

use std::collections::BTreeMap;

use situ_core::asr::{Asr, Element};
use situ_core::ese::FreeText;
use situ_core::geo::{LatLon, Projection, View};
use situ_core::sector::{LineKind, SectorData};
use situ_core::store::{Track, TrafficStore};
use situ_core::symbology::Symbology;
use situ_core::tag::tag_lines;
use situ_proto::FlightPlanState;

use crate::display_list::{Color, DisplayList, Item};

/// Colours and sizes. Sizes are in logical pixels and get multiplied by
/// `scale` so the picture looks the same on high-density screens.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub scale: f32,
    pub background: Color,
    pub geo: Color,
    pub boundary: Color,
    pub procedure: Color,
    pub runway: Color,
    pub region: Color,
    pub fix: Color,
    pub fix_name: Color,
    pub navaid: Color,
    pub navaid_name: Color,
    pub airport: Color,
    pub airport_name: Color,
    pub label: Color,
    pub range_ring: Color,
    pub target: Color,
    pub target_assumed: Color,
    pub target_pending: Color,
    pub history: Color,
    pub font_size: f32,
    pub label_font_size: f32,
    /// Length of the velocity vector, in minutes of flight.
    pub vector_minutes: f64,
    /// Fix and navaid names appear above this zoom level.
    pub fix_names_min_px_per_nm: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            scale: 1.0,
            background: [0, 0, 0],
            geo: [70, 82, 92],
            boundary: [58, 96, 128],
            procedure: [84, 84, 60],
            runway: [200, 200, 200],
            region: [48, 52, 56],
            fix: [96, 104, 112],
            fix_name: [96, 104, 112],
            navaid: [96, 104, 112],
            navaid_name: [96, 104, 112],
            airport: [120, 128, 136],
            airport_name: [120, 128, 136],
            label: [120, 128, 136],
            range_ring: [40, 44, 48],
            target: [110, 200, 120],
            target_assumed: [240, 240, 240],
            target_pending: [255, 190, 60],
            history: [90, 130, 95],
            font_size: 13.0,
            label_font_size: 11.0,
            vector_minutes: 1.0,
            fix_names_min_px_per_nm: 6.0,
        }
    }
}

impl Style {
    /// Takes the map colours from EuroScope symbology settings. Entries the
    /// settings do not have keep their current colour.
    pub fn apply_symbology(&mut self, symbology: &Symbology) {
        let set = |target: &mut Color, group: &str, item: &str| {
            if let Some(c) = symbology.color(group, item) {
                *target = c;
            }
        };
        set(&mut self.geo, "Geo", "line");
        set(&mut self.boundary, "ARTCC boundary", "line");
        set(&mut self.procedure, "Sids", "line");
        set(&mut self.runway, "Runways", "centerline");
        set(&mut self.fix, "Fixes", "symbol");
        set(&mut self.fix_name, "Fixes", "name");
        set(&mut self.navaid, "VORs", "symbol");
        set(&mut self.navaid_name, "VORs", "name");
        set(&mut self.airport, "Airports", "symbol");
        set(&mut self.airport_name, "Airports", "name");
        set(&mut self.label, "Other", "freetext");
    }
}

/// Altitudes outside this band are not shown. 0 means no limit on that side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AltitudeFilter {
    pub below_ft: i32,
    pub above_ft: i32,
}

impl AltitudeFilter {
    fn hides(&self, track: &Track) -> bool {
        let Some(target) = &track.target else {
            return false;
        };
        // No reported altitude, or a flight this position is working: the
        // filter never takes those off the scope.
        let mine = matches!(
            track.flight_plan.as_ref().map(|f| f.state),
            Some(
                FlightPlanState::Assumed
                    | FlightPlanState::TransferToMe
                    | FlightPlanState::TransferFromMe
            )
        );
        if !target.mode_c || mine {
            return false;
        }
        target.altitude_ft < self.below_ft
            || (self.above_ft > 0 && target.altitude_ft > self.above_ft)
    }
}

struct Batch {
    color: Color,
    width: f32,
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
    fixes: Vec<Point>,
    navaids: Vec<Point>,
    airports: Vec<Point>,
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
        let mut batches: BTreeMap<(u8, Color), Vec<[f64; 4]>> = BTreeMap::new();
        let mut add = |order: u8, color: Color, a: LatLon, b: LatLon| {
            let (x1, y1) = projection.project(a);
            let (x2, y2) = projection.project(b);
            batches
                .entry((order, color))
                .or_default()
                .push([x1, y1, x2, y2]);
        };
        for group in &sector.lines {
            let (order, default, element) = match group.kind {
                LineKind::Geo => (0, style.geo, Element::Geo),
                LineKind::Sid => (1, style.procedure, Element::Sid),
                LineKind::Star => (1, style.procedure, Element::Star),
                LineKind::Artcc => (2, style.boundary, Element::Artcc),
                LineKind::ArtccHigh => (2, style.boundary, Element::ArtccHigh),
                LineKind::ArtccLow => (2, style.boundary, Element::ArtccLow),
            };
            if !shows(element, &group.name, "") {
                continue;
            }
            for s in &group.segments {
                add(order, s.color.unwrap_or(default), s.a, s.b);
            }
        }
        for r in &sector.runways {
            let name = format!("{} {}-{}", r.airport, r.ident_a, r.ident_b);
            if shows(Element::Runway, &name, "centerline") {
                add(3, style.runway, r.a, r.b);
            }
        }

        let fills = sector
            .regions
            .iter()
            .filter(|r| r.points.len() >= 3 && shows(Element::Region, &r.name, "polygon"))
            .map(|r| Fill {
                color: r.color.unwrap_or(style.region),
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
        let mut navaids = points(&sector.vors, Element::Vor);
        navaids.extend(points(&sector.ndbs, Element::Ndb));
        Self {
            fills,
            names_always: asr.is_some(),
            batches: batches
                .into_iter()
                .map(|((order, color), segments)| Batch {
                    color,
                    width: if order == 3 { 1.5 } else { 1.0 },
                    segments,
                })
                .collect(),
            fixes: points(&sector.fixes, Element::Fix),
            navaids,
            airports: points(&sector.airports, Element::Airport),
            labels,
        }
    }
}

/// Builds everything visible in `view`.
pub fn build(
    sector: Option<&PreparedSector>,
    store: &TrafficStore,
    projection: &Projection,
    view: &View,
    style: &Style,
) -> DisplayList {
    build_filtered(
        sector,
        store,
        projection,
        view,
        style,
        AltitudeFilter::default(),
    )
}

/// Like [`build`], leaving out targets the altitude filter hides.
pub fn build_filtered(
    sector: Option<&PreparedSector>,
    store: &TrafficStore,
    projection: &Projection,
    view: &View,
    style: &Style,
    filter: AltitudeFilter,
) -> DisplayList {
    let mut list = DisplayList {
        background: style.background,
        items: Vec::new(),
    };
    let s = style.scale;
    let bounds = Bounds::new(view, 64.0 * s);

    match sector {
        Some(sector) => draw_sector(&mut list, sector, view, style, &bounds),
        None => draw_range_rings(&mut list, view, style),
    }

    // Symbols first, then tags, so a tag is never hidden under a neighbour's
    // symbol or history trail.
    let visible = visible_tracks(store, projection, view, filter, &bounds);

    for &(track, sx, sy) in &visible {
        let color = track_color(track, style);
        let target = track.target.as_ref().expect("visible tracks have a target");

        let dots = track.history.len();
        for (i, past) in track.history.iter().enumerate() {
            let (x, y) = projection.project(*past);
            let (hx, hy) = view.to_screen(x, y);
            // Older dots are smaller.
            let radius = (1.0 + 1.0 * (i + 1) as f32 / dots as f32) * s;
            list.items.push(Item::Circle {
                cx: hx,
                cy: hy,
                radius,
                color: style.history,
                stroke: None,
            });
        }

        if target.ground_speed_kt > 0 && style.vector_minutes > 0.0 {
            let ahead = LatLon::new(target.lat, target.lon).offset(
                target.track_deg as f64,
                target.ground_speed_kt as f64 * style.vector_minutes / 60.0,
            );
            let (x, y) = projection.project(ahead);
            let (vx, vy) = view.to_screen(x, y);
            list.items.push(Item::Lines {
                segments: vec![[sx, sy, vx, vy]],
                color,
                width: s,
            });
        }

        let r = 4.0 * s;
        list.items.push(Item::Polygon {
            points: vec![[sx, sy - r], [sx + r, sy], [sx, sy + r], [sx - r, sy]],
            color,
            width: 1.5 * s,
        });

        if store.asel() == Some(track.callsign.as_str()) {
            let r = ASEL_BOX * s;
            list.items.push(Item::Polygon {
                points: vec![
                    [sx - r, sy - r],
                    [sx + r, sy - r],
                    [sx + r, sy + r],
                    [sx - r, sy + r],
                ],
                color,
                width: s,
            });
        }
    }

    for &(track, sx, sy) in &visible {
        let lines = tag_lines(track, store.transition_altitude_ft());
        if lines.is_empty() {
            continue;
        }
        let color = track_color(track, style);
        let tag = TagBox::new(sx, sy, &lines, style);
        list.items.push(Item::Lines {
            segments: vec![[sx + 5.0 * s, sy - 4.0 * s, tag.x - 3.0 * s, tag.bottom]],
            color,
            width: s,
        });
        for (i, text) in lines.into_iter().enumerate() {
            list.items.push(Item::Text {
                x: tag.x,
                y: tag.top + tag.line_height * i as f32,
                text,
                size: style.font_size * s,
                color,
            });
        }
    }

    list
}

/// Half the side of the square drawn around the selected aircraft.
const ASEL_BOX: f32 = 8.0;

/// What a click at a screen position landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Symbol(String),
    Tag(String),
}

impl Hit {
    pub fn callsign(&self) -> &str {
        match self {
            Hit::Symbol(c) | Hit::Tag(c) => c,
        }
    }
}

/// Finds the aircraft drawn at screen position (`x`, `y`), with the same
/// arguments as [`build_filtered`]. Tags are drawn over symbols, so they win.
pub fn hit_test(
    store: &TrafficStore,
    projection: &Projection,
    view: &View,
    style: &Style,
    filter: AltitudeFilter,
    x: f32,
    y: f32,
) -> Option<Hit> {
    let s = style.scale;
    let bounds = Bounds::new(view, 0.0);
    let visible = visible_tracks(store, projection, view, filter, &bounds);
    // Later tracks are drawn on top, so look at them first.
    for &(track, sx, sy) in visible.iter().rev() {
        let lines = tag_lines(track, store.transition_altitude_ft());
        if lines.is_empty() {
            continue;
        }
        let tag = TagBox::new(sx, sy, &lines, style);
        if x >= tag.x - 2.0 * s && x <= tag.right && y >= tag.top && y <= tag.bottom {
            return Some(Hit::Tag(track.callsign.clone()));
        }
    }
    let reach = ASEL_BOX * s;
    visible
        .iter()
        .rev()
        .filter(|(_, sx, sy)| (x - sx).abs() <= reach && (y - sy).abs() <= reach)
        .min_by(|a, b| {
            let d = |t: &(&Track, f32, f32)| (x - t.1).hypot(y - t.2);
            d(a).total_cmp(&d(b))
        })
        .map(|(track, _, _)| Hit::Symbol(track.callsign.clone()))
}

fn visible_tracks<'a>(
    store: &'a TrafficStore,
    projection: &Projection,
    view: &View,
    filter: AltitudeFilter,
    bounds: &Bounds,
) -> Vec<(&'a Track, f32, f32)> {
    store
        .tracks()
        .filter(|track| !filter.hides(track))
        .filter_map(|track| {
            let (x, y) = projection.project(track.position()?);
            let (sx, sy) = view.to_screen(x, y);
            bounds.contains(sx, sy).then_some((track, sx, sy))
        })
        .collect()
}

/// Where a tag sits relative to its symbol, in screen pixels.
struct TagBox {
    x: f32,
    top: f32,
    bottom: f32,
    right: f32,
    line_height: f32,
}

impl TagBox {
    fn new(sx: f32, sy: f32, lines: &[String], style: &Style) -> Self {
        let s = style.scale;
        let line_height = (style.font_size * 1.2 * s).round();
        let x = sx + 16.0 * s;
        let bottom = sy - 12.0 * s;
        // The tag font is monospaced, about 0.6 em per character.
        let widest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        Self {
            x,
            top: bottom - line_height * lines.len() as f32,
            bottom,
            right: x + widest as f32 * style.font_size * 0.6 * s,
            line_height,
        }
    }
}

fn track_color(track: &Track, style: &Style) -> Color {
    match track.flight_plan.as_ref().map(|f| f.state) {
        Some(FlightPlanState::Assumed) => style.target_assumed,
        Some(FlightPlanState::TransferToMe | FlightPlanState::TransferFromMe) => {
            style.target_pending
        }
        _ => style.target,
    }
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
            });
        }
    }

    let show_names = sector.names_always || view.px_per_nm >= style.fix_names_min_px_per_nm;
    let label_size = style.label_font_size * s;
    let name = |list: &mut DisplayList, text: &str, x: f32, y: f32, color: Color| {
        list.items.push(Item::Text {
            x: x + 6.0 * s,
            y: y - label_size / 2.0,
            text: text.to_owned(),
            size: label_size,
            color,
        });
    };

    if show_names {
        for p in &sector.fixes {
            let (x, y) = view.to_screen(p.x, p.y);
            if bounds.contains(x, y) {
                if p.symbol {
                    let r = 3.0 * s;
                    list.items.push(Item::Polygon {
                        points: vec![[x, y - r], [x + r, y + r * 0.8], [x - r, y + r * 0.8]],
                        color: style.fix,
                        width: s,
                    });
                }
                if p.label {
                    name(list, &p.name, x, y, style.fix_name);
                }
            }
        }
    }
    for p in &sector.navaids {
        let (x, y) = view.to_screen(p.x, p.y);
        if bounds.contains(x, y) {
            if p.symbol {
                let r = 3.5 * s;
                list.items.push(Item::Polygon {
                    points: vec![
                        [x - r, y - r],
                        [x + r, y - r],
                        [x + r, y + r],
                        [x - r, y + r],
                    ],
                    color: style.navaid,
                    width: s,
                });
            }
            if show_names && p.label {
                name(list, &p.name, x, y, style.navaid_name);
            }
        }
    }
    for p in &sector.airports {
        let (x, y) = view.to_screen(p.x, p.y);
        if bounds.contains(x, y) {
            if p.symbol {
                list.items.push(Item::Circle {
                    cx: x,
                    cy: y,
                    radius: 3.0 * s,
                    color: style.airport,
                    stroke: Some(s),
                });
            }
            if p.label {
                name(list, &p.name, x, y, style.airport_name);
            }
        }
    }
    if show_names {
        for (p, color) in &sector.labels {
            let (x, y) = view.to_screen(p.x, p.y);
            if bounds.contains(x, y) {
                list.items.push(Item::Text {
                    x,
                    y,
                    text: p.name.clone(),
                    size: label_size,
                    color: color.unwrap_or(style.label),
                });
            }
        }
    }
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
    use situ_proto::{FlightPlan, ServerMessage, Target};

    const CENTER: LatLon = LatLon::new(45.0, -73.0);

    fn store_with(targets: &[(&str, f64, f64)]) -> TrafficStore {
        let mut store = TrafficStore::new();
        for (cs, lat, lon) in targets {
            store.apply(
                ServerMessage::Target(Target {
                    callsign: cs.to_string(),
                    lat: *lat,
                    lon: *lon,
                    altitude_ft: 12000,
                    ground_speed_kt: 300,
                    track_deg: 90.0,
                    ..Default::default()
                }),
                0.0,
            );
        }
        store
    }

    #[test]
    fn draws_visible_targets_only() {
        let store = store_with(&[("NEAR", 45.1, -73.0), ("FAR", 52.0, -60.0)]);
        let view = View::new(800.0, 600.0, 5.0);
        let list = build(
            None,
            &store,
            &Projection::new(CENTER),
            &view,
            &Style::default(),
        );
        let texts: Vec<_> = list.texts().collect();
        assert_eq!(texts, ["NEAR", "120", "300"]);
    }

    #[test]
    fn velocity_vector_points_along_track() {
        let store = store_with(&[("EAST", 45.0, -73.0)]);
        let view = View::new(800.0, 600.0, 10.0);
        let list = build(
            None,
            &store,
            &Projection::new(CENTER),
            &view,
            &Style::default(),
        );
        let vector = list
            .items
            .iter()
            .find_map(|i| match i {
                Item::Lines { segments, .. } if segments[0][0] == 400.0 => Some(segments[0]),
                _ => None,
            })
            .expect("vector from the target at screen centre");
        // 300 kt for one minute is 5 nm, 50 px to the right at 10 px/nm.
        assert!((vector[2] - 450.0).abs() < 0.5, "{vector:?}");
        assert!((vector[3] - 300.0).abs() < 0.5, "{vector:?}");
    }

    #[test]
    fn assumed_tracks_use_their_own_colour() {
        let mut store = store_with(&[("MINE", 45.0, -73.0)]);
        store.apply(
            ServerMessage::FlightPlan(FlightPlan {
                callsign: "MINE".into(),
                state: FlightPlanState::Assumed,
                ..Default::default()
            }),
            0.0,
        );
        let style = Style::default();
        let view = View::new(800.0, 600.0, 10.0);
        let list = build(None, &store, &Projection::new(CENTER), &view, &style);
        assert!(list.items.iter().any(|i| matches!(
            i,
            Item::Text { text, color, .. } if text == "MINE" && *color == style.target_assumed
        )));
    }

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
        // One fix symbol: the triangle for BBBBB.
        let symbols = list
            .items
            .iter()
            .filter(|i| matches!(i, Item::Polygon { .. }))
            .count();
        assert_eq!((fills, segments, symbols), (1, 1, 1));
        assert_eq!(list.texts().collect::<Vec<_>>(), ["AAAAA", "11B"]);
    }

    #[test]
    fn altitude_filter_spares_assumed_flights() {
        let mut store = store_with(&[("LOW", 45.0, -73.0), ("MINE", 45.1, -73.0)]);
        store.apply(
            ServerMessage::FlightPlan(FlightPlan {
                callsign: "MINE".into(),
                state: FlightPlanState::Assumed,
                ..Default::default()
            }),
            0.0,
        );
        let view = View::new(800.0, 600.0, 10.0);
        let filter = AltitudeFilter {
            below_ft: 15000,
            above_ft: 0,
        };
        let list = build_filtered(
            None,
            &store,
            &Projection::new(CENTER),
            &view,
            &Style::default(),
            filter,
        );
        let texts: Vec<_> = list.texts().collect();
        assert!(
            texts.contains(&"MINE") && !texts.contains(&"LOW"),
            "{texts:?}"
        );
    }

    #[test]
    fn clicks_find_symbols_and_tags() {
        let store = store_with(&[("ONE", 45.0, -73.0), ("TWO", 45.0, -72.5)]);
        let projection = Projection::new(CENTER);
        let view = View::new(800.0, 600.0, 4.0);
        let style = Style::default();
        let filter = AltitudeFilter::default();
        let hit = |x, y| hit_test(&store, &projection, &view, &style, filter, x, y);

        // ONE is in the middle of the scope; its tag is up and to the right.
        assert_eq!(hit(402.0, 301.0), Some(Hit::Symbol("ONE".into())));
        assert_eq!(hit(420.0, 280.0), Some(Hit::Tag("ONE".into())));
        assert_eq!(hit(380.0, 330.0), None);
        assert_eq!(hit(10.0, 10.0), None);
        // Hidden by the filter means not clickable either.
        let high = AltitudeFilter {
            below_ft: 20000,
            above_ft: 0,
        };
        assert_eq!(
            hit_test(&store, &projection, &view, &style, high, 402.0, 301.0),
            None
        );
    }

    #[test]
    fn asel_gets_a_box() {
        let mut store = store_with(&[("ONE", 45.0, -73.0)]);
        let projection = Projection::new(CENTER);
        let view = View::new(800.0, 600.0, 4.0);
        let style = Style::default();
        let polygons = |store: &TrafficStore| {
            build(None, store, &projection, &view, &style)
                .items
                .iter()
                .filter(|i| matches!(i, Item::Polygon { .. }))
                .count()
        };
        assert_eq!(polygons(&store), 1);
        store.apply(
            ServerMessage::Asel(situ_proto::Asel {
                callsign: "ONE".into(),
            }),
            0.0,
        );
        assert_eq!(polygons(&store), 2);
    }
}
