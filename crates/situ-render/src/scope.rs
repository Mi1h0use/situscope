//! Builds the display list for one scope window.

use std::collections::BTreeMap;

use situ_core::geo::{LatLon, Projection, View};
use situ_core::sector::{LineKind, SectorData};
use situ_core::store::{Track, TrafficStore};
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
    pub fix: Color,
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
            fix: [96, 104, 112],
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
}

/// Sector data projected once, so a frame only has to scale and translate.
pub struct PreparedSector {
    batches: Vec<Batch>,
    fixes: Vec<Point>,
    navaids: Vec<Point>,
    airports: Vec<Point>,
    labels: Vec<(Point, Option<Color>)>,
}

impl PreparedSector {
    pub fn new(sector: &SectorData, projection: &Projection, style: &Style) -> Self {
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
            let (order, default) = match group.kind {
                LineKind::Geo => (0, style.geo),
                LineKind::Sid | LineKind::Star => (1, style.procedure),
                LineKind::Artcc | LineKind::ArtccHigh | LineKind::ArtccLow => (2, style.boundary),
            };
            for s in &group.segments {
                add(order, s.color.unwrap_or(default), s.a, s.b);
            }
        }
        for r in &sector.runways {
            add(3, style.runway, r.a, r.b);
        }

        let point = |name: &str, pos: LatLon| {
            let (x, y) = projection.project(pos);
            Point {
                name: name.to_owned(),
                x,
                y,
            }
        };
        Self {
            batches: batches
                .into_iter()
                .map(|((order, color), segments)| Batch {
                    color,
                    width: if order == 3 { 1.5 } else { 1.0 },
                    segments,
                })
                .collect(),
            fixes: sector.fixes.iter().map(|p| point(&p.name, p.pos)).collect(),
            navaids: sector
                .vors
                .iter()
                .chain(&sector.ndbs)
                .map(|p| point(&p.name, p.pos))
                .collect(),
            airports: sector
                .airports
                .iter()
                .map(|p| point(&p.name, p.pos))
                .collect(),
            labels: sector
                .labels
                .iter()
                .map(|l| (point(&l.text, l.pos), l.color))
                .collect(),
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
    let visible: Vec<(&Track, f32, f32)> = store
        .tracks()
        .filter_map(|track| {
            let (x, y) = projection.project(track.position()?);
            let (sx, sy) = view.to_screen(x, y);
            bounds.contains(sx, sy).then_some((track, sx, sy))
        })
        .collect();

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
    }

    let line_height = (style.font_size * 1.2 * s).round();
    for &(track, sx, sy) in &visible {
        let lines = tag_lines(track, store.transition_altitude_ft());
        if lines.is_empty() {
            continue;
        }
        let color = track_color(track, style);
        let tag_x = sx + 16.0 * s;
        let tag_bottom = sy - 12.0 * s;
        let tag_top = tag_bottom - line_height * lines.len() as f32;
        list.items.push(Item::Lines {
            segments: vec![[sx + 5.0 * s, sy - 4.0 * s, tag_x - 3.0 * s, tag_bottom]],
            color,
            width: s,
        });
        for (i, text) in lines.into_iter().enumerate() {
            list.items.push(Item::Text {
                x: tag_x,
                y: tag_top + line_height * i as f32,
                text,
                size: style.font_size * s,
                color,
            });
        }
    }

    list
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

    let show_names = view.px_per_nm >= style.fix_names_min_px_per_nm;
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
                let r = 3.0 * s;
                list.items.push(Item::Polygon {
                    points: vec![[x, y - r], [x + r, y + r * 0.8], [x - r, y + r * 0.8]],
                    color: style.fix,
                    width: s,
                });
                name(list, &p.name, x, y, style.fix);
            }
        }
    }
    for p in &sector.navaids {
        let (x, y) = view.to_screen(p.x, p.y);
        if bounds.contains(x, y) {
            let r = 3.5 * s;
            list.items.push(Item::Polygon {
                points: vec![
                    [x - r, y - r],
                    [x + r, y - r],
                    [x + r, y + r],
                    [x - r, y + r],
                ],
                color: style.fix,
                width: s,
            });
            if show_names {
                name(list, &p.name, x, y, style.fix);
            }
        }
    }
    for p in &sector.airports {
        let (x, y) = view.to_screen(p.x, p.y);
        if bounds.contains(x, y) {
            list.items.push(Item::Circle {
                cx: x,
                cy: y,
                radius: 3.0 * s,
                color: style.label,
                stroke: Some(s),
            });
            name(list, &p.name, x, y, style.label);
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
}
