#include "bridge_plugin.h"

#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>

#include "protocol/messages.h"

#ifndef SITU_BRIDGE_VERSION
#define SITU_BRIDGE_VERSION "0.0.0"
#endif

namespace situ {
namespace {

using namespace EuroScopePlugIn;

const char* const kPluginName = "Situscope Bridge";
const char* const kSettingPort = "SituscopePort";
const char* const kSettingBind = "SituscopeBind";
const char* const kSettingToken = "SituscopeToken";
const char* const kSettingReadOnly = "SituscopeReadOnly";
const char* const kAselKey = "asel";

// A target that has not reported for this long is taken off the display.
const std::chrono::seconds kTargetTimeout{60};

std::string text(const char* s) { return s ? std::string(s) : std::string(); }

// EuroScope keeps ground states and the clearance flag as scratch pad codes:
// setting the pad to one changes the state. The pad text is put back after.
bool setScratchCode(CFlightPlan& fp, const char* code) {
    CFlightPlanControllerAssignedData assigned = fp.GetControllerAssignedData();
    const std::string previous = text(assigned.GetScratchPadString());
    if (!assigned.SetScratchPadString(code)) return false;
    if (previous != code) assigned.SetScratchPadString(previous.c_str());
    return true;
}

// Current UTC time plus `minutes`, as HHMM.
std::string etaIn(int minutes) {
    using namespace std::chrono;
    long now = static_cast<long>(
        duration_cast<std::chrono::minutes>(system_clock::now().time_since_epoch()).count());
    long t = (now + minutes) % (24 * 60);
    char buf[8];
    std::snprintf(buf, sizeof buf, "%02ld%02ld", t / 60, t % 60);
    return buf;
}

const char* stateName(int state) {
    switch (state) {
        case FLIGHT_PLAN_STATE_NOTIFIED: return "notified";
        case FLIGHT_PLAN_STATE_COORDINATED: return "coordinated";
        case FLIGHT_PLAN_STATE_TRANSFER_TO_ME_INITIATED: return "transfer_to_me";
        case FLIGHT_PLAN_STATE_TRANSFER_FROM_ME_INITIATED: return "transfer_from_me";
        case FLIGHT_PLAN_STATE_ASSUMED: return "assumed";
        case FLIGHT_PLAN_STATE_REDUNDANT: return "redundant";
        default: return "non_concerned";
    }
}

std::string targetKey(const std::string& callsign) { return "a:" + callsign + ":t"; }
std::string planKey(const std::string& callsign) { return "a:" + callsign + ":f"; }
std::string aircraftPrefix(const std::string& callsign) { return "a:" + callsign + ":"; }
std::string controllerKey(const std::string& callsign) { return "c:" + callsign; }

}  // namespace

// Nothing thrown in here may ever reach EuroScope: an escaped exception
// would take the whole controller client down with it.
#define SITU_GUARD_BEGIN try {
#define SITU_GUARD_END \
    }                  \
    catch (...) {      \
    }

BridgePlugin::BridgePlugin()
    : CPlugIn(COMPATIBILITY_CODE, kPluginName, SITU_BRIDGE_VERSION, "Situscope contributors",
              "github.com/Mi1h0use/situscope") {
    SITU_GUARD_BEGIN
    startServer();
    SITU_GUARD_END
}

BridgePlugin::~BridgePlugin() {
    SITU_GUARD_BEGIN
    server_.stop();
    SITU_GUARD_END
}

std::string BridgePlugin::setting(const char* key, const std::string& fallback) {
    const char* value = GetDataFromSettings(key);
    return (value && *value) ? std::string(value) : fallback;
}

void BridgePlugin::say(const std::string& message) {
    DisplayUserMessage("Situscope", "Bridge", message.c_str(), true, true, false, false, false);
}

void BridgePlugin::startServer() {
    Server::Config config;
    bindAddress_ = setting(kSettingBind, "127.0.0.1");
    config.bindAddress = bindAddress_;
    int port = std::atoi(setting(kSettingPort, std::to_string(kDefaultPort)).c_str());
    config.port = (port > 0 && port < 65536) ? static_cast<unsigned short>(port) : kDefaultPort;
    config.token = setting(kSettingToken, "");
    readOnly_ = setting(kSettingReadOnly, "0") == "1";
    config.acceptCommands = !readOnly_;
    config.helloLine = currentHello();

    // Anything but loopback exposes traffic data to the network, so it is
    // only allowed together with a token.
    if (config.bindAddress != "127.0.0.1" && config.token.empty()) {
        say("Refusing to listen on " + config.bindAddress +
            " without a token. Set one with: .situ token <secret>");
        listening_ = false;
        return;
    }

    std::string error;
    listening_ = server_.start(config, error);
    if (listening_) {
        say("Listening on " + config.bindAddress + ":" + std::to_string(server_.port()) +
            (readOnly_ ? ", read-only" : ""));
        // Position updates only arrive as aircraft report, so pick up the
        // targets EuroScope already has.
        targetSeen_.clear();
        for (CRadarTarget rt = RadarTargetSelectFirst(); rt.IsValid();
             rt = RadarTargetSelectNext(rt)) {
            publishTarget(rt);
        }
        publishAirports();
        sweep();
    } else {
        say("Not running: " + error);
    }
}

std::string BridgePlugin::currentHello() {
    return helloLine("euroscope-bridge", SITU_BRIDGE_VERSION, myCallsign_, transitionAltitude_,
                     !readOnly_);
}

// Airports and runways active in EuroScope, from the sector file.
void BridgePlugin::publishAirports() {
    ActiveAirports a;
    SelectActiveSectorfile();
    for (CSectorElement e = SectorFileElementSelectFirst(SECTOR_ELEMENT_AIRPORT); e.IsValid();
         e = SectorFileElementSelectNext(e, SECTOR_ELEMENT_AIRPORT)) {
        std::string name = text(e.GetName());
        if (name.empty()) continue;
        if (e.IsElementActive(true)) a.departure.push_back(name);
        if (e.IsElementActive(false)) a.arrival.push_back(name);
    }
    for (CSectorElement e = SectorFileElementSelectFirst(SECTOR_ELEMENT_RUNWAY); e.IsValid();
         e = SectorFileElementSelectNext(e, SECTOR_ELEMENT_RUNWAY)) {
        for (int end = 0; end < 2; ++end) {
            ActiveRunway r;
            r.airport = text(e.GetAirportName());
            r.runway = text(e.GetRunwayName(end));
            r.departure = e.IsElementActive(true, end);
            r.arrival = e.IsElementActive(false, end);
            if (!r.runway.empty() && (r.departure || r.arrival)) a.runways.push_back(r);
        }
    }
    server_.publish("airports", toLine(a), true);
}

void BridgePlugin::OnAirportRunwayActivityChanged() {
    SITU_GUARD_BEGIN
    if (listening_) publishAirports();
    SITU_GUARD_END
}

void BridgePlugin::publishAsel() {
    CFlightPlan asel = FlightPlanSelectASEL();
    server_.publish(kAselKey, aselLine(asel.IsValid() ? text(asel.GetCallsign()) : ""), true);
}

// Runs on EuroScope's thread, which is the only one allowed to call the SDK.
void BridgePlugin::runCommands() {
    for (const Server::Inbound& in : server_.takeCommands()) {
        std::string error;
        try {
            error = execute(in.command);
        } catch (...) {
            error = "failed inside EuroScope";
        }
        // Publish what changed first, so the display sees it before the result.
        CFlightPlan fp = FlightPlanSelect(in.command.callsign.c_str());
        if (fp.IsValid()) publishFlightPlan(fp);
        publishAsel();
        server_.reply(in.client, resultLine(in.command.id, error.empty(), error));
    }
}

void HelperScreen::OnAsrContentToBeClosed() {
    owner_.screenClosed(this);
    delete this;
}

CRadarScreen* BridgePlugin::OnRadarScreenCreated(const char*, bool, bool, bool, bool) {
    screens_.push_back(new HelperScreen(*this));
    return screens_.back();
}

void BridgePlugin::screenClosed(HelperScreen* screen) {
    for (auto it = screens_.begin(); it != screens_.end(); ++it) {
        if (*it == screen) {
            screens_.erase(it);
            return;
        }
    }
}

// Returns why the command failed, or nothing.
std::string BridgePlugin::execute(const Command& cmd) {
    CFlightPlan fp = FlightPlanSelect(cmd.callsign.c_str());
    if (!fp.IsValid()) return cmd.callsign + " not found";
    const bool mine = fp.GetTrackingControllerIsMe();
    const std::string tracker = text(fp.GetTrackingControllerCallsign());
    const bool offeredToMe = fp.GetState() == FLIGHT_PLAN_STATE_TRANSFER_TO_ME_INITIATED;

    using Kind = Command::Kind;
    switch (cmd.kind) {
        case Kind::Select:
            SetASELAircraft(fp);
            return "";
        case Kind::Track:
            // On my own aircraft this recalls a pending handoff.
            if (mine) return fp.StartTracking() ? "" : "EuroScope refused to recall the handoff";
            if (!tracker.empty()) return "tracked by " + tracker;
            return fp.StartTracking() ? "" : "EuroScope refused to assume it";
        case Kind::Release:
            if (!mine) return "not tracked by you";
            return fp.EndTracking() ? "" : "EuroScope refused to release it";
        case Kind::HandoffInitiate:
            if (!mine) return "not tracked by you";
            if (cmd.to.empty()) return "no controller given";
            return fp.InitiateHandoff(cmd.to.c_str()) ? "" : "cannot hand off to " + cmd.to;
        case Kind::HandoffAccept:
            if (!offeredToMe) return "no handoff offered to you";
            fp.AcceptHandoff();
            return "";
        case Kind::HandoffRefuse:
            if (!offeredToMe) return "no handoff offered to you";
            fp.RefuseHandoff();
            return "";
        case Kind::SetClearedAltitude:
            if (cmd.altitudeFt < 0) return "invalid altitude";
            return fp.GetControllerAssignedData().SetClearedAltitude(cmd.altitudeFt)
                       ? ""
                       : "EuroScope refused the altitude";
        case Kind::Uncorrelate:
            fp.Uncorrelate();
            return "";
        case Kind::SetCommType:
            return fp.GetControllerAssignedData().SetCommunicationType(cmd.text[0])
                       ? ""
                       : "EuroScope refused the comm type";
        case Kind::SetGroundState:
            return setScratchCode(fp, cmd.text.c_str()) ? "" : "EuroScope refused the ground state";
        case Kind::SetCleared:
            return setScratchCode(fp, cmd.cleared ? "CLEA" : "NOTC")
                       ? ""
                       : "EuroScope refused the clearance flag";
        case Kind::SetSquawk:
            return fp.GetControllerAssignedData().SetSquawk(cmd.text.c_str())
                       ? ""
                       : "EuroScope refused the squawk";
        case Kind::SetFinalAltitude:
            return fp.GetControllerAssignedData().SetFinalAltitude(cmd.altitudeFt)
                       ? ""
                       : "EuroScope refused the level";
        case Kind::SetAssignedSpeed:
            return fp.GetControllerAssignedData().SetAssignedSpeed(cmd.value)
                       ? ""
                       : "EuroScope refused the speed";
        case Kind::SetAssignedMach:
            // Sent in thousandths, the way EuroScope gives it back (see
            // publishFlightPlan).
            return fp.GetControllerAssignedData().SetAssignedMach(cmd.value * 10)
                       ? ""
                       : "EuroScope refused the Mach number";
        case Kind::SetAssignedRate:
            return fp.GetControllerAssignedData().SetAssignedRate(cmd.value)
                       ? ""
                       : "EuroScope refused the rate";
        case Kind::SetAssignedHeading:
            return fp.GetControllerAssignedData().SetAssignedHeading(cmd.value)
                       ? ""
                       : "EuroScope refused the heading";
        case Kind::Correlate: {
            const std::string& target = cmd.to.empty() ? cmd.callsign : cmd.to;
            CRadarTarget rt = RadarTargetSelect(target.c_str());
            if (!rt.IsValid()) return "no radar target " + target;
            return fp.CorrelateWithRadarTarget(rt) ? "" : "EuroScope refused to correlate";
        }
        case Kind::Coordinate:
            return fp.InitiateCoordination(cmd.to.c_str(), cmd.text.c_str(), cmd.altitudeFt)
                       ? ""
                       : "cannot coordinate with " + cmd.to;
        case Kind::SetStripAnnotation:
            return fp.GetControllerAssignedData().SetFlightStripAnnotation(cmd.value,
                                                                          cmd.text.c_str())
                       ? ""
                       : "EuroScope refused the annotation";
        case Kind::RunPluginFunction: {
            // Runs as if the tag were clicked; most functions act on the ASEL.
            // Whether it worked only shows later in the flight plan.
            if (screens_.empty()) return "no EuroScope display open";
            SetASELAircraft(fp);
            POINT pt{0, 0};
            RECT area{0, 0, 0, 0};
            screens_.back()->StartTagFunction(cmd.callsign.c_str(), nullptr, 0,
                                              cmd.callsign.c_str(),
                                              cmd.to.empty() ? nullptr : cmd.to.c_str(),
                                              cmd.value, pt, area);
            return "";
        }
        case Kind::PushStrip:
            fp.PushFlightStrip(cmd.to.c_str());
            return "";
        case Kind::AcceptCoordination:
            fp.AcceptCoordination();
            return "";
        case Kind::RefuseCoordination:
            fp.RefuseCoordination();
            return "";
        case Kind::SetDirectTo:
            return fp.GetControllerAssignedData().SetDirectToPointName(cmd.text.c_str())
                       ? ""
                       : "EuroScope refused the direct";
        case Kind::AmendFlightPlan: {
            if (!tracker.empty() && !mine) return "tracked by " + tracker;
            const Command::Amendment& a = cmd.amendment;
            CFlightPlanData data = fp.GetFlightPlanData();
            bool ok = true;
            if (a.hasRules) ok = data.SetPlanType(a.rules.c_str()) && ok;
            if (a.hasAircraftInfo) ok = data.SetAircraftInfo(a.aircraftInfo.c_str()) && ok;
            if (a.hasOrigin) ok = data.SetOrigin(a.origin.c_str()) && ok;
            if (a.hasDestination) ok = data.SetDestination(a.destination.c_str()) && ok;
            if (a.hasAlternate) ok = data.SetAlternate(a.alternate.c_str()) && ok;
            if (a.hasTas) ok = data.SetTrueAirspeed(a.trueAirspeedKt) && ok;
            if (a.hasAltitude) ok = data.SetFinalAltitude(a.altitudeFt) && ok;
            if (a.hasDepartureEstimated) {
                ok = data.SetEstimatedDepartureTime(a.departureEstimated.c_str()) && ok;
            }
            if (a.hasDepartureActual) {
                ok = data.SetActualDepartureTime(a.departureActual.c_str()) && ok;
            }
            if (a.hasEnrouteHours) ok = data.SetEnrouteHours(a.enrouteHours.c_str()) && ok;
            if (a.hasEnrouteMinutes) ok = data.SetEnrouteMinutes(a.enrouteMinutes.c_str()) && ok;
            if (a.hasFuelHours) ok = data.SetFuelHours(a.fuelHours.c_str()) && ok;
            if (a.hasFuelMinutes) ok = data.SetFuelMinutes(a.fuelMinutes.c_str()) && ok;
            if (a.hasRoute) ok = data.SetRoute(a.route.c_str()) && ok;
            if (a.hasRemarks) ok = data.SetRemarks(a.remarks.c_str()) && ok;
            if (!ok) return "EuroScope refused a field";
            return data.AmendFlightPlan() ? "" : "EuroScope refused the amendment";
        }
        case Kind::SetScratchpad:
            return fp.GetControllerAssignedData().SetScratchPadString(cmd.text.c_str())
                       ? ""
                       : "EuroScope refused the scratchpad";
    }
    return "unsupported command";
}

void BridgePlugin::publishTarget(CRadarTarget& rt) {
    if (!rt.IsValid()) return;
    CRadarTargetPositionData pos = rt.GetPosition();
    if (!pos.IsValid()) return;
    Target t;
    t.callsign = text(rt.GetCallsign());
    if (t.callsign.empty()) return;
    CPosition where = pos.GetPosition();
    t.lat = where.m_Latitude;
    t.lon = where.m_Longitude;
    // Despite its name this one is corrected for local pressure.
    t.altitudeFt = pos.GetPressureAltitude();
    t.flightLevelFt = pos.GetFlightLevel();
    t.groundSpeedKt = pos.GetReportedGS();
    t.trackDeg = rt.GetTrackHeading();
    t.verticalSpeedFpm = rt.GetVerticalSpeed();
    t.squawk = text(pos.GetSquawk());
    t.modeC = pos.GetTransponderC();
    t.radarFlags = pos.GetRadarFlags();
    t.ident = pos.GetTransponderI();
    t.correlated = rt.GetCorrelatedFlightPlan().IsValid();
    // Never deduplicated: a repeated report still proves the target is alive.
    server_.publish(targetKey(t.callsign), toLine(t), false);
    targetSeen_[t.callsign] = std::chrono::steady_clock::now();
}

void BridgePlugin::publishFlightPlan(CFlightPlan& fp) {
    if (!fp.IsValid()) return;
    FlightPlan f;
    f.callsign = text(fp.GetCallsign());
    if (f.callsign.empty()) return;

    CFlightPlanData data = fp.GetFlightPlanData();
    f.aircraftType = text(data.GetAircraftFPType());
    char wake = data.GetAircraftWtc();
    if (wake > ' ' && wake != '?') f.wake = std::string(1, wake);
    f.rules = text(data.GetPlanType());
    f.origin = text(data.GetOrigin());
    f.destination = text(data.GetDestination());
    f.route = text(data.GetRoute());
    f.cruiseAltitudeFt = data.GetFinalAltitude();
    f.aircraftInfo = text(data.GetAircraftInfo());
    f.alternate = text(data.GetAlternate());
    f.trueAirspeedKt = data.GetTrueAirspeed();
    f.departureEstimated = text(data.GetEstimatedDepartureTime());
    f.departureActual = text(data.GetActualDepartureTime());
    f.enrouteHours = text(data.GetEnrouteHours());
    f.enrouteMinutes = text(data.GetEnrouteMinutes());
    f.fuelHours = text(data.GetFuelHours());
    f.fuelMinutes = text(data.GetFuelMinutes());
    CFlightPlanExtractedRoute route = fp.GetExtractedRoute();
    for (int i = 0; i < route.GetPointsNumber(); ++i) {
        FlightPlan::RoutePoint p;
        p.name = text(route.GetPointName(i));
        if (i > 0) {
            p.airway = text(route.GetPointAirwayName(i));
            p.airwayClass = route.GetPointAirwayClassification(i);
        }
        int minutes = route.GetPointDistanceInMinutes(i);
        if (minutes >= 0) p.eta = etaIn(minutes);
        CPosition position = route.GetPointPosition(i);
        p.hasPosition = position.m_Latitude != 0.0 || position.m_Longitude != 0.0;
        p.lat = position.m_Latitude;
        p.lon = position.m_Longitude;
        f.routePoints.push_back(p);
    }
    f.routeCalculatedIndex = route.GetPointsCalculatedIndex();
    f.routeAssignedIndex = route.GetPointsAssignedIndex();
    char capabilities = data.GetCapibilities();
    if (capabilities > ' ' && capabilities != '?') f.capabilities = std::string(1, capabilities);
    f.remarks = text(data.GetRemarks());

    CFlightPlanControllerAssignedData assigned = fp.GetControllerAssignedData();
    // 1 and 2 are EuroScope's "cleared ILS / visual approach" markers, and
    // the protocol uses the same values.
    f.clearedAltitudeFt = assigned.GetClearedAltitude();
    f.assignedSquawk = text(assigned.GetSquawk());
    f.scratchpad = text(assigned.GetScratchPadString());
    for (int i = 0; i < 9; ++i) f.stripAnnotations.push_back(text(assigned.GetFlightStripAnnotation(i)));
    while (!f.stripAnnotations.empty() && f.stripAnnotations.back().empty())
        f.stripAnnotations.pop_back();
    f.assignedSpeedKt = assigned.GetAssignedSpeed();
    f.assignedRateFpm = assigned.GetAssignedRate();
    // The SDK says "x100" but gives 750 as its example for M.75; no
    // aircraft here flies M1.0, so a three-digit value is thousandths.
    int mach = assigned.GetAssignedMach();
    f.assignedMach = mach >= 100 ? (mach + 5) / 10 : mach;
    // The controller-assigned one wins over the filed one.
    char comm = assigned.GetCommunicationType();
    if (comm <= ' ' || comm == '?') comm = data.GetCommunicationType();
    if (comm == 'V' || comm == 'R' || comm == 'T') comm = static_cast<char>(comm - 'A' + 'a');
    if (comm == 'v' || comm == 'r' || comm == 't') f.commType = std::string(1, comm);

    f.trackingController = text(fp.GetTrackingControllerCallsign());
    f.handoffTarget = text(fp.GetHandoffTargetControllerCallsign());
    f.state = stateName(fp.GetState());
    f.trackingId = text(fp.GetTrackingControllerId());
    f.handoffTargetId = text(fp.GetHandoffTargetControllerId());
    f.nextController = text(fp.GetCoordinatedNextController());
    f.sid = text(data.GetSidName());
    f.star = text(data.GetStarName());
    f.departureRunway = text(data.GetDepartureRwy());
    f.arrivalRunway = text(data.GetArrivalRwy());
    f.groundState = text(fp.GetGroundState());
    f.cleared = fp.GetClearenceFlag();
    f.assignedHeading = assigned.GetAssignedHeading();
    f.directTo = text(assigned.GetDirectToPointName());
    f.entry.point = text(fp.GetEntryCoordinationPointName());
    f.entry.altitudeFt = fp.GetEntryCoordinationAltitude();
    f.entry.pointState = fp.GetEntryCoordinationPointState();
    f.entry.altitudeState = fp.GetEntryCoordinationAltitudeState();
    f.exit.point = text(fp.GetExitCoordinationPointName());
    f.exit.altitudeFt = fp.GetExitCoordinationAltitude();
    f.exit.pointState = fp.GetExitCoordinationNameState();
    f.exit.altitudeState = fp.GetExitCoordinationAltitudeState();
    f.sectorEntryMinutes = fp.GetSectorEntryMinutes();
    f.sectorExitMinutes = fp.GetSectorExitMinutes();
    f.distanceToDestinationNm = fp.GetDistanceToDestination();
    if (fp.GetFPState() == FLIGHT_PLAN_STATE_SIMULATED && !fp.GetCorrelatedRadarTarget().IsValid()) {
        CRadarTargetPositionData p = fp.GetFPTrackPosition();
        if (p.IsValid()) {
            CPosition at = p.GetPosition();
            f.predicted.valid = std::isfinite(at.m_Latitude) && std::isfinite(at.m_Longitude);
            f.predicted.lat = at.m_Latitude;
            f.predicted.lon = at.m_Longitude;
            f.predicted.altitudeFt = p.GetPressureAltitude();
            f.predicted.groundSpeedKt = p.GetReportedGS();
            f.predicted.headingDeg = p.GetReportedHeading();
        }
    }
    server_.publish(planKey(f.callsign), toLine(f), true);
}

void BridgePlugin::publishController(CController& c) {
    if (!c.IsValid() || !c.IsController()) return;
    Controller out;
    out.callsign = text(c.GetCallsign());
    if (out.callsign.empty()) return;
    out.positionId = text(c.GetPositionId());
    out.frequencyMhz = c.GetPrimaryFrequency();
    out.facility = c.GetFacility();
    out.name = text(c.GetFullName());
    out.ongoing = c.IsOngoingAble();
    server_.publish(controllerKey(out.callsign), toLine(out), true);
}

// Walks everything EuroScope knows. Tracking and handoff changes do not
// reliably come with a callback, so this runs every second; unchanged data
// is filtered out by the server and costs nothing on the wire.
void BridgePlugin::sweep() {
    for (CFlightPlan fp = FlightPlanSelectFirst(); fp.IsValid(); fp = FlightPlanSelectNext(fp)) {
        publishFlightPlan(fp);
    }
    for (CController c = ControllerSelectFirst(); c.IsValid(); c = ControllerSelectNext(c)) {
        publishController(c);
    }

    // EuroScope does not always say when a target is gone.
    const auto now = std::chrono::steady_clock::now();
    for (auto it = targetSeen_.begin(); it != targetSeen_.end();) {
        if (now - it->second > kTargetTimeout) {
            server_.remove(targetKey(it->first), removeTargetLine(it->first));
            it = targetSeen_.erase(it);
        } else {
            ++it;
        }
    }

    publishAsel();

    CController me = ControllerMyself();
    myCallsign_ = me.IsValid() ? text(me.GetCallsign()) : std::string();
    transitionAltitude_ = GetTransitionAltitude();
    server_.setHello(currentHello());
}

void BridgePlugin::OnRadarTargetPositionUpdate(CRadarTarget radarTarget) {
    SITU_GUARD_BEGIN
    if (!listening_) return;
    // Called many times a second with traffic around, so commands do not
    // wait for the next timer tick.
    runCommands();
    publishTarget(radarTarget);
    SITU_GUARD_END
}

void BridgePlugin::OnFlightPlanFlightPlanDataUpdate(CFlightPlan flightPlan) {
    SITU_GUARD_BEGIN
    if (listening_) publishFlightPlan(flightPlan);
    SITU_GUARD_END
}

void BridgePlugin::OnFlightPlanControllerAssignedDataUpdate(CFlightPlan flightPlan, int) {
    SITU_GUARD_BEGIN
    if (listening_) publishFlightPlan(flightPlan);
    SITU_GUARD_END
}

void BridgePlugin::OnFlightPlanDisconnect(CFlightPlan flightPlan) {
    SITU_GUARD_BEGIN
    if (!listening_ || !flightPlan.IsValid()) return;
    std::string callsign = text(flightPlan.GetCallsign());
    if (callsign.empty()) return;
    targetSeen_.erase(callsign);
    server_.remove(aircraftPrefix(callsign), removeAircraftLine(callsign));
    SITU_GUARD_END
}

void BridgePlugin::OnControllerPositionUpdate(CController controller) {
    SITU_GUARD_BEGIN
    if (listening_) publishController(controller);
    SITU_GUARD_END
}

void BridgePlugin::OnControllerDisconnect(CController controller) {
    SITU_GUARD_BEGIN
    if (!listening_ || !controller.IsValid()) return;
    std::string callsign = text(controller.GetCallsign());
    if (!callsign.empty()) {
        server_.remove(controllerKey(callsign), removeControllerLine(callsign));
    }
    SITU_GUARD_END
}

void BridgePlugin::OnTimer(int counter) {
    SITU_GUARD_BEGIN
    if (!listening_) return;
    runCommands();
    sweep();
    // Activity changes come with a callback; this only catches a missed one.
    if (counter % 10 == 0) publishAirports();
    SITU_GUARD_END
}

// Chat-line commands:
//   .situ                    show status
//   .situ port <number>      change the TCP port
//   .situ bind <address>     127.0.0.1 (default) or e.g. 0.0.0.0 for other PCs
//   .situ token <secret>     require this token from displays ("none" clears)
//   .situ readonly on|off    refuse or accept commands from displays
bool BridgePlugin::OnCompileCommand(const char* commandLine) {
    SITU_GUARD_BEGIN
    std::string line = text(commandLine);
    if (line.compare(0, 5, ".situ") != 0 || (line.size() > 5 && line[5] != ' ')) return false;

    std::string rest = line.size() > 6 ? line.substr(6) : std::string();
    std::string verb = rest.substr(0, rest.find(' '));
    std::string arg = rest.size() > verb.size() + 1 ? rest.substr(verb.size() + 1) : std::string();

    if (verb.empty()) {
        if (listening_) {
            say("Listening on " + bindAddress_ + ":" + std::to_string(server_.port()) +
                (readOnly_ ? ", read-only, " : ", ") + std::to_string(server_.clientCount()) +
                " display(s) connected");
        } else {
            say("Not running. Check the settings with .situ port / bind / token");
        }
        return true;
    }

    const char* key = nullptr;
    const char* label = nullptr;
    if (verb == "port") {
        int port = std::atoi(arg.c_str());
        if (port <= 0 || port > 65535) {
            say("Usage: .situ port <1-65535>");
            return true;
        }
        key = kSettingPort;
        label = "TCP port of the Situscope bridge";
    } else if (verb == "bind" && !arg.empty()) {
        key = kSettingBind;
        label = "Address the Situscope bridge listens on";
    } else if (verb == "token" && !arg.empty()) {
        if (arg == "none") arg.clear();
        key = kSettingToken;
        label = "Token displays must present to the Situscope bridge";
    } else if (verb == "readonly" && (arg == "on" || arg == "off")) {
        arg = arg == "on" ? "1" : "0";
        key = kSettingReadOnly;
        label = "Whether the Situscope bridge refuses commands from displays";
    } else {
        say("Commands: .situ | .situ port <n> | .situ bind <address> | .situ token <secret|none>"
            " | .situ readonly <on|off>");
        return true;
    }

    SaveDataToSettings(key, label, arg.c_str());
    server_.stop();
    listening_ = false;
    startServer();
    return true;
    SITU_GUARD_END
    return false;
}

}  // namespace situ

namespace {
situ::BridgePlugin* g_plugin = nullptr;
}

void __declspec(dllexport) EuroScopePlugInInit(EuroScopePlugIn::CPlugIn** ppPlugInInstance) {
    try {
        g_plugin = new situ::BridgePlugin();
    } catch (...) {
        g_plugin = nullptr;
    }
    *ppPlugInInstance = g_plugin;
}

void __declspec(dllexport) EuroScopePlugInExit() {
    delete g_plugin;
    g_plugin = nullptr;
}
