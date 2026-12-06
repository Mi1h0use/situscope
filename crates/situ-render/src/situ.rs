//! The VATCANSitu traffic layer of a CSiT ("IFR") display: target symbols,
//! data tags, leader lines, history, CJS, the altitude filter and the top
//! menu bar, drawn the way the plug-in draws them with GDI.
//!
//! Geometry is in VATCANSitu's own pixels, multiplied by the display scale,
//! so at scale 1 every coordinate matches the plug-in exactly.

use std::collections::{HashMap, HashSet};

use situ_core::geo::{LatLon, Projection, View};
use situ_core::store::{Track, TrafficStore};
use situ_proto::{FlightPlan, FlightPlanState, Target, CLEARED_ILS, CLEARED_VISUAL};

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;

pub const WHITE: Color = [255, 255, 255];
pub const ORANGE: Color = [242, 120, 57];
pub const YELLOW: Color = [202, 205, 169];
pub const MAGENTA: Color = [197, 38, 212];
pub const RED: Color = [209, 39, 27];
/// The handoff position ID on line 2 of the tag.
pub const HANDOFF_YELLOW: Color = [255, 234, 46];
pub const MENU_GREY1: Color = [40, 40, 40];
pub const MENU_GREY2: Color = [55, 55, 55];
pub const MENU_GREY3: Color = [66, 66, 66];
pub const MENU_GREY4: Color = [140, 140, 140];
pub const MENU_TEXT: Color = [230, 230, 230];
pub const MENU_GREEN: Color = [0, 135, 0];
pub const MENU_BORDER: Color = [166, 166, 166];

/// Height of the menu bar at the top of the radar area.
pub const MENU_HEIGHT: i32 = 60;

/// Tag cell heights (GDI `lfHeight`).
const TAG_FONT: f32 = 14.0;
const BIG_ACID_FONT: f32 = 16.0;
const MENU_FONT: f32 = 12.0;

/// Where the plug-in puts a new alpha tag, relative to the target.
pub const DEFAULT_TAG_OFFSET: (i32, i32) = (20, -20);
/// Radius around the target that the leader line leaves clear.
const PPS_AREA_RADIUS: f64 = 9.0;
/// Seconds a tag keeps blinking after the next controller accepted it.
pub const HANDOFF_ACCEPTED_BLINK_S: f64 = 12.0;

/// Display state the plug-in keeps per radar screen.
#[derive(Debug, Clone)]
pub struct SituState {
    /// My position ID, e.g. `UL`.
    pub my_id: String,
    /// Bravo tags opened to alpha by clicking the target.
    pub opened: HashSet<String>,
    /// Alpha tag offsets moved by the controller.
    pub tag_offsets: HashMap<String, (i32, i32)>,
    /// Aircraft whose handoff the next controller just accepted, and when.
    pub handoff_accepted: HashMap<String, f64>,
    /// "ALL": every tag alpha, altitude filter off.
    pub all: bool,
    /// The altitude filter button is pressed.
    pub filter_on: bool,
    /// Altitude filter, hundreds of feet; 0 = no limit.
    pub filter_low: i32,
    pub filter_high: i32,
    /// Callsign, SFI and comm type in the larger font.
    pub big_acid: bool,
    /// "Ext": altitude items can be expanded per aircraft.
    pub ext: bool,
    /// Aircraft with the extended altitude items shown.
    pub ext_alt: HashSet<String>,
    pub history_dots: usize,
    /// True on the half seconds where blinking items are white.
    pub half_sec_tick: bool,
    pub halo_radius_nm: i32,
    pub ptl_minutes: i32,
    /// Panels open over the menu bar.
    pub setup_open: bool,
    pub dest_open: bool,
    pub quick_look_open: bool,
    /// A submenu that replaces the menu bar.
    pub bar_menu: Option<BarMenu>,
    /// Aircraft with a halo, and with a predicted track line.
    pub halos: HashSet<String>,
    pub ptls: HashSet<String>,
    /// A halo follows the pointer.
    pub halo_cursor: bool,
    /// The pointer, in radar pixels, for the halo cursor.
    pub cursor: Option<(i32, i32)>,
    /// PTLs on every target; on westbound or eastbound ones.
    pub ptl_all: bool,
    pub ptl_wb: bool,
    pub ptl_eb: bool,
    /// Quick-looked CJS position IDs: their traffic shows alpha tags.
    pub quick_look: HashSet<String>,
    /// The Dest Airport panel's five slots.
    pub dest: [DestSlot; 5],
    /// Highlighted destinations show distance, estimate, or both.
    pub dest_dme: bool,
    pub dest_est: bool,
    /// Stored by the panel; VATCANSitu does not use it.
    pub dest_vfr: bool,
    /// Per aircraft destination suffix: 1 distance, 2 estimate, 3 both.
    pub dest_label: HashMap<String, u8>,
    /// Airport positions from the sector file, for direct distances.
    pub airports: HashMap<String, LatLon>,
    /// Seconds since midnight UTC, for estimates.
    pub utc_seconds: u64,
}

/// A submenu shown in place of the menu bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarMenu {
    AltFilter,
    Halo,
    Ptl,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DestSlot {
    pub on: bool,
    pub icao: String,
}

/// Halo radii offered by the halo submenu, in NM.
pub const HALO_RADII: [i32; 6] = [3, 5, 10, 15, 20, 25];
/// PTL lengths offered by the PTL submenu, in minutes.
pub const PTL_LENGTHS: [i32; 20] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 20, 25, 30, 35, 40,
];
const PTL_GREEN: Color = [3, 102, 0];

impl SituState {
    /// The halo tool or PTL tool is active: target clicks toggle them.
    pub fn tool(&self) -> Option<BarMenu> {
        self.bar_menu.filter(|m| *m != BarMenu::AltFilter)
    }

    /// Whether the destination is one the Dest Airport panel highlights.
    pub fn dest_highlighted(&self, destination: &str) -> bool {
        !destination.is_empty()
            && self
                .dest
                .iter()
                .any(|d| d.on && d.icao.eq_ignore_ascii_case(destination))
    }
}

impl Default for SituState {
    fn default() -> Self {
        Self {
            my_id: String::new(),
            opened: HashSet::new(),
            tag_offsets: HashMap::new(),
            handoff_accepted: HashMap::new(),
            all: false,
            filter_on: true,
            filter_low: 0,
            filter_high: 0,
            big_acid: true,
            ext: false,
            ext_alt: HashSet::new(),
            history_dots: 4,
            half_sec_tick: false,
            halo_radius_nm: 5,
            ptl_minutes: 3,
            setup_open: false,
            dest_open: false,
            quick_look_open: false,
            bar_menu: None,
            halos: HashSet::new(),
            ptls: HashSet::new(),
            halo_cursor: false,
            cursor: None,
            ptl_all: false,
            ptl_wb: false,
            ptl_eb: false,
            quick_look: HashSet::new(),
            dest: Default::default(),
            dest_dme: false,
            dest_est: false,
            dest_vfr: false,
            dest_label: HashMap::new(),
            airports: HashMap::new(),
            utc_seconds: 0,
        }
    }
}

/// Tag levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagLevel {
    /// Limited: altitude only.
    Bravo,
    /// Full data tag.
    Alpha,
    /// Squawk and altitude of a target without a flight plan.
    Uncorrelated,
}

/// The clickable parts of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Symbol,
    Callsign,
    Sfi,
    CommType,
    Altitude,
    GroundSpeed,
    AssignedSpeed,
    AircraftType,
    Destination,
    Remarks,
    Squawk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRegion {
    pub rect: [i32; 4],
    pub callsign: String,
    pub part: Part,
}

/// Menu bar buttons that do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuButton {
    AltFilterOptions,
    AltFilterToggle,
    Halo,
    Ptl,
    QuickLook,
    All,
    Ext,
    ExtrapolatedTracks,
    Crda,
    WxHigh,
    WxAll,
    Setup,
    DestAirport,
    SetupBigAcid,
    SetupClose,
    /// Dest Airport slot check box, and its ICAO field.
    DestOn(usize),
    DestIcao(usize),
    DestDme,
    DestEst,
    DestVfr,
    DestClearAll,
    DestClose,
    /// A quick look check box, by index in [`MenuInfo::cjs`].
    QuickLookCjs(usize),
    QuickLookClose,
    QuickLookClearAll,
    QuickLookSelectAll,
    AltFilterCancel,
    AltFilterOk,
    AltFilterTop,
    AltFilterBase,
    HaloClose,
    HaloClearAll,
    HaloRadius(i32),
    HaloCursor,
    PtlClose,
    PtlClearAll,
    PtlAll,
    PtlLength(i32),
    PtlWb,
    PtlEb,
    /// A panel's background: takes the click, does nothing.
    Panel,
}

/// What a frame drew where, for clicks.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// Later entries are on top.
    pub regions: Vec<HitRegion>,
    pub buttons: Vec<([i32; 4], MenuButton)>,
}

impl Layout {
    /// The topmost target item at a pixel.
    pub fn hit(&self, x: i32, y: i32) -> Option<&HitRegion> {
        self.regions.iter().rev().find(|r| inside(r.rect, x, y))
    }

    pub fn button(&self, x: i32, y: i32) -> Option<MenuButton> {
        self.button_at(x, y).map(|(_, b)| b)
    }

    /// The topmost menu button at a pixel, with where it is.
    pub fn button_at(&self, x: i32, y: i32) -> Option<([i32; 4], MenuButton)> {
        self.buttons
            .iter()
            .rev()
            .find(|(r, _)| inside(*r, x, y))
            .copied()
    }
}

fn inside([l, t, r, b]: [i32; 4], x: i32, y: i32) -> bool {
    x >= l && x < r && y >= t && y < b
}

/// Everything the layer needs to know about one aircraft.
pub struct Aircraft<'a> {
    pub track: &'a Track,
    pub target: &'a Target,
    pub plan: Option<&'a FlightPlan>,
    pub flags: u8,
    pub correlated: bool,
    pub vfr: bool,
    pub rvsm: bool,
    pub adsb: bool,
    pub medevac: bool,
    pub tracked_by_me: bool,
    pub handoff_to_me: bool,
    pub handoff_in_progress: bool,
    /// Altitude as the tag shows it: flight level above the transition
    /// altitude, else altitude.
    pub altitude_ft: i32,
}

impl<'a> Aircraft<'a> {
    pub fn new(track: &'a Track, store: &TrafficStore, state: &SituState) -> Option<Self> {
        let target = track.target.as_ref()?;
        let plan = track.flight_plan.as_ref();
        // Unknown radar returns are taken as primary plus Mode C, which is
        // what EuroScope's radar simulation gives most aircraft.
        let flags = target.radar_flags.unwrap_or(3);
        let correlated = target.correlated.unwrap_or(plan.is_some());
        let remarks = plan.map_or("", |p| p.remarks.as_str());
        let me = store.source().map_or("", |s| s.callsign.as_str());
        let tracked_by_me = plan.is_some_and(|p| {
            matches!(
                p.state,
                FlightPlanState::Assumed | FlightPlanState::TransferFromMe
            ) || (!p.tracking_controller.is_empty() && p.tracking_controller == me)
        });
        let handoff_to_me = plan.is_some_and(|p| {
            p.state == FlightPlanState::TransferToMe
                || (!state.my_id.is_empty() && p.handoff_target_id == state.my_id)
        });
        let handoff_in_progress = handoff_to_me
            || plan.is_some_and(|p| {
                p.state == FlightPlanState::TransferFromMe || !p.handoff_target_id.is_empty()
            });
        let ta = store.transition_altitude_ft();
        let altitude_ft = match target.flight_level_ft {
            Some(fl) if ta > 0 && target.altitude_ft > ta => fl,
            _ => target.altitude_ft,
        };
        Some(Self {
            track,
            target,
            plan,
            flags,
            correlated,
            vfr: plan.is_some_and(|p| p.rules == "V"),
            rvsm: plan.is_some_and(|p| matches!(p.capabilities.as_str(), "L" | "W" | "Z")),
            adsb: remarks.contains("STS/ADSB"),
            medevac: remarks.contains("STS/MEDEVAC"),
            tracked_by_me,
            handoff_to_me,
            handoff_in_progress,
            altitude_ft,
        })
    }

    pub fn callsign(&self) -> &str {
        &self.track.callsign
    }

    /// Whether a tag, history and CJS are drawn at all.
    pub fn has_tag(&self) -> bool {
        self.flags != 0 && (self.flags != 4 || self.adsb)
    }

    pub fn level(&self, state: &SituState) -> TagLevel {
        let uncorrelated =
            (!self.correlated && !self.adsb) || (self.flags != 0 && self.adsb && !self.correlated);
        if uncorrelated {
            TagLevel::Uncorrelated
        } else if self.tracked_by_me
            || self.handoff_to_me
            || state.all
            || state.opened.contains(self.callsign())
            || state.handoff_accepted.contains_key(self.callsign())
            || self.plan.is_some_and(|p| {
                !p.tracking_id.is_empty() && state.quick_look.contains(&p.tracking_id)
            })
        {
            TagLevel::Alpha
        } else {
            TagLevel::Bravo
        }
    }

    /// The altitude filter rule.
    pub fn filtered(&self, state: &SituState) -> bool {
        if !state.filter_on || state.all || self.tracked_by_me || self.handoff_in_progress {
            return false;
        }
        let alt = self.altitude_ft;
        alt < state.filter_low * 100
            || (state.filter_high > 0 && alt > state.filter_high * 100 && self.flags != 1)
    }

    fn emergency(&self) -> bool {
        matches!(self.target.squawk.as_str(), "7600" | "7700")
    }

    /// Tags blink white for a handoff to me, an ident, or a fresh accept.
    fn blinking(&self, state: &SituState) -> bool {
        self.handoff_to_me
            || self.target.ident
            || state.handoff_accepted.contains_key(self.callsign())
    }

    fn pps_color(&self, state: &SituState) -> Color {
        let color = if self.flags == 1 {
            MAGENTA
        } else if self.emergency() {
            RED
        } else if self.vfr && self.correlated {
            ORANGE
        } else {
            YELLOW
        };
        if self.target.ident && state.half_sec_tick {
            WHITE
        } else {
            color
        }
    }
}

/// Three-digit hundreds, as the tag shows altitudes.
fn three_digits(hundreds: i32) -> String {
    format!("{:03}", hundreds.max(0))
}

/// Draws the layer. Returns where things went, for clicks.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    list: &mut DisplayList,
    store: &TrafficStore,
    projection: &Projection,
    view: &View,
    scale: f32,
    state: &SituState,
    top: i32,
) -> Layout {
    let mut layout = Layout::default();
    let s = scale;
    let (w, h) = (view.width as i32, view.height as i32);
    let mut shown = Vec::new();
    for track in store.tracks() {
        let Some(ac) = Aircraft::new(track, store, state) else {
            continue;
        };
        if ac.filtered(state) {
            continue;
        }
        let (x, y) = projection.project(track.position().expect("has a target"));
        let (sx, sy) = view.to_screen(x, y);
        let p = (sx.round() as i32, sy.round() as i32);
        // Only targets on the radar area, below the menu bar.
        let margin = (80.0 * s) as i32;
        if p.0 < -margin || p.0 > w + margin || p.1 < top - margin || p.1 > h + margin {
            continue;
        }
        shown.push((ac, p));
    }

    let mut painter = Painter { list, s };
    for (ac, p) in &shown {
        if ac.has_tag() && ac.target.ground_speed_kt > 10 {
            painter.history(ac, projection, view, state);
        }
        if painter_ptl(ac, state) {
            painter.ptl(ac, projection, view, state);
        }
        if state.halos.contains(ac.callsign()) {
            painter.halo(*p, state.halo_radius_nm, view);
        }
        painter.pps(ac, *p, state, &mut layout);
        if ac
            .plan
            .is_some_and(|f| state.dest_highlighted(&f.destination))
        {
            let k = |v: i32| painter.k(v);
            painter.list.items.push(Item::Ellipse {
                rect: [p.0 - k(7), p.1 - k(6), p.0 + k(8), p.1 + k(8)],
                color: WHITE,
                filled: false,
            });
        }
    }
    for (ac, p) in &shown {
        if !ac.has_tag() {
            continue;
        }
        if ac.correlated && ac.flags >= 2 {
            painter.cjs(ac, *p, state);
        }
        match ac.level(state) {
            TagLevel::Alpha => painter.alpha(ac, *p, state, &mut layout),
            TagLevel::Bravo if ac.flags != 1 => painter.bravo(ac, *p, state, &mut layout),
            TagLevel::Uncorrelated if ac.flags != 1 => painter.uncorrelated(ac, *p, &mut layout),
            _ => {}
        }
    }
    // The halo cursor goes over the targets, under the menus.
    if let (true, Some(c)) = (state.halo_cursor, state.cursor) {
        painter.halo(c, state.halo_radius_nm, view);
    }
    layout
}

/// Whether an aircraft shows a predicted track line: toggled on it, PTL
/// All, or the eastbound / westbound filters by reported heading.
fn painter_ptl(ac: &Aircraft, state: &SituState) -> bool {
    if state.ptls.contains(ac.callsign()) {
        return true;
    }
    let heading = ac.target.track_deg.round() as i32;
    (state.ptl_all && ac.flags != 0 && !(ac.flags == 4 && !ac.adsb))
        || (state.ptl_eb && (1..=180).contains(&heading))
        || (state.ptl_wb && (181..=359).contains(&heading))
}

/// The suffix the Dest Airport panel's DME and EST boxes give.
fn dest_panel_mode(state: &SituState) -> u8 {
    u8::from(state.dest_dme) | (u8::from(state.dest_est) << 1)
}

/// The destination with VATCANSitu's suffix: `-` distance, `-` estimate,
/// or both (`mode` 1, 2, 3).
pub fn destination_label(ac: &Aircraft, state: &SituState, mode: u8) -> String {
    let Some(plan) = ac.plan else {
        return String::new();
    };
    let mut out = plan.destination.clone();
    if mode == 0 {
        return out;
    }
    // Direct distance when the airport is in the sector file, else
    // EuroScope's distance along the route.
    let distance = match state.airports.get(&plan.destination) {
        Some(airport) => ac.track.position().map_or(0.0, |p| p.distance_nm(*airport)),
        None => plan.distance_to_destination_nm.max(0.0),
    };
    let gs = ac.target.ground_speed_kt;
    let estimate = (gs > 0).then(|| {
        let t = state.utc_seconds + (distance * 3600.0 / gs as f64) as u64;
        format!("{:02}:{:02}", t / 3600 % 24, t / 60 % 60)
    });
    if mode & 1 != 0 {
        out.push_str(&format!("-{}", distance as i64));
    }
    if mode & 2 != 0 {
        out.push('-');
        out.push_str(estimate.as_deref().unwrap_or(""));
    }
    out
}

struct Painter<'l> {
    list: &'l mut DisplayList,
    s: f32,
}

impl Painter<'_> {
    /// Scales a plug-in pixel distance.
    fn k(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }

    fn pen(&mut self, p: (i32, i32), pts: &[(i32, i32)], closed: bool, color: Color) {
        let points = pts
            .iter()
            .map(|&(x, y)| [p.0 + self.k(x), p.1 + self.k(y)])
            .collect();
        self.list.items.push(Item::Pen {
            points,
            closed,
            color,
        });
    }

    /// Draws `text` with its cell's top-left at (x, y); returns the right
    /// edge, like `DT_CALCRECT`.
    fn text(&mut self, x: i32, y: i32, text: &str, face: Face, cell: f32, color: Color) -> i32 {
        let size = cell * self.s;
        let width = fonts().width(face, size, text) as i32;
        if !text.is_empty() {
            self.list.items.push(Item::Text {
                x: x as f32,
                y: y as f32,
                text: text.to_owned(),
                size,
                face,
                color,
            });
        }
        x + width
    }

    fn cell(&self, cell: f32) -> i32 {
        (cell * self.s).round() as i32
    }

    /// A 1 px circle of `radius_nm` around a point.
    fn halo(&mut self, p: (i32, i32), radius_nm: i32, view: &View) {
        let r = (radius_nm as f64 * view.px_per_nm).round() as i32;
        self.list.items.push(Item::Ellipse {
            rect: [p.0 - r, p.1 - r, p.0 + r, p.1 + r],
            color: YELLOW,
            filled: false,
        });
    }

    /// The predicted track line: where the aircraft will be after the PTL
    /// length at its ground speed, along its track over the last update.
    fn ptl(&mut self, ac: &Aircraft, projection: &Projection, view: &View, state: &SituState) {
        let Some(now) = ac.track.position() else {
            return;
        };
        let track = match ac.track.history.back() {
            Some(prev) if prev.distance_nm(now) > 0.0 => prev.bearing_deg(now),
            _ => ac.target.track_deg as f64,
        };
        let distance = state.ptl_minutes as f64 * ac.target.ground_speed_kt as f64 / 60.0;
        let ahead = now.offset(track, distance);
        let at = |p: LatLon| {
            let (x, y) = projection.project(p);
            let (sx, sy) = view.to_screen(x, y);
            [sx.round() as i32, sy.round() as i32]
        };
        self.list.items.push(Item::Pen {
            points: vec![at(now), at(ahead)],
            closed: false,
            color: PTL_GREEN,
        });
    }

    fn pps(&mut self, ac: &Aircraft, p: (i32, i32), state: &SituState, layout: &mut Layout) {
        let color = self.pps_shape(ac, p, state);
        if color.is_some() {
            let r = self.k(5);
            layout.regions.push(HitRegion {
                rect: [p.0 - r, p.1 - r, p.0 + r, p.1 + r],
                callsign: ac.callsign().to_owned(),
                part: Part::Symbol,
            });
        }
    }

    /// Returns the colour used, or `None` when nothing is drawn.
    fn pps_shape(&mut self, ac: &Aircraft, p: (i32, i32), state: &SituState) -> Option<Color> {
        let c = ac.pps_color(state);
        let triangle = [(-4, 4), (0, -4), (4, 4)];
        let ssr = matches!(ac.flags, 2 | 3) || (matches!(ac.flags, 5..=7) && !ac.adsb);
        match ac.flags {
            0 => return None,
            1 if ac.correlated => self.pen(p, &triangle, true, c),
            1 => {
                self.pen(p, &[(0, 4), (0, 0), (-4, -4)], false, c);
                self.pen(p, &[(0, 0), (4, -4)], false, c);
            }
            4 if !ac.adsb => return None,
            _ if ssr => {
                let plain = matches!(ac.flags, 2 | 3);
                if plain && ac.emergency() {
                    let points = triangle
                        .iter()
                        .map(|&(x, y)| [p.0 + self.k(x), p.1 + self.k(y)])
                        .collect();
                    self.list.items.push(Item::PenFill { points, color: c });
                    self.pen(p, &triangle, true, c);
                } else if plain && ac.target.squawk == "1200" && !ac.correlated {
                    self.pen(p, &triangle, true, c);
                } else if ac.correlated && ac.vfr {
                    let r = [
                        p.0 - self.k(4),
                        p.1 - self.k(4),
                        p.0 + self.k(6),
                        p.1 + self.k(6),
                    ];
                    self.list.items.push(Item::Ellipse {
                        rect: r,
                        color: c,
                        filled: false,
                    });
                    self.pen(p, &[(-3, -2), (1, 4), (4, -2)], false, c);
                } else if ac.correlated && ac.rvsm {
                    self.pen(p, &[(0, -5), (5, 0), (0, 5), (-5, 0)], true, c);
                    self.pen(p, &[(0, -5), (0, 5)], false, c);
                } else if ac.correlated {
                    self.pen(
                        p,
                        &[(-4, -2), (-4, 2), (0, 5), (4, 2), (4, -2), (0, -5)],
                        true,
                        c,
                    );
                } else {
                    self.pen(p, &[(-4, -4), (5, 5)], false, c);
                    self.pen(p, &[(0, -5), (0, 6)], false, c);
                    self.pen(p, &[(4, -4), (-5, 5)], false, c);
                    self.pen(p, &[(-5, 0), (6, 0)], false, c);
                }
            }
            _ => {
                // ADS-B.
                let r = [
                    p.0 - self.k(4),
                    p.1 - self.k(4),
                    p.0 + self.k(4),
                    p.1 + self.k(4),
                ];
                self.list.items.push(Item::Rect {
                    rect: r,
                    color: c,
                    filled: false,
                });
                if ac.correlated {
                    if ac.rvsm {
                        self.pen(p, &[(0, -4), (0, 4)], false, c);
                    }
                } else {
                    for (dx, dy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                        self.pen(p, &[(6 * dx, 6 * dy), (dx, dy)], false, c);
                    }
                    for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                        self.pen(p, &[(6 * dx, 6 * dy), (dx, dy)], false, c);
                    }
                }
            }
        }
        Some(c)
    }

    fn history(&mut self, ac: &Aircraft, projection: &Projection, view: &View, state: &SituState) {
        let color = if ac.flags == 1 {
            MAGENTA
        } else if ac.vfr {
            ORANGE
        } else {
            YELLOW
        };
        let history = &ac.track.history;
        let skip = history.len().saturating_sub(state.history_dots);
        for past in history.iter().skip(skip) {
            let (x, y) = projection.project(*past);
            let (sx, sy) = view.to_screen(x, y);
            let (x, y) = (sx.round() as i32, sy.round() as i32);
            let r = self.k(1);
            self.list.items.push(Item::Ellipse {
                rect: [x - r, y - r, x + r, y + r],
                color,
                filled: true,
            });
        }
    }

    fn cjs(&mut self, ac: &Aircraft, p: (i32, i32), state: &SituState) {
        let Some(plan) = ac.plan else { return };
        if plan.tracking_id.is_empty() {
            return;
        }
        let leaving = (0..=2).contains(&plan.sector_exit_minutes);
        let blink = ac.tracked_by_me && leaving && !ac.handoff_in_progress;
        let color = if blink && state.half_sec_tick {
            WHITE
        } else {
            YELLOW
        };
        let (x, y) = (p.0 - self.k(8), p.1 - self.k(20));
        self.text(x, y, &plan.tracking_id, Face::EuroScope, TAG_FONT, color);
    }

    fn bravo(&mut self, ac: &Aircraft, p: (i32, i32), state: &SituState, layout: &mut Layout) {
        let (x, y) = (p.0 + self.k(10), p.1 - self.k(7));
        let right = self.altitude_and_rate(ac, x, y, YELLOW);
        layout.regions.push(HitRegion {
            rect: [x, y, right, y + self.cell(TAG_FONT)],
            callsign: ac.callsign().to_owned(),
            part: Part::Altitude,
        });
        // A highlighted destination shows under the altitude, overlapping
        // it by two pixels.
        if ac
            .plan
            .is_some_and(|f| state.dest_highlighted(&f.destination))
        {
            let text = destination_label(ac, state, dest_panel_mode(state));
            let (x, y) = (p.0 + self.k(38), y + self.cell(TAG_FONT) - self.k(2));
            let right = self.text(x, y, &text, Face::EuroScope, TAG_FONT, WHITE);
            layout.regions.push(HitRegion {
                rect: [x, y, right, y + self.cell(TAG_FONT)],
                callsign: ac.callsign().to_owned(),
                part: Part::Destination,
            });
        }
    }

    fn uncorrelated(&mut self, ac: &Aircraft, p: (i32, i32), layout: &mut Layout) {
        let x = p.0 + self.k(10);
        let y0 = p.1 - self.k(19);
        let right = self.text(x, y0, &ac.target.squawk, Face::EuroScope, TAG_FONT, YELLOW);
        layout.regions.push(HitRegion {
            rect: [x, y0, right, y0 + self.cell(TAG_FONT)],
            callsign: ac.callsign().to_owned(),
            part: Part::Squawk,
        });
        let y1 = p.1 - self.k(7);
        let right = self.altitude_and_rate(ac, x, y1, YELLOW);
        layout.regions.push(HitRegion {
            rect: [x, y1, right, y1 + self.cell(TAG_FONT)],
            callsign: ac.callsign().to_owned(),
            part: Part::Altitude,
        });
    }

    /// Altitude, then the climb/descent arrow and rate when above 400 fpm.
    /// Returns the right edge.
    fn altitude_and_rate(&mut self, ac: &Aircraft, x: i32, y: i32, color: Color) -> i32 {
        let alt = three_digits((ac.altitude_ft + 50) / 100);
        let mut right = self.text(x, y, &alt, Face::EuroScope, TAG_FONT, color);
        let vs = ac.target.vertical_speed_fpm;
        if vs.abs() > 400 {
            // In the EuroScope font '^' and '|' are up and down arrows.
            let arrow = if vs > 0 { "^" } else { "|" };
            right = self.text(right, y, arrow, Face::EuroScope, TAG_FONT, color);
            let rate = format!("{:02}", (vs / 200).abs());
            right = self.text(right, y, &rate, Face::EuroScope, TAG_FONT, color);
        }
        right
    }

    fn alpha(&mut self, ac: &Aircraft, p: (i32, i32), state: &SituState, layout: &mut Layout) {
        let Some(plan) = ac.plan else { return };
        let cs = ac.callsign().to_owned();
        let blink = ac.blinking(state) && state.half_sec_tick;
        let tint = |c: Color| if blink { WHITE } else { c };
        let (ox, oy) = state
            .tag_offsets
            .get(&cs)
            .copied()
            .unwrap_or(DEFAULT_TAG_OFFSET);
        let (ox, oy) = (self.k(ox), self.k(oy));
        let ax = p.0 + ox;
        let line = |n: i32| p.1 + oy + (n as f32 * 11.0 * self.s).round() as i32;
        let (y1, y2, y3, y4) = (line(0), line(1), line(2), line(3));
        let mut region = |rect: [i32; 4], part| {
            layout.regions.push(HitRegion {
                rect,
                callsign: cs.clone(),
                part,
            })
        };

        // Line 1: [MEDEVAC] ACID + weight, SFI, comm type.
        let (face, cell, top) = if state.big_acid {
            (Face::EuroScope, BIG_ACID_FONT, y1 - self.k(2))
        } else {
            (Face::EuroScope, TAG_FONT, y1)
        };
        let mut x = ax;
        if ac.medevac {
            x = self.text(x, top, "+", Face::EuroScopeBold, TAG_FONT, tint(RED));
        }
        let weight = if matches!(plan.aircraft_type.as_str(), "B752" | "B753") {
            "/"
        } else {
            match plan.wake.as_str() {
                "H" => "+",
                "L" => "-",
                "J" => "$",
                _ => " ",
            }
        };
        let acid = format!("{cs}{weight}");
        let right = self.text(x, top, &acid, face, cell, tint(YELLOW));
        region([x, top, right, y2], Part::Callsign);
        x = right;

        let sfi = &plan.scratchpad;
        // The SFI is the letter in a " X" or " X REMARKS" scratchpad. An
        // empty one still leaves a space to click on.
        let sfi_form = sfi.starts_with(' ') && sfi.get(2..).and_then(|r| r.find(' ')) == Some(0);
        let sfi_text = if sfi_form || (!sfi.is_empty() && sfi.len() < 3) {
            sfi.get(1..2).unwrap_or("")
        } else if sfi.is_empty() {
            " "
        } else {
            ""
        };
        let right = self.text(x, top, sfi_text, face, cell, tint(YELLOW));
        region([x, top, right.max(x + 1), y2], Part::Sfi);
        x = right;
        let comm = match plan.comm_type.as_str() {
            "r" => "/r",
            "t" => "/t",
            _ => "",
        };
        let right = self.text(x, top, comm, face, cell, tint(YELLOW));
        region([x, top, right.max(x + 1), y2], Part::CommType);
        let line1_right = right;

        // Line 2: altitude, rate, cleared, filed, handoff, speed, assigned.
        let mut x = ax;
        let right = self.altitude_and_rate(ac, x, y2, tint(YELLOW));
        region([x, y2, right, y3], Part::Altitude);
        x = right + self.k(8);
        let cleared = plan.cleared_altitude_ft;
        let ext = state.ext && state.ext_alt.contains(&cs);
        if ((ac.altitude_ft - cleared).abs() > 200 && cleared != 0) || ext {
            let text = match cleared {
                0 => "Cclr".to_owned(),
                CLEARED_ILS | CLEARED_VISUAL => "CAPR".to_owned(),
                c => format!("C{}", three_digits(c / 100)),
            };
            x = self.text(x, y2, &text, Face::EuroScope, TAG_FONT, tint(ORANGE)) + self.k(8);
        }
        if ext {
            let filed = match plan.cruise_altitude_ft {
                0 => "Ffld".to_owned(),
                f => format!("F{}", three_digits(f / 100)),
            };
            x = self.text(x, y2, &filed, Face::EuroScope, TAG_FONT, tint(ORANGE)) + self.k(8);
        }
        let handoff = if !state.my_id.is_empty() && plan.handoff_target_id == state.my_id {
            plan.tracking_id.as_str()
        } else {
            plan.handoff_target_id.as_str()
        };
        x = self.text(
            x,
            y2,
            handoff,
            Face::EuroScope,
            TAG_FONT,
            tint(HANDOFF_YELLOW),
        ) + self.k(8);
        x = x.max(ax + self.k(38));
        let gs = (ac.target.ground_speed_kt / 10).to_string();
        let right = self.text(x, y2, &gs, Face::EuroScope, TAG_FONT, tint(YELLOW));
        region([x, y2, right, y3], Part::GroundSpeed);
        x = right + self.k(8);
        let mut assigned = Vec::new();
        if ac.flags == 4 && ac.target.flight_level_ft.unwrap_or(ac.target.altitude_ft) >= 28000 {
            if plan.assigned_speed_kt != 0 {
                assigned.push(format!("A{}", plan.assigned_speed_kt));
            } else if plan.assigned_mach != 0 {
                assigned.push(format!("A.{}", plan.assigned_mach));
            }
        } else {
            if plan.assigned_speed_kt != 0 {
                assigned.push(format!("A{}", plan.assigned_speed_kt));
            }
            if plan.assigned_mach != 0 {
                assigned.push(format!("A.{}", plan.assigned_mach));
            }
        }
        for text in assigned {
            let right = self.text(x, y2, &text, Face::EuroScope, TAG_FONT, tint(ORANGE));
            region([x, y2, right, y3], Part::AssignedSpeed);
            x = right + self.k(8);
        }

        // Line 3: type, destination.
        let right = self.text(
            ax,
            y3,
            &plan.aircraft_type,
            Face::EuroScope,
            TAG_FONT,
            tint(YELLOW),
        );
        region([ax, y3, right, y4], Part::AircraftType);
        let x = right + self.k(10);
        let highlighted = state.dest_highlighted(&plan.destination);
        let (mode, color) = if highlighted {
            (dest_panel_mode(state), tint(WHITE))
        } else {
            (
                state.dest_label.get(&cs).copied().unwrap_or(0),
                tint(YELLOW),
            )
        };
        let label = destination_label(ac, state, mode);
        let right = self.text(x, y3, &label, Face::EuroScope, TAG_FONT, color);
        region([x, y3, right, y4], Part::Destination);

        // Line 4: controller remarks, without the SFI prefix.
        if sfi.len() > 2 {
            let mut remarks = sfi.as_str();
            if remarks.starts_with(' ') {
                remarks = &remarks[1..];
                if remarks.find(' ') == Some(1) {
                    remarks = &remarks[2..];
                }
            }
            let right = self.text(ax, y4, remarks, Face::EuroScope, TAG_FONT, tint(YELLOW));
            region([ax, y4, right, y4 + self.cell(TAG_FONT)], Part::Remarks);
        }

        self.leader(ac, p, (ox, oy), line1_right, top, state);
    }

    /// The connector from the target to the tag, at 30, 45, 60 or 90
    /// degrees, then level to the tag.
    fn leader(
        &mut self,
        ac: &Aircraft,
        p: (i32, i32),
        (ox, oy): (i32, i32),
        line1_right: i32,
        line1_top: i32,
        state: &SituState,
    ) {
        // The plug-in compares pointers for the handoff case here, so in
        // practice only an ident makes the leader blink.
        let color = if ac.target.ident && state.half_sec_tick {
            WHITE
        } else {
            YELLOW
        };
        let connector_x = if ox >= 0 {
            p.0 + ox - self.k(3)
        } else {
            line1_right + self.k(3)
        };
        let connector_y = p.1 + oy + self.k(7);
        let area = PPS_AREA_RADIUS * self.s as f64;
        let (px, py) = (p.0 as f64, p.1 as f64);
        let mut origin;
        let mut dogleg = (p.0, connector_y);

        if connector_x != p.0 {
            let dx = (connector_x - p.0).abs() as f64;
            let dy = (p.1 - connector_y).abs() as f64;
            let phi = (dy / dx).atan();
            use std::f64::consts::PI;
            let theta = if phi < PI / 6.0 {
                30f64
            } else if phi < PI / 4.0 {
                45.0
            } else if phi < PI / 3.0 {
                60.0
            } else {
                30.0
            }
            .to_radians();
            let rise = py - connector_y as f64;
            let (sin, cos) = (area * theta.sin(), area * theta.cos());
            dogleg.0 = (px + rise / theta.tan()) as i32;
            origin = ((px + cos) as i32, (py - sin) as i32);
            if connector_x < p.0 {
                dogleg.0 = (px - rise / theta.tan()) as i32;
                origin = ((px - cos) as i32, (py - sin) as i32);
            }
            if connector_y > p.1 && connector_x > p.0 {
                dogleg.0 = (px - rise / theta.tan()) as i32;
                origin = ((px + cos) as i32, (py + sin) as i32);
            }
            if connector_y > p.1 && connector_x < p.0 {
                dogleg.0 = (px + rise / theta.tan()) as i32;
                origin = ((px - cos) as i32, (py + sin) as i32);
            }
            if phi >= PI / 3.0 {
                dogleg.0 = p.0;
                origin = (p.0, vertical(p, connector_y, area));
            }
        } else {
            origin = (p.0, vertical(p, connector_y, area));
        }
        if dogleg.1 == p.1 {
            let side = if ox > 0 { area } else { -area };
            origin = ((px + side) as i32, p.1);
            dogleg.0 = origin.0;
        }

        if line1_right < dogleg.0 {
            let down = if state.big_acid { 9 } else { 7 };
            let start = [line1_right + self.k(5), line1_top + self.k(down)];
            self.list.items.push(Item::Pen {
                points: vec![start, [dogleg.0, dogleg.1]],
                closed: false,
                color,
            });
        }
        self.list.items.push(Item::Pen {
            points: vec![
                [origin.0, origin.1],
                [dogleg.0, dogleg.1],
                [connector_x, connector_y],
            ],
            closed: false,
            color,
        });
        if ac.adsb {
            let (r0, r1) = (self.k(3), self.k(4));
            self.list.items.push(Item::Ellipse {
                rect: [dogleg.0 - r0, dogleg.1 - r0, dogleg.0 + r1, dogleg.1 + r1],
                color,
                filled: false,
            });
        }
    }
}

/// Leader origin straight above or below the target.
fn vertical(p: (i32, i32), connector_y: i32, area: f64) -> i32 {
    if connector_y < p.1 {
        p.1 - area as i32
    } else {
        p.1 + area as i32
    }
}

/// What the menu bar shows besides the plug-in's own state.
#[derive(Debug, Clone, Default)]
pub struct MenuInfo {
    /// Aircraft under my jurisdiction.
    pub jurisdiction: usize,
    /// Position IDs the quick look panel offers.
    pub cjs: Vec<String>,
    /// Nautical miles across the radar area.
    pub range_nm: f64,
    pub px_per_nm: f64,
    /// Sector file name, as EuroScope reports it.
    pub map_name: String,
}

/// Draws the menu bar along the top of the radar area, `width` pixels wide.
pub fn draw_menu_bar(
    list: &mut DisplayList,
    width: i32,
    scale: f32,
    state: &SituState,
    info: &MenuInfo,
    layout: &mut Layout,
) {
    let mut m = Menu {
        list,
        s: scale,
        layout,
    };
    m.background([0, 0, width, MENU_HEIGHT]);
    match state.bar_menu {
        Some(BarMenu::AltFilter) => alt_filter_menu(&mut m, state),
        Some(BarMenu::Halo) => halo_menu(&mut m, state),
        Some(BarMenu::Ptl) => ptl_menu(&mut m, state),
        None => main_layer(&mut m, state, info),
    }
    if state.setup_open {
        m.panel([0, 0, 305, 175]);
        m.text_centred([240, 63, 45, 15], "Big ACID");
        m.check([225, 66], state.big_acid, MenuButton::SetupBigAcid);
        m.button(
            [245, 170, 50, 20],
            "Close",
            false,
            MENU_TEXT,
            Some(MenuButton::SetupClose),
        );
    }
    if state.dest_open {
        m.panel([218, 0, 330, 90]);
        let slots = [(228, 36), (228, 62), (283, 36), (283, 62), (338, 83)];
        for (i, (x, y)) in slots.into_iter().enumerate() {
            m.check([x, y], state.dest[i].on, MenuButton::DestOn(i));
            m.field(
                [x + 15, y - 2, 32, 15],
                &state.dest[i].icao,
                MenuButton::DestIcao(i),
            );
        }
        m.check([398, 36], state.dest_dme, MenuButton::DestDme);
        m.text_centred([403, 25, 40, 30], "DME");
        m.check([448, 36], state.dest_est, MenuButton::DestEst);
        m.text_centred([451, 25, 40, 30], "EST");
        m.check([398, 62], state.dest_vfr, MenuButton::DestVfr);
        m.text_centred([403, 51, 40, 30], "VFR");
        m.button(
            [488, 90, 40, 20],
            "Close",
            false,
            MENU_TEXT,
            Some(MenuButton::DestClose),
        );
        m.button(
            [398, 78, 80, 20],
            "Clear All Dest",
            false,
            MENU_TEXT,
            Some(MenuButton::DestClearAll),
        );
    }
    if state.quick_look_open {
        m.panel([306, 0, 670, 60]);
        m.button(
            [900, 30, 70, 23],
            "Close",
            false,
            MENU_TEXT,
            Some(MenuButton::QuickLookClose),
        );
        m.button(
            [828, 30, 70, 23],
            "Clear All",
            false,
            MENU_TEXT,
            Some(MenuButton::QuickLookClearAll),
        );
        m.button(
            [828, 55, 70, 23],
            "Select All",
            false,
            MENU_TEXT,
            Some(MenuButton::QuickLookSelectAll),
        );
        let (mut dx, mut dy) = (0, 0);
        for (i, id) in info.cjs.iter().enumerate() {
            m.check(
                [317 + dx, 12 + dy],
                state.quick_look.contains(id),
                MenuButton::QuickLookCjs(i),
            );
            m.text_left([330 + dx, 11 + dy, 20, 10], id);
            dx += 38;
            if dx >= 440 {
                dx = 0;
                dy += 26;
            }
        }
    }
}

/// The Alt Filter submenu: Cancel, Clear Filter, OK and the two limits.
fn alt_filter_menu(m: &mut Menu, state: &SituState) {
    let (x, y) = (10, 6);
    m.button(
        [x, y, 50, 46],
        "Cancel",
        false,
        MENU_TEXT,
        Some(MenuButton::AltFilterCancel),
    );
    // VATCANSitu draws Clear Filter but gives it nothing to do.
    m.button([x + 52, y, 50, 46], "", false, MENU_TEXT, None);
    m.text_centred([x + 52, y + 12, 50, 15], "Clear");
    m.text_centred([x + 52, y + 22, 50, 15], "Filter");
    m.button(
        [x + 104, y, 50, 46],
        "OK",
        false,
        MENU_TEXT,
        Some(MenuButton::AltFilterOk),
    );
    let (x, y) = (x + 144, y + 6);
    m.text_centred([x, y, 55, 15], "Top:");
    m.field(
        [x + 45, y, 25, 15],
        &three_digits(state.filter_high),
        MenuButton::AltFilterTop,
    );
    m.text_centred([x, y + 20, 55, 15], "Base:");
    m.field(
        [x + 45, y + 20, 25, 15],
        &three_digits(state.filter_low),
        MenuButton::AltFilterBase,
    );
}

/// The halo submenu; while it is open, clicking a target toggles its halo.
fn halo_menu(m: &mut Menu, state: &SituState) {
    let (x, y) = (10, 6);
    m.button(
        [x, y, 70, 46],
        "Close",
        false,
        MENU_TEXT,
        Some(MenuButton::HaloClose),
    );
    m.button(
        [x + 72, y, 70, 46],
        "",
        false,
        MENU_TEXT,
        Some(MenuButton::HaloClearAll),
    );
    m.text_centred([x + 72, y + 12, 70, 15], "Clear All");
    m.text_centred([x + 72, y + 22, 70, 15], "Halos");
    m.text_centred([x + 144, y, 220, 13], "Halo Radius - nm");
    for (i, r) in HALO_RADII.into_iter().enumerate() {
        m.button(
            [x + 164 + 22 * i as i32, y + 13, 20, 15],
            &r.to_string(),
            r == state.halo_radius_nm,
            MENU_TEXT,
            Some(MenuButton::HaloRadius(r)),
        );
    }
    m.button(
        [370, y, 70, 46],
        "",
        state.halo_cursor,
        MENU_TEXT,
        Some(MenuButton::HaloCursor),
    );
    m.text_centred([370, y + 12, 70, 15], "Display");
    m.text_centred([370, y + 22, 70, 15], "Halo Cursor");
    m.text_centred([460, y, 200, 15], "Toggle Halo cursor ON - OFF.");
    m.text_centred([460, y + 16, 200, 15], "Select a Halo Radius.");
    m.text_centred(
        [460, y + 32, 200, 15],
        "Click on target to toggle Halo ON - OFF.",
    );
}

/// The PTL submenu; while it is open, clicking a target toggles its PTL.
fn ptl_menu(m: &mut Menu, state: &SituState) {
    let (x, y) = (10, 6);
    m.button(
        [x, y, 70, 46],
        "Close",
        false,
        MENU_TEXT,
        Some(MenuButton::PtlClose),
    );
    m.button(
        [x + 72, y, 70, 46],
        "",
        false,
        MENU_TEXT,
        Some(MenuButton::PtlClearAll),
    );
    m.text_centred([x + 72, y + 12, 70, 15], "Clear All");
    m.text_centred([x + 72, y + 22, 70, 15], "PTLs");
    m.button(
        [x + 144, y, 70, 46],
        "PTL All",
        state.ptl_all,
        MENU_TEXT,
        Some(MenuButton::PtlAll),
    );
    // Drawn by VATCANSitu without a function.
    m.button([x + 216, y, 70, 23], "Uncorr", false, MENU_TEXT, None);
    m.button([x + 216, y + 23, 70, 23], "Timeout", false, MENU_TEXT, None);
    let x = x + 288;
    m.text_centred([x, y, 250, 15], "PTL Length - Minutes");
    for (i, len) in PTL_LENGTHS.into_iter().enumerate() {
        let (col, row) = (i as i32 % 10, i as i32 / 10);
        m.button(
            [x + 12 + 22 * col, y + 15 + 15 * row, 20, 15],
            &len.to_string(),
            len == state.ptl_minutes,
            MENU_TEXT,
            Some(MenuButton::PtlLength(len)),
        );
    }
    m.button(
        [540, y, 35, 46],
        "WB",
        state.ptl_wb,
        MENU_TEXT,
        Some(MenuButton::PtlWb),
    );
    m.button(
        [577, y, 35, 46],
        "EB",
        state.ptl_eb,
        MENU_TEXT,
        Some(MenuButton::PtlEb),
    );
    m.text_centred([610, y, 150, 15], "Click on targets to toggle");
    m.text_centred([610, y + 16, 150, 15], "PTL ON-OFF.");
}

/// The menu bar's normal contents.
fn main_layer(m: &mut Menu, state: &SituState, info: &MenuInfo) {
    let x0 = 8;
    m.centred_text([x0, 14, x0 + 42, 29], &info.jurisdiction.to_string());
    m.button([x0 + 50, 6, 43, 23], "Tag HL", false, MENU_TEXT, None);
    m.button(
        [x0 + 95, 6, 43, 23],
        "Setup",
        false,
        MENU_TEXT,
        Some(MenuButton::Setup),
    );
    m.button(
        [x0 + 140, 6, 70, 23],
        "Aircraft State",
        false,
        MENU_TEXT,
        None,
    );
    m.button([x0 + 212, 6, 80, 23], "SSR:", false, MENU_TEXT, None);
    m.button([x0, 31, 48, 23], "Misc", false, MENU_GREY4, None);
    m.button([x0 + 50, 31, 43, 23], "Areas", false, MENU_TEXT, None);
    m.button([x0 + 95, 31, 43, 23], "Tags", false, MENU_TEXT, None);
    m.button(
        [x0 + 140, 31, 70, 23],
        "Flight Plan",
        false,
        MENU_TEXT,
        None,
    );
    m.button(
        [x0 + 212, 31, 80, 23],
        "Dest Airport",
        false,
        MENU_TEXT,
        Some(MenuButton::DestAirport),
    );

    m.button([310, 6, 70, 23], "Relocate", false, MENU_TEXT, None);
    m.button([310, 31, 35, 23], "Zoom", false, MENU_TEXT, None);
    m.button([345, 31, 35, 23], "Pan", false, MENU_TEXT, None);
    m.centred_text([388, 6, 438, 21], "Range");
    let per_inch = if info.px_per_nm > 0.0 {
        (109.0 / info.px_per_nm).round() as i64
    } else {
        0
    };
    m.centred_text([388, 21, 438, 36], &format!("1\" = {per_inch}nm"));
    m.dropdown(
        [388, 38, 35, 15],
        &(info.range_nm.round() as i64).to_string(),
    );
    m.button([423, 38, 15, 15], "", false, MENU_GREY4, None);
    m.icon([423, 38, 15, 15], &[(-2, -2), (3, -2), (1, 3)], MENU_GREY4);
    m.centred_text([440, 11, 475, 26], "Map");
    m.dropdown([448, 32, 75, 18], &info.map_name);
    m.button([521, 32, 18, 18], "", false, MENU_GREY4, None);
    m.icon([521, 32, 18, 18], &[(-2, -2), (3, -2), (1, 3)], MENU_GREY4);
    m.button([483, 6, 55, 23], "Overlays", true, MENU_TEXT, None);
    m.button([553, 6, 45, 23], "Preset", false, MENU_GREY4, None);
    m.dropdown([553, 32, 73, 18], "preset");
    m.button([626, 32, 18, 18], "", false, MENU_GREY4, None);
    m.icon([626, 32, 18, 18], &[(-2, -2), (3, -2), (1, 3)], MENU_GREY4);
    m.button([600, 6, 45, 23], "Back", false, MENU_GREY4, None);

    m.button(
        [658, 6, 50, 23],
        "Alt Filter",
        false,
        MENU_TEXT,
        Some(MenuButton::AltFilterOptions),
    );
    let filter = format!(
        "{} - {}",
        three_digits(state.filter_low),
        three_digits(state.filter_high)
    );
    m.button(
        [658, 31, 50, 23],
        &filter,
        state.filter_on,
        MENU_TEXT,
        Some(MenuButton::AltFilterToggle),
    );
    let halo = format!("Halo {}", state.halo_radius_nm);
    m.button(
        [722, 6, 45, 23],
        &halo,
        false,
        MENU_TEXT,
        Some(MenuButton::Halo),
    );
    let ptl = format!("PTL {}", state.ptl_minutes);
    m.button(
        [722, 31, 45, 23],
        &ptl,
        false,
        MENU_TEXT,
        Some(MenuButton::Ptl),
    );
    m.button([769, 6, 35, 23], "RBL", false, MENU_TEXT, None);
    m.button([769, 31, 35, 23], "PIV", false, MENU_TEXT, None);
    m.button([806, 6, 50, 23], "Rings 20", false, MENU_TEXT, None);
    m.button([806, 31, 50, 23], "Grid", false, MENU_TEXT, None);
    m.button([858, 6, 50, 23], "Airspace", false, MENU_TEXT, None);
    m.green_button([916, 6, 55, 23], &format!("CJS - {}", state.my_id));
    m.button(
        [916, 31, 55, 23],
        "Qck Look",
        !state.quick_look.is_empty(),
        MENU_TEXT,
        Some(MenuButton::QuickLook),
    );

    let t = 980;
    m.button([t, 6, 30, 23], "", false, MENU_GREY4, None);
    m.icon(
        [t, 6, 30, 23],
        &[
            (0, 0),
            (0, -5),
            (0, 5),
            (0, 0),
            (4, -4),
            (-4, 4),
            (0, 0),
            (4, 4),
            (-4, -4),
            (0, 0),
            (-5, 0),
            (5, 0),
            (0, 0),
        ],
        MENU_GREY4,
    );
    m.button(
        [t, 31, 30, 23],
        "ALL",
        state.all,
        MENU_TEXT,
        Some(MenuButton::All),
    );
    m.button(
        [t + 30, 6, 30, 23],
        "Ext",
        state.ext,
        MENU_TEXT,
        Some(MenuButton::Ext),
    );
    m.button([t + 30, 31, 60, 23], "EMode", false, MENU_GREY4, None);
    m.button(
        [t + 60, 6, 30, 23],
        "",
        false,
        MENU_TEXT,
        Some(MenuButton::ExtrapolatedTracks),
    );
    m.icon(
        [t + 60, 6, 30, 23],
        &[
            (0, -5),
            (-1, -4),
            (-1, -2),
            (-5, 2),
            (-5, 3),
            (-1, 1),
            (-1, 4),
            (-4, 6),
            (-4, 7),
            (0, 6),
            (4, 7),
            (4, 6),
            (1, 4),
            (1, 1),
            (5, 3),
            (5, 2),
            (1, -2),
            (1, -4),
            (0, -5),
        ],
        MENU_TEXT,
    );
    m.button([t + 92, 6, 62, 23], "Auto Tag", false, MENU_GREY4, None);
    m.button(
        [t + 92, 31, 62, 23],
        "CRDA",
        false,
        MENU_TEXT,
        Some(MenuButton::Crda),
    );
    m.button([t + 162, 6, 30, 23], "Ins1", false, MENU_GREY4, None);
    m.button([t + 162, 31, 30, 23], "Ins2", false, MENU_GREY4, None);

    let w = 1180;
    m.button(
        [w, 6, 30, 23],
        "High",
        false,
        MENU_TEXT,
        Some(MenuButton::WxHigh),
    );
    m.button(
        [w + 30, 6, 30, 23],
        "All",
        false,
        MENU_TEXT,
        Some(MenuButton::WxAll),
    );
    m.button([w, 31, 60, 23], "TOPS", false, MENU_GREY4, None);
    m.button([w + 62, 6, 30, 23], "", false, MENU_GREY4, None);
    m.icon(
        [w + 62, 6, 30, 23],
        &[(2, -5), (5, -5), (1, 0), (4, 0), (-3, 5), (0, 0), (-2, 0)],
        MENU_GREY4,
    );
    m.button([w + 62, 31, 30, 23], "Hist", false, MENU_GREY4, None);
}

struct Menu<'l> {
    list: &'l mut DisplayList,
    s: f32,
    layout: &'l mut Layout,
}

impl Menu<'_> {
    fn k(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }

    /// `[x, y, w, h]` in plug-in pixels to a scaled `[l, t, r, b]`.
    fn rect(&self, [x, y, w, h]: [i32; 4]) -> [i32; 4] {
        [self.k(x), self.k(y), self.k(x + w), self.k(y + h)]
    }

    fn fill(&mut self, rect: [i32; 4], color: Color) {
        self.list.items.push(Item::Rect {
            rect,
            color,
            filled: true,
        });
    }

    fn outline(&mut self, rect: [i32; 4], color: Color) {
        self.list.items.push(Item::Rect {
            rect,
            color,
            filled: false,
        });
    }

    /// GDI `Draw3dRect`: top and left in `tl`, bottom and right in `br`.
    fn bevel(&mut self, [l, t, r, b]: [i32; 4], tl: Color, br: Color) {
        self.fill([l, t, r - 1, t + 1], tl);
        self.fill([l, t, l + 1, b - 1], tl);
        self.fill([l, b - 1, r, b], br);
        self.fill([r - 1, t, r, b], br);
    }

    fn background(&mut self, rect: [i32; 4]) {
        let rect = self.rect(rect);
        self.fill(rect, MENU_GREY3);
        self.outline(rect, MENU_BORDER);
    }

    /// `TopMenu::DrawButton`: a two-pixel grey frame, the fill, and two
    /// nested bevels that swap when pressed; the label centred.
    fn button(
        &mut self,
        rect: [i32; 4],
        label: &str,
        pressed: bool,
        text: Color,
        action: Option<MenuButton>,
    ) {
        let fill = if pressed { MENU_GREY1 } else { MENU_GREY3 };
        self.framed(rect, label, pressed, fill, text, action);
    }

    fn green_button(&mut self, rect: [i32; 4], label: &str) {
        self.framed(rect, label, false, MENU_GREEN, MENU_TEXT, None);
    }

    fn framed(
        &mut self,
        rect: [i32; 4],
        label: &str,
        pressed: bool,
        fill: Color,
        text: Color,
        action: Option<MenuButton>,
    ) {
        let [l, t, r, b] = self.rect(rect);
        let (tl, br) = if pressed {
            (MENU_GREY2, MENU_GREY4)
        } else {
            (MENU_GREY4, MENU_GREY2)
        };
        // The 2 px pen straddles the edge; its outer half shows.
        self.outline([l - 1, t - 1, r + 1, b + 1], MENU_GREY4);
        self.fill([l, t, r, b], fill);
        self.bevel([l, t, r, b], tl, br);
        self.bevel([l + 1, t + 1, r - 1, b - 1], tl, br);
        self.label([l + 1, t + 1, r - 1, b - 1], label, text, true);
        if let Some(action) = action {
            self.layout.buttons.push(([l, t, r, b], action));
        }
    }

    /// `TopMenu::MakeDropDown`: a sunken field with left-aligned text.
    fn dropdown(&mut self, rect: [i32; 4], text: &str) {
        let [l, t, r, b] = self.rect(rect);
        self.outline([l - 1, t - 1, r + 1, b + 1], MENU_GREY4);
        self.fill([l, t, r, b], MENU_GREY3);
        self.bevel([l, t, r, b], MENU_GREY2, MENU_GREY4);
        self.bevel([l + 1, t + 1, r - 1, b - 1], MENU_GREY2, MENU_GREY4);
        self.label([l + 1, t + 1, r - 1, b - 1], text, MENU_TEXT, false);
    }

    /// A panel over the menu bar, which takes clicks on its background.
    fn panel(&mut self, rect: [i32; 4]) {
        self.background(rect);
        let r = self.rect(rect);
        self.layout.buttons.push((r, MenuButton::Panel));
    }

    /// `MakeText`: centred in `[x, y, w, h]`.
    fn text_centred(&mut self, rect: [i32; 4], text: &str) {
        let r = self.rect(rect);
        self.label(r, text, MENU_TEXT, true);
    }

    /// `MakeTextLeft`.
    fn text_left(&mut self, rect: [i32; 4], text: &str) {
        let r = self.rect(rect);
        self.label(r, text, MENU_TEXT, false);
    }

    /// A 10 by 10 check box: a small button, pressed when ticked.
    fn check(&mut self, [x, y]: [i32; 2], on: bool, action: MenuButton) {
        self.button([x, y, 10, 10], "", on, MENU_TEXT, Some(action));
    }

    /// `MakeField`: a sunken box with the value on the left; clicking it
    /// edits the value.
    fn field(&mut self, rect: [i32; 4], text: &str, action: MenuButton) {
        self.dropdown(rect, text);
        let r = self.rect(rect);
        self.layout.buttons.push((r, action));
    }

    fn centred_text(&mut self, rect: [i32; 4], text: &str) {
        let rect = [
            self.k(rect[0]),
            self.k(rect[1]),
            self.k(rect[2]),
            self.k(rect[3]),
        ];
        self.label(rect, text, MENU_TEXT, true);
    }

    /// `DrawText` with `DT_SINGLELINE | DT_VCENTER`, centred or left.
    fn label(&mut self, [l, t, r, b]: [i32; 4], text: &str, color: Color, centre: bool) {
        if text.is_empty() {
            return;
        }
        let size = MENU_FONT * self.s;
        let f = fonts();
        let w = f.width(Face::SegoeBold, size, text) as i32;
        let x = if centre { l + (r - l - w) / 2 } else { l };
        // DrawText clips to its rectangle: keep the characters that fit.
        let mut right = x;
        let text: String = text
            .chars()
            .take_while(|&c| {
                right += f.advance(Face::SegoeBold, size, c) as i32;
                right <= r || x < l
            })
            .collect();
        let y = t + (b - t - size.round() as i32) / 2;
        self.list.items.push(Item::Text {
            x: x as f32,
            y: y as f32,
            text,
            size,
            face: Face::SegoeBold,
            color,
        });
    }

    /// `TopMenu::DrawIconBut`: a filled polygon centred on the button.
    fn icon(&mut self, [x, y, w, h]: [i32; 4], points: &[(i32, i32)], color: Color) {
        let (cx, cy) = (x + w / 2 - 1, y + h / 2);
        let pts: Vec<[i32; 2]> = points
            .iter()
            .map(|&(px, py)| [self.k(cx + px), self.k(cy + py)])
            .collect();
        self.list.items.push(Item::PenFill {
            points: pts.clone(),
            color,
        });
        self.list.items.push(Item::Pen {
            points: pts,
            closed: true,
            color,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use situ_core::geo::LatLon;
    use situ_proto::{FlightPlan, ServerHello, ServerMessage, Target};

    const CENTER: LatLon = LatLon::new(45.0, -73.0);

    fn store(plan: Option<FlightPlan>, target: Target) -> TrafficStore {
        let mut s = TrafficStore::new();
        s.apply(
            ServerMessage::Hello(ServerHello {
                callsign: "MTL_CTR".into(),
                transition_altitude_ft: 18000,
                ..Default::default()
            }),
            0.0,
        );
        if let Some(p) = plan {
            s.apply(ServerMessage::FlightPlan(p), 0.0);
        }
        s.apply(ServerMessage::Target(target), 0.0);
        s
    }

    fn target(cs: &str) -> Target {
        Target {
            callsign: cs.into(),
            lat: CENTER.lat,
            lon: CENTER.lon,
            altitude_ft: 24000,
            flight_level_ft: Some(23900),
            ground_speed_kt: 450,
            vertical_speed_fpm: -1500,
            squawk: "2301".into(),
            radar_flags: Some(3),
            correlated: Some(true),
            ..Default::default()
        }
    }

    fn plan(cs: &str, state: FlightPlanState) -> FlightPlan {
        FlightPlan {
            callsign: cs.into(),
            aircraft_type: "B77W".into(),
            wake: "H".into(),
            rules: "I".into(),
            destination: "CYYZ".into(),
            cleared_altitude_ft: 11000,
            tracking_controller: if state == FlightPlanState::Assumed {
                "MTL_CTR".into()
            } else {
                String::new()
            },
            tracking_id: "MT".into(),
            state,
            ..Default::default()
        }
    }

    fn render(store: &TrafficStore, state: &SituState) -> (DisplayList, Layout, (i32, i32)) {
        let projection = Projection::new(CENTER);
        let view = View::new(800.0, 600.0, 4.0);
        let mut list = DisplayList::default();
        let layout = draw(
            &mut list,
            store,
            &projection,
            &view,
            1.0,
            state,
            MENU_HEIGHT,
        );
        (list, layout, (400, 300))
    }

    #[test]
    fn tracked_aircraft_gets_the_alpha_tag() {
        let s = store(Some(plan("ACA1", FlightPlanState::Assumed)), target("ACA1"));
        let (list, layout, p) = render(&s, &SituState::default());
        let texts: Vec<&str> = list.texts().collect();
        // Callsign with the heavy symbol, flight level with the descent
        // arrow and rate, cleared level, ground speed / 10, type, destination.
        for want in [
            "ACA1+", "239", "|", "07", "C110", "45", "B77W", "CYYZ", "MT",
        ] {
            assert!(texts.contains(&want), "{want} missing from {texts:?}");
        }
        let callsign = layout
            .hit(p.0 + 22, p.1 - 18)
            .expect("callsign is clickable");
        assert_eq!(callsign.part, Part::Callsign);
        assert_eq!(layout.hit(p.0, p.1).unwrap().part, Part::Symbol);
        // A hexagon for a correlated IFR target without RVSM.
        assert!(list
            .items
            .iter()
            .any(|i| matches!(i, Item::Pen { points, closed: true, .. } if points.len() == 6)));
    }

    #[test]
    fn untracked_aircraft_gets_the_bravo_tag_until_opened() {
        let s = store(
            Some(plan("ACA1", FlightPlanState::NonConcerned)),
            target("ACA1"),
        );
        let mut state = SituState::default();
        let (list, _, _) = render(&s, &state);
        let texts: Vec<&str> = list.texts().collect();
        assert_eq!(texts, ["MT", "239", "|", "07"]);
        state.opened.insert("ACA1".into());
        let (list, _, _) = render(&s, &state);
        assert!(list.texts().any(|t| t == "ACA1+"));
    }

    #[test]
    fn uncorrelated_target_shows_squawk_and_asterisk() {
        let mut t = target("N123");
        t.correlated = Some(false);
        let s = store(None, t);
        let (list, layout, p) = render(&s, &SituState::default());
        let texts: Vec<&str> = list.texts().collect();
        assert_eq!(texts, ["2301", "239", "|", "07"]);
        let pens = list
            .items
            .iter()
            .filter(|i| matches!(i, Item::Pen { closed: false, .. }))
            .count();
        assert_eq!(pens, 4, "asterisk");
        assert_eq!(layout.hit(p.0 + 12, p.1 - 15).unwrap().part, Part::Squawk);
    }

    #[test]
    fn altitude_filter_spares_my_traffic() {
        let state = SituState {
            filter_low: 250,
            ..Default::default()
        };
        let s = store(
            Some(plan("ACA1", FlightPlanState::NonConcerned)),
            target("ACA1"),
        );
        assert!(render(&s, &state).0.items.is_empty());
        let s = store(Some(plan("ACA1", FlightPlanState::Assumed)), target("ACA1"));
        assert!(!render(&s, &state).0.items.is_empty());
    }

    #[test]
    fn ptl_and_halo_draw_on_request() {
        let s = store(Some(plan("ACA1", FlightPlanState::Assumed)), target("ACA1"));
        let base = render(&s, &SituState::default()).0.items.len();
        let state = SituState {
            ptl_all: true,
            ..Default::default()
        };
        let (list, _, p) = render(&s, &state);
        assert_eq!(list.items.len(), base + 1);
        let line = list.items.iter().find_map(|i| match i {
            Item::Pen { points, color, .. } if *color == PTL_GREEN => Some(points.clone()),
            _ => None,
        });
        // 450 kt for 3 minutes is 22.5 NM.
        let line = line.expect("a PTL");
        assert_eq!(line[0], [p.0, p.1]);
        assert_ne!(line[1], line[0]);
        let mut state = SituState::default();
        state.halos.insert("ACA1".into());
        assert_eq!(render(&s, &state).0.items.len(), base + 1);
    }

    #[test]
    fn destination_suffix_follows_the_mode() {
        let mut p = plan("ACA1", FlightPlanState::Assumed);
        p.distance_to_destination_nm = 225.0;
        let s = store(Some(p), target("ACA1"));
        let mut state = SituState {
            utc_seconds: 10 * 3600,
            ..Default::default()
        };
        let track = s.track("ACA1").unwrap();
        let ac = Aircraft::new(track, &s, &state).unwrap();
        assert_eq!(destination_label(&ac, &state, 0), "CYYZ");
        assert_eq!(destination_label(&ac, &state, 1), "CYYZ-225");
        assert_eq!(destination_label(&ac, &state, 3), "CYYZ-225-10:30");
        state.airports.insert("CYYZ".into(), CENTER);
        let ac = Aircraft::new(track, &s, &state).unwrap();
        assert_eq!(destination_label(&ac, &state, 1), "CYYZ-0");
    }

    #[test]
    fn menu_bar_buttons_are_clickable() {
        let mut list = DisplayList::default();
        let mut layout = Layout::default();
        let state = SituState {
            my_id: "UL".into(),
            filter_low: 5,
            filter_high: 280,
            ..Default::default()
        };
        let info = MenuInfo {
            jurisdiction: 2,
            range_nm: 193.0,
            px_per_nm: 9.0,
            // Short enough to fit the box in any font; longer names are
            // clipped, and CI runners have no Segoe UI.
            map_name: "CZUL".into(),
            ..Default::default()
        };
        draw_menu_bar(&mut list, 1400, 1.0, &state, &info, &mut layout);
        let texts: Vec<&str> = list.texts().collect();
        for want in ["005 - 280", "CJS - UL", "1\" = 12nm", "193", "CZUL", "2"] {
            assert!(texts.contains(&want), "{want} missing");
        }
        assert_eq!(layout.button(990, 40), Some(MenuButton::All));
        assert_eq!(layout.button(680, 40), Some(MenuButton::AltFilterToggle));
        assert_eq!(layout.button(60, 15), None, "Tag HL does nothing");
    }
}
