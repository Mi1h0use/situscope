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
