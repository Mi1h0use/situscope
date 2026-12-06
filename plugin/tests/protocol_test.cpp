// Unit tests for the parts of the protocol code that read input.
#include <cstdio>
#include <string>

#include "../src/protocol/messages.h"

static int failures = 0;

#define CHECK(cond)                                                    \
    do {                                                               \
        if (!(cond)) {                                                 \
            std::printf("FAILED %s:%d: %s\n", __FILE__, __LINE__, #cond); \
            ++failures;                                                \
        }                                                              \
    } while (0)

int main() {
    situ::ClientHello hello;

    CHECK(situ::parseClientHello(R"({"type":"hello","protocol":1,"client":"situscope/0.1.0"})", hello));
    CHECK(hello.protocol == 1);
    CHECK(hello.client == "situscope/0.1.0");
    CHECK(hello.token.empty());

    CHECK(situ::parseClientHello(
        " { \"token\" : \"s3cr\\\"et\\u00e9\" , \"future\" : null, \"x\": true, \"protocol\" : 7 , \"type\":\"hello\" } \r",
        hello));
    CHECK(hello.protocol == 7);
    CHECK(hello.token == "s3cr\"et\xC3\xA9");

    // Not a hello, malformed, nested or truncated input is refused.
    CHECK(!situ::parseClientHello(R"({"type":"target","protocol":1})", hello));
    CHECK(!situ::parseClientHello(R"({"protocol":1})", hello));
    CHECK(!situ::parseClientHello("", hello));
    CHECK(!situ::parseClientHello("hello", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello","protocol":1)", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello","a":{"b":1}})", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello","a":[1]})", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello"} trailing)", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello","token":"unterminated)", hello));
    CHECK(!situ::parseClientHello(R"({"type":"hello","token":"bad\u12"})", hello));

    // Commands.
    situ::Command cmd;
    std::string error;
    using situ::ParseResult;
    using Kind = situ::Command::Kind;
    CHECK(situ::parseCommand(R"({"type":"select","id":12,"callsign":"ACA123"})", cmd, error) ==
          ParseResult::Command);
    CHECK(cmd.kind == Kind::Select && cmd.id == 12 && cmd.callsign == "ACA123");
    CHECK(situ::parseCommand(
              R"({"type":"handoff","id":3,"callsign":"ACA123","action":"initiate","to":"TOR_CTR"})",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::HandoffInitiate && cmd.to == "TOR_CTR");
    CHECK(situ::parseCommand(R"({"type":"handoff","id":4,"callsign":"A","action":"refuse"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::HandoffRefuse);
    CHECK(situ::parseCommand(
              R"({"type":"set_cleared_altitude","id":5,"callsign":"A","altitude_ft":24000})", cmd,
              error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetClearedAltitude && cmd.altitudeFt == 24000);
    // UTF-8 becomes Latin-1; what Latin-1 cannot hold becomes '?'.
    CHECK(situ::parseCommand(
              "{\"type\":\"set_scratchpad\",\"id\":6,\"callsign\":\"A\",\"text\":\"\xC3\xA9t\xE2\x82\xAC\"}",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetScratchpad && cmd.text == "\xE9t?");

    CHECK(situ::parseCommand(R"({"type":"set_comm_type","id":12,"callsign":"A","comm":"r"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetCommType && cmd.text == "r");
    CHECK(situ::parseCommand(R"({"type":"set_comm_type","id":13,"callsign":"A","comm":"x"})", cmd,
                             error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"set_ground_state","id":15,"callsign":"A","state":"PUSH"})",
                             cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetGroundState && cmd.text == "PUSH");
    CHECK(situ::parseCommand(R"({"type":"set_ground_state","id":16,"callsign":"A","state":"X"})",
                             cmd, error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"set_cleared","id":17,"callsign":"A","cleared":true})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetCleared && cmd.cleared);
    CHECK(situ::parseCommand(R"({"type":"set_squawk","id":18,"callsign":"A","squawk":"2381"})", cmd,
                             error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"set_squawk","id":19,"callsign":"A","squawk":"2371"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetSquawk && cmd.text == "2371");
    CHECK(situ::parseCommand(
              R"({"type":"set_final_altitude","id":20,"callsign":"A","altitude_ft":35000})", cmd,
              error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetFinalAltitude && cmd.altitudeFt == 35000);
    CHECK(situ::parseCommand(
              R"({"type":"set_assigned_speed","id":23,"callsign":"A","speed_kt":250})", cmd,
              error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetAssignedSpeed && cmd.value == 250);
    CHECK(situ::parseCommand(R"({"type":"set_assigned_mach","id":24,"callsign":"A","mach":78})",
                             cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetAssignedMach && cmd.value == 78);
    CHECK(situ::parseCommand(
              R"({"type":"set_assigned_heading","id":25,"callsign":"A","heading":0})", cmd,
              error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetAssignedHeading && cmd.value == 0);
    CHECK(situ::parseCommand(
              R"({"type":"set_assigned_heading","id":26,"callsign":"A","heading":361})", cmd,
              error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"set_direct_to","id":27,"callsign":"A","point":"KANUR"})",
                             cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetDirectTo && cmd.text == "KANUR");
    CHECK(situ::parseCommand(
              R"({"type":"set_assigned_rate","id":38,"callsign":"A","rate_fpm":1500})", cmd,
              error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetAssignedRate && cmd.value == 1500);
    CHECK(situ::parseCommand(R"({"type":"correlate","id":29,"callsign":"A","target":"B"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::Correlate && cmd.to == "B");
    CHECK(situ::parseCommand(R"({"type":"correlate","id":30,"callsign":"A"})", cmd, error) ==
          ParseResult::Command);
    CHECK(cmd.kind == Kind::Correlate && cmd.to.empty());
    CHECK(situ::parseCommand(
              R"({"type":"coordinate","id":31,"callsign":"A","to":"TOR_CTR","point":"KANUR","altitude_ft":24000})",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::Coordinate && cmd.to == "TOR_CTR" && cmd.text == "KANUR" &&
          cmd.altitudeFt == 24000);
    CHECK(situ::parseCommand(R"({"type":"coordinate","id":32,"callsign":"A","to":"TOR_CTR"})", cmd,
                             error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"accept_coordination","id":33,"callsign":"A"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::AcceptCoordination);
    CHECK(situ::parseCommand(R"({"type":"refuse_coordination","id":34,"callsign":"A"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::RefuseCoordination);
    CHECK(situ::parseCommand(
              R"({"type":"set_strip_annotation","id":35,"callsign":"A","index":0,"text":"PO TFC"})",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::SetStripAnnotation && cmd.value == 0 && cmd.text == "PO TFC");
    CHECK(situ::parseCommand(
              R"({"type":"set_strip_annotation","id":36,"callsign":"A","index":9,"text":""})", cmd,
              error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"push_strip","id":37,"callsign":"A","to":"TOR_CTR"})", cmd,
                             error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::PushStrip && cmd.to == "TOR_CTR");
    CHECK(situ::parseCommand(
              R"({"type":"run_plugin_function","id":39,"callsign":"A","plugin":"CCAMS","function":871})",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::RunPluginFunction && cmd.to == "CCAMS" && cmd.value == 871);
    CHECK(situ::parseCommand(R"({"type":"run_plugin_function","id":40,"callsign":"A"})", cmd,
                             error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"set_direct_to","id":28,"callsign":"A"})", cmd, error) ==
          ParseResult::Invalid);
    CHECK(situ::parseCommand(
              R"({"type":"amend_flight_plan","id":21,"callsign":"A","route":"KANUR T781","altitude_ft":33000,"rules":"V"})",
              cmd, error) == ParseResult::Command);
    CHECK(cmd.kind == Kind::AmendFlightPlan && cmd.amendment.hasRoute &&
          cmd.amendment.route == "KANUR T781" && cmd.amendment.altitudeFt == 33000 &&
          cmd.amendment.rules == "V" && !cmd.amendment.hasOrigin);
    CHECK(situ::parseCommand(R"({"type":"amend_flight_plan","id":22,"callsign":"A","rules":"X"})",
                             cmd, error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"uncorrelate","id":14,"callsign":"A"})", cmd, error) ==
          ParseResult::Command);
    CHECK(cmd.kind == Kind::Uncorrelate);

    // Without an id there is nobody to answer; a repeated hello is ignored.
    CHECK(situ::parseCommand(R"({"type":"track","callsign":"A"})", cmd, error) == ParseResult::Ignore);
    CHECK(situ::parseCommand(R"({"type":"track","id":-1,"callsign":"A"})", cmd, error) ==
          ParseResult::Ignore);
    CHECK(situ::parseCommand(R"({"type":"hello","id":1,"protocol":1})", cmd, error) ==
          ParseResult::Ignore);
    CHECK(situ::parseCommand("garbage", cmd, error) == ParseResult::Ignore);

    // With an id, a bad command is answered.
    CHECK(situ::parseCommand(R"({"type":"warp","id":7,"callsign":"A"})", cmd, error) ==
          ParseResult::Invalid);
    CHECK(cmd.id == 7 && !error.empty());
    CHECK(situ::parseCommand(R"({"type":"track","id":8})", cmd, error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(R"({"type":"handoff","id":9,"callsign":"A","action":"steal"})", cmd,
                             error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(
              R"({"type":"set_cleared_altitude","id":10,"callsign":"A","altitude_ft":"high"})", cmd,
              error) == ParseResult::Invalid);
    CHECK(situ::parseCommand(
              R"({"type":"set_cleared_altitude","id":11,"callsign":"A","altitude_ft":1.5})", cmd,
              error) == ParseResult::Invalid);

    // Output is always a single line, whatever the input contains.
    situ::FlightPlan plan;
    plan.callsign = "A\nB";
    plan.route = std::string("x\0y", 3);
    const std::string line = situ::toLine(plan);
    CHECK(line.find('\n') == std::string::npos);
    CHECK(line.find('\0') == std::string::npos);
    CHECK(line.find("A\\nB") != std::string::npos);

    if (failures == 0) std::printf("protocol_test: ok\n");
    return failures == 0 ? 0 : 1;
}
