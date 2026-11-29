//! Situscope display application.

// No console window behind the GUI on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod source;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use situ_core::asr::Asr;
use situ_core::ese::{EseData, FreeText};
use situ_core::geo::{LatLon, Projection, View};
use situ_core::sector::SectorData;
use situ_core::store::TrafficStore;
use situ_core::symbology::Symbology;
use situ_proto::{
    AircraftCommand, ClientMessage, CommandResult, FlightPlanState, Handoff, HandoffAction,
    ServerMessage, SetClearedAltitude, SetScratchpad, DEFAULT_PORT,
};
use situ_render::{AltitudeFilter, Hit, PreparedSector, Rasterizer, Style};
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

struct App {
    store: TrafficStore,
    projection: Projection,
    /// In physical pixels.
    view: View,
    sector: Option<SectorData>,
    free_text: Vec<FreeText>,
    /// Display definitions to choose from, in menu order.
    asr_files: Vec<PathBuf>,
    asr: Option<Asr>,
    filter: AltitudeFilter,
    /// Area to zoom to once the size of the scope is known.
    pending_area: Option<(LatLon, LatLon)>,
    prepared: Option<PreparedSector>,
    style: Style,
    rasterizer: Rasterizer,
    source: Source,
    token: String,
    source_status: String,
    notice: String,
    connected: bool,
    /// The centre follows the traffic until the user or a sector file fixes it.
    auto_center: bool,
    last_drag: Option<(f64, f64)>,
    /// Where the left button went down, in physical pixels.
    press: Option<(f64, f64)>,
    /// The aircraft the menu is open for.
    menu_callsign: String,
    next_command_id: u64,
    /// What each unanswered command was, for error messages.
    pending: HashMap<u64, String>,
    /// Outcome of the last failed command, until the next one succeeds.
    command_notice: String,
    dirty: bool,
    started: Instant,
}

impl App {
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

    /// Switches to one of `asr_files`, or back to showing the whole sector
    /// file. Returns false if the file cannot be read.
    fn select_asr(&mut self, index: Option<usize>) -> bool {
        let asr = match index.and_then(|i| self.asr_files.get(i)) {
            Some(path) => match Asr::load(path) {
                Ok(asr) => Some(asr),
                Err(e) => {
                    self.notice = format!("{}: {e}", path.display());
                    self.dirty = true;
                    return false;
                }
            },
            None => None,
        };
        self.filter = AltitudeFilter {
            below_ft: asr.as_ref().map_or(0, |a| a.below_ft),
            above_ft: asr.as_ref().map_or(0, |a| a.above_ft),
        };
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
        true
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

    fn switch_source(&mut self, spec: SourceSpec) {
        // Dropping the old source stops its thread; anything it still had
        // queued is discarded along with its channel.
        self.source = source::spawn(spec);
        self.pending.clear();
        self.command_notice.clear();
        self.store.clear();
        self.connected = false;
        self.source_status.clear();
        self.dirty = true;
    }

    fn drain_source(&mut self) {
        let now = self.started.elapsed().as_secs_f64();
        while let Ok(event) = self.source.events.try_recv() {
            match event {
                SourceEvent::Status { text, connected } => {
                    if !connected && self.connected {
                        // Stale targets must not sit on the scope looking live.
                        self.store.clear();
                    }
                    self.source_status = text;
                    self.connected = connected;
                    self.dirty = true;
                }
                SourceEvent::Message(msg) => {
                    if let ServerMessage::Result(result) = &*msg {
                        self.on_result(result);
                        continue;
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
    }

    /// Sends a command made by `make` from a fresh id. `what` describes it
    /// in error messages.
    fn command(&mut self, what: String, make: impl FnOnce(u64) -> ClientMessage) {
        if !self.store.accepts_commands() {
            self.command_notice = format!("{what}: this source does not take commands");
            self.dirty = true;
            return;
        }
        self.next_command_id += 1;
        let id = self.next_command_id;
        self.pending.insert(id, what);
        self.source.send(make(id));
    }

    fn on_result(&mut self, result: &CommandResult) {
        let what = self.pending.remove(&result.id).unwrap_or_default();
        if result.ok {
            self.command_notice.clear();
        } else {
            let why = if result.message.is_empty() {
                "refused"
            } else {
                &result.message
            };
            self.command_notice = format!("{what}: {why}");
        }
        self.dirty = true;
    }

    fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        situ_render::scope::hit_test(
            &self.store,
            &self.projection,
            &self.view,
            &self.style,
            self.filter,
            x as f32,
            y as f32,
        )
    }

    fn select(&mut self, callsign: &str) {
        let callsign = callsign.to_owned();
        self.command(format!("Select {callsign}"), |id| {
            ClientMessage::Select(AircraftCommand { id, callsign })
        });
    }

    /// Carries out a choice from the aircraft menu.
    fn menu_action(&mut self, action: &str, ui: &MainWindow) {
        let callsign = self.menu_callsign.clone();
        if callsign.is_empty() {
            return;
        }
        let aircraft = |id| AircraftCommand {
            id,
            callsign: callsign.clone(),
        };
        let handoff = |id, action, to: String| {
            ClientMessage::Handoff(Handoff {
                id,
                callsign: callsign.clone(),
                action,
                to,
            })
        };
        match action {
            "track" => self.command(format!("Assume {callsign}"), |id| {
                ClientMessage::Track(aircraft(id))
            }),
            "release" => self.command(format!("Release {callsign}"), |id| {
                ClientMessage::Release(aircraft(id))
            }),
            "accept" => self.command(format!("Accept {callsign}"), |id| {
                handoff(id, HandoffAction::Accept, String::new())
            }),
            "refuse" => self.command(format!("Refuse {callsign}"), |id| {
                handoff(id, HandoffAction::Refuse, String::new())
            }),
            "handoff" => {
                let to = ui.get_menu_handoff_to().trim().to_uppercase();
                self.command(format!("Hand off {callsign} to {to}"), |id| {
                    handoff(id, HandoffAction::Initiate, to)
                });
            }
            "cleared" => {
                // Typed in hundreds of feet; empty clears it.
                let text = ui.get_menu_cleared();
                let text = text.trim();
                let altitude_ft = if text.is_empty() {
                    Some(0)
                } else {
                    text.parse::<i32>()
                        .ok()
                        .filter(|v| (1..=999).contains(v))
                        .map(|v| v * 100)
                };
                let Some(altitude_ft) = altitude_ft else {
                    self.command_notice = format!("{text} is not a level");
                    self.dirty = true;
                    return;
                };
                self.command(format!("Cleared altitude of {callsign}"), |id| {
                    ClientMessage::SetClearedAltitude(SetClearedAltitude {
                        id,
                        callsign: callsign.clone(),
                        altitude_ft,
                    })
                });
            }
            "scratchpad" => {
                let text = ui.get_menu_scratchpad().trim().to_owned();
                self.command(format!("Scratchpad of {callsign}"), |id| {
                    ClientMessage::SetScratchpad(SetScratchpad {
                        id,
                        callsign: callsign.clone(),
                        text,
                    })
                });
            }
            _ => {}
        }
    }

    /// Fills in the aircraft menu for `callsign`. Returns false if the
    /// aircraft is unknown.
    fn prepare_menu(&mut self, callsign: &str, ui: &MainWindow) -> bool {
        let Some(track) = self.store.track(callsign) else {
            return false;
        };
        let fp = track.flight_plan.as_ref();
        let me = self.store.source().map(|s| s.callsign.as_str());
        let mine = fp.is_some_and(|f| {
            f.state == FlightPlanState::Assumed
                || f.state == FlightPlanState::TransferFromMe
                || (!f.tracking_controller.is_empty() && Some(f.tracking_controller.as_str()) == me)
        });
        let untracked = fp.is_none_or(|f| f.tracking_controller.is_empty());
        let offered = fp.is_some_and(|f| f.state == FlightPlanState::TransferToMe);
        ui.set_menu_callsign(callsign.into());
        ui.set_menu_mine(mine);
        ui.set_menu_untracked(untracked && !mine);
        ui.set_menu_offered(offered);
        let cleared = fp
            .map(|f| f.cleared_altitude_ft)
            .filter(|&c| c > situ_proto::CLEARED_VISUAL)
            .map_or(String::new(), |c| format!("{:03}", c / 100));
        ui.set_menu_cleared(cleared.into());
        ui.set_menu_scratchpad(fp.map_or("", |f| f.scratchpad.as_str()).into());
        ui.set_menu_handoff_to(SharedString::new());
        self.menu_callsign = callsign.to_owned();
        true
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

    fn status_line(&self) -> String {
        let mut parts = vec![self.source_status.clone()];
        if self.connected {
            parts.push(format!("{} targets", self.store.target_count()));
        }
        let across = self.view.width / self.view.px_per_nm;
        parts.push(format!("{across:.0} nm across"));
        if !self.notice.is_empty() {
            parts.push(self.notice.clone());
        }
        if !self.command_notice.is_empty() {
            parts.push(self.command_notice.clone());
        }
        parts.retain(|p| !p.is_empty());
        parts.join("  ·  ")
    }

    fn render(&mut self) -> Option<Image> {
        let (w, h) = (self.view.width as u32, self.view.height as u32);
        let list = situ_render::scope::build_filtered(
            self.prepared.as_ref(),
            &self.store,
            &self.projection,
            &self.view,
            &self.style,
            self.filter,
        );
        let pixmap = self.rasterizer.render(&list, w, h)?;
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
    ui.set_address(options.address.clone().into());

    let mut notice = String::new();
    let sector = options
        .sector
        .as_ref()
        .and_then(|path| match SectorData::load(path) {
            Ok(sector) => {
                notice = format!(
                    "{} ({} lines)",
                    if sector.name.is_empty() {
                        "sector"
                    } else {
                        &sector.name
                    },
                    sector.segment_count()
                );
                Some(sector)
            }
            Err(e) => {
                notice = format!("sector file {}: {e}", path.display());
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
    let mut asr_files = Vec::new();
    let mut symbology_file = options.symbology.clone();
    if let Some(dir) = &search_dir {
        let look_for_symbology = symbology_file.is_none();
        find_display_files(dir, 4, &mut asr_files, &mut |path| {
            if look_for_symbology && symbology_file.is_none() {
                symbology_file = Some(path.to_path_buf());
            }
        });
    }
    asr_files.sort_by_key(|p| p.file_name().map(|n| n.to_ascii_lowercase()));
    if let Some(path) = &options.asr {
        if !asr_files.contains(path) {
            asr_files.insert(0, path.clone());
        }
    }
    let mut style = Style::default();
    if let Some(Ok(symbology)) = symbology_file.as_deref().map(Symbology::load) {
        style.apply_symbology(&symbology);
    }

    let fixed_center = options
        .center
        .or_else(|| sector.as_ref().and_then(|s| s.default_center()));
    let app = Rc::new(RefCell::new(App {
        store: TrafficStore::new(),
        projection: Projection::new(DEFAULT_CENTER),
        view: View::new(1.0, 1.0, DEFAULT_PX_PER_NM),
        sector,
        free_text,
        asr_files,
        asr: None,
        filter: AltitudeFilter::default(),
        pending_area: None,
        prepared: None,
        style,
        rasterizer: Rasterizer::new(),
        source: source::spawn(options.source),
        token: options.token,
        source_status: String::new(),
        notice,
        connected: false,
        auto_center: fixed_center.is_none(),
        last_drag: None,
        press: None,
        menu_callsign: String::new(),
        next_command_id: 0,
        pending: HashMap::new(),
        command_notice: String::new(),
        dirty: true,
        started: Instant::now(),
    }));
    app.borrow_mut()
        .set_projection(fixed_center.unwrap_or(DEFAULT_CENTER));

    // Entry 0 of the menu shows the whole sector file.
    let mut names: Vec<SharedString> = vec!["All of sector file".into()];
    names.extend(app.borrow().asr_files.iter().map(|p| {
        p.file_stem()
            .map(|n| n.to_string_lossy().trim().to_owned())
            .unwrap_or_default()
            .into()
    }));
    ui.set_asr_names(ModelRc::new(VecModel::from(names)));
    if let Some(path) = &options.asr {
        let mut app = app.borrow_mut();
        let index = app.asr_files.iter().position(|p| p == path);
        if app.select_asr(index) {
            ui.set_asr_index(index.map_or(0, |i| i as i32 + 1));
        }
        show_filter(&ui, app.filter);
    }

    // Slint reports logical pixels; the scope works in physical ones.
    let scale = {
        let weak = ui.as_weak();
        move || {
            weak.upgrade()
                .map(|ui| ui.window().scale_factor() as f64)
                .unwrap_or(1.0)
        }
    };

    ui.on_drag_started({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y| {
            let s = scale();
            app.borrow_mut().last_drag = Some((x as f64 * s, y as f64 * s));
        }
    });
    ui.on_dragged({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y| {
            let s = scale();
            let (x, y) = (x as f64 * s, y as f64 * s);
            let mut app = app.borrow_mut();
            if let Some((px, py)) = app.last_drag.replace((x, y)) {
                app.view.pan_px(x - px, y - py);
                app.auto_center = false;
                app.dirty = true;
            }
        }
    });
    ui.on_pressed({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y| {
            let s = scale();
            app.borrow_mut().press = Some((x as f64 * s, y as f64 * s));
        }
    });
    ui.on_released({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y| {
            let s = scale();
            let (x, y) = (x as f64 * s, y as f64 * s);
            let mut app = app.borrow_mut();
            let Some((px, py)) = app.press.take() else {
                return;
            };
            if (x - px).hypot(y - py) > CLICK_SLOP_PX {
                return;
            }
            if let Some(hit) = app.hit(x, y) {
                app.select(hit.callsign());
            }
        }
    });
    ui.on_menu_requested({
        let (app, scale) = (app.clone(), scale.clone());
        let weak = ui.as_weak();
        move |x, y| {
            let Some(ui) = weak.upgrade() else { return };
            let s = scale();
            let mut app = app.borrow_mut();
            let Some(hit) = app.hit(x as f64 * s, y as f64 * s) else {
                return;
            };
            if app.prepare_menu(hit.callsign(), &ui) {
                ui.set_menu_x(x);
                ui.set_menu_y(y);
                drop(app);
                ui.invoke_show_menu();
            }
        }
    });
    ui.on_menu_action({
        let app = app.clone();
        let weak = ui.as_weak();
        move |action| {
            let Some(ui) = weak.upgrade() else { return };
            app.borrow_mut().menu_action(&action, &ui);
        }
    });
    ui.on_zoomed({
        let (app, scale) = (app.clone(), scale.clone());
        move |x, y, delta| {
            let s = scale();
            let mut app = app.borrow_mut();
            // One mouse wheel notch is about 60-120 units depending on the OS.
            let factor = (delta as f64 / 400.0).clamp(-1.0, 1.0).exp();
            app.view.zoom_at(x as f64 * s, y as f64 * s, factor);
            app.dirty = true;
        }
    });
    ui.on_asr_selected({
        let app = app.clone();
        let weak = ui.as_weak();
        move |index| {
            let mut app = app.borrow_mut();
            app.select_asr((index as usize).checked_sub(1));
            if let Some(ui) = weak.upgrade() {
                show_filter(&ui, app.filter);
            }
        }
    });
    ui.on_filter_changed({
        let app = app.clone();
        move |low, high| {
            let mut app = app.borrow_mut();
            // Typed in hundreds of feet, as on the real displays.
            let level = |s: &str| s.trim().parse::<i32>().map_or(0, |v| v.max(0) * 100);
            app.filter = AltitudeFilter {
                below_ft: level(&low),
                above_ft: level(&high),
            };
            app.dirty = true;
        }
    });
    ui.on_connect_requested({
        let app = app.clone();
        move |address| {
            let mut app = app.borrow_mut();
            let address = address.trim().to_owned();
            if address.is_empty() {
                return;
            }
            // A bare host means the default port.
            let address = if address.contains(':') {
                address
            } else {
                format!("{address}:{DEFAULT_PORT}")
            };
            let token = app.token.clone();
            app.auto_center = app.sector.is_none();
            app.switch_source(SourceSpec::Bridge { address, token });
        }
    });
    ui.on_demo_requested({
        let app = app.clone();
        move || {
            let mut app = app.borrow_mut();
            app.auto_center = app.sector.is_none();
            app.switch_source(SourceSpec::Demo { count: DEMO_COUNT });
        }
    });

    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(33), {
        let app = app.clone();
        let weak = ui.as_weak();
        let screenshot = options.screenshot;
        let screenshot_after = options.screenshot_after;
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut app = app.borrow_mut();
            app.drain_source();

            let s = ui.window().scale_factor();
            let width = (ui.get_scope_width() * s).round().max(1.0) as f64;
            let height = (ui.get_scope_height() * s).round().max(1.0) as f64;
            if width != app.view.width || height != app.view.height || s != app.style.scale {
                app.view.width = width;
                app.view.height = height;
                if s != app.style.scale {
                    app.style.scale = s;
                }
                app.dirty = true;
            }
            app.fit_pending_area();

            if app.dirty {
                app.dirty = false;
                if let Some(image) = app.render() {
                    ui.set_scope(image);
                }
                ui.set_status(app.status_line().into());
                ui.set_connected(app.connected);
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

fn show_filter(ui: &MainWindow, filter: AltitudeFilter) {
    let level = |ft: i32| {
        if ft > 0 {
            format!("{:03}", ft / 100)
        } else {
            String::new()
        }
    };
    ui.set_filter_low(level(filter.below_ft).into());
    ui.set_filter_high(level(filter.above_ft).into());
}

/// Collects `.asr` files under `dir`, and reports any file that looks like
/// EuroScope symbology settings.
fn find_display_files(
    dir: &Path,
    depth: u32,
    asr: &mut Vec<PathBuf>,
    symbology: &mut dyn FnMut(&Path),
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                find_display_files(&path, depth - 1, asr, symbology);
            }
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".asr") {
            asr.push(path);
        } else if name.ends_with(".txt") && name.contains("symbology") {
            symbology(&path);
        }
    }
}

fn save_screenshot(ui: &MainWindow, path: &std::path::Path) -> Result<(), String> {
    use situ_render::tiny_skia::{IntSize, Pixmap};
    let shot = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let size = IntSize::from_wh(shot.width(), shot.height()).ok_or("empty window")?;
    let pixmap = Pixmap::from_vec(shot.as_bytes().to_vec(), size).ok_or("bad snapshot size")?;
    pixmap.save_png(path).map_err(|e| e.to_string())
}
