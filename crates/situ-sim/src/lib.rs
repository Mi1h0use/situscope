//! Stand-ins for the EuroScope bridge: a deterministic synthetic traffic
//! generator and a reader for recorded sessions. Used for development,
//! tests and demos, so the display can run without EuroScope.

use std::io::BufRead;

use situ_proto::{
    ActiveAirports, ActiveRunway, Asel, ClientMessage, Controller, FlightPlan, FlightPlanState,
    HandoffAction, Recorded, ServerHello, ServerMessage, Target, CAPABILITY_COMMANDS,
    PROTOCOL_VERSION,
};

pub mod server;

/// Montréal / Trudeau, the centre of the synthetic traffic.
pub const CENTER_LAT: f64 = 45.4706;
pub const CENTER_LON: f64 = -73.7408;

/// The position the simulator is logged in as.
pub const MY_CALLSIGN: &str = "MTL_CTR";
/// A neighbour that hands traffic over now and then.
const NEIGHBOUR: &str = "TOR_CTR";
/// Simulated seconds between handoffs from the neighbour.
const HANDOFF_EVERY_S: f64 = 90.0;

const AIRLINES: &[&str] = &[
    "ACA", "WJA", "JZA", "TSC", "POE", "FLE", "CJT", "SKW", "DAL", "AAL",
];
const TYPES: &[(&str, &str)] = &[
    ("B38M", "M"),
    ("A320", "M"),
    ("A223", "M"),
    ("DH8D", "M"),
    ("B77W", "H"),
    ("B789", "H"),
    ("CRJ9", "M"),
    ("C172", "L"),
];
const AIRPORTS: &[&str] = &[
    "CYUL", "CYOW", "CYQB", "CYYZ", "CYHZ", "KBOS", "KJFK", "CYMX",
];

/// Small deterministic generator; sessions must be reproducible in tests.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.unit() * (hi - lo)
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() % items.len() as u64) as usize]
    }
}

struct Aircraft {
    callsign: String,
    lat: f64,
    lon: f64,
    track: f64,
    turn_rate: f64,
    gs: f64,
    alt: f64,
    target_alt: f64,
    squawk: String,
    plan: FlightPlan,
    /// Separated from its flight plan by a command.
    uncorrelated: bool,
    /// Waiting at CYUL for departure; does not move.
    on_ground: bool,
}

/// Aircraft wandering inside a circle around the centre.
pub struct Generator {
    rng: Rng,
    /// Separate from `rng` so commands and handoffs do not change the traffic.
    events: Rng,
    aircraft: Vec<Aircraft>,
    radius_nm: f64,
    asel: String,
    until_handoff_s: f64,
    until_distance_s: f64,
}

impl Generator {
    pub fn new(seed: u64, count: usize) -> Self {
        let mut rng = Rng(seed);
        let radius_nm = 120.0;
        let mut aircraft = Vec::with_capacity(count);
        for i in 0..count {
            let (ty, wake) = *rng.pick(TYPES);
            let light = wake == "L";
            let bearing = rng.range(0.0, 360.0f64).to_radians();
            let dist = radius_nm * rng.unit().sqrt();
            let lat = CENTER_LAT + dist * bearing.cos() / 60.0;
            let lon = CENTER_LON + dist * bearing.sin() / (60.0 * CENTER_LAT.to_radians().cos());
            let alt = if light {
                rng.range(25.0, 95.0).round() * 100.0
            } else {
                rng.range(60.0, 400.0).round() * 100.0
            };
            // A third of the traffic is climbing or descending.
            let target_alt = match rng.next() % 3 {
                0 if !light => rng.range(60.0, 400.0).round() * 100.0,
                _ => alt,
            };
            let callsign = if light {
                format!(
                    "C{}{}{}{}",
                    'F',
                    letter(&mut rng),
                    letter(&mut rng),
                    letter(&mut rng)
                )
            } else {
                format!(
                    "{}{}",
                    rng.pick(AIRLINES),
                    100 + (rng.next() % 900) + i as u64 % 7
                )
            };
            let squawk = format!("{:04o}", 0o1000 + rng.next() % 0o6000);
            let origin = *rng.pick(AIRPORTS);
            let destination = *rng.pick(AIRPORTS);
            let state = match rng.next() % 4 {
                0 => FlightPlanState::Assumed,
                1 => FlightPlanState::Notified,
                _ => FlightPlanState::NonConcerned,
            };
            aircraft.push(Aircraft {
                plan: FlightPlan {
                    callsign: callsign.clone(),
                    aircraft_type: ty.into(),
                    wake: wake.into(),
                    rules: if light { "V" } else { "I" }.into(),
                    origin: origin.into(),
                    destination: destination.into(),
                    cruise_altitude_ft: target_alt.max(alt) as i32,
                    cleared_altitude_ft: if target_alt != alt {
                        target_alt as i32
                    } else {
                        0
                    },
                    assigned_squawk: squawk.clone(),
                    tracking_controller: if state == FlightPlanState::Assumed {
                        MY_CALLSIGN.into()
                    } else {
                        String::new()
                    },
                    state,
                    ..Default::default()
                },
                callsign,
                lat,
                lon,
                track: rng.range(0.0, 360.0),
                turn_rate: 0.0,
                gs: if light {
                    rng.range(90.0, 130.0)
                } else {
                    rng.range(220.0, 480.0)
                },
                alt,
                target_alt,
                squawk,
                uncorrelated: false,
                on_ground: false,
            });
        }
        // Colliding random callsigns would make two aircraft share a track.
        aircraft.sort_by(|a, b| a.callsign.cmp(&b.callsign));
        aircraft.dedup_by(|a, b| a.callsign == b.callsign);
        let mut events = Rng(seed ^ 0x5eed_5eed_5eed_5eed);
        aircraft.extend(ground_departures(&mut events));
        for a in &mut aircraft {
            a.plan.route_points = planned_route(&a.plan, a.lat, a.lon);
        }
        Self {
            rng,
            events,
            aircraft,
            radius_nm,
            asel: String::new(),
            until_handoff_s: HANDOFF_EVERY_S,
            until_distance_s: 10.0,
        }
    }

    /// Greeting of a simulator that accepts commands.
    pub fn hello() -> ServerMessage {
        let ServerMessage::Hello(mut hello) = Self::read_only_hello() else {
            unreachable!()
        };
        hello.capabilities = vec![CAPABILITY_COMMANDS.into()];
        ServerMessage::Hello(hello)
    }

    /// Greeting for a replay, which cannot act on commands.
    pub fn read_only_hello() -> ServerMessage {
        ServerMessage::Hello(ServerHello {
            protocol: PROTOCOL_VERSION,
            source: "sim".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            callsign: MY_CALLSIGN.into(),
            transition_altitude_ft: 18000,
            capabilities: Vec::new(),
        })
    }

    /// Everything a newly connected display needs, excluding `hello`.
    pub fn snapshot(&self) -> Vec<ServerMessage> {
        let mut out = vec![
            ServerMessage::Controller(Controller {
                callsign: MY_CALLSIGN.into(),
                position_id: "MT".into(),
                frequency_mhz: 132.35,
                facility: 6,
                name: "Simulated".into(),
                ongoing: true,
            }),
            ServerMessage::Controller(Controller {
                callsign: NEIGHBOUR.into(),
                position_id: "TC".into(),
                frequency_mhz: 134.15,
                facility: 6,
                name: "Simulated neighbour".into(),
                ongoing: true,
            }),
        ];
        for a in &self.aircraft {
            out.push(ServerMessage::FlightPlan(published(a)));
            out.push(ServerMessage::Target(a.target(0.0)));
        }
        out.push(ServerMessage::ActiveAirports(ActiveAirports {
            departure: vec!["CYUL".into()],
            arrival: vec!["CYUL".into()],
            runways: vec![
                ActiveRunway {
                    airport: "CYUL".into(),
                    runway: "24L".into(),
                    departure: true,
                    arrival: false,
                },
                ActiveRunway {
                    airport: "CYUL".into(),
                    runway: "24R".into(),
                    departure: false,
                    arrival: true,
                },
            ],
        }));
        if !self.asel.is_empty() {
            out.push(ServerMessage::Asel(Asel {
                callsign: self.asel.clone(),
            }));
        }
        out.push(ServerMessage::Synced);
        out
    }

    /// Advances the simulation and returns the new position reports.
    pub fn step(&mut self, dt_s: f64) -> Vec<ServerMessage> {
        let mut out = Vec::with_capacity(self.aircraft.len());
        for a in &mut self.aircraft {
            if a.on_ground {
                out.push(ServerMessage::Target(a.target(0.0)));
                continue;
            }
            let d_north = (a.lat - CENTER_LAT) * 60.0;
            let d_east = (a.lon - CENTER_LON) * 60.0 * CENTER_LAT.to_radians().cos();
            let dist = d_north.hypot(d_east);
            // A direct or an assigned heading is flown; otherwise wander.
            let direct = usize::try_from(a.plan.route_assigned_index)
                .ok()
                .and_then(|i| a.plan.route_points.get(i))
                .and_then(|p| Some((p.lat?, p.lon?)));
            let wanted = match direct {
                Some((lat, lon)) => {
                    let north = (lat - a.lat) * 60.0;
                    let east = (lon - a.lon) * 60.0 * CENTER_LAT.to_radians().cos();
                    Some(east.atan2(north).to_degrees().rem_euclid(360.0))
                }
                None if a.plan.assigned_heading > 0 => Some(a.plan.assigned_heading as f64),
                None => None,
            };
            if let Some(want) = wanted {
                let diff = (want - a.track + 540.0).rem_euclid(360.0) - 180.0;
                a.turn_rate = diff.clamp(-3.0, 3.0);
            } else if dist > self.radius_nm {
                // Outside the area: turn back towards the centre.
                let home = (-d_east).atan2(-d_north).to_degrees().rem_euclid(360.0);
                let diff = (home - a.track + 540.0).rem_euclid(360.0) - 180.0;
                a.turn_rate = diff.clamp(-3.0, 3.0);
            } else if self.rng.unit() < 0.02 * dt_s {
                a.turn_rate = if self.rng.unit() < 0.5 {
                    0.0
                } else {
                    self.rng.range(-3.0, 3.0)
                };
            }
            a.track = (a.track + a.turn_rate * dt_s).rem_euclid(360.0);

            let travelled = a.gs * dt_s / 3600.0;
            let trk = a.track.to_radians();
            a.lat += travelled * trk.cos() / 60.0;
            a.lon += travelled * trk.sin() / (60.0 * a.lat.to_radians().cos());

            let vs = vertical_speed(a.alt, a.target_alt);
            a.alt += vs * dt_s / 60.0;
            if (a.alt - a.target_alt).abs() < 50.0 {
                a.alt = a.target_alt;
            }
            out.push(ServerMessage::Target(a.target(vs)));
        }

        self.until_handoff_s -= dt_s;
        if self.until_handoff_s <= 0.0 {
            self.until_handoff_s += HANDOFF_EVERY_S;
            let candidates: Vec<usize> = (0..self.aircraft.len())
                .filter(|&i| self.aircraft[i].plan.state == FlightPlanState::NonConcerned)
                .collect();
            if !candidates.is_empty() {
                let i = *self.events.pick(&candidates);
                let plan = &mut self.aircraft[i].plan;
                plan.tracking_controller = NEIGHBOUR.into();
                plan.handoff_target = MY_CALLSIGN.into();
                plan.state = FlightPlanState::TransferToMe;
                out.push(ServerMessage::FlightPlan(published(&self.aircraft[i])));
            }
        }

        // Arrivals into CYUL report their distance to go now and then, and
        // the neighbour answers my coordination requests.
        self.until_distance_s -= dt_s;
        if self.until_distance_s <= 0.0 {
            self.until_distance_s += 10.0;
            for a in &mut self.aircraft {
                let mut answered = false;
                for c in [&mut a.plan.entry, &mut a.plan.exit].into_iter().flatten() {
                    for state in [&mut c.point_state, &mut c.altitude_state] {
                        if *state == situ_proto::COORDINATION_REQUESTED_BY_ME {
                            *state = situ_proto::COORDINATION_ACCEPTED;
                            answered = true;
                        }
                    }
                }
                if answered {
                    out.push(ServerMessage::FlightPlan(published(a)));
                }
            }
            for a in &self.aircraft {
                if a.plan.destination == "CYUL" && !a.on_ground {
                    out.push(ServerMessage::FlightPlan(published(a)));
                }
            }
        }
        out
    }

    /// Carries out a command as the bridge would. Returns the outcome and the
    /// updates to publish.
    pub fn apply(&mut self, cmd: &ClientMessage) -> (Result<(), String>, Vec<ServerMessage>) {
        let Some(callsign) = cmd.callsign() else {
            return (Err("unsupported command".into()), Vec::new());
        };
        let Some(a) = self.aircraft.iter_mut().find(|a| a.callsign == callsign) else {
            return (Err(format!("{callsign} not found")), Vec::new());
        };
        let plan = &mut a.plan;
        let mine = plan.tracking_controller == MY_CALLSIGN;
        let result = match cmd {
            ClientMessage::Select(_) => {
                self.asel = callsign.to_owned();
                return (
                    Ok(()),
                    vec![ServerMessage::Asel(Asel {
                        callsign: self.asel.clone(),
                    })],
                );
            }
            ClientMessage::Track(_) => {
                if !plan.tracking_controller.is_empty() && !mine {
                    Err(format!("tracked by {}", plan.tracking_controller))
                } else {
                    plan.tracking_controller = MY_CALLSIGN.into();
                    plan.state = FlightPlanState::Assumed;
                    Ok(())
                }
            }
            ClientMessage::Release(_) => {
                if !mine {
                    Err("not tracked by you".into())
                } else {
                    plan.tracking_controller.clear();
                    plan.handoff_target.clear();
                    plan.state = FlightPlanState::NonConcerned;
                    Ok(())
                }
            }
            ClientMessage::Handoff(h) => match h.action {
                HandoffAction::Initiate if !mine => Err("not tracked by you".into()),
                HandoffAction::Initiate if h.to.is_empty() => Err("no controller given".into()),
                HandoffAction::Initiate => {
                    plan.handoff_target = h.to.clone();
                    plan.state = FlightPlanState::TransferFromMe;
                    Ok(())
                }
                _ if plan.state != FlightPlanState::TransferToMe => {
                    Err("no handoff offered to you".into())
                }
                HandoffAction::Accept => {
                    plan.tracking_controller = MY_CALLSIGN.into();
                    plan.handoff_target.clear();
                    plan.state = FlightPlanState::Assumed;
                    Ok(())
                }
                HandoffAction::Refuse => {
                    plan.handoff_target.clear();
                    plan.state = FlightPlanState::Notified;
                    Ok(())
                }
            },
            ClientMessage::SetClearedAltitude(c) => {
                if c.altitude_ft < 0 {
                    Err("invalid altitude".into())
                } else {
                    plan.cleared_altitude_ft = c.altitude_ft;
                    if c.altitude_ft > situ_proto::CLEARED_VISUAL {
                        a.target_alt = c.altitude_ft as f64;
                    }
                    Ok(())
                }
            }
            ClientMessage::SetScratchpad(c) => {
                plan.scratchpad = c.text.clone();
                Ok(())
            }
            ClientMessage::SetCommType(c) => {
                plan.comm_type = c.comm.clone();
                Ok(())
            }
            ClientMessage::Uncorrelate(_) => {
                a.uncorrelated = true;
                Ok(())
            }
            ClientMessage::Coordinate(c) => {
                if c.to != NEIGHBOUR {
                    Err(format!("cannot coordinate with {}", c.to))
                } else {
                    // Mine leave through the exit point; others enter.
                    let slot = if mine {
                        &mut plan.exit
                    } else {
                        &mut plan.entry
                    };
                    *slot = Some(situ_proto::Coordination {
                        point: c.point.clone(),
                        altitude_ft: c.altitude_ft,
                        point_state: situ_proto::COORDINATION_REQUESTED_BY_ME,
                        altitude_state: if c.altitude_ft > 0 {
                            situ_proto::COORDINATION_REQUESTED_BY_ME
                        } else {
                            situ_proto::COORDINATION_NONE
                        },
                    });
                    Ok(())
                }
            }
            ClientMessage::AcceptCoordination(_) | ClientMessage::RefuseCoordination(_) => {
                let answer = if matches!(cmd, ClientMessage::AcceptCoordination(_)) {
                    situ_proto::COORDINATION_ACCEPTED
                } else {
                    situ_proto::COORDINATION_REFUSED
                };
                let mut found = false;
                for c in [&mut plan.entry, &mut plan.exit].into_iter().flatten() {
                    for state in [&mut c.point_state, &mut c.altitude_state] {
                        if *state == situ_proto::COORDINATION_REQUESTED_BY_OTHER {
                            *state = answer;
                            found = true;
                        }
                    }
                }
                if found {
                    Ok(())
                } else {
                    Err("no coordination asked of you".into())
                }
            }
            // Stands in for CCAMS: a code nobody else has.
            ClientMessage::RunPluginFunction(c)
                if c.plugin == "CCAMS" && c.function == situ_proto::CCAMS_AUTO_ASSIGN =>
            {
                plan.assigned_squawk = format!("{:04o}", 0o4000 + self.rng.next() % 0o1000);
                Ok(())
            }
            ClientMessage::RunPluginFunction(c) => Err(format!(
                "no function {} in plug-in {}",
                c.function, c.plugin
            )),
            ClientMessage::SetStripAnnotation(c) => {
                let i = usize::from(c.index);
                if i > 8 {
                    Err("annotations go from 0 to 8".into())
                } else {
                    if plan.strip_annotations.len() <= i {
                        plan.strip_annotations.resize(i + 1, String::new());
                    }
                    plan.strip_annotations[i] = c.text.clone();
                    while plan.strip_annotations.last().is_some_and(String::is_empty) {
                        plan.strip_annotations.pop();
                    }
                    Ok(())
                }
            }
            // The strip goes nowhere the display can see.
            ClientMessage::PushStrip(c) => {
                if c.to == NEIGHBOUR {
                    Ok(())
                } else {
                    Err(format!("{} is not online", c.to))
                }
            }
            // Simulated targets only ever match their own flight plan.
            ClientMessage::Correlate(c) => {
                if c.target.is_empty() || c.target == c.callsign {
                    a.uncorrelated = false;
                    Ok(())
                } else {
                    Err(format!("no radar target {}", c.target))
                }
            }
            ClientMessage::SetGroundState(c) => {
                if !situ_proto::GROUND_STATES.contains(&c.state.as_str()) {
                    Err(format!("unknown ground state {}", c.state))
                } else {
                    plan.ground_state = if c.state == "NSTS" {
                        String::new()
                    } else {
                        c.state.clone()
                    };
                    Ok(())
                }
            }
            ClientMessage::SetCleared(c) => {
                plan.cleared = c.cleared;
                Ok(())
            }
            ClientMessage::SetSquawk(c) => {
                let octal =
                    c.squawk.len() == 4 && c.squawk.chars().all(|d| ('0'..='7').contains(&d));
                if octal {
                    plan.assigned_squawk = c.squawk.clone();
                    Ok(())
                } else {
                    Err("a squawk is four octal digits".into())
                }
            }
            ClientMessage::SetFinalAltitude(c) => {
                if c.altitude_ft <= 0 {
                    Err("invalid altitude".into())
                } else {
                    plan.cruise_altitude_ft = c.altitude_ft;
                    Ok(())
                }
            }
            ClientMessage::SetAssignedSpeed(c) => {
                plan.assigned_speed_kt = c.speed_kt.max(0);
                if c.speed_kt > 0 {
                    plan.assigned_mach = 0;
                }
                Ok(())
            }
            ClientMessage::SetAssignedMach(c) => {
                plan.assigned_mach = c.mach.max(0);
                if c.mach > 0 {
                    plan.assigned_speed_kt = 0;
                }
                Ok(())
            }
            ClientMessage::SetAssignedHeading(c) => {
                if (0..=360).contains(&c.heading) {
                    plan.assigned_heading = c.heading;
                    Ok(())
                } else {
                    Err("invalid heading".into())
                }
            }
            ClientMessage::SetAssignedRate(c) => {
                if (0..=9999).contains(&c.rate_fpm) {
                    plan.assigned_rate_fpm = c.rate_fpm;
                    Ok(())
                } else {
                    Err("invalid rate".into())
                }
            }
            ClientMessage::SetDirectTo(c) => {
                if c.point.is_empty() {
                    plan.direct_to.clear();
                    plan.route_assigned_index = -1;
                    Ok(())
                } else if let Some(i) = plan.route_points.iter().position(|p| p.name == c.point) {
                    plan.direct_to = c.point.clone();
                    plan.route_assigned_index = i as i32;
                    plan.assigned_heading = 0;
                    Ok(())
                } else {
                    Err(format!("{} is not on the route", c.point))
                }
            }
            ClientMessage::AmendFlightPlan(m) => {
                let set = |field: &mut String, v: &Option<String>| {
                    if let Some(v) = v {
                        *field = v.clone();
                    }
                };
                set(&mut plan.rules, &m.rules);
                set(&mut plan.aircraft_info, &m.aircraft_info);
                set(&mut plan.origin, &m.origin);
                set(&mut plan.destination, &m.destination);
                set(&mut plan.alternate, &m.alternate);
                set(&mut plan.departure_estimated, &m.departure_estimated);
                set(&mut plan.departure_actual, &m.departure_actual);
                set(&mut plan.enroute_hours, &m.enroute_hours);
                set(&mut plan.enroute_minutes, &m.enroute_minutes);
                set(&mut plan.fuel_hours, &m.fuel_hours);
                set(&mut plan.fuel_minutes, &m.fuel_minutes);
                if m.route.is_some() {
                    // Recompiled from the new route text, without positions.
                    plan.route_points.clear();
                    plan.route_assigned_index = -1;
                }
                set(&mut plan.route, &m.route);
                set(&mut plan.remarks, &m.remarks);
                if let Some(tas) = m.true_airspeed_kt {
                    plan.true_airspeed_kt = tas;
                }
                if let Some(alt) = m.altitude_ft {
                    plan.cruise_altitude_ft = alt;
                }
                // The type is the middle of the aircraft information.
                if let Some(ty) = plan.aircraft_info.split('/').nth(1) {
                    plan.aircraft_type = ty.to_owned();
                }
                Ok(())
            }
            ClientMessage::Hello(_) | ClientMessage::Unknown => unreachable!(),
        };
        let updates = if result.is_ok() {
            vec![ServerMessage::FlightPlan(published(a))]
        } else {
            Vec::new()
        };
        (result, updates)
    }

    pub fn len(&self) -> usize {
        self.aircraft.len()
    }

    pub fn is_empty(&self) -> bool {
        self.aircraft.is_empty()
    }
}

/// Position ID of a simulated controller callsign.
fn position_id(callsign: &str) -> &'static str {
    match callsign {
        MY_CALLSIGN => "MT",
        NEIGHBOUR => "TC",
        _ => "",
    }
}

/// A flight plan as the bridge would send it, with the derived fields
/// filled in.
fn published(a: &Aircraft) -> FlightPlan {
    let plan = &a.plan;
    let jet = plan.wake != "L";
    FlightPlan {
        tracking_id: position_id(&plan.tracking_controller).into(),
        handoff_target_id: position_id(&plan.handoff_target).into(),
        capabilities: if jet { "L" } else { "G" }.into(),
        comm_type: if plan.comm_type.is_empty() {
            "v".into()
        } else {
            plan.comm_type.clone()
        },
        // Notified traffic is on its way in; mine is inside.
        sector_entry_minutes: match plan.state {
            FlightPlanState::Notified | FlightPlanState::TransferToMe => 6,
            FlightPlanState::Assumed => 0,
            _ => -1,
        },
        sector_exit_minutes: if plan.tracking_controller == MY_CALLSIGN {
            10
        } else {
            -1
        },
        distance_to_destination_nm: if plan.destination == "CYUL" {
            let d_north = (a.lat - CENTER_LAT) * 60.0;
            let d_east = (a.lon - CENTER_LON) * 60.0 * CENTER_LAT.to_radians().cos();
            d_north.hypot(d_east)
        } else {
            -1.0
        },
        aircraft_info: if plan.aircraft_info.is_empty() {
            format!("{}/{}/L", plan.wake, plan.aircraft_type)
        } else {
            plan.aircraft_info.clone()
        },
        true_airspeed_kt: if plan.true_airspeed_kt == 0 {
            if jet {
                450
            } else {
                110
            }
        } else {
            plan.true_airspeed_kt
        },
        route_points: if plan.route_points.is_empty() {
            route_points(plan)
        } else {
            plan.route_points.clone()
        },
        route_calculated_index: current_leg(&plan.route_points, a.lat, a.lon),
        ..plan.clone()
    }
}

/// Where the simulated airports are.
fn airport_position(icao: &str) -> Option<(f64, f64)> {
    Some(match icao {
        "CYUL" => (CENTER_LAT, CENTER_LON),
        "CYOW" => (45.3225, -75.6692),
        "CYQB" => (46.7911, -71.3933),
        "CYYZ" => (43.6772, -79.6306),
        "CYHZ" => (44.8808, -63.5086),
        "KBOS" => (42.3656, -71.0096),
        "KJFK" => (40.6398, -73.7789),
        "CYMX" => (45.6795, -74.0387),
        _ => return None,
    })
}

/// A route with positions: the origin, three made-up fixes spread between
/// the aircraft and its destination, and the destination.
fn planned_route(plan: &FlightPlan, lat: f64, lon: f64) -> Vec<situ_proto::RoutePoint> {
    let point = |name: String, at: Option<(f64, f64)>| situ_proto::RoutePoint {
        name,
        airway_class: situ_proto::AIRWAY_NO_DATA_DIRECT,
        lat: at.map(|p| p.0),
        lon: at.map(|p| p.1),
        ..Default::default()
    };
    let mut points = vec![point(plan.origin.clone(), airport_position(&plan.origin))];
    if let Some((dlat, dlon)) = airport_position(&plan.destination) {
        let tag = plan.destination.get(1..).unwrap_or("SIM");
        for i in 1..=3 {
            let f = i as f64 / 4.0;
            let at = (lat + (dlat - lat) * f, lon + (dlon - lon) * f);
            points.push(point(format!("{tag}{i:02}"), Some(at)));
        }
    }
    points.push(point(
        plan.destination.clone(),
        airport_position(&plan.destination),
    ));
    points
}

/// Index of the route leg closest to the aircraft; -1 without positions.
fn current_leg(points: &[situ_proto::RoutePoint], lat: f64, lon: f64) -> i32 {
    let xy = |p: &situ_proto::RoutePoint| {
        Some(((p.lon? - lon) * CENTER_LAT.to_radians().cos(), p.lat? - lat))
    };
    let mut best = (-1, f64::MAX);
    for (i, pair) in points.windows(2).enumerate() {
        let (Some(a), Some(b)) = (xy(&pair[0]), xy(&pair[1])) else {
            continue;
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (-(a.0 * dx + a.1 * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = (a.0 + t * dx).hypot(a.1 + t * dy);
        if d < best.1 {
            best = (i as i32, d);
        }
    }
    best.0
}

/// The route as plain points, all direct, as a compiled route would list
/// them without navigation data.
fn route_points(plan: &FlightPlan) -> Vec<situ_proto::RoutePoint> {
    let mut names = vec![plan.origin.clone()];
    names.extend(
        plan.route
            .split_whitespace()
            .filter(|t| *t != "DCT")
            .map(|t| t.split('/').next().unwrap_or(t).to_owned()),
    );
    names.push(plan.destination.clone());
    names.retain(|n| !n.is_empty());
    names
        .into_iter()
        .map(|name| situ_proto::RoutePoint {
            name,
            airway_class: situ_proto::AIRWAY_NO_DATA_DIRECT,
            ..Default::default()
        })
        .collect()
}

/// A few aircraft parked at CYUL in different ground states, for the
/// departure list.
fn ground_departures(rng: &mut Rng) -> Vec<Aircraft> {
    let states = ["", "STUP", "PUSH", "TAXI"];
    (0..4)
        .map(|i| {
            let callsign = format!("{}{}", rng.pick(AIRLINES), 600 + rng.next() % 300);
            let (ty, wake) = *rng.pick(&TYPES[..7]);
            let destination = *rng.pick(&AIRPORTS[1..]);
            let squawk = format!("{:04o}", 0o2000 + rng.next() % 0o1000);
            Aircraft {
                plan: FlightPlan {
                    callsign: callsign.clone(),
                    aircraft_type: ty.into(),
                    wake: wake.into(),
                    rules: "I".into(),
                    origin: "CYUL".into(),
                    destination: destination.into(),
                    cruise_altitude_ft: 35000,
                    assigned_squawk: squawk.clone(),
                    sid: "CYUL5".into(),
                    departure_runway: "24L".into(),
                    ground_state: states[i].into(),
                    cleared: i >= 1,
                    ..Default::default()
                },
                callsign,
                lat: CENTER_LAT + 0.004 * i as f64,
                lon: CENTER_LON - 0.006 * i as f64,
                track: 240.0,
                turn_rate: 0.0,
                gs: 0.0,
                alt: 118.0,
                target_alt: 118.0,
                squawk,
                uncorrelated: false,
                on_ground: true,
            }
        })
        .collect()
}

fn letter(rng: &mut Rng) -> char {
    (b'A' + (rng.next() % 26) as u8) as char
}

fn vertical_speed(alt: f64, target: f64) -> f64 {
    if target > alt {
        1800.0
    } else if target < alt {
        -1500.0
    } else {
        0.0
    }
}

impl Aircraft {
    fn target(&self, vs: f64) -> Target {
        Target {
            callsign: self.callsign.clone(),
            // Rounded like a real feed; also keeps recordings compact.
            lat: (self.lat * 1e6).round() / 1e6,
            lon: (self.lon * 1e6).round() / 1e6,
            altitude_ft: self.alt.round() as i32,
            flight_level_ft: Some(self.alt.round() as i32),
            ground_speed_kt: self.gs.round() as i32,
            track_deg: (self.track * 10.0).round() as f32 / 10.0,
            vertical_speed_fpm: vs as i32,
            squawk: self.squawk.clone(),
            mode_c: true,
            radar_flags: Some(situ_proto::RADAR_PRIMARY | situ_proto::RADAR_MODE_C),
            ident: false,
            correlated: Some(!self.uncorrelated),
        }
    }
}

/// Reads a recording: one [`Recorded`] JSON object per line. Blank lines and
/// lines starting with `#` are skipped.
pub fn read_recording(reader: impl BufRead) -> std::io::Result<Vec<Recorded>> {
    let mut out = Vec::new();
    for (n, line) in reader.lines().enumerate() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let rec = situ_proto::decode_recorded(line).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("line {}: {e}", n + 1),
            )
        })?;
        out.push(rec);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_neighbour_accepts_coordination() {
        let mut sim = Generator::new(7, 10);
        let callsign = sim.aircraft[0].callsign.clone();
        let coordinate = |to: &str| {
            ClientMessage::Coordinate(situ_proto::Coordinate {
                id: 1,
                callsign: callsign.clone(),
                to: to.into(),
                point: "KANUR".into(),
                altitude_ft: 24000,
            })
        };
        assert!(sim.apply(&coordinate("NOBODY")).0.is_err());
        assert_eq!(sim.apply(&coordinate(NEIGHBOUR)).0, Ok(()));
        let plan = &sim.aircraft[0].plan;
        let c = plan.exit.as_ref().or(plan.entry.as_ref()).unwrap();
        assert_eq!(c.altitude_state, situ_proto::COORDINATION_REQUESTED_BY_ME);
        sim.step(11.0);
        let plan = &sim.aircraft[0].plan;
        let c = plan.exit.as_ref().or(plan.entry.as_ref()).unwrap();
        assert_eq!(
            (c.point_state, c.altitude_state),
            (
                situ_proto::COORDINATION_ACCEPTED,
                situ_proto::COORDINATION_ACCEPTED
            )
        );
    }

    #[test]
    fn strip_annotations_keep_their_index() {
        let mut sim = Generator::new(7, 10);
        let callsign = sim.aircraft[0].callsign.clone();
        let annotate = |index: u8, text: &str| {
            ClientMessage::SetStripAnnotation(situ_proto::SetStripAnnotation {
                id: 1,
                callsign: callsign.clone(),
                index,
                text: text.into(),
            })
        };
        assert_eq!(sim.apply(&annotate(2, "R")).0, Ok(()));
        assert_eq!(sim.aircraft[0].plan.strip_annotations, ["", "", "R"]);
        assert_eq!(sim.apply(&annotate(2, "")).0, Ok(()));
        assert!(sim.aircraft[0].plan.strip_annotations.is_empty());
        assert!(sim.apply(&annotate(9, "X")).0.is_err());
    }

    #[test]
    fn ccams_auto_assign_gives_a_new_code() {
        let mut sim = Generator::new(7, 10);
        let callsign = sim.aircraft[0].callsign.clone();
        let before = sim.aircraft[0].plan.assigned_squawk.clone();
        let run = |plugin: &str| {
            ClientMessage::RunPluginFunction(situ_proto::RunPluginFunction {
                id: 1,
                callsign: callsign.clone(),
                plugin: plugin.into(),
                function: situ_proto::CCAMS_AUTO_ASSIGN,
            })
        };
        assert_eq!(sim.apply(&run("CCAMS")).0, Ok(()));
        assert_ne!(sim.aircraft[0].plan.assigned_squawk, before);
        assert!(sim.apply(&run("Other")).0.is_err());
    }

    #[test]
    fn uncorrelate_and_correlate() {
        use situ_proto::{AircraftCommand, Correlate};
        let mut sim = Generator::new(7, 10);
        let callsign = sim.aircraft[0].callsign.clone();
        let id = 1;
        let uncorrelate = ClientMessage::Uncorrelate(AircraftCommand {
            id,
            callsign: callsign.clone(),
        });
        assert_eq!(sim.apply(&uncorrelate).0, Ok(()));
        assert!(sim.aircraft[0].uncorrelated);
        let correlate = |target: &str| {
            ClientMessage::Correlate(Correlate {
                id,
                callsign: callsign.clone(),
                target: target.into(),
            })
        };
        assert!(sim.apply(&correlate("OTHER")).0.is_err());
        assert_eq!(sim.apply(&correlate("")).0, Ok(()));
        assert!(!sim.aircraft[0].uncorrelated);
    }

    #[test]
    fn direct_to_a_route_point() {
        let mut sim = Generator::new(7, 10);
        let a = &sim.aircraft[0];
        let callsign = a.callsign.clone();
        let point = a.plan.route_points[1].name.clone();
        let direct = |point: &str| {
            ClientMessage::SetDirectTo(situ_proto::SetDirectTo {
                id: 1,
                callsign: callsign.clone(),
                point: point.into(),
            })
        };
        let (result, updates) = sim.apply(&direct(&point));
        assert_eq!(result, Ok(()));
        let ServerMessage::FlightPlan(plan) = &updates[0] else {
            panic!("expected a flight plan");
        };
        assert_eq!(
            (plan.direct_to.as_str(), plan.route_assigned_index),
            (point.as_str(), 1)
        );
        assert!(sim.apply(&direct("NOWHERE")).0.is_err());
        assert_eq!(sim.apply(&direct("")).0, Ok(()));
        assert_eq!(sim.aircraft[0].plan.route_assigned_index, -1);
    }

    #[test]
    fn routes_have_positions_and_a_current_leg() {
        let plan = FlightPlan {
            origin: "CYOW".into(),
            destination: "CYQB".into(),
            ..Default::default()
        };
        let route = planned_route(&plan, CENTER_LAT, CENTER_LON);
        let names: Vec<_> = route.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["CYOW", "YQB01", "YQB02", "YQB03", "CYQB"]);
        assert!(route.iter().all(|p| p.lat.is_some() && p.lon.is_some()));
        // Just past the second fix, the aircraft is on the leg it starts.
        let (lat, lon) = (route[2].lat.unwrap(), route[2].lon.unwrap());
        assert_eq!(current_leg(&route, lat + 0.01, lon + 0.02), 2);
    }

    #[test]
    fn deterministic_and_moving() {
        let mut a = Generator::new(7, 40);
        let mut b = Generator::new(7, 40);
        assert_eq!(a.snapshot(), b.snapshot());
        let first = a.step(1.0);
        assert_eq!(first, b.step(1.0));
        let targets = first
            .iter()
            .filter(|m| matches!(m, ServerMessage::Target(_)))
            .count();
        assert_eq!(targets, a.len());
        let later = a.step(1.0);
        assert_ne!(first, later);
        assert!(matches!(a.snapshot().last(), Some(ServerMessage::Synced)));
    }

    #[test]
    fn traffic_stays_in_the_area() {
        let mut g = Generator::new(1, 60);
        let mut last = Vec::new();
        for _ in 0..3600 {
            last = g.step(5.0);
        }
        for m in last {
            let ServerMessage::Target(t) = m else {
                continue;
            };
            let d = ((t.lat - CENTER_LAT) * 60.0).hypot((t.lon - CENTER_LON) * 42.0);
            assert!(d < 200.0, "{} wandered {d} nm away", t.callsign);
            assert!((0.0..360.0).contains(&t.track_deg));
        }
    }

    #[test]
    fn commands_change_the_traffic() {
        use situ_proto::{AircraftCommand, Handoff, SetClearedAltitude};
        let mut g = Generator::new(3, 40);
        let free = g
            .aircraft
            .iter()
            .find(|a| a.plan.state == FlightPlanState::NonConcerned)
            .unwrap()
            .callsign
            .clone();
        let cmd = |callsign: &str| AircraftCommand {
            id: 1,
            callsign: callsign.into(),
        };

        let (r, out) = g.apply(&ClientMessage::Select(cmd(&free)));
        assert!(r.is_ok());
        assert!(matches!(&out[..], [ServerMessage::Asel(a)] if a.callsign == free));

        assert!(g.apply(&ClientMessage::Release(cmd(&free))).0.is_err());
        let (r, out) = g.apply(&ClientMessage::Track(cmd(&free)));
        assert!(r.is_ok());
        let [ServerMessage::FlightPlan(fp)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(fp.state, FlightPlanState::Assumed);

        let (r, _) = g.apply(&ClientMessage::SetClearedAltitude(SetClearedAltitude {
            id: 2,
            callsign: free.clone(),
            altitude_ft: 12000,
        }));
        assert!(r.is_ok());
        let (r, _) = g.apply(&ClientMessage::Handoff(Handoff {
            id: 3,
            callsign: free.clone(),
            action: HandoffAction::Accept,
            to: String::new(),
        }));
        assert!(r.is_err(), "nothing was offered");
        assert!(g.apply(&ClientMessage::Track(cmd("NOBODY"))).0.is_err());
    }

    #[test]
    fn neighbour_hands_traffic_over() {
        let mut g = Generator::new(5, 40);
        let offered = (0..20)
            .flat_map(|_| g.step(5.0))
            .filter(|m| {
                matches!(m, ServerMessage::FlightPlan(f) if f.state == FlightPlanState::TransferToMe)
            })
            .count();
        assert_eq!(offered, 1);
    }

    #[test]
    fn reads_recordings() {
        let text = "# sample\n{\"t\":0.0,\"msg\":{\"type\":\"synced\"}}\n\n{\"t\":1.5,\"msg\":{\"type\":\"target\",\"callsign\":\"A\",\"lat\":1,\"lon\":2}}\n";
        let recs = read_recording(text.as_bytes()).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[1].t, 1.5);
        assert!(read_recording("not json\n".as_bytes()).is_err());
    }
}
