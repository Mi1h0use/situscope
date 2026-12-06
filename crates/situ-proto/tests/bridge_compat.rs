//! Checks that this crate understands what the C++ bridge writes.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use situ_proto::{
    decode_server, encode, AircraftCommand, ClientHello, ClientMessage, EntityKind,
    FlightPlanState, ServerMessage, SetClearedAltitude, CLEARED_ILS, PROTOCOL_VERSION,
};

/// Output of `plugin/tests/fixture_gen`, committed; CI fails if it is stale.
#[test]
fn parses_messages_written_by_the_bridge() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/bridge_messages.ndjson");
    let text = std::fs::read_to_string(&path).unwrap();
    let msgs: Vec<ServerMessage> = text
        .lines()
        .map(|l| decode_server(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect();
    assert_eq!(msgs.len(), 16);
    assert!(
        !msgs.contains(&ServerMessage::Unknown),
        "every sample must be understood"
    );

    let ServerMessage::Hello(hello) = &msgs[0] else {
        panic!("{:?}", msgs[0])
    };
    assert_eq!(hello.protocol, PROTOCOL_VERSION);
    assert_eq!(hello.callsign, "MTL_CTR");
    assert_eq!(hello.transition_altitude_ft, 18000);
    assert!(hello.accepts_commands());

    let ServerMessage::Controller(c) = &msgs[1] else {
        panic!("{:?}", msgs[1])
    };
    assert_eq!(c.name, "René Lévesque");
    assert_eq!(c.frequency_mhz, 132.35);
    assert!(c.ongoing);
    assert_eq!(c.facility, 6);

    let ServerMessage::FlightPlan(f) = &msgs[2] else {
        panic!("{:?}", msgs[2])
    };
    assert_eq!(f.route, "KANUR T781 \"QUOTED\" back\\slash");
    assert_eq!(f.scratchpad, "RWY 24R\tILS");
    assert_eq!(f.state, FlightPlanState::TransferFromMe);
    assert_eq!(f.cleared_altitude_ft, 24000);
    assert_eq!(f.handoff_target, "TOR_CTR");
    assert_eq!(
        (f.tracking_id.as_str(), f.handoff_target_id.as_str()),
        ("MT", "TC")
    );
    assert_eq!(f.next_controller, "TOR_CTR");
    assert_eq!((f.capabilities.as_str(), f.comm_type.as_str()), ("L", "r"));
    assert_eq!(f.remarks, "PBN/A1B1 STS/MEDEVAC");
    assert_eq!((f.assigned_speed_kt, f.assigned_mach), (250, 78));
    assert_eq!((f.sector_entry_minutes, f.sector_exit_minutes), (0, 2));
    assert_eq!(
        (f.sid.as_str(), f.departure_runway.as_str()),
        ("CYUL5", "24L")
    );
    assert_eq!(f.ground_state, "TAXI");
    assert!(f.cleared);
    assert_eq!((f.assigned_heading, f.direct_to.as_str()), (240, "KANUR"));
    let exit = f.exit.as_ref().unwrap();
    assert_eq!((exit.point.as_str(), exit.altitude_ft), ("KANUR", 24000));
    assert_eq!((exit.point_state, exit.altitude_state), (4, 2));
    assert_eq!(
        (f.aircraft_info.as_str(), f.alternate.as_str()),
        ("M/B38M/L", "CYOW")
    );
    assert_eq!(f.true_airspeed_kt, 450);
    assert_eq!(
        (f.departure_estimated.as_str(), f.departure_actual.as_str()),
        ("2330", "2335")
    );
    assert_eq!(
        (f.enroute_hours.as_str(), f.enroute_minutes.as_str()),
        ("1", "05")
    );
    assert_eq!(
        (f.fuel_hours.as_str(), f.fuel_minutes.as_str()),
        ("3", "10")
    );
    let names: Vec<&str> = f.route_points.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["CYUL", "KANUR", "CYYZ"]);
    assert_eq!(
        (
            f.route_points[1].airway.as_str(),
            f.route_points[1].eta.as_str()
        ),
        ("T781", "2350")
    );
    assert_eq!(
        f.route_points[2].airway_class,
        situ_proto::AIRWAY_NO_DATA_DIRECT
    );
    assert_eq!(
        (f.route_points[1].lat, f.route_points[1].lon),
        (Some(45.123456), Some(-75.5))
    );
    assert_eq!(f.route_points[0].lat, None);
    assert_eq!((f.route_calculated_index, f.route_assigned_index), (0, 1));
    assert_eq!(f.strip_annotations, ["PO TFC", "", "R"]);
    assert_eq!(f.assigned_rate_fpm, 1500);
    let p = f.predicted.as_ref().unwrap();
    assert_eq!(
        (
            p.lat,
            p.lon,
            p.altitude_ft,
            p.ground_speed_kt,
            p.heading_deg
        ),
        (45.5, -73.25, 12000, 280, 245)
    );
    assert!(f.entry.is_none());
    assert_eq!(f.distance_to_destination_nm, 271.5);

    let ServerMessage::Target(t) = &msgs[3] else {
        panic!("{:?}", msgs[3])
    };
    assert_eq!((t.lat, t.lon), (45.470556, -73.740833));
    assert_eq!(t.altitude_ft, 35012);
    assert_eq!(t.flight_level_ft, Some(34870));
    assert_eq!(t.vertical_speed_fpm, -1200);
    assert_eq!(t.track_deg, 271.5);
    assert!(t.mode_c);
    assert_eq!(t.radar_flags, Some(7));
    assert!(t.ident);
    assert_eq!(t.correlated, Some(true));

    let ServerMessage::FlightPlan(f) = &msgs[4] else {
        panic!("{:?}", msgs[4])
    };
    assert_eq!(f.cleared_altitude_ft, CLEARED_ILS);
    // Unknown values read back as "unknown", not as zero.
    assert_eq!(f.sector_exit_minutes, -1);
    assert!(f.distance_to_destination_nm < 0.0);

    let ServerMessage::Target(t) = &msgs[5] else {
        panic!("{:?}", msgs[5])
    };
    assert!(!t.mode_c);
    assert_eq!(t.squawk, "");
    assert_eq!(t.radar_flags, Some(1));
    assert_eq!(t.correlated, Some(false));

    let ServerMessage::Remove(r) = &msgs[6] else {
        panic!("{:?}", msgs[6])
    };
    assert_eq!(
        (r.kind, r.callsign.as_str()),
        (EntityKind::Target, "ACA123")
    );

    let ServerMessage::Remove(r) = &msgs[7] else {
        panic!("{:?}", msgs[7])
    };
    assert_eq!(
        (r.kind, r.callsign.as_str()),
        (EntityKind::Aircraft, "CFABC")
    );
    let ServerMessage::Asel(a) = &msgs[9] else {
        panic!("{:?}", msgs[9])
    };
    assert_eq!(a.callsign, "ACA123");
    let ServerMessage::Asel(a) = &msgs[10] else {
        panic!("{:?}", msgs[10])
    };
    assert_eq!(a.callsign, "");
    let ServerMessage::Result(r) = &msgs[11] else {
        panic!("{:?}", msgs[11])
    };
    assert_eq!((r.id, r.ok), (u64::MAX, false));
    assert_eq!(r.message, "tracked by TOR_CTR");
    let ServerMessage::Result(r) = &msgs[12] else {
        panic!("{:?}", msgs[12])
    };
    assert!(r.ok && r.message.is_empty());
    let ServerMessage::ActiveAirports(a) = &msgs[14] else {
        panic!("{:?}", msgs[14])
    };
    assert_eq!(a.departure, ["CYUL"]);
    assert_eq!(a.arrival, ["CYUL", "CYOW"]);
    assert_eq!(
        (a.runways[0].runway.as_str(), a.runways[0].departure),
        ("24L", true)
    );
    assert_eq!(msgs[15], ServerMessage::Synced);
}

struct Bridge {
    child: Child,
    port: u16,
}

impl Bridge {
    /// Starts the bridge's own server in its test harness, if one was built.
    fn start(token: &str) -> Option<Bridge> {
        Self::start_with(&[token])
    }

    fn start_with(args: &[&str]) -> Option<Bridge> {
        let exe = std::env::var_os("SITU_BRIDGE_SELFTEST")?;
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start selftest_server");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim()
            .strip_prefix("PORT ")
            .expect("port line")
            .parse()
            .unwrap();
        Some(Bridge { child, port })
    }

    fn connect(&self, hello: &str) -> BufReader<TcpStream> {
        self.connect_and_send(&[hello.to_owned()])
    }

    /// Sends all `lines` at once, as one write.
    fn connect_and_send(&self, lines: &[String]) -> BufReader<TcpStream> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut text = lines.join("\n");
        text.push('\n');
        stream.write_all(text.as_bytes()).unwrap();
        BufReader::new(stream)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn hello(token: &str) -> String {
    encode(&ClientMessage::Hello(ClientHello {
        protocol: PROTOCOL_VERSION,
        client: "test".into(),
        token: token.into(),
    }))
}

fn next(reader: &mut BufReader<TcpStream>) -> Option<ServerMessage> {
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => None,
        Ok(_) => Some(decode_server(line.trim()).unwrap_or_else(|e| panic!("{line}: {e}"))),
        Err(e) => panic!("read: {e}"),
    }
}

/// Talks to the real C++ server. Skipped unless `SITU_BRIDGE_SELFTEST` points
/// at the `selftest_server` binary built from `plugin/`.
#[test]
fn bridge_server_session() {
    let Some(bridge) = Bridge::start("") else {
        eprintln!("SITU_BRIDGE_SELFTEST not set, skipping");
        return;
    };
    let mut reader = bridge.connect(&hello(""));

    assert!(matches!(next(&mut reader), Some(ServerMessage::Hello(_))));
    let mut dump = Vec::new();
    loop {
        match next(&mut reader).expect("stream ended before synced") {
            ServerMessage::Synced => break,
            msg => dump.push(msg),
        }
    }
    // Controller, plan and target for ACA123, the ASEL and the active
    // airports. CFABC was removed
    // before we connected and each entity appears once despite being
    // published twice.
    assert_eq!(dump.len(), 5, "{dump:?}");
    assert!(dump.iter().all(|m| match m {
        ServerMessage::Controller(c) => c.callsign == "MTL_CTR",
        ServerMessage::FlightPlan(f) => f.callsign == "ACA123",
        ServerMessage::Target(t) => t.callsign == "ACA123",
        ServerMessage::Asel(a) => a.callsign == "ACA123",
        ServerMessage::ActiveAirports(_) => true,
        _ => false,
    }));

    // After the dump come live updates.
    let Some(ServerMessage::Target(live)) = next(&mut reader) else {
        panic!("expected live target")
    };
    assert_eq!(live.callsign, "LIVE1");

    // A second display gets the live target as part of its own dump, and the
    // first display sees the update triggered by the second one connecting.
    let mut second = bridge.connect(&hello(""));
    let mut saw_live = false;
    loop {
        match next(&mut second).expect("stream ended before synced") {
            ServerMessage::Synced => break,
            ServerMessage::Target(t) if t.callsign == "LIVE1" => saw_live = true,
            _ => {}
        }
    }
    assert!(saw_live);
    let Some(ServerMessage::Target(update)) = next(&mut reader) else {
        panic!("expected update")
    };
    assert!(update.altitude_ft > live.altitude_ft);
}

#[test]
fn bridge_server_refuses_bad_clients() {
    let Some(bridge) = Bridge::start("sesame") else {
        eprintln!("SITU_BRIDGE_SELFTEST not set, skipping");
        return;
    };
    let bad_hellos = [
        hello(""),
        hello("wrong!"),
        "garbage".to_owned(),
        r#"{"type":"hello","protocol":99,"token":"sesame"}"#.to_owned(),
    ];
    for bad in bad_hellos {
        let mut reader = bridge.connect(&bad);
        assert!(
            matches!(next(&mut reader), Some(ServerMessage::Error(_))),
            "{bad} should be refused"
        );
        assert_eq!(
            next(&mut reader),
            None,
            "connection closes after the refusal"
        );
    }
    let mut reader = bridge.connect(&hello("sesame"));
    assert!(matches!(next(&mut reader), Some(ServerMessage::Hello(_))));
}

fn select(id: u64, callsign: &str) -> String {
    encode(&ClientMessage::Select(AircraftCommand {
        id,
        callsign: callsign.into(),
    }))
}

/// Reads until the result of command `id`, skipping everything else.
fn result_of(reader: &mut BufReader<TcpStream>, id: u64) -> situ_proto::CommandResult {
    loop {
        match next(reader).expect("stream ended before the result") {
            ServerMessage::Result(r) if r.id == id => return r,
            ServerMessage::Result(r) => panic!("unexpected result {r:?}"),
            _ => {}
        }
    }
}

#[test]
fn bridge_server_answers_commands() {
    let Some(bridge) = Bridge::start("") else {
        eprintln!("SITU_BRIDGE_SELFTEST not set, skipping");
        return;
    };
    // Commands sent together with the hello still come after the dump.
    let mut reader = bridge.connect_and_send(&[
        hello(""),
        select(1, "ACA123"),
        select(2, "NOBODY"),
        r#"{"type":"track","callsign":"ACA123"}"#.to_owned(),
        r#"{"type":"warp","id":3,"callsign":"ACA123"}"#.to_owned(),
        encode(&ClientMessage::SetClearedAltitude(SetClearedAltitude {
            id: 4,
            callsign: "ACA123".into(),
            altitude_ft: 24000,
        })),
    ]);
    assert!(matches!(next(&mut reader), Some(ServerMessage::Hello(_))));
    while next(&mut reader) != Some(ServerMessage::Synced) {}

    // The malformed one is answered straight away, the rest by the plugin
    // side in order. The one without an id gets no answer at all.
    let mut results = Vec::new();
    while results.len() < 4 {
        if let Some(ServerMessage::Result(r)) = next(&mut reader) {
            results.push(r);
        }
    }
    results.sort_by_key(|r| r.id);
    assert_eq!(
        results.iter().map(|r| (r.id, r.ok)).collect::<Vec<_>>(),
        [(1, true), (2, false), (3, false), (4, true)]
    );
    assert_eq!(results[1].message, "not found");

    // Results go only to the display that asked.
    let mut other = bridge.connect(&hello(""));
    while next(&mut other) != Some(ServerMessage::Synced) {}
    writeln!(reader.get_mut(), "{}", select(5, "ACA123")).unwrap();
    assert!(result_of(&mut reader, 5).ok);
    writeln!(other.get_mut(), "{}", select(6, "ACA123")).unwrap();
    assert!(result_of(&mut other, 6).ok);
}

#[test]
fn read_only_bridge_refuses_commands() {
    let Some(bridge) = Bridge::start_with(&["", "readonly"]) else {
        eprintln!("SITU_BRIDGE_SELFTEST not set, skipping");
        return;
    };
    let mut reader = bridge.connect_and_send(&[hello(""), select(1, "ACA123")]);
    let r = result_of(&mut reader, 1);
    assert!(!r.ok);
    assert!(r.message.contains("read-only"), "{}", r.message);
}
