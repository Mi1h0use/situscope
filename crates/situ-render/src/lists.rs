//! EuroScope's flight-plan lists (SIL, SEL, DEP, ARR, FP): which aircraft
//! each holds, what its columns show, and how a list is drawn.
//!
//! Geometry was measured from lossless captures of EuroScope 3.2: columns
//! are 8 pixels per character with 2 pixels between them, rows 13 pixels.

use situ_core::lists::{Column, KeyValues, ListConfig, ListSize};
use situ_core::store::{Track, TrafficStore};
use situ_core::symbology::Symbology;
use situ_proto::FlightPlanState;

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;

/// Which list a configuration file describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    SectorInbound,
    SectorExit,
    Departure,
    Arrival,
    FlightPlan,
}

impl ListKind {
    /// From the id at the top of the list file.
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "SIL" => ListKind::SectorInbound,
            "SEL" => ListKind::SectorExit,
            "DEP" => ListKind::Departure,
            "ARR" => ListKind::Arrival,
            "FP" => ListKind::FlightPlan,
            _ => return None,
        })
    }

    pub fn title(self) -> &'static str {
        match self {
            ListKind::SectorInbound => "Sector Inbound List",
            ListKind::SectorExit => "Sector Exit List",
            ListKind::Departure => "Departure List",
            ListKind::Arrival => "Arrival List",
            ListKind::FlightPlan => "FP List",
        }
    }

    /// Filter toggles after the three standard buttons.
    pub fn filters(self) -> &'static [char] {
        match self {
            ListKind::FlightPlan => &['I', 'V', 'C', 'U', 'O', 'N'],
            _ => &[],
        }
    }
}

/// FP list filters, from the general settings `m_Show...InFpList` keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FpFilters {
    pub ifr: bool,
    pub vfr: bool,
    pub correlated: bool,
    pub uncorrelated: bool,
    pub concerned: bool,
    pub unconcerned: bool,
}

impl Default for FpFilters {
    fn default() -> Self {
        Self {
            ifr: true,
            vfr: true,
            correlated: true,
            uncorrelated: true,
            concerned: true,
            unconcerned: false,
        }
    }
}

impl FpFilters {
    pub fn from_settings(s: &KeyValues) -> Self {
        let d = Self::default();
        Self {
            ifr: s.flag("m_ShowIFRInFpList", d.ifr),
            vfr: s.flag("m_ShowVFRInFpList", d.vfr),
            correlated: s.flag("m_ShowCorrelatedInFpList", d.correlated),
            uncorrelated: s.flag("m_ShowUncorrelatedInFpList", d.uncorrelated),
            concerned: s.flag("m_ShowConcernedInFpList", d.concerned),
            unconcerned: s.flag("m_ShowUnconcernedInFpList", d.unconcerned),
        }
    }

    /// The toggles in button order I V C U O N.
    pub fn as_array(&self) -> [bool; 6] {
        [
            self.ifr,
            self.vfr,
            self.correlated,
            self.uncorrelated,
            self.concerned,
            self.unconcerned,
        ]
    }

    pub fn toggle(&mut self, i: usize) {
        let f = [
            &mut self.ifr,
            &mut self.vfr,
            &mut self.correlated,
            &mut self.uncorrelated,
            &mut self.concerned,
            &mut self.unconcerned,
        ];
        if let Some(v) = f.into_iter().nth(i) {
            *v = !*v;
        }
    }
}

/// What a row needs to know about where it is shown.
pub struct Context<'a> {
    pub store: &'a TrafficStore,
    pub symbology: &'a Symbology,
    /// My position ID.
    pub my_id: &'a str,
    pub fp_filters: FpFilters,
}

/// One row: the aircraft and each enabled column's text and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub callsign: String,
    pub cells: Vec<(String, Color)>,
}

/// The rows of a list, filtered, sorted and cut to its size.
pub fn rows(kind: ListKind, config: &ListConfig, ctx: &Context) -> Vec<Row> {
    let mut rows: Vec<Row> = ctx
        .store
        .tracks()
        .filter(|t| member(kind, t, ctx))
        .map(|t| Row {
            callsign: t.callsign.clone(),
            cells: config
                .enabled_columns()
                .map(|c| (cell_text(c, t, ctx), cell_color(c, t, ctx)))
                .collect(),
        })
        .collect();
    let key = config.ordering_column.unsigned_abs() as usize;
    if key >= 1 && key <= config.enabled_columns().count() {
        rows.sort_by(|a, b| a.cells[key - 1].0.cmp(&b.cells[key - 1].0));
        if config.ordering_column < 0 {
            rows.reverse();
        }
    }
    if let ListSize::Maximum(n) | ListSize::Fixed(n) = config.size {
        rows.truncate(n as usize);
    }
    rows
}

fn tracked_by_me(t: &Track, ctx: &Context) -> bool {
    let me = ctx.store.source().map_or("", |s| s.callsign.as_str());
    t.flight_plan.as_ref().is_some_and(|p| {
        matches!(
            p.state,
            FlightPlanState::Assumed | FlightPlanState::TransferFromMe
        ) || (!me.is_empty() && p.tracking_controller == me)
    })
}

/// Which aircraft a list holds. Departure and arrival lists need the active
/// airports, which the bridge does not send yet, so they stay empty.
fn member(kind: ListKind, t: &Track, ctx: &Context) -> bool {
    let Some(plan) = t.flight_plan.as_ref() else {
        return false;
    };
    match kind {
        // Will enter my sectors but is not inside yet.
        ListKind::SectorInbound => plan.sector_entry_minutes > 0 && !tracked_by_me(t, ctx),
        // Inside my sectors and tracked by me.
        ListKind::SectorExit => tracked_by_me(t, ctx),
        ListKind::Departure | ListKind::Arrival => false,
        ListKind::FlightPlan => {
            let f = ctx.fp_filters;
            let vfr = plan.rules == "V";
            let correlated = t
                .target
                .as_ref()
                .is_some_and(|tg| tg.correlated.unwrap_or(true));
            let concerned = plan.state != FlightPlanState::NonConcerned;
            (if vfr { f.vfr } else { f.ifr })
                && (if correlated {
                    f.correlated
                } else {
                    f.uncorrelated
                })
                && (if concerned {
                    f.concerned
                } else {
                    f.unconcerned
                })
        }
    }
}

/// What a column shows for an aircraft. Items the bridge has no data for
/// yet are left empty.
pub fn cell_text(column: &Column, t: &Track, ctx: &Context) -> String {
    let Some(plan) = t.flight_plan.as_ref() else {
        return String::new();
    };
    if !column.item_plugin.is_empty() {
        return String::new();
    }
    match column.item {
        9 => t.callsign.clone(),
        19 => plan.scratchpad.clone(),
        16 => plan.aircraft_type.clone(),
        63 => plan.rules.clone(),
        61 => plan.origin.clone(),
        17 => plan.destination.clone(),
        20 => {
            let level = match plan.cleared_altitude_ft {
                c if c > situ_proto::CLEARED_VISUAL => c,
                _ => plan.cruise_altitude_ft,
            };
            if level > 0 {
                format!("{:03}", level / 100)
            } else {
                String::new()
            }
        }
        60 => plan.assigned_squawk.clone(),
        2 => t
            .target
            .as_ref()
            .map_or(String::new(), |tg| tg.squawk.clone()),
        26 => {
            let id = if tracked_by_me(t, ctx) {
                &plan.handoff_target_id
            } else {
                &plan.tracking_id
            };
            if id.is_empty() {
                "--".into()
            } else {
                id.clone()
            }
        }
        _ => String::new(),
    }
}

/// The colour of a cell, from the symbology Datablock colours.
pub fn cell_color(column: &Column, t: &Track, ctx: &Context) -> Color {
    let s = ctx.symbology;
    let datablock = |item: &str, default: Color| s.color("Datablock", item).unwrap_or(default);
    let plan = t.flight_plan.as_ref();
    let emergency = t
        .target
        .as_ref()
        .is_some_and(|tg| matches!(tg.squawk.as_str(), "7500" | "7600" | "7700"));
    if emergency {
        return datablock("emergency", [255, 50, 50]);
    }
    match column.coloring {
        2 => {
            let level = plan.map_or(0, |p| p.cruise_altitude_ft / 1000);
            if level % 2 == 0 {
                datablock("even flight level", [0, 174, 0])
            } else {
                datablock("odd flight level", [100, 142, 181])
            }
        }
        n @ 3..=8 => datablock(&format!("user {}", n - 2), [255, 255, 255]),
        _ => {
            let state = plan.map_or(FlightPlanState::NonConcerned, |p| p.state);
            match state {
                FlightPlanState::NonConcerned => datablock("non concerned", [165, 171, 111]),
                FlightPlanState::Notified | FlightPlanState::Coordinated => {
                    datablock("notified", [202, 205, 169])
                }
                FlightPlanState::Assumed | FlightPlanState::TransferFromMe => {
                    datablock("assumed", [202, 205, 169])
                }
                FlightPlanState::TransferToMe => {
                    datablock("transfer to me initiated", [0, 255, 255])
                }
                FlightPlanState::Redundant => datablock("redundant", [180, 150, 180]),
            }
        }
    }
}

pub const CHAR_WIDTH: i32 = 8;
pub const COLUMN_GAP: i32 = 2;
pub const ROW_HEIGHT: i32 = 13;
pub const HEADER_HEIGHT: i32 = 11;
/// Cells of the header buttons, and the space between them.
const BUTTON: i32 = 9;
const BUTTON_GAP: i32 = 2;
const LIST_FONT: f32 = 14.0;
const BUTTON_FONT: f32 = 10.0;
const TITLE_FONT: f32 = 11.0;

const HEADER_TOP_LINE: Color = [128, 154, 146];
const HEADER_TOP: Color = [17, 65, 55];
const HEADER_BOTTOM: Color = [11, 65, 54];
const HEADER_EDGE: [Color; 2] = [[12, 49, 41], [9, 35, 29]];
const BUTTON_EDGE: Color = [14, 49, 41];
const BUTTON_LIGHT: Color = [77, 112, 105];
const HEADER_TEXT: Color = [220, 223, 222];
const BODY: Color = [30, 29, 28];

/// Width of a list in pixels at scale 1.
pub fn list_width(config: &ListConfig) -> i32 {
    let cols: Vec<&Column> = config.enabled_columns().collect();
    let chars: i32 = cols.iter().map(|c| c.width as i32).sum();
    3 + chars * CHAR_WIDTH + (cols.len().max(1) as i32 - 1) * COLUMN_GAP + 1
}

/// Height of a list with `rows` rows at scale 1.
pub fn list_height(config: &ListConfig, rows: usize) -> i32 {
    if config.header_only {
        return HEADER_HEIGHT;
    }
    let rows = match config.size {
        ListSize::Fixed(n) => n as usize,
        _ => rows,
    };
    HEADER_HEIGHT + 2 + ROW_HEIGHT * (rows as i32 + 1) + 2
}

/// Clickable parts of a drawn list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListPart {
    /// The header bar outside its buttons: drag to move.
    Header,
    SizeButton,
    ColumnsButton,
    SetupButton,
    /// One of the filter toggles after the standard buttons.
    Filter(usize),
    Collapse,
    Close,
    /// A row, by index.
    Row(usize),
}

/// A list ready to draw.
pub struct ListView<'a> {
    pub kind: ListKind,
    pub config: &'a ListConfig,
    pub rows: &'a [Row],
    /// State of the filter toggles, in button order.
    pub filters: &'a [bool],
    /// Colour of the column titles ("Other: list header").
    pub header_color: Color,
}

/// Draws a list with its header's top-left at `(x, y)` in pixels at scale
/// 1. Returns its clickable parts in physical pixels, topmost last.
pub fn draw(
    list: &mut DisplayList,
    view: &ListView,
    (x, y): (i32, i32),
    scale: f32,
) -> Vec<([i32; 4], ListPart)> {
    let ListView {
        kind,
        config,
        rows,
        filters,
        header_color,
    } = *view;
    let k = |v: i32| (v as f32 * scale).round() as i32;
    let mut parts = Vec::new();
    let fill = |list: &mut DisplayList, [l, t, r, b]: [i32; 4], color: Color| {
        list.items.push(Item::Rect {
            rect: [k(l), k(t), k(r), k(b)],
            color,
            filled: true,
        })
    };
    let text = |list: &mut DisplayList, tx: i32, ty: i32, s: &str, face, cell: f32, color| {
        if !s.is_empty() {
            list.items.push(Item::Text {
                x: k(tx) as f32,
                y: k(ty) as f32,
                text: s.to_owned(),
                size: cell * scale,
                face,
                color,
            })
        }
    };
    let w = list_width(config);
    let h = list_height(config, rows.len());

    // Body, then header.
    if !config.header_only {
        fill(list, [x, y + HEADER_HEIGHT, x + w, y + h], BODY);
    }
    fill(list, [x, y, x + w, y + 1], HEADER_TOP_LINE);
    for i in 0..8 {
        let c = lerp(HEADER_TOP, HEADER_BOTTOM, i as f32 / 7.0);
        fill(list, [x, y + 1 + i, x + w, y + 2 + i], c);
    }
    fill(list, [x, y + 9, x + w, y + 10], HEADER_EDGE[0]);
    fill(list, [x, y + 10, x + w, y + 11], HEADER_EDGE[1]);
    parts.push((
        [k(x), k(y), k(x + w), k(y + HEADER_HEIGHT)],
        ListPart::Header,
    ));

    // Left buttons: size, columns, setup, then the filters.
    let size_label = match config.size {
        ListSize::Unlimited => "0".to_owned(),
        ListSize::Maximum(n) | ListSize::Fixed(n) => n.to_string(),
    };
    let mut labels: Vec<(String, ListPart)> = vec![
        (size_label, ListPart::SizeButton),
        ("F".into(), ListPart::ColumnsButton),
        ("S".into(), ListPart::SetupButton),
    ];
    for (i, c) in kind.filters().iter().enumerate() {
        labels.push((c.to_string(), ListPart::Filter(i)));
    }
    fill(list, [x, y + 1, x + 1, y + 9], BUTTON_EDGE);
    let mut bx = x + 1;
    for (label, part) in &labels {
        let on = match part {
            ListPart::Filter(n) => filters.get(*n).copied().unwrap_or(false),
            _ => true,
        };
        let lw = fonts().width(Face::EuroScope, BUTTON_FONT, label) as i32;
        let color = if on { HEADER_TEXT } else { [90, 120, 110] };
        text(
            list,
            bx + (BUTTON - lw) / 2,
            y,
            label,
            Face::EuroScope,
            BUTTON_FONT,
            color,
        );
        parts.push(([k(bx), k(y), k(bx + BUTTON), k(y + HEADER_HEIGHT)], *part));
        bx += BUTTON;
        fill(list, [bx, y + 1, bx + BUTTON_GAP, y + 9], BUTTON_EDGE);
        bx += BUTTON_GAP;
    }

    // Title, centred.
    let title = kind.title();
    let tw = fonts().width(Face::Segoe, TITLE_FONT, title) as i32;
    text(
        list,
        x + (w - tw) / 2,
        y - 1,
        title,
        Face::Segoe,
        TITLE_FONT,
        HEADER_TEXT,
    );

    // Right buttons: collapse and close.
    let rx = x + w - 1 - 2 * BUTTON - BUTTON_GAP;
    fill(list, [rx - 2, y + 1, rx - 1, y + 9], BUTTON_EDGE);
    fill(list, [rx - 1, y + 1, rx, y + 9], BUTTON_LIGHT);
    let tri = [[rx + 2, y + 7], [rx + 6, y + 3], [rx + 10, y + 7]];
    list.items.push(Item::PenFill {
        points: tri.iter().map(|p| [k(p[0]), k(p[1])]).collect(),
        color: HEADER_TEXT,
    });
    parts.push((
        [k(rx), k(y), k(rx + BUTTON), k(y + HEADER_HEIGHT)],
        ListPart::Collapse,
    ));
    let cx = rx + BUTTON + BUTTON_GAP;
    fill(list, [cx - 2, y + 1, cx - 1, y + 9], BUTTON_EDGE);
    fill(list, [cx - 1, y + 1, cx, y + 9], BUTTON_LIGHT);
    for (a, b) in [((1, 1), (8, 8)), ((7, 1), (0, 8))] {
        list.items.push(Item::Pen {
            points: vec![[k(cx + a.0), k(y + a.1)], [k(cx + b.0), k(y + b.1)]],
            closed: false,
            color: HEADER_TEXT,
        });
    }
    fill(list, [x + w - 1, y + 1, x + w, y + 9], BUTTON_EDGE);
    parts.push((
        [k(cx), k(y), k(cx + BUTTON), k(y + HEADER_HEIGHT)],
        ListPart::Close,
    ));

    if config.header_only {
        return parts;
    }

    // Column titles and rows.
    let columns: Vec<&Column> = config.enabled_columns().collect();
    let place = |col: usize, s: &str| {
        let start: i32 = 3 + columns[..col]
            .iter()
            .map(|c| c.width as i32 * CHAR_WIDTH + COLUMN_GAP)
            .sum::<i32>();
        let c = columns[col];
        let tw = fonts().width(Face::EuroScope, LIST_FONT, s) as i32;
        if c.centred {
            x + start + (c.width as i32 * CHAR_WIDTH - tw) / 2
        } else {
            x + start
        }
    };
    let top = y + HEADER_HEIGHT + 1;
    for (i, c) in columns.iter().enumerate() {
        text(
            list,
            place(i, &c.title),
            top,
            &c.title,
            Face::EuroScope,
            LIST_FONT,
            header_color,
        );
    }
    for (r, row) in rows.iter().enumerate() {
        let ry = top + ROW_HEIGHT * (r as i32 + 1);
        for (i, (s, color)) in row.cells.iter().enumerate() {
            text(list, place(i, s), ry, s, Face::EuroScope, LIST_FONT, *color);
        }
        parts.push((
            [k(x), k(ry), k(x + w), k(ry + ROW_HEIGHT)],
            ListPart::Row(r),
        ));
    }
    parts
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let m = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    [m(0), m(1), m(2)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use situ_proto::{FlightPlan, ServerHello, ServerMessage, Target};

    const SEL: &str = "SEL\nm_Visible:1\nm_X:0\nm_Y:118\nm_LineNumber:0\nm_Resizable:1\n\
        m_OrderingColumn:1\nm_HeaderOnly:0\n\
        m_Column:ACID:7:0:9:0:8:1::::0:0.0\n\
        m_Column:():5:1:19:29:32:1::::1:0.0\n\
        m_Column:DIRECT:6:1:34:10:14:0::::1:0.0\n\
        m_Column:CLR:4:1:20:11:11:1::::2:0.0\nEND\n";

    fn store() -> TrafficStore {
        let mut s = TrafficStore::new();
        s.apply(
            ServerMessage::Hello(ServerHello {
                callsign: "MTL_CTR".into(),
                ..Default::default()
            }),
            0.0,
        );
        for (cs, state, cfl) in [
            ("ZZZ1", FlightPlanState::Assumed, 25000),
            ("AAA1", FlightPlanState::Assumed, 24000),
            ("NOT1", FlightPlanState::NonConcerned, 0),
        ] {
            s.apply(
                ServerMessage::FlightPlan(FlightPlan {
                    callsign: cs.into(),
                    state,
                    cleared_altitude_ft: cfl,
                    scratchpad: " A".into(),
                    ..Default::default()
                }),
                0.0,
            );
            s.apply(
                ServerMessage::Target(Target {
                    callsign: cs.into(),
                    ..Default::default()
                }),
                0.0,
            );
        }
        s
    }

    #[test]
    fn sector_exit_list_holds_my_traffic_sorted() {
        let config = ListConfig::parse(SEL);
        let store = store();
        let ctx = Context {
            store: &store,
            symbology: &Symbology::default(),
            my_id: "MT",
            fp_filters: FpFilters::default(),
        };
        let rows = rows(ListKind::SectorExit, &config, &ctx);
        let names: Vec<&str> = rows.iter().map(|r| r.callsign.as_str()).collect();
        assert_eq!(names, ["AAA1", "ZZZ1"]);
        // ACID, scratchpad and CLR; the disabled DIRECT column is left out.
        assert_eq!(rows[0].cells.len(), 3);
        assert_eq!(rows[0].cells[2].0, "240");
    }

    #[test]
    fn widths_follow_euroscope() {
        let config = ListConfig::parse(SEL);
        // ACID 7 + () 5 + CLR 4 characters, two gaps.
        assert_eq!(list_width(&config), 3 + 16 * 8 + 2 * 2 + 1);
        assert_eq!(list_height(&config, 0), 11 + 2 + 13 + 2);
        let mut list = DisplayList::default();
        let view = ListView {
            kind: ListKind::SectorExit,
            config: &config,
            rows: &[],
            filters: &[],
            header_color: [174, 174, 174],
        };
        let parts = draw(&mut list, &view, (0, 118), 1.0);
        assert!(list.texts().any(|t| t == "Sector Exit List"));
        assert!(list.texts().any(|t| t == "ACID"));
        let at = |x: i32, y: i32| {
            parts
                .iter()
                .rev()
                .find(|(r, _)| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
                .map(|(_, p)| *p)
        };
        assert_eq!(at(5, 122), Some(ListPart::SizeButton));
        assert_eq!(at(16, 122), Some(ListPart::ColumnsButton));
        assert_eq!(at(60, 122), Some(ListPart::Header));
    }
}
