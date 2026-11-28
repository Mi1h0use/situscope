# Bridge protocol

The bridge plugin and the display talk over TCP. The plugin listens (default
`127.0.0.1:47810`), the display connects. Both directions carry
newline-delimited JSON: one object per line, UTF-8, each with a `type` field.

Protocol version: **1**. The number changes only for incompatible changes.
Receivers must ignore fields and message types they do not know.

## Session

1. The display sends `hello`.
2. The bridge replies with its own `hello`, then one message for everything
   it currently knows, then `synced`.
3. The bridge then sends updates as they happen, for as long as the
   connection lasts.

If the bridge refuses the display (bad hello, wrong protocol version, wrong
token) it sends `error` and closes the connection. A display that says nothing
for five seconds after connecting is dropped.

A `hello` from the bridge always starts a clean slate: the display discards
whatever it knew before.

## Display to bridge

```json
{"type":"hello","protocol":1,"client":"situscope/0.1.0","token":"optional"}
```

`token` is required only when the bridge is configured with one.

## Bridge to display

```json
{"type":"hello","protocol":1,"source":"euroscope-bridge","version":"0.1.0","callsign":"MTL_CTR",
 "transition_altitude_ft":18000}
```

`callsign` is the position EuroScope is logged in as; omitted when offline.
`transition_altitude_ft` is the one set in EuroScope; omitted when unknown.
When either changes, the bridge sends a new `hello` followed by everything it
knows and `synced`, exactly as for a new connection.

```json
{"type":"target","callsign":"ACA123","lat":45.470556,"lon":-73.740833,"altitude_ft":35012,
 "flight_level_ft":34870,"ground_speed_kt":447,"track_deg":271.5,"vertical_speed_fpm":-1200,"squawk":"2301","mode_c":true}
```

A position report. Sent on every position update, even when nothing changed,
so the display can tell a parked aircraft from one that has gone. The display
drops a target that has not reported for 60 seconds, and so does the bridge.
`mode_c` is false when no altitude is being reported. `altitude_ft` is
corrected for local pressure; `flight_level_ft` is the same height at standard
pressure, and is what a display shows above the transition altitude.

```json
{"type":"flight_plan","callsign":"ACA123","aircraft_type":"B38M","wake":"M","rules":"I",
 "origin":"CYUL","destination":"CYYZ","route":"...","cruise_altitude_ft":36000,
 "cleared_altitude_ft":24000,"assigned_squawk":"2301","scratchpad":"",
 "tracking_controller":"MTL_CTR","handoff_target":"TOR_CTR","state":"assumed"}
```

Flight plan and controller-assigned data. Sent when anything in it changes.
Empty strings are omitted. `cleared_altitude_ft` is 0 when nothing is
assigned. `state` is one of `non_concerned`, `notified`, `coordinated`,
`transfer_to_me`, `assumed`, `transfer_from_me`, `redundant`, from the point
of view of the logged-in position.

```json
{"type":"controller","callsign":"MTL_CTR","position_id":"MT","frequency_mhz":132.350,
 "facility":6,"name":"..."}
```

An online controller. `facility`: 1 FSS, 2 DEL, 3 GND, 4 TWR, 5 APP/DEP,
6 CTR, 0 unknown.

```json
{"type":"remove","kind":"aircraft","callsign":"ACA123"}
{"type":"remove","kind":"target","callsign":"ACA123"}
{"type":"remove","kind":"controller","callsign":"MTL_CTR"}
```

`aircraft` removes both the target and the flight plan of that callsign.
`target` removes only the position, for an aircraft that stopped reporting.

```json
{"type":"synced"}
{"type":"error","message":"invalid token"}
```

## Recordings

A recording is a text file with one object per line, wrapping a bridge
message with the number of seconds since the recording started:

```json
{"t":12.5,"msg":{"type":"target","callsign":"ACA123","lat":45.47,"lon":-73.74}}
```

Blank lines and lines starting with `#` are ignored. `situ-sim --record`
writes this format; `situ-sim --replay` and `situscope --replay` read it.

## Implementations

- Rust: `crates/situ-proto`
- C++: `plugin/src/protocol`

`tests/fixtures/bridge_messages.ndjson` is written by the C++ code and parsed
by the Rust tests; CI fails if the two drift apart.
