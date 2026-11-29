// Runs the bridge server outside EuroScope with a few sample messages, so
// the network side can be exercised end to end on any platform.
//
//   selftest_server [token] [readonly]
//
// Prints "PORT <n>" once listening. After a display has connected and been
// brought up to date it publishes one more target update, to cover the live
// path as well as the initial dump. Commands about ACA123 succeed, a select
// also publishes the ASEL, anything else fails. Exits when stdin is closed.
#include <chrono>
#include <cstdio>
#include <iostream>
#include <string>
#include <thread>

#include "../src/net/server.h"
#include "sample_messages.h"

int main(int argc, char** argv) {
    situ::Server server;
    situ::Server::Config config;
    config.port = 0;
    config.token = argc > 1 ? argv[1] : "";
    config.acceptCommands = !(argc > 2 && std::string(argv[2]) == "readonly");
    const auto samples = situ::sampleMessages();
    config.helloLine = samples.front().line;

    std::string error;
    if (!server.start(config, error)) {
        std::fprintf(stderr, "selftest_server: %s\n", error.c_str());
        return 1;
    }
    for (const auto& sample : samples) {
        if (!sample.key.empty()) server.publish(sample.key, sample.line, true);
    }
    // Publishing the same thing again must not produce duplicates.
    for (const auto& sample : samples) {
        if (!sample.key.empty()) server.publish(sample.key, sample.line, true);
    }
    server.remove("a:CFABC:", situ::removeAircraftLine("CFABC"));
    // Removing something unknown must stay silent.
    server.remove("a:NOBODY:", situ::removeAircraftLine("NOBODY"));

    std::printf("PORT %u\n", static_cast<unsigned>(server.port()));
    std::fflush(stdout);

    std::thread live([&server] {
        std::size_t seen = 0;
        int sequence = 0;
        for (;;) {
            std::this_thread::sleep_for(std::chrono::milliseconds(20));
            const std::size_t now = server.clientCount();
            if (now > seen) {
                std::this_thread::sleep_for(std::chrono::milliseconds(100));
                situ::Target t;
                t.callsign = "LIVE1";
                t.lat = 46.0;
                t.lon = -74.0;
                t.altitudeFt = 10000 + 100 * ++sequence;
                server.publish("a:LIVE1:t", situ::toLine(t), false);
            }
            seen = now;

            for (const auto& in : server.takeCommands()) {
                const bool known = in.command.callsign == "ACA123";
                if (known && in.command.kind == situ::Command::Kind::Select) {
                    server.publish("asel", situ::aselLine(in.command.callsign), true);
                }
                server.reply(in.client,
                             situ::resultLine(in.command.id, known, known ? "" : "not found"));
            }
        }
    });
    live.detach();

    std::string ignored;
    while (std::getline(std::cin, ignored)) {
    }
    server.stop();
    return 0;
}
