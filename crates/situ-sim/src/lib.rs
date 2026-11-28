//! Stand-ins for the EuroScope bridge: a deterministic synthetic traffic
//! generator and a reader for recorded sessions. Used for development,
//! tests and demos, so the display can run without EuroScope.

use std::io::BufRead;

use situ_proto::{
    Controller, FlightPlan, FlightPlanState, Recorded, ServerHello, ServerMessage, Target,
    PROTOCOL_VERSION,
};

pub mod server;

/// Montréal / Trudeau, the centre of the synthetic traffic.
pub const CENTER_LAT: f64 = 45.4706;
pub const CENTER_LON: f64 = -73.7408;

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
}

/// Aircraft wandering inside a circle around the centre.
pub struct Generator {
    rng: Rng,
    aircraft: Vec<Aircraft>,
    radius_nm: f64,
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
                    state: match rng.next() % 4 {
                        0 => FlightPlanState::Assumed,
                        1 => FlightPlanState::Notified,
                        _ => FlightPlanState::NonConcerned,
                    },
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
            });
        }
        // Colliding random callsigns would make two aircraft share a track.
        aircraft.sort_by(|a, b| a.callsign.cmp(&b.callsign));
        aircraft.dedup_by(|a, b| a.callsign == b.callsign);
        Self {
            rng,
            aircraft,
            radius_nm,
        }
    }

    pub fn hello() -> ServerMessage {
        ServerMessage::Hello(ServerHello {
            protocol: PROTOCOL_VERSION,
            source: "sim".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            callsign: "MTL_CTR".into(),
            transition_altitude_ft: 18000,
        })
    }

    /// Everything a newly connected display needs, excluding `hello`.
    pub fn snapshot(&self) -> Vec<ServerMessage> {
        let mut out = vec![ServerMessage::Controller(Controller {
            callsign: "MTL_CTR".into(),
            position_id: "MT".into(),
            frequency_mhz: 132.35,
            facility: 6,
            name: "Simulated".into(),
        })];
        for a in &self.aircraft {
            out.push(ServerMessage::FlightPlan(a.plan.clone()));
            out.push(ServerMessage::Target(a.target(0.0)));
        }
        out.push(ServerMessage::Synced);
        out
    }

    /// Advances the simulation and returns the new position reports.
    pub fn step(&mut self, dt_s: f64) -> Vec<ServerMessage> {
        let mut out = Vec::with_capacity(self.aircraft.len());
        for a in &mut self.aircraft {
            let d_north = (a.lat - CENTER_LAT) * 60.0;
            let d_east = (a.lon - CENTER_LON) * 60.0 * CENTER_LAT.to_radians().cos();
            let dist = d_north.hypot(d_east);
            if dist > self.radius_nm {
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
        out
    }

    pub fn len(&self) -> usize {
        self.aircraft.len()
    }

    pub fn is_empty(&self) -> bool {
        self.aircraft.is_empty()
    }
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
    fn deterministic_and_moving() {
        let mut a = Generator::new(7, 40);
        let mut b = Generator::new(7, 40);
        assert_eq!(a.snapshot(), b.snapshot());
        let first = a.step(1.0);
        assert_eq!(first, b.step(1.0));
        assert_eq!(first.len(), a.len());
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
                panic!()
            };
            let d = ((t.lat - CENTER_LAT) * 60.0).hypot((t.lon - CENTER_LON) * 42.0);
            assert!(d < 200.0, "{} wandered {d} nm away", t.callsign);
            assert!((0.0..360.0).contains(&t.track_deg));
        }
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
