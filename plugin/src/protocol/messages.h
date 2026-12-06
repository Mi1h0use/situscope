// Wire messages of the Situscope bridge protocol.
//
// This file and messages.cpp have no EuroScope or Windows dependency so that
// they can be built and tested anywhere. The authoritative description of the
// format is docs/protocol.md; the Rust side lives in crates/situ-proto.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

namespace situ {

constexpr int kProtocolVersion = 1;
constexpr unsigned short kDefaultPort = 47810;

struct Target {
    std::string callsign;
    double lat = 0.0;
    double lon = 0.0;
    int altitudeFt = 0;     // corrected for local pressure
    int flightLevelFt = 0;  // at standard pressure
    int groundSpeedKt = 0;
    double trackDeg = 0.0;
    int verticalSpeedFpm = 0;
    std::string squawk;
    bool modeC = true;
    int radarFlags = -1;  // RADAR_POSITION_* bits; -1 unknown
    bool ident = false;
    bool correlated = true;
};

struct FlightPlan {
    std::string callsign;
    std::string aircraftType;
    std::string wake;
    std::string rules;
    std::string origin;
    std::string destination;
    std::string route;
    int cruiseAltitudeFt = 0;
    int clearedAltitudeFt = 0;
    std::string assignedSquawk;
    std::string scratchpad;
    std::string trackingController;
    std::string handoffTarget;
    // One of: non_concerned, notified, coordinated, transfer_to_me, assumed,
    // transfer_from_me, redundant.
    std::string state = "non_concerned";
    std::string trackingId;       // position IDs
    std::string handoffTargetId;
    std::string nextController;   // callsign
    std::string capabilities;     // one letter
    std::string commType;         // v, r or t
    std::string remarks;
    int assignedSpeedKt = 0;
    int assignedMach = 0;         // x100
    int assignedRateFpm = 0;      // climb or descent, unsigned
    int sectorEntryMinutes = -1;
    int sectorExitMinutes = -1;
    double distanceToDestinationNm = -1.0;
    // EuroScope's own estimate of where the flight is, sent only for a
    // simulated flight plan with no radar target.
    struct Predicted {
        bool valid = false;
        double lat = 0.0;
        double lon = 0.0;
        int altitudeFt = 0;
        int groundSpeedKt = 0;
        int headingDeg = 0;
    } predicted;
    std::string sid;
    std::string star;
    std::string departureRunway;
    std::string arrivalRunway;
    std::string groundState;
    bool cleared = false;
    int assignedHeading = 0;
    std::string directTo;
    std::string aircraftInfo;
    std::string alternate;
    int trueAirspeedKt = 0;
    std::string departureEstimated;
    std::string departureActual;
    std::string enrouteHours;
    std::string enrouteMinutes;
    std::string fuelHours;
    std::string fuelMinutes;
    struct RoutePoint {
        std::string name;
        std::string airway;
        int airwayClass = 0;
        std::string eta;  // HHMM UTC, empty when passed or unknown
        bool hasPosition = false;
        double lat = 0.0;
        double lon = 0.0;
    };
    std::vector<RoutePoint> routePoints;
    int routeCalculatedIndex = -1;  // start of the leg the aircraft is on
    int routeAssignedIndex = -1;    // the direct-to point
    std::vector<std::string> stripAnnotations;  // 0-8, trailing empty ones dropped
    struct Coordination {
        std::string point;
        int altitudeFt = 0;
        int pointState = 0;
        int altitudeState = 0;
    };
    Coordination entry;
    Coordination exit;
};

struct ActiveRunway {
    std::string airport;
    std::string runway;
    bool departure = false;
    bool arrival = false;
};

struct ActiveAirports {
    std::vector<std::string> departure;
    std::vector<std::string> arrival;
    std::vector<ActiveRunway> runways;
};

struct Controller {
    std::string callsign;
    std::string positionId;
    double frequencyMhz = 0.0;
    int facility = 0;
    std::string name;
    bool ongoing = false;  // can answer ongoing coordination
};

// Each function returns one JSON object without a trailing newline.
// Input strings are taken as Windows-1252 / Latin-1, which is what EuroScope
// hands out, and are emitted as valid UTF-8 JSON.
// `commands` adds the "commands" capability.
std::string helloLine(const std::string& source, const std::string& version,
                      const std::string& callsign, int transitionAltitudeFt = 0,
                      bool commands = false);
std::string toLine(const Target& target);
std::string toLine(const FlightPlan& flightPlan);
std::string toLine(const Controller& controller);
std::string toLine(const ActiveAirports& airports);
std::string removeAircraftLine(const std::string& callsign);
std::string removeTargetLine(const std::string& callsign);
std::string removeControllerLine(const std::string& callsign);
std::string syncedLine();
std::string errorLine(const std::string& message);
// `callsign` empty: nothing selected.
std::string aselLine(const std::string& callsign);
std::string resultLine(std::uint64_t id, bool ok, const std::string& message);

struct ClientHello {
    int protocol = 0;
    std::string client;
    std::string token;
};

// Parses the first line a display sends. Returns false unless the line is a
// JSON object with "type":"hello". Unknown fields are ignored.
bool parseClientHello(const std::string& line, ClientHello& out);

// A command from a display. Strings are converted to Latin-1 for EuroScope;
// characters it cannot hold become '?'.
struct Command {
    enum class Kind {
        Select,
        Track,
        Release,
        HandoffInitiate,
        HandoffAccept,
        HandoffRefuse,
        SetClearedAltitude,
        SetScratchpad,
        Uncorrelate,
        SetCommType,
        SetGroundState,
        SetCleared,
        SetSquawk,
        SetFinalAltitude,
        SetAssignedSpeed,
        SetAssignedMach,
        SetAssignedHeading,
        SetAssignedRate,
        SetDirectTo,
        Correlate,
        Coordinate,
        AcceptCoordination,
        RefuseCoordination,
        SetStripAnnotation,
        PushStrip,
        RunPluginFunction,
        AmendFlightPlan,
    };
    Kind kind = Kind::Select;
    std::uint64_t id = 0;
    std::string callsign;
    std::string to;       // HandoffInitiate, PushStrip; RunPluginFunction: the
                          // plug-in, empty for EuroScope; Correlate: the radar target
                          // callsign, empty for the flight plan's own
    int altitudeFt = 0;   // SetClearedAltitude; Coordinate (0 for the point only)
    std::string text;     // SetScratchpad; SetCommType: v, r or t;
                          // SetGroundState; SetSquawk; SetDirectTo, Coordinate: point
                          // name, empty to clear
    bool cleared = false; // SetCleared
    int value = 0;        // SetStripAnnotation: index 0-8; RunPluginFunction: id;
                          // SetAssignedSpeed (kt), SetAssignedMach (x100),
                          // SetAssignedHeading (degrees); 0 clears
    // AmendFlightPlan: only the fields present in the command are changed.
    struct Amendment {
        bool hasRules = false, hasAircraftInfo = false, hasOrigin = false,
             hasDestination = false, hasAlternate = false, hasTas = false,
             hasAltitude = false, hasDepartureEstimated = false,
             hasDepartureActual = false, hasEnrouteHours = false,
             hasEnrouteMinutes = false, hasFuelHours = false, hasFuelMinutes = false,
             hasRoute = false, hasRemarks = false;
        std::string rules, aircraftInfo, origin, destination, alternate;
        int trueAirspeedKt = 0;
        int altitudeFt = 0;
        std::string departureEstimated, departureActual;
        std::string enrouteHours, enrouteMinutes, fuelHours, fuelMinutes;
        std::string route, remarks;
    } amendment;
};

enum class ParseResult {
    Command,  // `out` is ready to run
    Ignore,   // not a command (a repeated hello, or no id to answer)
    Invalid,  // answer `out.id` with `error`
};

// Parses a line a display sends after its hello.
ParseResult parseCommand(const std::string& line, Command& out, std::string& error);

}  // namespace situ
