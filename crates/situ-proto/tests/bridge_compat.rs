//! Checks that this crate understands what the C++ bridge writes.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use situ_proto::{
    decode_server, encode, ClientHello, ClientMessage, EntityKind, FlightPlanState, ServerMessage,
    PROTOCOL_VERSION,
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
    assert_eq!(msgs.len(), 11);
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

    let ServerMessage::Controller(c) = &msgs[1] else {
        panic!("{:?}", msgs[1])
    };
    assert_eq!(c.name, "René Lévesque");
    assert_eq!(c.frequency_mhz, 132.35);
    assert_eq!(c.facility, 6);

    let ServerMessage::FlightPlan(f) = &msgs[2] else {
        panic!("{:?}", msgs[2])
    };
    assert_eq!(f.route, "KANUR T781 \"QUOTED\" back\\slash");
    assert_eq!(f.scratchpad, "RWY 24R\tILS");
    assert_eq!(f.state, FlightPlanState::TransferFromMe);
    assert_eq!(f.cleared_altitude_ft, 24000);
    assert_eq!(f.handoff_target, "TOR_CTR");

    let ServerMessage::Target(t) = &msgs[3] else {
        panic!("{:?}", msgs[3])
    };
    assert_eq!((t.lat, t.lon), (45.470556, -73.740833));
    assert_eq!(t.altitude_ft, 35012);
    assert_eq!(t.flight_level_ft, Some(34870));
    assert_eq!(t.vertical_speed_fpm, -1200);
    assert_eq!(t.track_deg, 271.5);
    assert!(t.mode_c);

    let ServerMessage::Target(t) = &msgs[5] else {
        panic!("{:?}", msgs[5])
    };
    assert!(!t.mode_c);
    assert_eq!(t.squawk, "");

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
    assert_eq!(msgs[10], ServerMessage::Synced);
}

struct Bridge {
    child: Child,
    port: u16,
}

impl Bridge {
    /// Starts the bridge's own server in its test harness, if one was built.
    fn start(token: &str) -> Option<Bridge> {
        let exe = std::env::var_os("SITU_BRIDGE_SELFTEST")?;
        let mut child = Command::new(exe)
            .arg(token)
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
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        writeln!(stream, "{hello}").unwrap();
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
    // Controller, plus plan and target for ACA123. CFABC was removed before
    // we connected and each entity appears once despite being published twice.
    assert_eq!(dump.len(), 3, "{dump:?}");
    assert!(dump.iter().all(|m| match m {
        ServerMessage::Controller(c) => c.callsign == "MTL_CTR",
        ServerMessage::FlightPlan(f) => f.callsign == "ACA123",
        ServerMessage::Target(t) => t.callsign == "ACA123",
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
