// One of each message, with awkward values, shared by the test programs.
#pragma once

#include <string>
#include <vector>

#include "../src/protocol/messages.h"

namespace situ {

struct Sample {
    std::string key;
    std::string line;
};

inline std::vector<Sample> sampleMessages() {
    Target target;
    target.callsign = "ACA123";
    target.lat = 45.470556;
    target.lon = -73.740833;
    target.altitudeFt = 35012;
    target.flightLevelFt = 34870;
    target.groundSpeedKt = 447;
    target.trackDeg = 271.46;
    target.verticalSpeedFpm = -1200;
    target.squawk = "2301";
    target.radarFlags = 7;
    target.ident = true;

    Target primaryOnly;
    primaryOnly.callsign = "CFABC";
    primaryOnly.lat = -0.5;
    primaryOnly.lon = 179.999999;
    primaryOnly.modeC = false;
    primaryOnly.radarFlags = 1;
    primaryOnly.correlated = false;

    FlightPlan plan;
    plan.callsign = "ACA123";
    plan.aircraftType = "B38M";
    plan.wake = "M";
    plan.rules = "I";
    plan.origin = "CYUL";
    plan.destination = "CYYZ";
    plan.route = "KANUR T781 \"QUOTED\" back\\slash";
    plan.cruiseAltitudeFt = 36000;
    plan.clearedAltitudeFt = 24000;
    plan.assignedSquawk = "2301";
    plan.scratchpad = "RWY 24R\tILS";
    plan.trackingController = "MTL_CTR";
    plan.handoffTarget = "TOR_CTR";
    plan.state = "transfer_from_me";
    plan.trackingId = "MT";
    plan.handoffTargetId = "TC";
    plan.nextController = "TOR_CTR";
    plan.capabilities = "L";
    plan.commType = "r";
    plan.remarks = "PBN/A1B1 STS/MEDEVAC";
    plan.assignedSpeedKt = 250;
    plan.assignedMach = 78;
    plan.sectorEntryMinutes = 0;
    plan.sectorExitMinutes = 2;
    plan.distanceToDestinationNm = 271.46;
    plan.sid = "CYUL5";
    plan.departureRunway = "24L";
    plan.groundState = "TAXI";
    plan.cleared = true;
    plan.assignedHeading = 240;
    plan.directTo = "KANUR";
    plan.exit.point = "KANUR";
    plan.exit.altitudeFt = 24000;
    plan.exit.pointState = 4;
    plan.exit.altitudeState = 2;
    plan.aircraftInfo = "M/B38M/L";
    plan.alternate = "CYOW";
    plan.trueAirspeedKt = 450;
    plan.departureEstimated = "2330";
    plan.departureActual = "2335";
    plan.enrouteHours = "1";
    plan.enrouteMinutes = "05";
    plan.fuelHours = "3";
    plan.fuelMinutes = "10";
    plan.routePoints = {{"CYUL", "", 0, ""}, {"KANUR", "T781", 0, "2350"}, {"CYYZ", "", 3, "0040"}};
    plan.routePoints[1].hasPosition = true;
    plan.routePoints[1].lat = 45.123456;
    plan.routePoints[1].lon = -75.5;
    plan.routeCalculatedIndex = 0;
    plan.routeAssignedIndex = 1;
    plan.stripAnnotations = {"PO TFC", "", "R"};
    plan.assignedRateFpm = 1500;
    plan.predicted = {true, 45.5, -73.25, 12000, 280, 245};

    FlightPlan minimal;
    minimal.callsign = "CFABC";
    minimal.clearedAltitudeFt = 1;  // cleared ILS approach

    Controller controller;
    controller.callsign = "MTL_CTR";
    controller.positionId = "MT";
    controller.frequencyMhz = 132.35;
    controller.facility = 6;
    controller.ongoing = true;
    // Latin-1 bytes, as EuroScope would hand them over.
    controller.name = "Ren\xE9 L\xE9vesque";

    return {
        {"", helloLine("euroscope-bridge", "0.1.0", "MTL_CTR", 18000, true)},
        {"c:MTL_CTR", toLine(controller)},
        {"a:ACA123:f", toLine(plan)},
        {"a:ACA123:t", toLine(target)},
        {"a:CFABC:f", toLine(minimal)},
        {"a:CFABC:t", toLine(primaryOnly)},
        {"", removeTargetLine("ACA123")},
        {"", removeAircraftLine("CFABC")},
        {"", removeControllerLine("MTL_CTR")},
        {"asel", aselLine("ACA123")},
        {"", aselLine("")},
        {"", resultLine(18446744073709551615ull, false, "tracked by TOR_CTR")},
        {"", resultLine(2, true, "")},
        {"", errorLine("invalid token")},
        {"airports", toLine(ActiveAirports{{"CYUL"}, {"CYUL", "CYOW"}, {{"CYUL", "24L", true, false}}})},
        {"", syncedLine()},
    };
}

}  // namespace situ
