//! The current traffic picture, built from bridge messages.

use std::collections::{BTreeMap, VecDeque};

use situ_proto::{Controller, EntityKind, FlightPlan, ServerHello, ServerMessage, Target};

use crate::geo::LatLon;

/// Number of past positions kept per track for history dots.
pub const HISTORY_LEN: usize = 5;

/// A target that has not been updated for this long is dropped.
pub const TARGET_TIMEOUT_S: f64 = 60.0;

#[derive(Debug, Clone, Default)]
pub struct Track {
    pub callsign: String,
    pub target: Option<Target>,
    pub flight_plan: Option<FlightPlan>,
    /// Previous positions, oldest first. Does not include the current one.
    pub history: VecDeque<LatLon>,
    /// Time of the last position update, on the caller's clock.
    pub last_target_update: f64,
}

impl Track {
    pub fn position(&self) -> Option<LatLon> {
        self.target.as_ref().map(|t| LatLon::new(t.lat, t.lon))
    }
}

#[derive(Debug, Default)]
pub struct TrafficStore {
    tracks: BTreeMap<String, Track>,
    controllers: BTreeMap<String, Controller>,
    source: Option<ServerHello>,
    synced: bool,
    /// Callsign of the selected aircraft at the source, empty if none.
    asel: String,
    airports: situ_proto::ActiveAirports,
}

impl TrafficStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one message. `now` is any monotonic clock in seconds; it is
    /// only compared against later calls. Returns true if anything changed.
    pub fn apply(&mut self, msg: ServerMessage, now: f64) -> bool {
        match msg {
            ServerMessage::Hello(hello) => {
                // A hello starts a fresh session: whatever we had is stale.
                self.clear();
                self.source = Some(hello);
            }
            ServerMessage::Target(target) => {
                let track = self.track_mut(&target.callsign);
                if let Some(prev) = &track.target {
                    if prev.lat != target.lat || prev.lon != target.lon {
                        track.history.push_back(LatLon::new(prev.lat, prev.lon));
                        while track.history.len() > HISTORY_LEN {
                            track.history.pop_front();
                        }
                    }
                }
                track.target = Some(target);
                track.last_target_update = now;
            }
            ServerMessage::FlightPlan(fp) => {
                let track = self.track_mut(&fp.callsign);
                track.flight_plan = Some(fp);
            }
            ServerMessage::Controller(c) => {
                self.controllers.insert(c.callsign.clone(), c);
            }
            ServerMessage::ActiveAirports(a) => {
                if self.airports == a {
                    return false;
                }
                self.airports = a;
            }
            ServerMessage::Asel(a) => {
                if self.asel == a.callsign {
                    return false;
                }
                self.asel = a.callsign;
            }
            ServerMessage::Remove(r) => {
                return match r.kind {
                    EntityKind::Aircraft => {
                        if self.asel == r.callsign {
                            self.asel.clear();
                        }
                        self.tracks.remove(&r.callsign).is_some()
                    }
                    EntityKind::Target => self.drop_target(&r.callsign),
                    EntityKind::Controller => self.controllers.remove(&r.callsign).is_some(),
                };
            }
            ServerMessage::Synced => self.synced = true,
            // Results belong to whoever sent the command, not to the picture.
            ServerMessage::Error(_) | ServerMessage::Result(_) | ServerMessage::Unknown => {
                return false
            }
        }
        true
    }

    /// Drops targets that stopped updating. Returns true if any were dropped.
    pub fn expire(&mut self, now: f64) -> bool {
        let mut changed = false;
        for track in self.tracks.values_mut() {
            if track.target.is_some() && now - track.last_target_update > TARGET_TIMEOUT_S {
                track.target = None;
                track.history.clear();
                changed = true;
            }
        }
        if changed {
            self.tracks
                .retain(|_, t| t.target.is_some() || t.flight_plan.is_some());
        }
        changed
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.controllers.clear();
        self.source = None;
        self.synced = false;
        self.asel.clear();
        self.airports = Default::default();
    }

    /// Airports and runways active at the source.
    pub fn active_airports(&self) -> &situ_proto::ActiveAirports {
        &self.airports
    }

    /// The selected aircraft at the source, if any.
    pub fn asel(&self) -> Option<&str> {
        Some(self.asel.as_str()).filter(|a| !a.is_empty())
    }

    /// Whether the source can act on commands.
    pub fn accepts_commands(&self) -> bool {
        self.source.as_ref().is_some_and(|s| s.accepts_commands())
    }

    /// Tracks in callsign order.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.values()
    }

    pub fn track(&self, callsign: &str) -> Option<&Track> {
        self.tracks.get(callsign)
    }

    pub fn target_count(&self) -> usize {
        self.tracks.values().filter(|t| t.target.is_some()).count()
    }

    pub fn controllers(&self) -> impl Iterator<Item = &Controller> {
        self.controllers.values()
    }

    pub fn source(&self) -> Option<&ServerHello> {
        self.source.as_ref()
    }

    pub fn is_synced(&self) -> bool {
        self.synced
    }

    /// At or below this altitude tags show altitudes, above it flight levels.
    /// 0 when the source did not say.
    pub fn transition_altitude_ft(&self) -> i32 {
        self.source.as_ref().map_or(0, |s| s.transition_altitude_ft)
    }

    fn drop_target(&mut self, callsign: &str) -> bool {
        let Some(track) = self.tracks.get_mut(callsign) else {
            return false;
        };
        if track.target.take().is_none() {
            return false;
        }
        track.history.clear();
        if track.flight_plan.is_none() {
            self.tracks.remove(callsign);
        }
        true
    }

    fn track_mut(&mut self, callsign: &str) -> &mut Track {
        self.tracks
            .entry(callsign.to_owned())
            .or_insert_with(|| Track {
                callsign: callsign.to_owned(),
                ..Track::default()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use situ_proto::Remove;

    fn target(cs: &str, lat: f64) -> ServerMessage {
        ServerMessage::Target(Target {
            callsign: cs.into(),
            lat,
            lon: -73.0,
            ..Default::default()
        })
    }

    #[test]
    fn builds_history_and_merges_flight_plan() {
        let mut s = TrafficStore::new();
        for i in 0..8 {
            s.apply(target("ACA1", 45.0 + i as f64 * 0.01), i as f64);
        }
        // A repeat of the same position must not add a history dot.
        s.apply(target("ACA1", 45.07), 9.0);
        s.apply(
            ServerMessage::FlightPlan(FlightPlan {
                callsign: "ACA1".into(),
                destination: "CYYZ".into(),
                ..Default::default()
            }),
            9.0,
        );
        let t = s.track("ACA1").unwrap();
        assert_eq!(t.history.len(), HISTORY_LEN);
        assert!((t.history.back().unwrap().lat - 45.06).abs() < 1e-9);
        assert_eq!(t.flight_plan.as_ref().unwrap().destination, "CYYZ");
        assert_eq!(s.target_count(), 1);
    }

    #[test]
    fn remove_expire_and_new_session() {
        let mut s = TrafficStore::new();
        s.apply(target("A", 45.0), 0.0);
        s.apply(target("B", 46.0), 50.0);
        assert!(!s.expire(55.0));
        assert!(s.expire(70.0));
        assert!(s.track("A").is_none());
        assert!(s.track("B").is_some());

        assert!(s.apply(
            ServerMessage::Remove(Remove {
                kind: EntityKind::Aircraft,
                callsign: "B".into()
            }),
            71.0
        ));
        assert_eq!(s.tracks().count(), 0);

        // Losing only the position keeps a track that has a flight plan.
        for cs in ["D", "E"] {
            s.apply(target(cs, 45.0), 71.0);
        }
        s.apply(
            ServerMessage::FlightPlan(FlightPlan {
                callsign: "D".into(),
                ..Default::default()
            }),
            71.0,
        );
        for cs in ["D", "E"] {
            assert!(s.apply(
                ServerMessage::Remove(Remove {
                    kind: EntityKind::Target,
                    callsign: cs.into()
                }),
                71.5
            ));
        }
        assert!(s.track("D").is_some_and(|t| t.target.is_none()));
        assert!(s.track("E").is_none());
        s.apply(
            ServerMessage::Remove(Remove {
                kind: EntityKind::Aircraft,
                callsign: "D".into(),
            }),
            71.5,
        );

        s.apply(target("C", 45.0), 72.0);
        s.apply(ServerMessage::Synced, 72.0);
        assert!(s.is_synced());
        s.apply(ServerMessage::Hello(ServerHello::default()), 73.0);
        assert_eq!(s.tracks().count(), 0);
        assert!(!s.is_synced());
    }

    #[test]
    fn asel_follows_the_source() {
        use situ_proto::Asel;
        let mut s = TrafficStore::new();
        assert!(!s.accepts_commands());
        s.apply(
            ServerMessage::Hello(ServerHello {
                capabilities: vec![situ_proto::CAPABILITY_COMMANDS.into()],
                ..Default::default()
            }),
            0.0,
        );
        assert!(s.accepts_commands());
        s.apply(target("A", 45.0), 0.0);
        let asel = |c: &str| ServerMessage::Asel(Asel { callsign: c.into() });
        assert!(s.apply(asel("A"), 0.0));
        assert!(!s.apply(asel("A"), 0.0), "unchanged");
        assert_eq!(s.asel(), Some("A"));
        s.apply(
            ServerMessage::Remove(Remove {
                kind: EntityKind::Aircraft,
                callsign: "A".into(),
            }),
            1.0,
        );
        assert_eq!(s.asel(), None);
        s.apply(asel("B"), 1.0);
        s.apply(ServerMessage::Hello(ServerHello::default()), 2.0);
        assert_eq!(s.asel(), None);
    }
}
