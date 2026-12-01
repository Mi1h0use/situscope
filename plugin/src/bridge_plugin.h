// The EuroScope side of the bridge: copies what EuroScope knows into
// protocol messages and hands them to the server, and carries out the
// commands displays send. Deliberately does nothing else, so there is very
// little here that can go wrong inside EuroScope.
#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <winsock2.h>
#include <windows.h>

#include <chrono>
#include <map>
#include <string>

#include "EuroScopePlugIn.h"
#include "net/server.h"

namespace situ {

class BridgePlugin : public EuroScopePlugIn::CPlugIn {
public:
    BridgePlugin();
    ~BridgePlugin() override;

    void OnRadarTargetPositionUpdate(EuroScopePlugIn::CRadarTarget radarTarget) override;
    void OnFlightPlanFlightPlanDataUpdate(EuroScopePlugIn::CFlightPlan flightPlan) override;
    void OnFlightPlanControllerAssignedDataUpdate(EuroScopePlugIn::CFlightPlan flightPlan,
                                                  int dataType) override;
    void OnFlightPlanDisconnect(EuroScopePlugIn::CFlightPlan flightPlan) override;
    void OnControllerPositionUpdate(EuroScopePlugIn::CController controller) override;
    void OnControllerDisconnect(EuroScopePlugIn::CController controller) override;
    void OnTimer(int counter) override;
    void OnAirportRunwayActivityChanged() override;
    bool OnCompileCommand(const char* commandLine) override;

private:
    void startServer();
    void say(const std::string& message);
    std::string setting(const char* key, const std::string& fallback);

    void publishTarget(EuroScopePlugIn::CRadarTarget& radarTarget);
    void publishFlightPlan(EuroScopePlugIn::CFlightPlan& flightPlan);
    void publishController(EuroScopePlugIn::CController& controller);
    void sweep();
    std::string currentHello();
    void publishAsel();
    void publishAirports();
    void runCommands();
    std::string execute(const Command& command);

    Server server_;
    std::string myCallsign_;
    int transitionAltitude_ = 0;
    // When each target last reported, by callsign.
    std::map<std::string, std::chrono::steady_clock::time_point> targetSeen_;
    std::string bindAddress_;
    bool listening_ = false;
    bool readOnly_ = false;
};

}  // namespace situ
