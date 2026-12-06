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

After `hello`, the display may send commands, if the bridge's `hello` lists
the `commands` capability. Each carries an `id` chosen by the display:

```json
{"type":"select","id":1,"callsign":"ACA123"}
{"type":"track","id":2,"callsign":"ACA123"}
{"type":"release","id":3,"callsign":"ACA123"}
{"type":"handoff","id":4,"callsign":"ACA123","action":"initiate","to":"TOR_CTR"}
{"type":"handoff","id":5,"callsign":"ACA123","action":"accept"}
{"type":"handoff","id":6,"callsign":"ACA123","action":"refuse"}
{"type":"set_cleared_altitude","id":7,"callsign":"ACA123","altitude_ft":24000}
{"type":"set_scratchpad","id":8,"callsign":"ACA123","text":"RV"}
{"type":"set_comm_type","id":9,"callsign":"ACA123","comm":"r"}
{"type":"uncorrelate","id":10,"callsign":"ACA123"}
{"type":"set_ground_state","id":11,"callsign":"ACA123","state":"PUSH"}
{"type":"set_cleared","id":12,"callsign":"ACA123","cleared":true}
{"type":"set_squawk","id":13,"callsign":"ACA123","squawk":"2371"}
{"type":"set_final_altitude","id":14,"callsign":"ACA123","altitude_ft":35000}
{"type":"set_assigned_speed","id":15,"callsign":"ACA123","speed_kt":250}
{"type":"set_assigned_mach","id":16,"callsign":"ACA123","mach":78}
{"type":"set_assigned_heading","id":17,"callsign":"ACA123","heading":270}
{"type":"set_assigned_rate","id":25,"callsign":"ACA123","rate_fpm":1500}
{"type":"set_direct_to","id":18,"callsign":"ACA123","point":"KANUR"}
{"type":"correlate","id":19,"callsign":"ACA123","target":"ACA123"}
{"type":"coordinate","id":20,"callsign":"ACA123","to":"TOR_CTR","point":"KANUR","altitude_ft":24000}
{"type":"accept_coordination","id":21,"callsign":"ACA123"}
{"type":"refuse_coordination","id":22,"callsign":"ACA123"}
{"type":"set_strip_annotation","id":23,"callsign":"ACA123","index":0,"text":"PO TFC"}
{"type":"push_strip","id":24,"callsign":"ACA123","to":"TOR_CTR"}
{"type":"run_plugin_function","id":26,"callsign":"ACA123","plugin":"CCAMS","function":871}
{"type":"amend_flight_plan","id":15,"callsign":"ACA123","route":"KANUR T781 RAPID","altitude_ft":37000}
```

`select` makes the aircraft the ASEL. `track` assumes it, or on an aircraft
already tracked by me recalls a pending handoff; `release` drops it.
`set_comm_type` takes `v` (voice), `r` (receive only) or `t` (text).
`uncorrelate` separates the radar target from its flight plan. `set_cleared_altitude` takes the same values as `cleared_altitude_ft`
below; 0 clears it. An empty `text` clears the scratchpad.
`set_ground_state` takes `NSTS` (no state), `STUP`, `PUSH`, `TAXI` or
`DEPA`; it and `set_cleared` go through EuroScope's scratch pad codes, and
the scratch pad text is put back afterwards. `set_squawk` takes four octal
digits. `set_final_altitude` sets the controller's final level (RFL).
`set_assigned_speed` (knots), `set_assigned_mach` (Mach times 100) and
`set_assigned_heading` (degrees) and `set_assigned_rate` (feet per minute,
climb or descent) set the controller-assigned values; 0 clears.
`set_direct_to` clears the aircraft direct to a point of its route; an
empty `point` clears the direct. `correlate` links the flight plan to the
radar target named by `target` (the flight plan's own callsign when left
out). `coordinate` asks controller `to` to agree an entry or exit
`point` and, unless `altitude_ft` is left out, a level; the answer shows up
in the flight plan's `entry` / `exit` states. `accept_coordination` and
`refuse_coordination` answer a request made to me. `set_strip_annotation`
sets flight strip annotation `index` (0 to 8) and `push_strip` sends the
strip to controller `to`; VATCANSitu's point out is annotation 0 set to
`PO <message>`, then a push. `run_plugin_function` makes the aircraft the
ASEL and runs tag function `function` of plug-in `plugin` (EuroScope's own
when `plugin` is left out), as a click on its tag would; it needs a radar
display open in EuroScope. Success only means the function was started:
its effect, such as a squawk from CCAMS, arrives in later updates.
`amend_flight_plan` changes only the fields it carries (`rules`,
`aircraft_info`, `origin`, `destination`, `alternate`, `true_airspeed_kt`,
`altitude_ft`, `departure_estimated`, `departure_actual`, `enroute_hours`,
`enroute_minutes`, `fuel_hours`, `fuel_minutes`, `route`, `remarks`) and
sends the amended plan; it is refused while another controller tracks the
aircraft.

The bridge answers every command, to that display only, with a `result`
carrying the same `id`. Commands are carried out in the order they arrive,
on EuroScope's own schedule, so a result can take up to a second. Changes
they cause arrive as ordinary updates, usually before the result.

## Bridge to display

```json
{"type":"hello","protocol":1,"source":"euroscope-bridge","version":"0.1.0","callsign":"MTL_CTR",
 "transition_altitude_ft":18000,"capabilities":["commands"]}
```

`capabilities` lists optional features; omitted when there are none.
`commands` means the bridge takes commands; a bridge set to read-only
leaves it out and refuses them.

`callsign` is the position EuroScope is logged in as; omitted when offline.
`transition_altitude_ft` is the one set in EuroScope; omitted when unknown.
When either changes, the bridge sends a new `hello` followed by everything it
knows and `synced`, exactly as for a new connection.

```json
{"type":"target","callsign":"ACA123","lat":45.470556,"lon":-73.740833,"altitude_ft":35012,
 "flight_level_ft":34870,"ground_speed_kt":447,"track_deg":271.5,"vertical_speed_fpm":-1200,"squawk":"2301","mode_c":true,
 "radar_flags":3,"ident":false,"correlated":true}
```

A position report. Sent on every position update, even when nothing changed,
so the display can tell a parked aircraft from one that has gone. The display
drops a target that has not reported for 60 seconds, and so does the bridge.
`mode_c` is false when no altitude is being reported. `altitude_ft` is
corrected for local pressure; `flight_level_ft` is the same height at standard
pressure, and is what a display shows above the transition altitude.
`radar_flags` is EuroScope's set of radar returns: 1 primary, 2 Mode A/C,
4 Mode S, added together; omitted when unknown. `ident` is sent only while
the pilot is identing. `correlated` says whether EuroScope has matched the
target to a flight plan.

```json
{"type":"flight_plan","callsign":"ACA123","aircraft_type":"B38M","wake":"M","rules":"I",
 "origin":"CYUL","destination":"CYYZ","route":"...","cruise_altitude_ft":36000,
 "cleared_altitude_ft":24000,"assigned_squawk":"2301","scratchpad":"",
 "tracking_controller":"MTL_CTR","handoff_target":"TOR_CTR","state":"assumed",
 "tracking_id":"MT","handoff_target_id":"TC","next_controller":"TOR_CTR","capabilities":"L",
 "comm_type":"v","remarks":"...","assigned_speed_kt":250,"assigned_mach":78,"assigned_rate_fpm":1500,
 "sector_entry_minutes":0,"sector_exit_minutes":12,"distance_to_destination_nm":271.5}
```

Flight plan and controller-assigned data. Sent when anything in it changes.
Empty strings are omitted. `cleared_altitude_ft` is 0 when nothing is
assigned, 1 for a cleared ILS approach and 2 for a cleared visual approach. `state` is one of `non_concerned`, `notified`, `coordinated`,
`transfer_to_me`, `assumed`, `transfer_from_me`, `redundant`, from the point
of view of the logged-in position.

`tracking_id` and `handoff_target_id` are position IDs (e.g. `MT`);
`next_controller` is the callsign of the coordinated next controller.
`capabilities` is the flight plan's equipment letter. `comm_type` is `v`, `r`
or `t`, the controller-assigned one if set. `assigned_speed_kt` and
`assigned_mach` (Mach x 100) and `assigned_rate_fpm` are omitted when none
is assigned.
`sector_entry_minutes` and `sector_exit_minutes` are the times until the
aircraft enters and leaves the logged-in position's sectors (entry 0 when
already inside), omitted when it never enters them.
`distance_to_destination_nm` is omitted when unknown.
`sid`, `star`, `departure_runway` and `arrival_runway` are the assigned
ones. `ground_state` is EuroScope's (`STUP`, `PUSH`, `TAXI`, `DEPA`, ...),
`cleared` the clearance-received flag, `assigned_heading` in degrees,
`direct_to` the point cleared direct to. `entry` and `exit` describe sector
entry and exit coordination: `point`, `altitude_ft`, and `point_state` /
`altitude_state` (1 none, 2 requested by me, 3 requested by another
controller, 4 accepted, 5 refused, 6 manually accepted).
`aircraft_info` is the aircraft field as filed (`M/B38M/L`), with
`alternate`, `true_airspeed_kt`, `departure_estimated` and
`departure_actual` (`HHMM`), and `enroute_hours` / `enroute_minutes` /
`fuel_hours` / `fuel_minutes` as filed. `route_points` is the route as
EuroScope compiled it: each point's `name`, the `airway` from the previous
point (empty for direct), `airway_class` (0 valid, 1 wrong direction, 2 not
connected, 3 direct without data), `eta` (`HHMM` UTC, omitted for points
passed) and `lat` / `lon` when known. `route_calculated_index` is the point
where the leg the aircraft is flying starts, and `route_assigned_index` the
point it was cleared direct to; both are omitted when unknown or none.
`predicted` (`lat`, `lon`, `altitude_ft`, `ground_speed_kt`,
`heading_deg`) is EuroScope's estimate of where a simulated flight plan with
no radar target is. `strip_annotations` lists annotations 0 to 8 without the trailing empty
ones. Empty values are omitted.

```json
{"type":"controller","callsign":"MTL_CTR","position_id":"MT","frequency_mhz":132.350,
 "facility":6,"name":"...","ongoing":true}
```

An online controller. `facility`: 1 FSS, 2 DEL, 3 GND, 4 TWR, 5 APP/DEP,
6 CTR, 0 unknown. `ongoing` is set when the controller can answer
coordination requests.

```json
{"type":"remove","kind":"aircraft","callsign":"ACA123"}
{"type":"remove","kind":"target","callsign":"ACA123"}
{"type":"remove","kind":"controller","callsign":"MTL_CTR"}
```

`aircraft` removes both the target and the flight plan of that callsign.
`target` removes only the position, for an aircraft that stopped reporting.

```json
{"type":"active_airports","departure":["CYUL"],"arrival":["CYUL","CYOW"],
 "runways":[{"airport":"CYUL","runway":"24L","departure":true,"arrival":false}]}
```

Airports and runways active for departure and arrival in EuroScope. Sent
on connection and whenever they change.

```json
{"type":"asel","callsign":"ACA123"}
```

The aircraft selected in EuroScope. `callsign` is omitted when none is.

```json
{"type":"result","id":4,"ok":false,"message":"not tracked by you"}
```

The outcome of a command. `message` says why it failed; it may be omitted.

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
