//! Wire protocol between the EuroScope bridge plugin and the Situscope display.
//!
//! Transport is a TCP stream of newline-delimited JSON objects. Every object
//! carries a `type` field. The bridge sends [`ServerMessage`]s, the display
//! sends [`ClientMessage`]s.
//!
//! Session flow:
//!
//! 1. Display connects and sends [`ClientMessage::Hello`].
//! 2. Bridge answers with [`ServerMessage::Hello`], then one message per
//!    entity it currently knows, then [`ServerMessage::Synced`].
//! 3. From then on the bridge sends updates and removals as they happen.
//!
//! Fields that a sender does not know are omitted; receivers must ignore
//! unknown fields and unknown message types so that either side can be
//! upgraded first.

use serde::{Deserialize, Serialize};

/// Bumped only for incompatible changes. Additive changes keep the number.
pub const PROTOCOL_VERSION: u32 = 1;

/// Default TCP port of the bridge.
pub const DEFAULT_PORT: u16 = 47810;

/// Messages sent by the bridge (or by a simulator / replay standing in for it).
// Messages live only until they are applied, so their size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Hello(ServerHello),
    Target(Target),
    FlightPlan(FlightPlan),
    Controller(Controller),
    Remove(Remove),
    /// Marks the end of the initial state dump after `hello`.
    Synced,
    /// The connection is refused or about to be closed by the bridge.
    Error(ErrorInfo),
    /// The aircraft currently selected (ASEL) at the source.
    Asel(Asel),
    /// Outcome of one command, sent only to the display that sent it.
    Result(CommandResult),
    /// Airports and runways active for departure and arrival.
    ActiveAirports(ActiveAirports),
    /// Any message type this build does not know about.
    #[serde(other)]
    Unknown,
}

/// Listed in [`ServerHello::capabilities`] when the source accepts commands.
pub const CAPABILITY_COMMANDS: &str = "commands";

/// `cleared_altitude_ft` value meaning "cleared for an ILS approach".
pub const CLEARED_ILS: i32 = 1;
/// `cleared_altitude_ft` value meaning "cleared for a visual approach".
pub const CLEARED_VISUAL: i32 = 2;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ServerHello {
    pub protocol: u32,
    /// Free-form name of the data source, e.g. `euroscope-bridge` or `sim`.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub version: String,
    /// Callsign of the controller position the source is logged in as.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub callsign: String,
    /// At or below this, altitudes are shown; above it, flight levels.
    /// 0 when the source does not say.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transition_altitude_ft: i32,
    /// Optional features, e.g. [`CAPABILITY_COMMANDS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

impl ServerHello {
    pub fn accepts_commands(&self) -> bool {
        self.capabilities.iter().any(|c| c == CAPABILITY_COMMANDS)
    }
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}

/// A surveillance position report for one aircraft.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Target {
    pub callsign: String,
    pub lat: f64,
    pub lon: f64,
    /// Altitude in feet, corrected for local pressure.
    #[serde(default)]
    pub altitude_ft: i32,
    /// Altitude in feet at standard pressure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight_level_ft: Option<i32>,
    #[serde(default)]
    pub ground_speed_kt: i32,
    /// True track over the ground, degrees.
    #[serde(default)]
    pub track_deg: f32,
    #[serde(default)]
    pub vertical_speed_fpm: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub squawk: String,
    /// False when the transponder is not reporting altitude.
    #[serde(default = "yes")]
    pub mode_c: bool,
    /// Radar returns, an OR of [`RADAR_PRIMARY`], [`RADAR_MODE_C`] and
    /// [`RADAR_MODE_S`]. `None` when the source does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radar_flags: Option<u8>,
    /// The pilot pressed IDENT.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ident: bool,
    /// Whether the target is correlated with a flight plan. `None` when the
    /// source does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlated: Option<bool>,
}

/// [`Target::radar_flags`] bit: primary return.
pub const RADAR_PRIMARY: u8 = 1;
/// [`Target::radar_flags`] bit: Mode A/C reply.
pub const RADAR_MODE_C: u8 = 2;
/// [`Target::radar_flags`] bit: Mode S reply.
pub const RADAR_MODE_S: u8 = 4;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_negative(n: &i32) -> bool {
    *n < 0
}

fn minus_one() -> i32 {
    -1
}

fn yes() -> bool {
    true
}

impl Default for Target {
    /// Matches what an omitted field deserialises to, including `mode_c`.
    fn default() -> Self {
        Self {
            callsign: String::new(),
            lat: 0.0,
            lon: 0.0,
            altitude_ft: 0,
            flight_level_ft: None,
            ground_speed_kt: 0,
            track_deg: 0.0,
            vertical_speed_fpm: 0,
            squawk: String::new(),
            mode_c: true,
            radar_flags: None,
            ident: false,
            correlated: None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlightPlanState {
    #[default]
    NonConcerned,
    Notified,
    Coordinated,
    TransferToMe,
    Assumed,
    TransferFromMe,
    Redundant,
}

/// Flight plan and controller-assigned data for one aircraft.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FlightPlan {
    pub callsign: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub aircraft_type: String,
    /// Wake turbulence category letter.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wake: String,
    /// `I` or `V`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rules: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub destination: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub route: String,
    #[serde(default)]
    pub cruise_altitude_ft: i32,
    /// 0 when nothing has been assigned; [`CLEARED_ILS`] and
    /// [`CLEARED_VISUAL`] are approach clearances, not altitudes.
    #[serde(default)]
    pub cleared_altitude_ft: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assigned_squawk: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scratchpad: String,
    /// Callsign of the controller tracking the flight, empty if untracked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tracking_controller: String,
    /// Callsign of the controller a handoff is pending to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub handoff_target: String,
    #[serde(default)]
    pub state: FlightPlanState,
    /// Position ID of the tracking controller, e.g. `MT`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tracking_id: String,
    /// Position ID of the controller a handoff is pending to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub handoff_target_id: String,
    /// Callsign of the coordinated next controller, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_controller: String,
    /// Equipment suffix letter from the flight plan, e.g. `L`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub capabilities: String,
    /// `v`, `r` or `t`: the controller-assigned one, else the filed one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comm_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remarks: String,
    /// 0 when none is assigned.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assigned_speed_kt: i32,
    /// Mach number times 100; 0 when none is assigned.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assigned_mach: i32,
    /// Climb or descent rate, feet per minute; 0 when none is assigned.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assigned_rate_fpm: i32,
    /// Minutes until the aircraft enters my sectors: 0 when already inside,
    /// -1 when it never enters them or the source does not say.
    #[serde(default = "minus_one", skip_serializing_if = "is_negative")]
    pub sector_entry_minutes: i32,
    /// Minutes until the aircraft leaves my sectors; -1 when it never
    /// enters them or the source does not say.
    #[serde(default = "minus_one", skip_serializing_if = "is_negative")]
    pub sector_exit_minutes: i32,
    /// Distance still to fly to the destination; negative when unknown.
    #[serde(default = "minus_one_f", skip_serializing_if = "is_negative_f")]
    pub distance_to_destination_nm: f64,
    /// Where EuroScope estimates a simulated flight plan with no radar
    /// target to be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted: Option<Predicted>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub star: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub departure_runway: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub arrival_runway: String,
    /// EuroScope's ground state, e.g. `STUP`, `PUSH`, `TAXI`, `DEPA`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ground_state: String,
    /// The clearance-received flag.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cleared: bool,
    /// Degrees; 0 when none is assigned.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assigned_heading: i32,
    /// Point the aircraft was cleared direct to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub direct_to: String,
    /// Sector entry and exit coordination: point, level and the state of
    /// each ([`Coordination`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Coordination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<Coordination>,
    /// Aircraft information as filed, e.g. `H/B744/L`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub aircraft_info: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alternate: String,
    /// Filed true airspeed; 0 when not filed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub true_airspeed_kt: i32,
    /// Estimated and actual departure times, `HHMM` as filed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub departure_estimated: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub departure_actual: String,
    /// Time en route and fuel on board, hours and minutes as filed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub enroute_hours: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub enroute_minutes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fuel_hours: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fuel_minutes: String,
    /// The route as the source compiled it, point by point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_points: Vec<RoutePoint>,
    /// Index in `route_points` where the leg the aircraft is flying starts;
    /// -1 when unknown.
    #[serde(default = "minus_one", skip_serializing_if = "is_negative")]
    pub route_calculated_index: i32,
    /// Index in `route_points` of the point it was cleared direct to; -1
    /// when none.
    #[serde(default = "minus_one", skip_serializing_if = "is_negative")]
    pub route_assigned_index: i32,
    /// EuroScope's flight strip annotations 0 to 8, without the trailing
    /// empty ones. VATCANSitu's point outs travel in the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strip_annotations: Vec<String>,
}

/// A flight plan's estimated position.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Predicted {
    pub lat: f64,
    pub lon: f64,
    pub altitude_ft: i32,
    pub ground_speed_kt: i32,
    pub heading_deg: i32,
}

/// One point of a compiled route.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct RoutePoint {
    pub name: String,
    /// Airway, SID or STAR from the previous point; empty for direct.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub airway: String,
    /// How that leg matched the airway: [`AIRWAY_VALID`] and the others.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub airway_class: i32,
    /// Estimated time over the point, `HHMM` UTC; empty when passed or
    /// unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub eta: String,
    /// Position, when the source knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lon: Option<f64>,
}

/// Airway classifications, as EuroScope numbers them.
pub const AIRWAY_VALID: i32 = 0;
pub const AIRWAY_DIRECTION_ERROR: i32 = 1;
pub const AIRWAY_UNCONNECTED: i32 = 2;
pub const AIRWAY_NO_DATA_DIRECT: i32 = 3;

/// A coordination point and level, as EuroScope tracks them for sector
/// entry and exit.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Coordination {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub point: String,
    /// 0 when none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub altitude_ft: i32,
    /// [`COORDINATION_NONE`] and the others below.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub point_state: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub altitude_state: i32,
}

/// Coordination states, as EuroScope numbers them.
pub const COORDINATION_NONE: i32 = 1;
pub const COORDINATION_REQUESTED_BY_ME: i32 = 2;
pub const COORDINATION_REQUESTED_BY_OTHER: i32 = 3;
pub const COORDINATION_ACCEPTED: i32 = 4;
pub const COORDINATION_REFUSED: i32 = 5;
pub const COORDINATION_MANUAL_ACCEPTED: i32 = 6;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ActiveAirports {
    #[serde(default)]
    pub departure: Vec<String>,
    #[serde(default)]
    pub arrival: Vec<String>,
    #[serde(default)]
    pub runways: Vec<ActiveRunway>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ActiveRunway {
    pub airport: String,
    pub runway: String,
    #[serde(default)]
    pub departure: bool,
    #[serde(default)]
    pub arrival: bool,
}

fn minus_one_f() -> f64 {
    -1.0
}

fn is_negative_f(n: &f64) -> bool {
    *n < 0.0
}

impl Default for FlightPlan {
    /// Matches what an omitted field deserialises to.
    fn default() -> Self {
        Self {
            callsign: String::new(),
            aircraft_type: String::new(),
            wake: String::new(),
            rules: String::new(),
            origin: String::new(),
            destination: String::new(),
            route: String::new(),
            cruise_altitude_ft: 0,
            cleared_altitude_ft: 0,
            assigned_squawk: String::new(),
            scratchpad: String::new(),
            tracking_controller: String::new(),
            handoff_target: String::new(),
            state: FlightPlanState::default(),
            tracking_id: String::new(),
            handoff_target_id: String::new(),
            next_controller: String::new(),
            capabilities: String::new(),
            comm_type: String::new(),
            remarks: String::new(),
            assigned_speed_kt: 0,
            assigned_mach: 0,
            assigned_rate_fpm: 0,
            sector_entry_minutes: -1,
            sector_exit_minutes: -1,
            distance_to_destination_nm: -1.0,
            predicted: None,
            sid: String::new(),
            star: String::new(),
            departure_runway: String::new(),
            arrival_runway: String::new(),
            ground_state: String::new(),
            cleared: false,
            assigned_heading: 0,
            direct_to: String::new(),
            entry: None,
            exit: None,
            aircraft_info: String::new(),
            alternate: String::new(),
            true_airspeed_kt: 0,
            departure_estimated: String::new(),
            departure_actual: String::new(),
            enroute_hours: String::new(),
            enroute_minutes: String::new(),
            fuel_hours: String::new(),
            fuel_minutes: String::new(),
            route_points: Vec::new(),
            route_calculated_index: -1,
            route_assigned_index: -1,
            strip_annotations: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Controller {
    pub callsign: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub position_id: String,
    #[serde(default)]
    pub frequency_mhz: f64,
    /// 1 FSS, 2 DEL, 3 GND, 4 TWR, 5 APP/DEP, 6 CTR; 0 unknown.
    #[serde(default)]
    pub facility: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Can answer ongoing coordination requests (EuroScope's `<<`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub ongoing: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    /// The aircraft is gone: drops both its target and its flight plan.
    Aircraft,
    /// Only the position is gone; the flight plan stays.
    Target,
    Controller,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Remove {
    pub kind: EntityKind,
    pub callsign: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ErrorInfo {
    #[serde(default)]
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Asel {
    /// Empty when nothing is selected.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub callsign: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct CommandResult {
    /// The `id` of the command this answers.
    pub id: u64,
    pub ok: bool,
    /// Why it failed; may also be set on success.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// Messages sent by the display.
///
/// Everything but `hello` is a command. Each carries an `id` chosen by the
/// display, and the bridge answers every command with one
/// [`ServerMessage::Result`] carrying the same `id`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello(ClientHello),
    /// Makes the aircraft the ASEL.
    Select(AircraftCommand),
    /// Assumes the aircraft.
    Track(AircraftCommand),
    /// Releases a tracked aircraft.
    Release(AircraftCommand),
    Handoff(Handoff),
    SetClearedAltitude(SetClearedAltitude),
    SetScratchpad(SetScratchpad),
    /// Breaks the link between the radar target and its flight plan.
    Uncorrelate(AircraftCommand),
    SetCommType(SetCommType),
    /// Sets EuroScope's ground state.
    SetGroundState(SetGroundState),
    /// Sets or clears the clearance-received flag.
    SetCleared(SetCleared),
    /// Assigns a squawk.
    SetSquawk(SetSquawk),
    /// Sets the controller's final level (RFL).
    SetFinalAltitude(SetClearedAltitude),
    /// Assigns a speed in knots; 0 clears it.
    SetAssignedSpeed(SetAssignedSpeed),
    /// Assigns a Mach number times 100; 0 clears it.
    SetAssignedMach(SetAssignedMach),
    /// Assigns a heading in degrees; 0 clears it.
    SetAssignedHeading(SetAssignedHeading),
    /// Assigns a climb or descent rate in feet per minute; 0 clears it.
    SetAssignedRate(SetAssignedRate),
    /// Clears the aircraft direct to a point of its route; an empty point
    /// clears the direct.
    SetDirectTo(SetDirectTo),
    /// Links a flight plan to a radar target.
    Correlate(Correlate),
    /// Asks another controller to agree a sector entry or exit point and
    /// level.
    Coordinate(Coordinate),
    /// Accepts the coordination another controller asked of me.
    AcceptCoordination(AircraftCommand),
    /// Refuses it.
    RefuseCoordination(AircraftCommand),
    /// Sets one of the flight strip annotations.
    SetStripAnnotation(SetStripAnnotation),
    /// Sends the flight strip to another controller.
    PushStrip(PushStrip),
    /// Runs a tag function of another EuroScope plug-in (or EuroScope's own)
    /// as if the aircraft's tag were clicked. Success only means it was
    /// started; the effect shows in later flight plan updates.
    RunPluginFunction(RunPluginFunction),
    /// Changes flight plan fields and sends the amended plan.
    AmendFlightPlan(Box<Amendment>),
    #[serde(other)]
    Unknown,
}

impl ClientMessage {
    /// The command id, or `None` for `hello` and unknown messages.
    pub fn id(&self) -> Option<u64> {
        match self {
            ClientMessage::Select(c)
            | ClientMessage::Track(c)
            | ClientMessage::Release(c)
            | ClientMessage::Uncorrelate(c)
            | ClientMessage::AcceptCoordination(c)
            | ClientMessage::RefuseCoordination(c) => Some(c.id),
            ClientMessage::Coordinate(c) => Some(c.id),
            ClientMessage::SetStripAnnotation(c) => Some(c.id),
            ClientMessage::PushStrip(c) => Some(c.id),
            ClientMessage::RunPluginFunction(c) => Some(c.id),
            ClientMessage::SetCommType(c) => Some(c.id),
            ClientMessage::Handoff(c) => Some(c.id),
            ClientMessage::SetClearedAltitude(c) | ClientMessage::SetFinalAltitude(c) => Some(c.id),
            ClientMessage::SetGroundState(c) => Some(c.id),
            ClientMessage::SetCleared(c) => Some(c.id),
            ClientMessage::SetSquawk(c) => Some(c.id),
            ClientMessage::SetAssignedSpeed(c) => Some(c.id),
            ClientMessage::SetAssignedMach(c) => Some(c.id),
            ClientMessage::SetAssignedHeading(c) => Some(c.id),
            ClientMessage::SetDirectTo(c) => Some(c.id),
            ClientMessage::SetAssignedRate(c) => Some(c.id),
            ClientMessage::Correlate(c) => Some(c.id),
            ClientMessage::AmendFlightPlan(c) => Some(c.id),
            ClientMessage::SetScratchpad(c) => Some(c.id),
            ClientMessage::Hello(_) | ClientMessage::Unknown => None,
        }
    }

    /// The aircraft a command is about.
    pub fn callsign(&self) -> Option<&str> {
        match self {
            ClientMessage::Select(c)
            | ClientMessage::Track(c)
            | ClientMessage::Release(c)
            | ClientMessage::Uncorrelate(c)
            | ClientMessage::AcceptCoordination(c)
            | ClientMessage::RefuseCoordination(c) => Some(&c.callsign),
            ClientMessage::Coordinate(c) => Some(&c.callsign),
            ClientMessage::SetStripAnnotation(c) => Some(&c.callsign),
            ClientMessage::PushStrip(c) => Some(&c.callsign),
            ClientMessage::RunPluginFunction(c) => Some(&c.callsign),
            ClientMessage::SetCommType(c) => Some(&c.callsign),
            ClientMessage::Handoff(c) => Some(&c.callsign),
            ClientMessage::SetClearedAltitude(c) | ClientMessage::SetFinalAltitude(c) => {
                Some(&c.callsign)
            }
            ClientMessage::SetGroundState(c) => Some(&c.callsign),
            ClientMessage::SetCleared(c) => Some(&c.callsign),
            ClientMessage::SetSquawk(c) => Some(&c.callsign),
            ClientMessage::SetAssignedSpeed(c) => Some(&c.callsign),
            ClientMessage::SetAssignedMach(c) => Some(&c.callsign),
            ClientMessage::SetAssignedHeading(c) => Some(&c.callsign),
            ClientMessage::SetDirectTo(c) => Some(&c.callsign),
            ClientMessage::SetAssignedRate(c) => Some(&c.callsign),
            ClientMessage::Correlate(c) => Some(&c.callsign),
            ClientMessage::AmendFlightPlan(c) => Some(&c.callsign),
            ClientMessage::SetScratchpad(c) => Some(&c.callsign),
            ClientMessage::Hello(_) | ClientMessage::Unknown => None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct AircraftCommand {
    pub id: u64,
    pub callsign: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum HandoffAction {
    /// Offers the aircraft to `to`.
    #[default]
    Initiate,
    /// Takes an aircraft offered to us.
    Accept,
    /// Declines an aircraft offered to us.
    Refuse,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Handoff {
    pub id: u64,
    pub callsign: String,
    pub action: HandoffAction,
    /// Controller callsign; only for `initiate`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub to: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetClearedAltitude {
    pub id: u64,
    pub callsign: String,
    /// Same encoding as [`FlightPlan::cleared_altitude_ft`]; 0 clears it.
    pub altitude_ft: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetCommType {
    pub id: u64,
    pub callsign: String,
    /// `v` voice, `r` receive only, `t` text.
    pub comm: String,
}

/// Ground states a display may set.
pub const GROUND_STATES: [&str; 5] = ["NSTS", "STUP", "PUSH", "TAXI", "DEPA"];

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetGroundState {
    pub id: u64,
    pub callsign: String,
    /// One of [`GROUND_STATES`]; `NSTS` is "no state".
    pub state: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetCleared {
    pub id: u64,
    pub callsign: String,
    pub cleared: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetSquawk {
    pub id: u64,
    pub callsign: String,
    /// Four octal digits.
    pub squawk: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetAssignedSpeed {
    pub id: u64,
    pub callsign: String,
    pub speed_kt: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetAssignedMach {
    pub id: u64,
    pub callsign: String,
    /// Times 100.
    pub mach: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetAssignedHeading {
    pub id: u64,
    pub callsign: String,
    pub heading: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetAssignedRate {
    pub id: u64,
    pub callsign: String,
    pub rate_fpm: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetDirectTo {
    pub id: u64,
    pub callsign: String,
    pub point: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Correlate {
    pub id: u64,
    /// The flight plan.
    pub callsign: String,
    /// The radar target's callsign; empty for the flight plan's own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Coordinate {
    pub id: u64,
    pub callsign: String,
    /// The controller asked, by callsign.
    pub to: String,
    pub point: String,
    /// 0 to coordinate the point only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub altitude_ft: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetStripAnnotation {
    pub id: u64,
    pub callsign: String,
    /// 0 to 8.
    pub index: u8,
    pub text: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct PushStrip {
    pub id: u64,
    pub callsign: String,
    /// The controller, by callsign.
    pub to: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct RunPluginFunction {
    pub id: u64,
    pub callsign: String,
    /// The plug-in's name, e.g. `CCAMS`; empty for EuroScope's own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin: String,
    pub function: i32,
}

/// CCAMS's "Auto assign squawk" tag function.
pub const CCAMS_AUTO_ASSIGN: i32 = 871;

/// Flight plan fields to change; fields left out stay as they are.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Amendment {
    pub id: u64,
    pub callsign: String,
    /// `I` or `V`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aircraft_info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub true_airspeed_kt: Option<i32>,
    /// Filed cruise altitude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude_ft: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departure_estimated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departure_actual: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enroute_hours: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enroute_minutes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_hours: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_minutes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remarks: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct SetScratchpad {
    pub id: u64,
    pub callsign: String,
    /// Empty clears it.
    #[serde(default)]
    pub text: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ClientHello {
    pub protocol: u32,
    #[serde(default)]
    pub client: String,
    /// Shared secret, required when the bridge is configured with one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
}

/// One line of a recording: a message plus seconds since recording start.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Recorded {
    pub t: f64,
    pub msg: ServerMessage,
}

/// Serialises a message to a single line, without the trailing newline.
pub fn encode<T: Serialize>(msg: &T) -> String {
    serde_json::to_string(msg).expect("protocol messages always serialise")
}

pub fn decode_server(line: &str) -> Result<ServerMessage, serde_json::Error> {
    serde_json::from_str(line)
}

pub fn decode_client(line: &str) -> Result<ClientMessage, serde_json::Error> {
    serde_json::from_str(line)
}

pub fn decode_recorded(line: &str) -> Result<Recorded, serde_json::Error> {
    serde_json::from_str(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: ServerMessage) {
        let line = encode(&msg);
        assert!(!line.contains('\n'));
        assert_eq!(decode_server(&line).unwrap(), msg);
    }

    #[test]
    fn roundtrips() {
        roundtrip(ServerMessage::Hello(ServerHello {
            protocol: PROTOCOL_VERSION,
            source: "sim".into(),
            version: "0.1.0".into(),
            callsign: "MTL_CTR".into(),
            transition_altitude_ft: 18000,
            capabilities: vec![CAPABILITY_COMMANDS.into()],
        }));
        roundtrip(ServerMessage::Asel(Asel {
            callsign: "ACA123".into(),
        }));
        roundtrip(ServerMessage::Asel(Asel::default()));
        roundtrip(ServerMessage::Result(CommandResult {
            id: 7,
            ok: false,
            message: "not tracked by you".into(),
        }));
        roundtrip(ServerMessage::Target(Target {
            callsign: "ACA123".into(),
            lat: 45.47,
            lon: -73.74,
            altitude_ft: 35000,
            flight_level_ft: Some(34900),
            ground_speed_kt: 450,
            track_deg: 271.5,
            vertical_speed_fpm: -800,
            squawk: "2301".into(),
            mode_c: true,
            radar_flags: Some(RADAR_PRIMARY | RADAR_MODE_C),
            ident: true,
            correlated: Some(true),
        }));
        roundtrip(ServerMessage::FlightPlan(FlightPlan {
            callsign: "ACA123".into(),
            aircraft_type: "B38M".into(),
            state: FlightPlanState::TransferToMe,
            ..Default::default()
        }));
        roundtrip(ServerMessage::Controller(Controller {
            callsign: "MTL_CTR".into(),
            frequency_mhz: 132.35,
            facility: 6,
            ..Default::default()
        }));
        roundtrip(ServerMessage::Remove(Remove {
            kind: EntityKind::Aircraft,
            callsign: "ACA123".into(),
        }));
        roundtrip(ServerMessage::Synced);
    }

    #[test]
    fn wire_format_is_stable() {
        let line = encode(&ServerMessage::Remove(Remove {
            kind: EntityKind::Controller,
            callsign: "MTL_CTR".into(),
        }));
        assert_eq!(
            line,
            r#"{"type":"remove","kind":"controller","callsign":"MTL_CTR"}"#
        );
        assert_eq!(encode(&ServerMessage::Synced), r#"{"type":"synced"}"#);
    }

    #[test]
    fn tolerates_unknown_types_and_fields() {
        assert_eq!(
            decode_server(r#"{"type":"something_new","x":1}"#).unwrap(),
            ServerMessage::Unknown
        );
        let t = decode_server(r#"{"type":"target","callsign":"X","lat":1,"lon":2,"future":true}"#)
            .unwrap();
        match t {
            ServerMessage::Target(t) => {
                assert_eq!(t.callsign, "X");
                assert!(t.mode_c);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn client_hello() {
        let line = encode(&ClientMessage::Hello(ClientHello {
            protocol: 1,
            client: "situscope".into(),
            token: String::new(),
        }));
        assert_eq!(
            line,
            r#"{"type":"hello","protocol":1,"client":"situscope"}"#
        );
        assert!(matches!(
            decode_client(&line).unwrap(),
            ClientMessage::Hello(_)
        ));
    }

    #[test]
    fn command_wire_format() {
        let cases = [
            (
                ClientMessage::Select(AircraftCommand {
                    id: 1,
                    callsign: "ACA123".into(),
                }),
                r#"{"type":"select","id":1,"callsign":"ACA123"}"#,
            ),
            (
                ClientMessage::Handoff(Handoff {
                    id: 2,
                    callsign: "ACA123".into(),
                    action: HandoffAction::Initiate,
                    to: "TOR_CTR".into(),
                }),
                r#"{"type":"handoff","id":2,"callsign":"ACA123","action":"initiate","to":"TOR_CTR"}"#,
            ),
            (
                ClientMessage::SetClearedAltitude(SetClearedAltitude {
                    id: 3,
                    callsign: "ACA123".into(),
                    altitude_ft: 24000,
                }),
                r#"{"type":"set_cleared_altitude","id":3,"callsign":"ACA123","altitude_ft":24000}"#,
            ),
            (
                ClientMessage::SetScratchpad(SetScratchpad {
                    id: 4,
                    callsign: "ACA123".into(),
                    text: "RV".into(),
                }),
                r#"{"type":"set_scratchpad","id":4,"callsign":"ACA123","text":"RV"}"#,
            ),
        ];
        for (msg, line) in cases {
            assert_eq!(encode(&msg), line);
            assert_eq!(decode_client(line).unwrap(), msg);
        }
        assert_eq!(
            decode_client(r#"{"type":"track","id":9,"callsign":"X"}"#)
                .unwrap()
                .id(),
            Some(9)
        );
    }

    #[test]
    fn capabilities() {
        let old = decode_server(r#"{"type":"hello","protocol":1}"#).unwrap();
        let ServerMessage::Hello(old) = old else {
            panic!()
        };
        assert!(!old.accepts_commands());
        let new =
            decode_server(r#"{"type":"hello","protocol":1,"capabilities":["commands"]}"#).unwrap();
        let ServerMessage::Hello(new) = new else {
            panic!()
        };
        assert!(new.accepts_commands());
    }
}
