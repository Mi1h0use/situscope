//! Situscope display application.

// No console window behind the GUI on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod fp_dialog;
mod list_popups;
mod source;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use list_popups::{Choice, PopupAction};
use situ_core::asr::Asr;
use situ_core::ese::{EseData, FreeText};
use situ_core::geo::{LatLon, Projection, View};
use situ_core::lists::{KeyValues, ListConfig};
use situ_core::sector::SectorData;
use situ_core::store::TrafficStore;
use situ_core::symbology::Symbology;
use situ_proto::{
    AircraftCommand, ClientMessage, FlightPlanState, Handoff, HandoffAction, ServerMessage,
    DEFAULT_PORT,
};
use situ_render::chrome::{self, Handler};
use situ_render::es_popup::{self, PopupPart};
use situ_render::lists::{self as eslists, FpFilters, ListKind, ListPart, ListView, OnGround};
use situ_render::situ::{self, Aircraft, BarMenu, Layout, MenuButton, MenuInfo, Part, SituState};
use situ_render::situ_menu::{self, MenuAction, MenuHit, MenuLayout, OpenMenu};
use situ_render::{DisplayList, Item, PreparedSector, Rasterizer, Style};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use source::{Source, SourceEvent, SourceSpec};

slint::include_modules!();

const USAGE: &str = "\
situscope: scope display for the Situscope EuroScope bridge

USAGE:
    situscope [OPTIONS]

OPTIONS:
    --connect <HOST:PORT>   Bridge to connect to [default: 127.0.0.1:47810]
    --token <TOKEN>         Shared token, if the bridge requires one
    --demo [COUNT]          Show built-in synthetic traffic instead
    --replay <FILE>         Play back a recorded session instead
    --sector <FILE>         Sector file (.sct) to draw as background
    --asr <FILE>            Display definition (.asr) to open with
    --asr-dir <DIR>         Where to look for .asr files to choose from
                            [default: the sector file's folder]
    --symbology <FILE>      EuroScope symbology settings, for map colours
    --center <LAT,LON>      Centre of the display, in decimal degrees
    -h, --help              Print this help

ENVIRONMENT:
    SITUSCOPE_SECTOR        Sector file to use when --sector is not given
";

/// Montréal / Trudeau: where the display opens with nothing else to go on.
const DEFAULT_CENTER: LatLon = LatLon::new(45.4706, -73.7408);
const DEFAULT_PX_PER_NM: f64 = 4.0;
const DEMO_COUNT: usize = 60;
/// A press that moves less than this, in physical pixels, is a click.
const CLICK_SLOP_PX: f64 = 4.0;
/// Height of EuroScope's title bar, which its list positions include.
const ES_TITLE_BAR: i32 = 24;

struct Options {
    source: SourceSpec,
    address: String,
    token: String,
    sector: Option<PathBuf>,
    asr: Option<PathBuf>,
    asr_dir: Option<PathBuf>,
    symbology: Option<PathBuf>,
    center: Option<LatLon>,
    /// Development aid: save the window to this PNG, then exit.
    screenshot: Option<PathBuf>,
    screenshot_after: f64,
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut address = format!("127.0.0.1:{DEFAULT_PORT}");
    let mut token = String::new();
    let mut demo = None;
    let mut replay = None;
    let mut sector = std::env::var_os("SITUSCOPE_SECTOR").map(PathBuf::from);
    let mut asr = None;
    let mut asr_dir = None;
    let mut symbology = None;
    let mut center = None;
    let mut screenshot = None;
    let mut screenshot_after = 3.0;

    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--connect" => address = value("--connect")?,
            "--token" => token = value("--token")?,
            "--replay" => replay = Some(PathBuf::from(value("--replay")?)),
            "--sector" => sector = Some(PathBuf::from(value("--sector")?)),
            "--asr" => asr = Some(PathBuf::from(value("--asr")?)),
            "--asr-dir" => asr_dir = Some(PathBuf::from(value("--asr-dir")?)),
            "--symbology" => symbology = Some(PathBuf::from(value("--symbology")?)),
            "--center" => {
                let v = value("--center")?;
                let parsed = v.split_once(',').and_then(|(lat, lon)| {
                    Some(LatLon::new(
                        lat.trim().parse().ok()?,
                        lon.trim().parse().ok()?,
                    ))
                });
                match parsed {
                    Some(p) if p.lat.abs() <= 90.0 && p.lon.abs() <= 180.0 => center = Some(p),
                    _ => return Err(format!("invalid --center {v}, expected LAT,LON")),
                }
            }
            "--screenshot" => screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--screenshot-after" => {
                screenshot_after = value("--screenshot-after")?
                    .parse()
                    .map_err(|_| "invalid --screenshot-after")?;
            }
            "--demo" => {
                let count = match args.peek().and_then(|v| v.parse().ok()) {
                    Some(n) => {
                        args.next();
                        n
                    }
                    None => DEMO_COUNT,
                };
                demo = Some(count);
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }

    let source = match (demo, replay) {
        (Some(_), Some(_)) => return Err("--demo and --replay cannot be combined".into()),
        (Some(count), None) => SourceSpec::Demo { count },
        (None, Some(path)) => SourceSpec::Replay { path },
        (None, None) => SourceSpec::Bridge {
            address: address.clone(),
            token: token.clone(),
        },
    };
    Ok(Some(Options {
        source,
        address,
        token,
        sector,
        asr,
        asr_dir,
        symbology,
        center,
        screenshot,
        screenshot_after,
    }))
}

/// What the inline editor changes.
#[derive(Debug, Clone, PartialEq)]
enum EditTarget {
    /// An aircraft's scratch pad.
    Scratchpad(String),
    /// The altitude filter limits, in hundreds of feet.
    FilterTop,
    FilterBase,
    /// A Dest Airport slot.
    DestIcao(usize),
}

/// EuroScope's popup edit box over a field.
#[derive(Debug, Clone)]
struct Edit {
    target: EditTarget,
    /// The box, in physical pixels.
    rect: [i32; 4],
    text: String,
}

/// A mouse button held down on the radar area.
struct Press {
    button: i32,
    /// Where it went down and where it is now, in physical pixels.
    start: (f64, f64),
    last: (f64, f64),
    moved: bool,
    /// For a middle-button tag drag: the aircraft and its tag offset then.
    tag: Option<(String, (i32, i32))>,
    /// For a list drag: which list and where it was.
    list: Option<(usize, (i32, i32))>,
}

struct App {
    store: TrafficStore,
    projection: Projection,
    /// In physical pixels.
    view: View,
    sector: Option<SectorData>,
    free_text: Vec<FreeText>,
    asr: Option<Asr>,
    /// CSiT display with the VATCANSitu menu bar ("IFR"), or without ("VFR").
    menu_bar: bool,
    situ: SituState,
    /// Where the last frame drew things, for clicks.
    layout: Layout,
    /// Area to zoom to once the size of the scope is known.
    pending_area: Option<(LatLon, LatLon)>,
    prepared: Option<PreparedSector>,
    style: Style,
    rasterizer: Rasterizer,
    source: Source,
    /// Messages in the chat area, oldest first.
    chat: Vec<String>,
    last_status: String,
    /// Name of the open display file, for the title bar.
    display_name: String,
    /// Window size in physical pixels.
    window: (f64, f64),
    /// Display files found next to the sector file, in menu order.
    asr_files: Vec<PathBuf>,
    /// The bridge to connect to from the Connection menu.
    bridge: SourceSpec,
    /// EuroScope's flight plan lists, as configured.
    lists: Vec<(ListKind, ListConfig)>,
    fp_filters: FpFilters,
    /// Limits of EuroScope's on-the-ground test, for the Departure list.
    on_ground: OnGround,
    /// SEL drawn under SIL (`m_ConnectSELtoSIL`).
    sel_under_sil: bool,
    /// Where the last frame drew each list's top-left, by list index; a
    /// list is moved to fit a window smaller than EuroScope's.
    list_drawn_at: Vec<(usize, (i32, i32))>,
    /// Where the last frame drew the lists: list index and part.
    list_parts: Vec<([i32; 4], usize, ListPart)>,
    /// VATCANSitu's aircraft menu, when open.
    menu: Option<OpenMenu>,
    /// A EuroScope popup opened from a list, and what it acts on.
    popup: Option<(es_popup::Popup, PopupAction)>,
    /// Where the last frame drew the popup.
    popup_parts: Vec<([i32; 4], PopupPart)>,
    /// The inline editor, when open.
    edit: Option<Edit>,
    /// The editor changed and the window must follow.
    edit_dirty: bool,
    /// A flight plan dialog to open, by callsign.
    open_fp: Option<String>,
    /// The open flight plan dialog.
    fp: Option<FpDialog>,
    menu_layout: MenuLayout,
    /// Preferred SFI letters (`prefSFI` in the display file).
    pref_sfi: String,
    /// The second the title bar clock last showed.
    clock_second: u64,
    connected: bool,
    /// The centre follows the traffic until the user or a sector file fixes it.
    auto_center: bool,
    press: Option<Press>,
    next_command_id: u64,
    dirty: bool,
    started: Instant,
}

impl App {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn set_projection(&mut self, center: LatLon) {
        self.projection = Projection::new(center);
        self.prepared = self.sector.as_ref().map(|s| {
            PreparedSector::with_selection(
                s,
                &self.free_text,
                self.asr.as_ref(),
                &self.projection,
                &self.style,
            )
        });
        self.view.center_x = 0.0;
        self.view.center_y = 0.0;
        self.dirty = true;
    }

    /// Opens a display definition, or the whole sector file without one.
    fn open_asr(&mut self, asr: Option<Asr>) {
        let plugin = |key: &str| {
            asr.as_ref()
                .and_then(|a| a.plugin.get(&("VATCANSitu".to_owned(), key.to_owned())))
                .cloned()
        };
        let level = |key: &str| plugin(key).and_then(|v| v.trim().parse::<i32>().ok());
        self.situ.filter_low = level("altFilterLow").unwrap_or(0);
        self.situ.filter_high = level("altFilterHigh").unwrap_or(0);
        self.menu_bar = plugin("DisplayTypeName").is_none_or(|t| t != "VFR");
        self.pref_sfi = plugin("prefSFI")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ABCDEFGHIJ".into());
        self.view
            .set_rotation_deg(asr.as_ref().map_or(0.0, |a| a.rotation_deg));
        let area = asr.as_ref().and_then(|a| a.window_area);
        self.asr = asr;
        match area {
            Some((sw, ne)) => {
                self.auto_center = false;
                self.set_projection(LatLon::new(
                    (sw.lat + ne.lat) / 2.0,
                    (sw.lon + ne.lon) / 2.0,
                ));
                self.pending_area = Some((sw, ne));
                self.fit_pending_area();
            }
            None => self.set_projection(self.projection.center()),
        }
    }

    fn fit_pending_area(&mut self) {
        // Before the window is laid out the scope is one pixel across.
        if self.view.width < 2.0 || self.view.height < 2.0 {
            return;
        }
        if let Some((sw, ne)) = self.pending_area.take() {
            self.view
                .fit(self.projection.project(sw), self.projection.project(ne));
            self.dirty = true;
        }
    }

    fn drain_source(&mut self) {
        let now = self.now();
        while let Ok(event) = self.source.events.try_recv() {
            match event {
                SourceEvent::Status { text, connected } => {
                    if !connected && self.connected {
                        // Stale targets must not sit on the scope looking live.
                        self.store.clear();
                    }
                    if text != self.last_status {
                        self.say(&text);
                        self.last_status = text;
                    }
                    self.connected = connected;
                    self.dirty = true;
                }
                SourceEvent::Message(msg) => {
                    match &*msg {
                        ServerMessage::Result(result) => {
                            if !result.ok {
                                let message = result.message.clone();
                                self.say(&message);
                            }
                            continue;
                        }
                        ServerMessage::FlightPlan(fp) => self.note_handoff_accepted(fp, now),
                        _ => {}
                    }
                    let synced = matches!(*msg, ServerMessage::Synced);
                    self.dirty |= self.store.apply(*msg, now);
                    if synced && self.auto_center {
                        self.center_on_traffic();
                    }
                }
            }
        }
        self.dirty |= self.store.expire(now);
        let before = self.situ.handoff_accepted.len();
        self.situ
            .handoff_accepted
            .retain(|_, t| now - *t < situ::HANDOFF_ACCEPTED_BLINK_S);
        self.dirty |= before != self.situ.handoff_accepted.len();
    }

    /// The plug-in blinks a tag for a while after the next controller took
    /// it, then drops it to bravo.
    fn note_handoff_accepted(&mut self, fp: &situ_proto::FlightPlan, now: f64) {
        let was_mine_leaving = self
            .store
            .track(&fp.callsign)
            .and_then(|t| t.flight_plan.as_ref())
            .is_some_and(|old| old.state == FlightPlanState::TransferFromMe);
        if was_mine_leaving
            && !matches!(
                fp.state,
                FlightPlanState::TransferFromMe | FlightPlanState::Assumed
            )
        {
            self.situ.handoff_accepted.insert(fp.callsign.clone(), now);
            self.situ.opened.remove(&fp.callsign);
        }
    }

    fn center_on_traffic(&mut self) {
        let positions: Vec<LatLon> = self.store.tracks().filter_map(|t| t.position()).collect();
        if positions.is_empty() {
            return;
        }
        let n = positions.len() as f64;
        // A plain mean is fine for a regional picture; this only picks where
        // the display opens.
        let center = LatLon::new(
            positions.iter().map(|p| p.lat).sum::<f64>() / n,
            positions.iter().map(|p| p.lon).sum::<f64>() / n,
        );
        self.auto_center = false;
        self.set_projection(center);
    }

    /// My position ID, from the controller list.
    fn my_id(&self) -> String {
        let me = self.store.source().map_or("", |s| s.callsign.as_str());
        self.store
            .controllers()
            .find(|c| !me.is_empty() && c.callsign == me)
            .map(|c| c.position_id.clone())
            .unwrap_or_default()
    }

    /// Adds a line to the chat area, the way EuroScope shows plug-in
    /// messages: `[HH:MM:SS] Sender: text`.
    fn say(&mut self, text: &str) {
        let (h, m, sec) = utc_now();
        self.chat
            .push(format!("[{h:02}:{m:02}:{sec:02}] Situscope: {text}"));
        if self.chat.len() > 200 {
            self.chat.remove(0);
        }
        self.dirty = true;
    }

    /// Switches to another traffic source. Dropping the old one stops its
    /// thread and discards whatever it still had queued.
    fn switch_source(&mut self, spec: SourceSpec) {
        self.source = source::spawn(spec);
        self.store.clear();
        self.connected = false;
        self.last_status.clear();
        self.dirty = true;
    }

    /// Converts window pixels to radar-area pixels, if inside the radar.
    fn to_radar(&self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        (y >= 0.0 && y < self.view.height).then_some((x, y))
    }

    /// Opens a display file, or the whole sector file with `None`.
    fn open_display(&mut self, path: Option<&Path>) {
        let asr = match path.map(Asr::load) {
            Some(Ok(asr)) => Some(asr),
            Some(Err(e)) => {
                self.say(&format!("{}: {e}", path.unwrap().display()));
                return;
            }
            None => None,
        };
        self.display_name = path
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().trim().to_owned())
            .unwrap_or_default();
        self.open_asr(asr);
    }

    /// The topmost list part at a window pixel.
    fn list_part(&self, (x, y): (f64, f64)) -> Option<(usize, ListPart)> {
        let (x, y) = (x as i32, y as i32);
        self.list_parts
            .iter()
            .rev()
            .find(|([l, t, r, b], _, _)| x >= *l && x < *r && y >= *t && y < *b)
            .map(|(_, i, p)| (*i, *p))
    }

    /// A click on a list at a physical pixel.
    fn list_click(&mut self, button: i32, index: usize, part: ListPart, at: (i32, i32)) {
        let Some((kind, config)) = self.lists.get_mut(index) else {
            return;
        };
        let kind = *kind;
        self.dirty = true;
        match (button, part) {
            (0, ListPart::Collapse) => config.header_only = !config.header_only,
            (0, ListPart::Close) => config.visible = false,
            (0, ListPart::Filter(i)) if kind == ListKind::FlightPlan => self.fp_filters.toggle(i),
            (0, ListPart::SizeButton) => {
                self.popup = Some(list_popups::list_size(index, config, at))
            }
            (0, ListPart::ColumnsButton) => {
                self.popup = Some(list_popups::columns(index, config, at))
            }
            // A second click on the sorting column reverses it.
            (0, ListPart::ColumnTitle(i)) => {
                let n = i as i32 + 1;
                config.ordering_column = if config.ordering_column == n { -n } else { n };
            }
            (_, ListPart::Cell(r, c)) => {
                let config = config.clone();
                let rows = eslists::rows(kind, &config, &self.list_context_data());
                let (Some(row), Some(column)) = (rows.get(r), config.enabled_columns().nth(c))
                else {
                    return;
                };
                let callsign = row.callsign.clone();
                self.select(&callsign);
                let (function, plugin) = if button == 0 {
                    (column.left_function, &column.left_plugin)
                } else {
                    (column.right_function, &column.right_plugin)
                };
                let cell = self
                    .list_parts
                    .iter()
                    .find(|(_, i, p)| *i == index && *p == part)
                    .map_or([at.0, at.1, at.0 + 60, at.1 + 13], |(rect, _, _)| *rect);
                if plugin.is_empty() {
                    self.list_function(function, &callsign, at, cell);
                }
            }
            // The setup dialog is not built yet.
            _ => {}
        }
    }

    /// Runs one of EuroScope's tag functions from a list cell. Functions
    /// not built yet do nothing beyond selecting the aircraft.
    fn list_function(&mut self, function: u32, callsign: &str, at: (i32, i32), cell: [i32; 4]) {
        let Some(track) = self.store.track(callsign) else {
            return;
        };
        let tracked_by_me =
            Aircraft::new(track, &self.store, &self.situ).is_some_and(|a| a.tracked_by_me);
        let tracked_by_other = !tracked_by_me
            && track
                .flight_plan
                .as_ref()
                .is_some_and(|p| !p.tracking_controller.is_empty());
        // EuroScope offers these only when nobody else tracks the aircraft.
        if tracked_by_other && matches!(function, 11 | 12 | 14 | 15 | 29 | 32) {
            return;
        }
        let cleared = track.flight_plan.as_ref().is_some_and(|p| p.cleared);
        self.popup = match function {
            7 => {
                self.open_fp = Some(callsign.to_owned());
                None
            }
            8 => list_popups::handoff(track, &self.store, tracked_by_me, at),
            11 => list_popups::temp_altitude(track, at),
            12 => list_popups::assigned_speed(track, at),
            14 => list_popups::assigned_heading(track, at),
            15 => list_popups::assigned_mach(track, at),
            27 => {
                let callsign = callsign.to_owned();
                self.command(|id| {
                    ClientMessage::SetCleared(situ_proto::SetCleared {
                        id,
                        callsign,
                        cleared: !cleared,
                    })
                });
                None
            }
            28 => list_popups::ground_status(track, at),
            29 => {
                self.start_edit(EditTarget::Scratchpad(callsign.to_owned()), cell);
                None
            }
            32 => Some(list_popups::comm_type(callsign, at)),
            _ => None,
        };
    }

    /// Opens the inline editor over `rect` (physical pixels) on the
    /// current value.
    fn start_edit(&mut self, target: EditTarget, rect: [i32; 4]) {
        let text = match &target {
            EditTarget::Scratchpad(cs) => self
                .store
                .track(cs)
                .and_then(|t| t.flight_plan.as_ref())
                .map(|p| p.scratchpad.clone())
                .unwrap_or_default(),
            EditTarget::FilterTop => format!("{:03}", self.situ.filter_high),
            EditTarget::FilterBase => format!("{:03}", self.situ.filter_low),
            EditTarget::DestIcao(i) => self.situ.dest[*i].icao.clone(),
        };
        self.edit = Some(Edit { target, rect, text });
        self.edit_dirty = true;
    }

    /// Ends inline editing; `Some` applies the text.
    fn finish_edit(&mut self, text: Option<String>) {
        self.edit_dirty = true;
        self.dirty = true;
        let (Some(edit), Some(text)) = (self.edit.take(), text) else {
            return;
        };
        let text = text.to_uppercase();
        match edit.target {
            // CZUL capitalises scratch pads (`SET_CapitalizeFPAndScratch`).
            // Spaces stay: VATCANSitu's SFI is a leading " X".
            EditTarget::Scratchpad(callsign) => self.command(|id| {
                ClientMessage::SetScratchpad(situ_proto::SetScratchpad { id, callsign, text })
            }),
            // Flight levels; anything else leaves the limit as it was.
            EditTarget::FilterTop | EditTarget::FilterBase => {
                if let Ok(level) = text.trim().parse::<i32>() {
                    if edit.target == EditTarget::FilterTop {
                        self.situ.filter_high = level.max(0);
                    } else {
                        self.situ.filter_low = level.max(0);
                    }
                }
            }
            EditTarget::DestIcao(i) => {
                self.situ.dest[i].icao = text.trim().chars().take(4).collect();
            }
        }
    }

    /// A click while a list popup is open. Returns true if the popup took
    /// it; a click outside closes it.
    fn popup_click(&mut self, button: i32, at: (i32, i32)) -> bool {
        let Some((mut popup, action)) = self.popup.take() else {
            return false;
        };
        self.dirty = true;
        match es_popup::hit(&self.popup_parts, at.0, at.1) {
            None => return true,
            Some(PopupPart::Frame) => {}
            Some(PopupPart::ScrollUp) => popup.scroll_by(-1),
            Some(PopupPart::ScrollDown) => popup.scroll_by(1),
            Some(PopupPart::Entry(i)) if button == 0 => {
                if popup.entries.get(i).is_some_and(|e| e.enabled) {
                    return self.popup_choose(popup, action, i, at);
                }
            }
            Some(PopupPart::Entry(_)) => {}
        }
        self.popup = Some((popup, action));
        true
    }

    /// Acts on entry `i` of a popup. Returns true.
    fn popup_choose(
        &mut self,
        mut popup: es_popup::Popup,
        action: PopupAction,
        i: usize,
        at: (i32, i32),
    ) -> bool {
        match action {
            PopupAction::ListSize(list, sizes) => {
                if let (Some((_, config)), Some(size)) = (self.lists.get_mut(list), sizes.get(i)) {
                    config.size = *size;
                }
            }
            // Columns stay open so several can be toggled.
            PopupAction::Columns(list) => {
                if let Some((_, config)) = self.lists.get_mut(list) {
                    if let Some(c) = config.columns.get_mut(i) {
                        c.enabled = !c.enabled;
                    }
                    popup.entries = list_popups::columns_entries(config);
                }
                self.popup = Some((popup, PopupAction::Columns(list)));
            }
            PopupAction::Aircraft(cs, choices) => {
                let Some(choice) = choices.get(i).cloned() else {
                    return true;
                };
                self.aircraft_choice(cs, choice, at);
            }
        }
        true
    }

    fn aircraft_choice(&mut self, cs: String, choice: Choice, at: (i32, i32)) {
        let handoff = |action, to: String| {
            let callsign = cs.clone();
            move |id| {
                ClientMessage::Handoff(Handoff {
                    id,
                    callsign,
                    action,
                    to,
                })
            }
        };
        match choice {
            Choice::Assume => {
                let callsign = cs.clone();
                self.command(|id| ClientMessage::Track(AircraftCommand { id, callsign }))
            }
            Choice::Accept => self.command(handoff(HandoffAction::Accept, String::new())),
            Choice::Refuse => self.command(handoff(HandoffAction::Refuse, String::new())),
            Choice::Transfer(to) => self.command(handoff(HandoffAction::Initiate, to)),
            Choice::ManualTransfer => {
                self.popup = Some(list_popups::manual_transfer(&cs, &self.store, at));
            }
            Choice::Release => {
                let callsign = cs.clone();
                self.command(|id| ClientMessage::Release(AircraftCommand { id, callsign }))
            }
            Choice::Uncorrelate => {
                let callsign = cs.clone();
                self.command(|id| ClientMessage::Uncorrelate(AircraftCommand { id, callsign }))
            }
            Choice::ClearedAltitude(altitude_ft) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetClearedAltitude(situ_proto::SetClearedAltitude {
                        id,
                        callsign,
                        altitude_ft,
                    })
                })
            }
            Choice::GroundState(state) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetGroundState(situ_proto::SetGroundState {
                        id,
                        callsign,
                        state: state.to_owned(),
                    })
                })
            }
            Choice::AssignedSpeed(speed_kt) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetAssignedSpeed(situ_proto::SetAssignedSpeed {
                        id,
                        callsign,
                        speed_kt,
                    })
                })
            }
            Choice::AssignedMach(mach) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetAssignedMach(situ_proto::SetAssignedMach {
                        id,
                        callsign,
                        mach,
                    })
                })
            }
            Choice::AssignedHeading(heading) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetAssignedHeading(situ_proto::SetAssignedHeading {
                        id,
                        callsign,
                        heading,
                    })
                })
            }
            Choice::Comm(c) => {
                let callsign = cs.clone();
                self.command(|id| {
                    ClientMessage::SetCommType(situ_proto::SetCommType {
                        id,
                        callsign,
                        comm: c.to_string(),
                    })
                })
            }
        }
    }

    /// The pointer moved: hover highlight in the popup.
    fn popup_hover(&mut self, at: (i32, i32)) {
        let hit = es_popup::hit(&self.popup_parts, at.0, at.1);
        if let Some((popup, _)) = self.popup.as_mut() {
            let hover = match hit {
                Some(PopupPart::Entry(i)) => Some(i),
                _ => popup.hover,
            };
            if hover != popup.hover {
                popup.hover = hover;
                self.dirty = true;
            }
        }
    }

    fn over_popup(&self, at: (f64, f64)) -> bool {
        self.popup.is_some() && es_popup::hit(&self.popup_parts, at.0 as i32, at.1 as i32).is_some()
    }

    fn list_context_data(&self) -> eslists::Context<'_> {
        eslists::Context {
            store: &self.store,
            symbology: &self.style.symbology,
            my_id: &self.situ.my_id,
            fp_filters: self.fp_filters,
            on_ground: self.on_ground,
            utc_minutes: (utc_seconds() % 86_400 / 60) as u32,
        }
    }

    /// Draws the visible lists in window pixels.
    fn draw_lists(&mut self, list: &mut situ_render::DisplayList) {
        let s = self.style.scale;
        let header_color = self
            .style
            .symbology
            .color("Other", "list header")
            .unwrap_or([174, 174, 174]);
        let ctx = self.list_context_data();
        let filters = self.fp_filters.as_array();
        let mut parts = Vec::new();
        let mut sil_corner = None;
        let mut drawn_at = Vec::new();
        for (i, (kind, config)) in self.lists.iter().enumerate() {
            if !config.visible {
                continue;
            }
            let rows = eslists::rows(*kind, config, &ctx);
            // Positions are EuroScope window coordinates, which count its
            // 24 pixel title bar; Situscope has none.
            let mut at = (config.x, config.y - ES_TITLE_BAR);
            // Docked SEL hangs under SIL, 6 pixels below it.
            if *kind == ListKind::SectorExit && self.sel_under_sil {
                if let Some(corner) = sil_corner {
                    at = corner;
                }
            }
            // Keep the list inside a window smaller than EuroScope's.
            let width = eslists::list_width(config);
            let max_x = (self.window.0 / s as f64) as i32 - width;
            let max_y = (self.view.height / s as f64) as i32 - eslists::HEADER_HEIGHT;
            at = (at.0.min(max_x).max(0), at.1.min(max_y).max(0));
            if *kind == ListKind::SectorInbound {
                let bottom = at.1 + eslists::list_height(config, rows.len());
                sil_corner = Some((at.0, bottom + 6));
            }
            drawn_at.push((i, at));
            let view = ListView {
                kind: *kind,
                config,
                rows: &rows,
                filters: &filters,
                header_color,
            };
            for (rect, part) in eslists::draw(list, &view, at, s) {
                parts.push((rect, i, part));
            }
        }
        self.list_parts = parts;
        self.list_drawn_at = drawn_at;
    }

    /// The window title: what EuroScope's title bar shows.
    fn window_title(&self) -> String {
        let me = self
            .store
            .source()
            .map(|s| s.callsign.clone())
            .unwrap_or_default();
        let mut parts = vec!["Situscope".to_owned()];
        if !me.is_empty() {
            let frequency = self
                .store
                .controllers()
                .find(|c| c.callsign == me)
                .map(|c| format!(" {:.3}", c.frequency_mhz))
                .unwrap_or_default();
            parts.push(format!("{me}{frequency}"));
        }
        if !self.display_name.is_empty() {
            parts.push(self.display_name.clone());
        }
        if let Some(asel) = self.store.asel() {
            parts.push(format!("ASEL {asel}"));
        }
        let (h, m, sec) = utc_now();
        parts.push(format!("{h:02}:{m:02}:{sec:02}Z"));
        parts.join("  -  ")
    }

    /// Sends a command if the source takes them; does nothing otherwise.
    fn command(&mut self, make: impl FnOnce(u64) -> ClientMessage) {
        if !self.store.accepts_commands() {
            return;
        }
        self.next_command_id += 1;
        self.source.send(make(self.next_command_id));
    }

    fn select(&mut self, callsign: &str) {
        let callsign = callsign.to_owned();
        self.command(|id| ClientMessage::Select(AircraftCommand { id, callsign }));
    }

    fn menu_top(&self) -> i32 {
        if self.menu_bar {
            (situ::MENU_HEIGHT as f32 * self.style.scale).round() as i32
        } else {
            0
        }
    }

    /// The open menu's primary and secondary entries.
    fn menu_entries(&self) -> Option<(Vec<situ_menu::Entry>, Vec<situ_menu::Entry>)> {
        let menu = self.menu.as_ref()?;
        let track = self.store.track(&menu.callsign)?;
        let ac = Aircraft::new(track, &self.store, &self.situ)?;
        let primary = situ_menu::entries(&ac, &self.store);
        let letters = if menu.sfi_expanded {
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        } else {
            &self.pref_sfi
        };
        let secondary = menu
            .sub
            .map(|(sub, _)| situ_menu::submenu_entries(sub, &self.store, letters))
            .unwrap_or_default();
        Some((primary, secondary))
    }

    /// The pointer moved over the radar area: hover highlight, and open the
    /// secondary menu of a row that has one.
    fn hover(&mut self, x: i32, y: i32) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        menu.hover = Some((x, y));
        if let Some(MenuHit::Primary(row)) = self.menu_layout.hit(x, y) {
            let entries = self.menu_entries().map(|e| e.0).unwrap_or_default();
            let sub = entries.get(row).and_then(|e| e.submenu).map(|s| (s, row));
            if let Some(menu) = self.menu.as_mut() {
                if menu.sub.map(|s| s.0) != sub.map(|s| s.0) {
                    menu.sfi_expanded = false;
                }
                menu.sub = sub;
            }
        }
        self.dirty = true;
    }

    /// A click while the menu is open. Returns true if the menu took it.
    fn menu_click(&mut self, button: i32, x: i32, y: i32) -> bool {
        let Some(menu) = self.menu.clone() else {
            return false;
        };
        let hit = self.menu_layout.hit(x, y);
        let entry = match (&hit, self.menu_entries()) {
            (Some(MenuHit::Primary(i)), Some((p, _))) => p.get(*i).cloned(),
            (Some(MenuHit::Secondary(i)), Some((_, s))) => s.get(*i).cloned(),
            _ => None,
        };
        self.dirty = true;
        let Some(entry) = entry.filter(|_| button == 0) else {
            // Any other click closes the menu.
            self.menu = None;
            return true;
        };
        if entry.submenu.is_some() {
            if let (Some(MenuHit::Primary(row)), Some(m)) = (hit, self.menu.as_mut()) {
                m.sub = entry.submenu.map(|s| (s, row));
            }
            return true;
        }
        let Some(action) = entry.action else {
            return true;
        };
        let cs = menu.callsign.clone();
        match action {
            MenuAction::SfiExpand => {
                if let Some(m) = self.menu.as_mut() {
                    m.sfi_expanded = true;
                }
                return true;
            }
            MenuAction::Assume => {
                self.command(|id| ClientMessage::Track(AircraftCommand { id, callsign: cs }))
            }
            MenuAction::Release => {
                self.command(|id| ClientMessage::Release(AircraftCommand { id, callsign: cs }))
            }
            MenuAction::Decorrelate => {
                self.command(|id| ClientMessage::Uncorrelate(AircraftCommand { id, callsign: cs }))
            }
            MenuAction::FlightPlan => self.open_fp = Some(cs),
            MenuAction::Handoff(to) => self.handoff(cs, to),
            MenuAction::HandoffTo(position) => {
                let to = self
                    .store
                    .controllers()
                    .find(|c| c.position_id == position)
                    .map(|c| c.callsign.clone());
                if let Some(to) = to {
                    self.handoff(cs, to);
                }
            }
            MenuAction::Sfi(choice) => {
                let current = self
                    .store
                    .track(&cs)
                    .and_then(|t| t.flight_plan.as_ref())
                    .map(|p| p.scratchpad.clone())
                    .unwrap_or_default();
                let text = situ_menu::modify_sfi(&current, &choice);
                self.command(|id| {
                    ClientMessage::SetScratchpad(situ_proto::SetScratchpad {
                        id,
                        callsign: cs,
                        text,
                    })
                });
            }
            MenuAction::CommType(c) => self.command(|id| {
                ClientMessage::SetCommType(situ_proto::SetCommType {
                    id,
                    callsign: cs,
                    comm: c.to_string(),
                })
            }),
        }
        self.menu = None;
        true
    }

    fn handoff(&mut self, callsign: String, to: String) {
        self.command(|id| {
            ClientMessage::Handoff(Handoff {
                id,
                callsign,
                action: HandoffAction::Initiate,
                to,
            })
        });
    }

    /// A click (press and release without moving) at a physical pixel.
    fn click(&mut self, button: i32, x: f64, y: f64) {
        let (xi, yi) = (x as i32, y as i32);
        if self.over_menu_bar(xi, yi) {
            if button == 0 {
                if let Some((rect, b)) = self.layout.button_at(xi, yi) {
                    self.menu_button(b, rect);
                }
            }
            return;
        }
        if self.menu_click(button, xi, yi) {
            return;
        }
        let Some(hit) = self.layout.hit(xi, yi).cloned() else {
            return;
        };
        if button == 1 && hit.part == Part::Callsign {
            self.select(&hit.callsign);
            self.menu = Some(OpenMenu {
                callsign: hit.callsign.clone(),
                at: (xi, yi),
                sub: None,
                sfi_expanded: false,
                hover: None,
            });
            self.dirty = true;
            return;
        }
        let cs = hit.callsign;
        let tracked_by_me = self
            .store
            .track(&cs)
            .and_then(|t| Aircraft::new(t, &self.store, &self.situ))
            .is_some_and(|a| a.tracked_by_me);
        let handoff_to_me = self
            .store
            .track(&cs)
            .and_then(|t| Aircraft::new(t, &self.store, &self.situ))
            .is_some_and(|a| a.handoff_to_me);
        match (button, hit.part) {
            (0, Part::Symbol) => {
                self.select(&cs);
                // With the halo or PTL tool, the click also toggles those.
                let set = match self.situ.tool() {
                    Some(BarMenu::Halo) => Some(&mut self.situ.halos),
                    Some(BarMenu::Ptl) => Some(&mut self.situ.ptls),
                    _ => None,
                };
                if let Some(set) = set {
                    if !set.remove(&cs) {
                        set.insert(cs.clone());
                    }
                }
                // Bravo opens to alpha; alpha closes unless it is mine,
                // ALL is on, or it was opened for another reason.
                if !self.situ.opened.remove(&cs) && !tracked_by_me && !self.situ.all {
                    self.situ.opened.insert(cs);
                }
            }
            // The SFI, comm type and remarks edit the scratch pad; right
            // click picks the comm type.
            (0, Part::Sfi | Part::CommType | Part::Remarks) => {
                self.select(&cs);
                let [l, t, r, b] = hit.rect;
                let width = (60.0 * self.style.scale) as i32;
                self.start_edit(EditTarget::Scratchpad(cs), [l, t, r.max(l + width), b]);
            }
            (1, Part::Sfi | Part::CommType | Part::Remarks) => {
                self.select(&cs);
                self.popup = Some(list_popups::comm_type(&cs, (xi, yi)));
            }
            (1, Part::Altitude) => {
                self.select(&cs);
                if let Some(track) = self.store.track(&cs) {
                    self.popup = list_popups::temp_altitude(track, (xi, yi));
                }
            }
            // Ground speed: left assigns a speed, right a Mach number;
            // right on the destination assigns a heading.
            (_, Part::GroundSpeed | Part::AssignedSpeed) | (1, Part::Destination) => {
                self.select(&cs);
                if let Some(track) = self.store.track(&cs) {
                    self.popup = match (button, hit.part) {
                        (1, Part::Destination) => list_popups::assigned_heading(track, (xi, yi)),
                        (0, _) => list_popups::assigned_speed(track, (xi, yi)),
                        _ => list_popups::assigned_mach(track, (xi, yi)),
                    };
                }
            }
            (1, Part::AircraftType) => {
                self.select(&cs);
                self.open_fp = Some(cs);
            }
            // Cycles the destination's distance and estimate, unless the
            // Dest Airport panel highlights it.
            (0, Part::Destination) => {
                let highlighted = self
                    .store
                    .track(&cs)
                    .and_then(|t| t.flight_plan.as_ref())
                    .is_some_and(|p| self.situ.dest_highlighted(&p.destination));
                if !highlighted {
                    let mode = self.situ.dest_label.entry(cs).or_insert(0);
                    *mode = (*mode + 1) % 4;
                }
            }
            (0, Part::Callsign) => {
                self.select(&cs);
                if handoff_to_me {
                    let callsign = cs.clone();
                    self.command(|id| {
                        ClientMessage::Handoff(Handoff {
                            id,
                            callsign,
                            action: HandoffAction::Accept,
                            to: String::new(),
                        })
                    });
                }
            }
            (0, Part::Altitude) => {
                if self.situ.ext && !self.situ.ext_alt.remove(&cs) {
                    self.situ.ext_alt.insert(cs);
                }
            }
            (_, Part::Symbol | Part::Callsign | Part::AircraftType | Part::Squawk) => {
                self.select(&cs);
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn menu_button(&mut self, button: MenuButton, rect: [i32; 4]) {
        let st = &mut self.situ;
        let flip = |b: &mut bool| *b = !*b;
        match button {
            MenuButton::AltFilterToggle => flip(&mut st.filter_on),
            MenuButton::All => flip(&mut st.all),
            MenuButton::Ext => {
                flip(&mut st.ext);
                if !st.ext {
                    st.ext_alt.clear();
                }
            }
            MenuButton::Setup => st.setup_open = true,
            MenuButton::SetupBigAcid => flip(&mut st.big_acid),
            MenuButton::SetupClose => st.setup_open = false,
            MenuButton::DestAirport => {
                st.dest_open = true;
                st.quick_look_open = false;
            }
            MenuButton::DestOn(i) => flip(&mut st.dest[i].on),
            MenuButton::DestIcao(i) => self.start_edit(EditTarget::DestIcao(i), rect),
            MenuButton::DestDme => flip(&mut st.dest_dme),
            MenuButton::DestEst => flip(&mut st.dest_est),
            MenuButton::DestVfr => flip(&mut st.dest_vfr),
            MenuButton::DestClearAll => st.dest.iter_mut().for_each(|d| d.on = false),
            MenuButton::DestClose => st.dest_open = false,
            MenuButton::QuickLook => {
                st.quick_look_open = true;
                st.dest_open = false;
            }
            MenuButton::QuickLookCjs(i) => {
                if let Some(id) = situ_menu::nearby_cjs(&self.store).get(i) {
                    if !self.situ.quick_look.remove(id) {
                        self.situ.quick_look.insert(id.clone());
                    }
                }
            }
            MenuButton::QuickLookClose => st.quick_look_open = false,
            MenuButton::QuickLookClearAll => st.quick_look.clear(),
            MenuButton::QuickLookSelectAll => {
                self.situ.quick_look = situ_menu::nearby_cjs(&self.store).into_iter().collect();
            }
            MenuButton::AltFilterOptions => st.bar_menu = Some(BarMenu::AltFilter),
            // The limits apply as typed; OK and Cancel both close.
            MenuButton::AltFilterCancel | MenuButton::AltFilterOk => st.bar_menu = None,
            MenuButton::AltFilterTop => self.start_edit(EditTarget::FilterTop, rect),
            MenuButton::AltFilterBase => self.start_edit(EditTarget::FilterBase, rect),
            MenuButton::Halo => st.bar_menu = Some(BarMenu::Halo),
            MenuButton::HaloClose | MenuButton::PtlClose => st.bar_menu = None,
            MenuButton::HaloClearAll => st.halos.clear(),
            MenuButton::HaloRadius(r) => st.halo_radius_nm = r,
            MenuButton::HaloCursor => flip(&mut st.halo_cursor),
            MenuButton::Ptl => st.bar_menu = Some(BarMenu::Ptl),
            MenuButton::PtlClearAll => {
                st.ptls.clear();
                st.ptl_all = false;
            }
            MenuButton::PtlAll => flip(&mut st.ptl_all),
            MenuButton::PtlLength(n) => st.ptl_minutes = n,
            MenuButton::PtlWb => flip(&mut st.ptl_wb),
            MenuButton::PtlEb => flip(&mut st.ptl_eb),
            // Extrapolated flight plans, CRDA and weather are not built.
            MenuButton::ExtrapolatedTracks
            | MenuButton::Crda
            | MenuButton::WxHigh
            | MenuButton::WxAll
            | MenuButton::Panel => {}
        }
        self.dirty = true;
    }

    /// Whether a radar pixel is on the menu bar or one of its panels,
    /// which hang below it.
    fn over_menu_bar(&self, x: i32, y: i32) -> bool {
        self.menu_bar && (y < self.menu_top() || self.layout.button_at(x, y).is_some())
    }

    /// VATCANSitu's function keys: F3 toggles PTL All, F9 toggles ALL.
    fn function_key(&mut self, n: i32) {
        match n {
            // Escape closes an open popup or tag menu.
            0 => {
                if self.popup.take().is_none() && self.menu.take().is_none() {
                    return;
                }
            }
            3 => self.situ.ptl_all = !self.situ.ptl_all,
            9 => self.situ.all = !self.situ.all,
            _ => return,
        }
        self.dirty = true;
    }

    /// Moves a dragged alpha tag, with the plug-in's limits and snaps.
    fn drag_tag(&mut self, callsign: &str, start: (i32, i32), dx: f64, dy: f64) {
        let s = self.style.scale as f64;
        let (mut x, mut y) = (
            start.0 + (dx / s).round() as i32,
            start.1 + (dy / s).round() as i32,
        );
        let width = 60;
        x = x.clamp(-60 - width, 60);
        y = y.clamp(-45 - 25, 45);
        if x > -width / 2 && x < 3 {
            x = 3;
        } else if x > -width && x <= -width / 2 {
            x = -width;
        }
        if y > -14 && y < 0 {
            y = -7;
        }
        self.situ.tag_offsets.insert(callsign.to_owned(), (x, y));
        if self.situ.all {
            self.situ.opened.insert(callsign.to_owned());
        }
        self.dirty = true;
    }

    fn render(&mut self) -> Option<Image> {
        let (w, h) = (self.window.0 as u32, self.window.1 as u32);
        self.situ.my_id = self.my_id();
        self.situ.utc_seconds = utc_seconds() % 86_400;
        let mut list =
            situ_render::scope::build_map(self.prepared.as_ref(), &self.view, &self.style);
        let top = self.menu_top();
        self.layout = situ::draw(
            &mut list,
            &self.store,
            &self.projection,
            &self.view,
            self.style.scale,
            &self.situ,
            top,
        );
        if self.menu_bar {
            let s = self.style.scale as f64;
            let jurisdiction = self
                .store
                .tracks()
                .filter_map(|t| Aircraft::new(t, &self.store, &self.situ))
                .filter(|a| a.tracked_by_me)
                .count();
            let info = MenuInfo {
                jurisdiction,
                cjs: situ_menu::nearby_cjs(&self.store),
                range_nm: self.view.width / self.view.px_per_nm,
                px_per_nm: self.view.px_per_nm / s,
                map_name: self
                    .sector
                    .as_ref()
                    .map(|s| s.name.clone())
                    .unwrap_or_default(),
            };
            situ::draw_menu_bar(
                &mut list,
                (self.view.width / s) as i32,
                self.style.scale,
                &self.situ,
                &info,
                &mut self.layout,
            );
        }
        // VATCANSitu's aircraft menu, over everything on the radar.
        if let (Some(menu), Some((primary, secondary))) = (self.menu.clone(), self.menu_entries()) {
            let bounds = (w as i32, self.view.height as i32);
            self.menu_layout = situ_menu::draw(
                &mut list,
                &menu,
                &primary,
                &secondary,
                bounds,
                self.style.scale,
            );
        } else {
            self.menu = None;
            self.menu_layout = MenuLayout::default();
        }
        // The radar area above the chat area.
        let chat_background = self
            .style
            .symbology
            .color("Chat", "background")
            .unwrap_or([8, 8, 8]);
        let mut window = DisplayList {
            background: chat_background,
            items: vec![Item::Rect {
                rect: [0, 0, w as i32, self.view.height as i32],
                color: list.background,
                filled: true,
            }],
        };
        window.items.extend(list.items);
        self.draw_lists(&mut window);
        // A list popup, over everything.
        self.popup_parts = match &self.popup {
            Some((popup, _)) => {
                es_popup::draw(&mut window, popup, (w as i32, h as i32), self.style.scale)
            }
            None => Vec::new(),
        };
        let handlers = [Handler {
            name: "Situscope".into(),
            unread: false,
            selected: false,
        }];
        let chat = chrome::Chat {
            handlers: &handlers,
            lines: &self.chat,
            command: "",
            background: chat_background,
        };
        chrome::draw_chat(&mut window, w as i32, h as i32, self.style.scale, &chat);

        let pixmap = self.rasterizer.render(&window, w, h)?;
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(pixmap.data(), w, h);
        Some(Image::from_rgba8_premultiplied(buffer))
    }
}

fn main() {
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return,
        Err(e) => {
            eprintln!("situscope: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(options) {
        eprintln!("situscope: {e}");
        std::process::exit(1);
    }
}

fn run(options: Options) -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;

    let mut notices = Vec::new();
    let sector = options
        .sector
        .as_ref()
        .and_then(|path| match SectorData::load(path) {
            Ok(sector) => Some(sector),
            Err(e) => {
                notices.push(format!("sector file {}: {e}", path.display()));
                None
            }
        });

    // Labels live in the .ese file that ships next to the sector file.
    let free_text = options
        .sector
        .as_ref()
        .and_then(|path| EseData::load(&path.with_extension("ese")).ok())
        .map(|ese| ese.free_text)
        .unwrap_or_default();

    let search_dir = options
        .asr_dir
        .clone()
        .or_else(|| Some(options.sector.as_ref()?.parent()?.to_path_buf()));
    // EuroScope settings files ship in the sector package's folders.
    let mut symbology_file = options.symbology.clone();
    let (mut list_files, mut general, mut layout) = (Vec::new(), None, None);
    let mut asr_files = Vec::new();
    if let Some(dir) = &search_dir {
        find_settings_files(dir, 4, &mut |path, name| {
            if name.ends_with(".asr") {
                asr_files.push(path.to_path_buf());
            } else if !name.ends_with(".txt") {
            } else if name.contains("symbology") {
                symbology_file.get_or_insert_with(|| path.to_path_buf());
            } else if name.contains("list configuration") {
                list_files.push(path.to_path_buf());
            } else if name.contains("general settings") {
                general.get_or_insert_with(|| path.to_path_buf());
            } else if name.contains("screen layout") {
                layout.get_or_insert_with(|| path.to_path_buf());
            }
        });
    }
    list_files.sort();
    asr_files.sort_by_key(|p| p.file_name().map(|n| n.to_ascii_lowercase()));
    if let Some(path) = &options.asr {
        if !asr_files.contains(path) {
            asr_files.insert(0, path.clone());
        }
    }
    let mut lists: Vec<(ListKind, ListConfig)> = list_files
        .iter()
        .filter_map(|p| ListConfig::load(p).ok())
        .filter_map(|c| Some((ListKind::from_id(&c.id)?, c)))
        .collect();
    // SIL first, so SEL can dock under it.
    lists.sort_by_key(|(k, _)| *k != ListKind::SectorInbound);
    let general = general
        .and_then(|p| KeyValues::load(&p).ok())
        .unwrap_or_default();
    let fp_filters = FpFilters::from_settings(&general);
    let layout = layout
        .and_then(|p| KeyValues::load(&p).ok())
        .unwrap_or_default();
    let sel_under_sil = layout.flag("m_ConnectSELtoSIL", false);
    let on_ground = OnGround::from_settings(&layout);
    let mut style = Style::default();
    if let Some(Ok(symbology)) = symbology_file.as_deref().map(Symbology::load) {
        style.apply_symbology(&symbology);
    }
    let asr = match options.asr.as_deref().map(Asr::load) {
        Some(Ok(asr)) => Some(asr),
        Some(Err(e)) => {
            notices.push(format!("display file: {e}"));
            None
        }
        None => None,
    };

    let fixed_center = options
        .center
        .or_else(|| sector.as_ref().and_then(|s| s.default_center()));
    let app = Rc::new(RefCell::new(App {
        store: TrafficStore::new(),
        projection: Projection::new(DEFAULT_CENTER),
        view: View::new(1.0, 1.0, DEFAULT_PX_PER_NM),
        sector,
        free_text,
        asr: None,
        menu_bar: true,
        situ: SituState::default(),
        layout: Layout::default(),
        pending_area: None,
        prepared: None,
        style,
        rasterizer: Rasterizer::new(),
        source: source::spawn(options.source),
        chat: Vec::new(),
        last_status: String::new(),
        display_name: options
            .asr
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().trim().to_owned())
            .unwrap_or_default(),
        window: (1.0, 1.0),
        asr_files: asr_files.clone(),
        bridge: SourceSpec::Bridge {
            address: options.address.clone(),
            token: options.token.clone(),
        },
        lists,
        fp_filters,
        on_ground,
        sel_under_sil,
        list_parts: Vec::new(),
        list_drawn_at: Vec::new(),
        menu: None,
        popup: None,
        popup_parts: Vec::new(),
        edit: None,
        edit_dirty: false,
        open_fp: None,
        fp: None,
        menu_layout: MenuLayout::default(),
        pref_sfi: "ABCDEFGHIJ".into(),
        clock_second: 0,
        connected: false,
        auto_center: fixed_center.is_none(),
        press: None,
        next_command_id: 0,
        dirty: true,
        started: Instant::now(),
    }));
    {
        let mut app = app.borrow_mut();
        app.situ.airports = app
            .sector
            .iter()
            .flat_map(|s| &s.airports)
            .map(|a| (a.name.clone(), a.pos))
            .collect();
        app.set_projection(fixed_center.unwrap_or(DEFAULT_CENTER));
        app.open_asr(asr);
        for notice in notices {
            app.say(&notice);
        }
    }

    // Menus.
    let names: Vec<SharedString> = asr_files
        .iter()
        .map(|p| {
            p.file_stem()
                .map(|n| n.to_string_lossy().trim().to_owned())
                .unwrap_or_default()
                .into()
        })
        .collect();
    ui.set_display_names(ModelRc::new(VecModel::from(names)));
    ui.set_bridge_label(format!("Bridge {}", options.address).into());
    let refresh_lists = {
        let (app, weak) = (app.clone(), ui.as_weak());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let entries: Vec<ListEntry> = app
                .borrow()
                .lists
                .iter()
                .map(|(kind, c)| ListEntry {
                    name: kind.title().into(),
                    visible: c.visible,
                })
                .collect();
            ui.set_list_entries(ModelRc::new(VecModel::from(entries)));
        }
    };
    refresh_lists();
    ui.on_toggle_list({
        let (app, refresh) = (app.clone(), refresh_lists.clone());
        move |i| {
            {
                let mut app = app.borrow_mut();
                if let Some((_, c)) = app.lists.get_mut(i as usize) {
                    c.visible = !c.visible;
                }
                app.dirty = true;
            }
            refresh();
        }
    });
    ui.on_open_display({
        let app = app.clone();
        move |i| {
            let mut app = app.borrow_mut();
            if let Some(path) = app.asr_files.get(i as usize).cloned() {
                app.open_display(Some(&path));
            }
        }
    });
    ui.on_whole_sector({
        let app = app.clone();
        move || app.borrow_mut().open_display(None)
    });
    ui.on_open_display_file({
        let app = app.clone();
        move || {
            let start = app
                .borrow()
                .asr_files
                .first()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let mut dialog = rfd::FileDialog::new().add_filter("EuroScope display", &["asr"]);
            if let Some(dir) = start {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                app.borrow_mut().open_display(Some(&path));
            }
        }
    });
    ui.on_use_bridge({
        let app = app.clone();
        move || {
            let mut app = app.borrow_mut();
            let spec = app.bridge.clone();
            app.auto_center = app.sector.is_none();
            app.switch_source(spec);
        }
    });
    ui.on_use_demo({
        let app = app.clone();
        move || {
            let mut app = app.borrow_mut();
            app.auto_center = app.sector.is_none();
            app.switch_source(SourceSpec::Demo { count: DEMO_COUNT });
        }
    });
    ui.on_exit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_function_key({
        let app = app.clone();
        move |n| app.borrow_mut().function_key(n)
    });
    ui.on_edit_accepted({
        let app = app.clone();
        move |text| app.borrow_mut().finish_edit(Some(text.to_string()))
    });
    ui.on_edit_cancelled({
        let app = app.clone();
        move || app.borrow_mut().finish_edit(None)
    });

    // Slint reports logical pixels; the scope works in physical ones.
    let scale = {
        let weak = ui.as_weak();
        move || {
            weak.upgrade()
                .map(|ui| ui.window().scale_factor() as f64)
                .unwrap_or(1.0)
        }
    };

    ui.on_pointer({
        let (app, scale) = (app.clone(), scale.clone());
        move |kind, button, x, y| {
            let s = scale();
            let at = (x as f64 * s, y as f64 * s);
            let mut app = app.borrow_mut();
            if kind == 2 {
                let cursor = app.to_radar(at).map(|(x, y)| (x as i32, y as i32));
                if app.situ.halo_cursor && cursor != app.situ.cursor {
                    app.dirty = true;
                }
                app.situ.cursor = cursor;
                app.popup_hover((at.0 as i32, at.1 as i32));
                if let Some(r) = app.to_radar(at) {
                    app.hover(r.0 as i32, r.1 as i32);
                }
                return;
            }
            if kind == 0 && app.edit.is_some() {
                app.finish_edit(None);
            }
            if kind == 0 {
                // Middle button on an alpha tag item starts a tag drag.
                let radar = app.to_radar(at);
                let tag = (button == 2)
                    .then(|| radar.and_then(|r| app.layout.hit(r.0 as i32, r.1 as i32).cloned()))
                    .flatten()
                    .filter(|h| h.part != Part::Symbol && h.part != Part::Squawk)
                    .map(|h| {
                        let offset = app
                            .situ
                            .tag_offsets
                            .get(&h.callsign)
                            .copied()
                            .unwrap_or(situ::DEFAULT_TAG_OFFSET);
                        (h.callsign, offset)
                    });
                let over_popup = app.over_popup(at) || app.over_menu_bar(at.0 as i32, at.1 as i32);
                let tag = tag.filter(|_| !over_popup);
                let list = match app.list_part(at).filter(|_| !over_popup) {
                    Some((i, ListPart::Header)) if button == 0 => {
                        // Drag from where it is shown.
                        app.list_drawn_at
                            .iter()
                            .find(|(n, _)| *n == i)
                            .map(|(_, (x, y))| (i, (*x, *y + ES_TITLE_BAR)))
                    }
                    _ => None,
                };
                app.press = Some(Press {
                    button,
                    start: at,
                    last: at,
                    moved: false,
                    tag,
                    list,
                });
                return;
            }
            let Some(press) = app.press.take() else {
                return;
            };
            if press.button == button && !press.moved {
                let point = (at.0 as i32, at.1 as i32);
                let on_menu = app.over_menu_bar(point.0, point.1) && app.popup.is_none();
                if app.popup_click(button, point) {
                } else if on_menu {
                    app.click(button, at.0, at.1);
                } else if let Some((i, part)) = app.list_part(at) {
                    app.list_click(button, i, part, point);
                } else if let Some(r) = app.to_radar(at) {
                    app.click(button, r.0, r.1);
                }
            } else if press.button != button {
                app.press = Some(press);
            }
        }
    });
    ui.on_moved({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y| {
            let s = scale();
            let at = (x as f64 * s, y as f64 * s);
            let mut app = app.borrow_mut();
            let Some(mut press) = app.press.take() else {
                return;
            };
            if (at.0 - press.start.0).hypot(at.1 - press.start.1) > CLICK_SLOP_PX {
                press.moved = true;
            }
            if let (true, Some((i, (x0, y0)))) = (press.moved, press.list) {
                let k = app.style.scale as f64;
                if let Some((_, c)) = app.lists.get_mut(i) {
                    c.x = x0 + ((at.0 - press.start.0) / k).round() as i32;
                    c.y = y0 + ((at.1 - press.start.1) / k).round() as i32;
                }
                app.dirty = true;
            } else if press.moved {
                match (press.button, &press.tag) {
                    // Right-drag pans, as in EuroScope.
                    (1, _) => {
                        app.view.pan_px(at.0 - press.last.0, at.1 - press.last.1);
                        app.auto_center = false;
                        app.dirty = true;
                    }
                    (2, Some((callsign, start))) => {
                        let (callsign, start) = (callsign.clone(), *start);
                        app.drag_tag(&callsign, start, at.0 - press.start.0, at.1 - press.start.1);
                    }
                    _ => {}
                }
            }
            press.last = at;
            app.press = Some(press);
        }
    });
    ui.on_zoomed({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y, delta| {
            let s = scale();
            let mut app = app.borrow_mut();
            // One mouse wheel notch is about 60-120 units depending on the OS.
            let at = (x as f64 * s, y as f64 * s);
            if app.over_popup(at) {
                if let Some((popup, _)) = app.popup.as_mut() {
                    popup.scroll_by(if delta > 0.0 { -1 } else { 1 });
                }
                app.dirty = true;
                return;
            }
            let factor = (delta as f64 / 400.0).clamp(-1.0, 1.0).exp();
            if let Some((x, y)) = app.to_radar((x as f64 * s, y as f64 * s)) {
                app.view.zoom_at(x, y, factor);
            }
            app.dirty = true;
        }
    });

    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(33), {
        let app_rc = app.clone();
        let app = app.clone();
        let weak = ui.as_weak();
        let screenshot = options.screenshot;
        let screenshot_after = options.screenshot_after;
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut app = app.borrow_mut();
            app.drain_source();

            // Blinking items swap colour every half second.
            let tick = (app.now() * 2.0) as u64 % 2 == 1;
            if tick != app.situ.half_sec_tick {
                app.situ.half_sec_tick = tick;
                app.dirty = true;
            }

            let s = ui.window().scale_factor();
            let width = (ui.get_scope_width() * s).round().max(1.0) as f64;
            let height = (ui.get_scope_height() * s).round().max(1.0) as f64;
            if (width, height) != app.window || s != app.style.scale {
                app.window = (width, height);
                app.style.scale = s;
                let furniture = (chrome::chat_height() as f32 * s) as f64;
                app.view.width = width;
                app.view.height = (height - furniture).max(1.0);
                app.dirty = true;
            }
            // The title bar clock.
            let second = utc_seconds();
            if second != app.clock_second {
                app.clock_second = second;
                app.dirty = true;
            }
            app.fit_pending_area();

            if app.edit_dirty {
                app.edit_dirty = false;
                sync_editor(&ui, &app, s);
            }
            app.refresh_fp_dialog();
            if let Some(callsign) = app.open_fp.take() {
                drop(app);
                open_fp_dialog(&app_rc, callsign);
                app = app_rc.borrow_mut();
            }

            if app.dirty {
                app.dirty = false;
                if let Some(image) = app.render() {
                    ui.set_scope(image);
                }
                ui.set_title_text(app.window_title().into());
            }

            if let Some(path) = &screenshot {
                if app.started.elapsed().as_secs_f64() >= screenshot_after {
                    let code = match save_screenshot(&ui, path) {
                        Ok(()) => 0,
                        Err(e) => {
                            eprintln!("situscope: screenshot failed: {e}");
                            1
                        }
                    };
                    std::process::exit(code);
                }
            }
        }
    });

    ui.run()
}

/// Shows, moves or hides the inline editor to match the app.
fn sync_editor(ui: &MainWindow, app: &App, s: f32) {
    let Some(edit) = &app.edit else {
        ui.set_edit_visible(false);
        return;
    };
    let [l, t, r, b] = edit.rect;
    let px = |v: i32| v as f32 / s;
    ui.set_edit_x(px(l));
    ui.set_edit_y(px(t));
    ui.set_edit_width(px(r - l).max(40.0));
    ui.set_edit_height(px(b - t).max(13.0));
    ui.set_edit_font_size(11.0);
    ui.set_edit_text(edit.text.clone().into());
    ui.set_edit_visible(true);
    ui.invoke_focus_edit();
}

/// The open flight plan dialog.
struct FpDialog {
    callsign: String,
    window: FlightPlanDialog,
    /// The flight plan the dialog last showed.
    plan: situ_proto::FlightPlan,
}

impl App {
    fn transition_ft(&self) -> i32 {
        match self.store.transition_altitude_ft() {
            0 => 18000,
            t => t,
        }
    }

    fn fp_read_only(&self, callsign: &str) -> bool {
        let tracked_by_other = self.store.track(callsign).is_some_and(|t| {
            t.flight_plan
                .as_ref()
                .is_some_and(|p| !p.tracking_controller.is_empty())
                && !Aircraft::new(t, &self.store, &self.situ).is_some_and(|a| a.tracked_by_me)
        });
        tracked_by_other || !self.store.accepts_commands()
    }

    /// Follows flight plan updates in the open dialog.
    fn refresh_fp_dialog(&mut self) {
        let Some(dialog) = &self.fp else {
            return;
        };
        let Some(plan) = self
            .store
            .track(&dialog.callsign)
            .and_then(|t| t.flight_plan.clone())
        else {
            return;
        };
        let read_only = self.fp_read_only(&dialog.callsign);
        let transition = self.transition_ft();
        let Some(dialog) = self.fp.as_mut() else {
            return;
        };
        dialog.window.set_read_only(read_only);
        if plan == dialog.plan {
            return;
        }
        let w = &dialog.window;
        let new = fp_dialog::fields(&plan, transition);
        let merged = fp_dialog::merge(&w.get_original(), &w.get_fields(), &new);
        w.set_original(new);
        w.set_fields(merged);
        w.set_route_rows(route_model(&plan));
        dialog.plan = plan;
    }

    /// Acts on a dialog button.
    fn fp_button(&mut self, button: FpButton) {
        let Some(dialog) = &self.fp else {
            return;
        };
        let (w, callsign) = (dialog.window.clone_strong(), dialog.callsign.clone());
        let (original, mut fields) = (w.get_original(), w.get_fields());
        match button {
            FpButton::Ok => {
                self.next_command_id += 1;
                let id = self.next_command_id;
                match fp_dialog::amendment(id, &callsign, &original, &fields) {
                    Ok(a) => {
                        if self.store.accepts_commands() {
                            self.source
                                .send(ClientMessage::AmendFlightPlan(Box::new(a)));
                        }
                        self.close_fp();
                    }
                    Err(e) => self.say(&format!("{callsign}: invalid {e}")),
                }
            }
            FpButton::Cancel => self.close_fp(),
            FpButton::Squawk => {
                let squawk = fields.squawk.trim().to_owned();
                if squawk.is_empty() {
                    self.say(&format!("{callsign}: enter a squawk"));
                    return;
                }
                let cs = callsign.clone();
                self.command(|id| {
                    ClientMessage::SetSquawk(situ_proto::SetSquawk {
                        id,
                        callsign: cs,
                        squawk,
                    })
                });
                let mut o = original;
                o.squawk = fields.squawk.clone();
                w.set_original(o);
            }
            FpButton::TempAlt => {
                let altitude_ft = if fields.temp_alt.trim().is_empty() {
                    Some(0)
                } else {
                    fp_dialog::parse_altitude(&fields.temp_alt)
                };
                let Some(altitude_ft) = altitude_ft else {
                    self.say(&format!("{callsign}: invalid temp alt {}", fields.temp_alt));
                    return;
                };
                let cs = callsign.clone();
                self.command(|id| {
                    ClientMessage::SetClearedAltitude(situ_proto::SetClearedAltitude {
                        id,
                        callsign: cs,
                        altitude_ft,
                    })
                });
                let mut o = original;
                o.temp_alt = fields.temp_alt.clone();
                w.set_original(o);
            }
            FpButton::Rfl => {
                let Some(altitude_ft) = fp_dialog::parse_altitude(&fields.rfl) else {
                    self.say(&format!("{callsign}: invalid RFL {}", fields.rfl));
                    return;
                };
                let cs = callsign.clone();
                self.command(|id| {
                    ClientMessage::SetFinalAltitude(situ_proto::SetClearedAltitude {
                        id,
                        callsign: cs,
                        altitude_ft,
                    })
                });
                fields.rfl = Default::default();
                w.set_fields(fields);
            }
        }
    }

    fn close_fp(&mut self) {
        if let Some(dialog) = self.fp.take() {
            let _ = dialog.window.hide();
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum FpButton {
    Ok,
    Cancel,
    Squawk,
    TempAlt,
    Rfl,
}

/// The route list rows of a flight plan.
fn route_model(
    plan: &situ_proto::FlightPlan,
) -> slint::ModelRc<slint::ModelRc<slint::StandardListViewItem>> {
    let rows: Vec<slint::ModelRc<slint::StandardListViewItem>> =
        fp_dialog::route_rows(&plan.route_points)
            .into_iter()
            .map(|row| {
                let cells: Vec<slint::StandardListViewItem> =
                    row.iter().map(|c| c.as_str().into()).collect();
                slint::ModelRc::new(slint::VecModel::from(cells))
            })
            .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// Opens EuroScope's flight plan dialog for an aircraft, replacing any open
/// one.
fn open_fp_dialog(app: &Rc<RefCell<App>>, callsign: String) {
    let Some(plan) = app
        .borrow()
        .store
        .track(&callsign)
        .and_then(|t| t.flight_plan.clone())
    else {
        return;
    };
    let Ok(window) = FlightPlanDialog::new() else {
        return;
    };
    let fields = fp_dialog::fields(&plan, app.borrow().transition_ft());
    window.set_callsign(callsign.as_str().into());
    window.set_original(fields.clone());
    window.set_fields(fields);
    window.set_route_rows(route_model(&plan));
    window.set_read_only(app.borrow().fp_read_only(&callsign));
    let button = |b: FpButton| {
        let app = app.clone();
        move || app.borrow_mut().fp_button(b)
    };
    window.on_ok(button(FpButton::Ok));
    window.on_cancel(button(FpButton::Cancel));
    window.on_set_squawk(button(FpButton::Squawk));
    window.on_set_temp_alt(button(FpButton::TempAlt));
    window.on_set_rfl(button(FpButton::Rfl));
    window.window().on_close_requested({
        let app = app.clone();
        move || {
            app.borrow_mut().fp = None;
            slint::CloseRequestResponse::HideWindow
        }
    });
    let _ = window.show();
    let mut app = app.borrow_mut();
    app.close_fp();
    app.fp = Some(FpDialog {
        callsign,
        window,
        plan,
    });
}

/// Reports every file under `dir`, `depth` folders deep, with its
/// lower-case name.
fn find_settings_files(dir: &Path, depth: u32, found: &mut dyn FnMut(&Path, &str)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                find_settings_files(&path, depth - 1, found);
            }
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        found(&path, &name);
    }
}

fn save_screenshot(ui: &MainWindow, path: &std::path::Path) -> Result<(), String> {
    use situ_render::tiny_skia::{IntSize, Pixmap};
    let shot = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let size = IntSize::from_wh(shot.width(), shot.height()).ok_or("empty window")?;
    let pixmap = Pixmap::from_vec(shot.as_bytes().to_vec(), size).ok_or("bad snapshot size")?;
    pixmap.save_png(path).map_err(|e| e.to_string())
}

/// Seconds since the Unix epoch.
fn utc_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Current UTC time of day as hours, minutes, seconds.
fn utc_now() -> (u64, u64, u64) {
    let day = utc_seconds() % 86_400;
    (day / 3600, day / 60 % 60, day % 60)
}
