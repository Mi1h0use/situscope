//! Situscope display application.

// No console window behind the GUI on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod source;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use situ_core::geo::{LatLon, Projection, View};
use situ_core::sector::SectorData;
use situ_core::store::TrafficStore;
use situ_proto::{ServerMessage, DEFAULT_PORT};
use situ_render::{PreparedSector, Rasterizer, Style};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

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
    --center <LAT,LON>      Centre of the display, in decimal degrees
    -h, --help              Print this help

ENVIRONMENT:
    SITUSCOPE_SECTOR        Sector file to use when --sector is not given
";

/// Montréal / Trudeau: where the display opens with nothing else to go on.
const DEFAULT_CENTER: LatLon = LatLon::new(45.4706, -73.7408);
const DEFAULT_PX_PER_NM: f64 = 4.0;
const DEMO_COUNT: usize = 60;

struct Options {
    source: SourceSpec,
    address: String,
    token: String,
    sector: Option<PathBuf>,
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
    dirty: bool,
    started: Instant,
}

impl App {
    fn set_projection(&mut self, center: LatLon) {
        self.projection = Projection::new(center);
        self.prepared = self
            .sector
            .as_ref()
            .map(|s| PreparedSector::new(s, &self.projection, &self.style));
        self.view.center_x = 0.0;
        self.view.center_y = 0.0;
        self.dirty = true;
    }

    fn switch_source(&mut self, spec: SourceSpec) {
        // Dropping the old source stops its thread; anything it still had
        // queued is discarded along with its channel.
        self.source = source::spawn(spec);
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
        parts.retain(|p| !p.is_empty());
        parts.join("  ·  ")
    }

    fn render(&mut self) -> Option<Image> {
        let (w, h) = (self.view.width as u32, self.view.height as u32);
        let list = situ_render::scope::build(
            self.prepared.as_ref(),
            &self.store,
            &self.projection,
            &self.view,
            &self.style,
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

    let fixed_center = options
        .center
        .or_else(|| sector.as_ref().and_then(|s| s.default_center()));
    let app = Rc::new(RefCell::new(App {
        store: TrafficStore::new(),
        projection: Projection::new(DEFAULT_CENTER),
        view: View::new(1.0, 1.0, DEFAULT_PX_PER_NM),
        sector,
        prepared: None,
        style: Style::default(),
        rasterizer: Rasterizer::new(),
        source: source::spawn(options.source),
        token: options.token,
        source_status: String::new(),
        notice,
        connected: false,
        auto_center: fixed_center.is_none(),
        last_drag: None,
        dirty: true,
        started: Instant::now(),
    }));
    app.borrow_mut()
        .set_projection(fixed_center.unwrap_or(DEFAULT_CENTER));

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

fn save_screenshot(ui: &MainWindow, path: &std::path::Path) -> Result<(), String> {
    use situ_render::tiny_skia::{IntSize, Pixmap};
    let shot = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let size = IntSize::from_wh(shot.width(), shot.height()).ok_or("empty window")?;
    let pixmap = Pixmap::from_vec(shot.as_bytes().to_vec(), size).ok_or("bad snapshot size")?;
    pixmap.save_png(path).map_err(|e| e.to_string())
}
