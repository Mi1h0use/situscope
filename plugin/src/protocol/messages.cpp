#include "messages.h"

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <map>

namespace situ {
namespace {

void appendEscaped(std::string& out, const std::string& in) {
    out.push_back('"');
    for (unsigned char c : in) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20 || c == 0x7f) {
                    char buf[8];
                    std::snprintf(buf, sizeof buf, "\\u%04x", c);
                    out += buf;
                } else if (c < 0x80) {
                    out.push_back(static_cast<char>(c));
                } else {
                    // Latin-1 byte to a two-byte UTF-8 sequence.
                    out.push_back(static_cast<char>(0xC0 | (c >> 6)));
                    out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
                }
        }
    }
    out.push_back('"');
}

// Builds a flat JSON object field by field.
class Object {
public:
    explicit Object(const char* type) {
        out_ = "{\"type\":\"";
        out_ += type;
        out_ += '"';
    }

    Object& str(const char* key, const std::string& value) {
        this->key(key);
        appendEscaped(out_, value);
        return *this;
    }

    // Omitted when empty, like the Rust side does.
    Object& optStr(const char* key, const std::string& value) {
        return value.empty() ? *this : str(key, value);
    }

    Object& integer(const char* key, long value) {
        this->key(key);
        out_ += std::to_string(value);
        return *this;
    }

    Object& number(const char* key, double value, int decimals) {
        this->key(key);
        if (!std::isfinite(value)) value = 0.0;
        char buf[48];
        std::snprintf(buf, sizeof buf, "%.*f", decimals, value);
        out_ += buf;
        return *this;
    }

    Object& boolean(const char* key, bool value) {
        this->key(key);
        out_ += value ? "true" : "false";
        return *this;
    }

    std::string done() {
        out_ += '}';
        return std::move(out_);
    }

private:
    void key(const char* k) {
        out_ += ",\"";
        out_ += k;
        out_ += "\":";
    }

    std::string out_;
};

// Minimal reader for one flat JSON object: string, number, boolean and null
// values only, which is all a display ever sends. Anything else fails.
class FlatParser {
public:
    explicit FlatParser(const std::string& text) : s_(text) {}

    bool parse(std::map<std::string, std::string>& out) {
        ws();
        if (!eat('{')) return false;
        ws();
        if (eat('}')) return end();
        for (;;) {
            std::string key, value;
            ws();
            if (!string(key)) return false;
            ws();
            if (!eat(':')) return false;
            ws();
            if (peek() == '"') {
                if (!string(value)) return false;
            } else if (!scalar(value)) {
                return false;
            }
            out[key] = value;
            ws();
            if (eat(',')) continue;
            if (eat('}')) return end();
            return false;
        }
    }

private:
    char peek() const { return i_ < s_.size() ? s_[i_] : '\0'; }
    bool eat(char c) {
        if (peek() != c) return false;
        ++i_;
        return true;
    }
    void ws() {
        while (i_ < s_.size() && (s_[i_] == ' ' || s_[i_] == '\t' || s_[i_] == '\r' || s_[i_] == '\n')) ++i_;
    }
    bool end() {
        ws();
        return i_ == s_.size();
    }

    bool scalar(std::string& out) {
        size_t start = i_;
        while (i_ < s_.size() && s_[i_] != ',' && s_[i_] != '}' && s_[i_] != ' ' &&
               s_[i_] != '\t' && s_[i_] != '\r' && s_[i_] != '\n') {
            char c = s_[i_];
            bool ok = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || c == '-' || c == '+' ||
                      c == '.' || c == 'E';
            if (!ok) return false;
            ++i_;
        }
        out = s_.substr(start, i_ - start);
        return !out.empty();
    }

    bool string(std::string& out) {
        if (!eat('"')) return false;
        while (i_ < s_.size()) {
            char c = s_[i_++];
            if (c == '"') return true;
            if (static_cast<unsigned char>(c) < 0x20) return false;
            if (c != '\\') {
                out.push_back(c);
                continue;
            }
            if (i_ >= s_.size()) return false;
            char e = s_[i_++];
            switch (e) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    if (i_ + 4 > s_.size()) return false;
                    unsigned code = 0;
                    for (int k = 0; k < 4; ++k) {
                        char h = s_[i_++];
                        code <<= 4;
                        if (h >= '0' && h <= '9') code |= static_cast<unsigned>(h - '0');
                        else if (h >= 'a' && h <= 'f') code |= static_cast<unsigned>(h - 'a' + 10);
                        else if (h >= 'A' && h <= 'F') code |= static_cast<unsigned>(h - 'A' + 10);
                        else return false;
                    }
                    // Surrogate pairs are not combined; nothing we read needs them.
                    if (code < 0x80) {
                        out.push_back(static_cast<char>(code));
                    } else if (code < 0x800) {
                        out.push_back(static_cast<char>(0xC0 | (code >> 6)));
                        out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
                    } else {
                        out.push_back(static_cast<char>(0xE0 | (code >> 12)));
                        out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
                        out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
                    }
                    break;
                }
                default: return false;
            }
        }
        return false;
    }

    const std::string& s_;
    size_t i_ = 0;
};

}  // namespace

std::string helloLine(const std::string& source, const std::string& version,
                      const std::string& callsign, int transitionAltitudeFt) {
    Object hello("hello");
    hello.integer("protocol", kProtocolVersion)
        .str("source", source)
        .str("version", version)
        .optStr("callsign", callsign);
    if (transitionAltitudeFt > 0) hello.integer("transition_altitude_ft", transitionAltitudeFt);
    return hello.done();
}

std::string toLine(const Target& t) {
    return Object("target")
        .str("callsign", t.callsign)
        .number("lat", t.lat, 6)
        .number("lon", t.lon, 6)
        .integer("altitude_ft", t.altitudeFt)
        .integer("flight_level_ft", t.flightLevelFt)
        .integer("ground_speed_kt", t.groundSpeedKt)
        .number("track_deg", t.trackDeg, 1)
        .integer("vertical_speed_fpm", t.verticalSpeedFpm)
        .optStr("squawk", t.squawk)
        .boolean("mode_c", t.modeC)
        .done();
}

std::string toLine(const FlightPlan& f) {
    return Object("flight_plan")
        .str("callsign", f.callsign)
        .optStr("aircraft_type", f.aircraftType)
        .optStr("wake", f.wake)
        .optStr("rules", f.rules)
        .optStr("origin", f.origin)
        .optStr("destination", f.destination)
        .optStr("route", f.route)
        .integer("cruise_altitude_ft", f.cruiseAltitudeFt)
        .integer("cleared_altitude_ft", f.clearedAltitudeFt)
        .optStr("assigned_squawk", f.assignedSquawk)
        .optStr("scratchpad", f.scratchpad)
        .optStr("tracking_controller", f.trackingController)
        .optStr("handoff_target", f.handoffTarget)
        .str("state", f.state)
        .done();
}

std::string toLine(const Controller& c) {
    return Object("controller")
        .str("callsign", c.callsign)
        .optStr("position_id", c.positionId)
        .number("frequency_mhz", c.frequencyMhz, 3)
        .integer("facility", c.facility)
        .optStr("name", c.name)
        .done();
}

std::string removeAircraftLine(const std::string& callsign) {
    return Object("remove").str("kind", "aircraft").str("callsign", callsign).done();
}

std::string removeTargetLine(const std::string& callsign) {
    return Object("remove").str("kind", "target").str("callsign", callsign).done();
}

std::string removeControllerLine(const std::string& callsign) {
    return Object("remove").str("kind", "controller").str("callsign", callsign).done();
}

std::string syncedLine() { return Object("synced").done(); }

std::string errorLine(const std::string& message) {
    return Object("error").str("message", message).done();
}

bool parseClientHello(const std::string& line, ClientHello& out) {
    std::map<std::string, std::string> fields;
    if (!FlatParser(line).parse(fields)) return false;
    auto type = fields.find("type");
    if (type == fields.end() || type->second != "hello") return false;
    out = ClientHello{};
    auto it = fields.find("protocol");
    if (it != fields.end()) out.protocol = std::atoi(it->second.c_str());
    it = fields.find("client");
    if (it != fields.end()) out.client = it->second;
    it = fields.find("token");
    if (it != fields.end()) out.token = it->second;
    return true;
}

}  // namespace situ
