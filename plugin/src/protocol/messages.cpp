#include "messages.h"

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <map>
#include <vector>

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

    Object& count(const char* key, std::uint64_t value) {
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

    Object& strList(const char* key, const std::vector<std::string>& values) {
        this->key(key);
        out_.push_back('[');
        for (std::size_t i = 0; i < values.size(); ++i) {
            if (i) out_.push_back(',');
            appendEscaped(out_, values[i]);
        }
        out_.push_back(']');
        return *this;
    }

    // A value that is already JSON.
    Object& raw(const char* key, const std::string& json) {
        this->key(key);
        out_ += json;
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

// UTF-8 to Latin-1. Anything outside Latin-1, or malformed, becomes '?'.
std::string toLatin1(const std::string& in) {
    std::string out;
    out.reserve(in.size());
    for (std::size_t i = 0; i < in.size();) {
        unsigned char c = static_cast<unsigned char>(in[i]);
        if (c < 0x80) {
            out.push_back(static_cast<char>(c));
            ++i;
            continue;
        }
        std::size_t length = c >= 0xF0 ? 4 : c >= 0xE0 ? 3 : c >= 0xC0 ? 2 : 1;
        if ((c == 0xC2 || c == 0xC3) && i + 1 < in.size() &&
            (static_cast<unsigned char>(in[i + 1]) & 0xC0) == 0x80) {
            out.push_back(static_cast<char>(((c & 0x03) << 6) |
                                            (static_cast<unsigned char>(in[i + 1]) & 0x3F)));
        } else {
            out.push_back('?');
        }
        i += length;
    }
    return out;
}

bool unsignedNumber(const std::string& s, std::uint64_t& out) {
    if (s.empty() || s.size() > 19) return false;
    std::uint64_t value = 0;
    for (char c : s) {
        if (c < '0' || c > '9') return false;
        value = value * 10 + static_cast<std::uint64_t>(c - '0');
    }
    out = value;
    return true;
}

bool signedNumber(const std::string& s, int& out) {
    std::size_t start = (!s.empty() && s[0] == '-') ? 1 : 0;
    if (s.size() == start || s.size() - start > 9) return false;
    long value = 0;
    for (std::size_t i = start; i < s.size(); ++i) {
        if (s[i] < '0' || s[i] > '9') return false;
        value = value * 10 + (s[i] - '0');
    }
    out = static_cast<int>(start ? -value : value);
    return true;
}

}  // namespace

std::string helloLine(const std::string& source, const std::string& version,
                      const std::string& callsign, int transitionAltitudeFt, bool commands) {
    Object hello("hello");
    hello.integer("protocol", kProtocolVersion)
        .str("source", source)
        .str("version", version)
        .optStr("callsign", callsign);
    if (transitionAltitudeFt > 0) hello.integer("transition_altitude_ft", transitionAltitudeFt);
    if (commands) hello.strList("capabilities", {"commands"});
    return hello.done();
}

std::string toLine(const Target& t) {
    Object o("target");
    o.str("callsign", t.callsign)
        .number("lat", t.lat, 6)
        .number("lon", t.lon, 6)
        .integer("altitude_ft", t.altitudeFt)
        .integer("flight_level_ft", t.flightLevelFt)
        .integer("ground_speed_kt", t.groundSpeedKt)
        .number("track_deg", t.trackDeg, 1)
        .integer("vertical_speed_fpm", t.verticalSpeedFpm)
        .optStr("squawk", t.squawk)
        .boolean("mode_c", t.modeC);
    if (t.radarFlags >= 0) o.integer("radar_flags", t.radarFlags);
    if (t.ident) o.boolean("ident", true);
    o.boolean("correlated", t.correlated);
    return o.done();
}

std::string toLine(const FlightPlan& f) {
    Object o("flight_plan");
    o.str("callsign", f.callsign)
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
        .optStr("tracking_id", f.trackingId)
        .optStr("handoff_target_id", f.handoffTargetId)
        .optStr("next_controller", f.nextController)
        .optStr("capabilities", f.capabilities)
        .optStr("comm_type", f.commType)
        .optStr("remarks", f.remarks);
    if (!f.stripAnnotations.empty()) o.strList("strip_annotations", f.stripAnnotations);
    if (f.assignedSpeedKt > 0) o.integer("assigned_speed_kt", f.assignedSpeedKt);
    if (f.assignedMach > 0) o.integer("assigned_mach", f.assignedMach);
    if (f.assignedRateFpm > 0) o.integer("assigned_rate_fpm", f.assignedRateFpm);
    if (f.sectorEntryMinutes >= 0) o.integer("sector_entry_minutes", f.sectorEntryMinutes);
    if (f.sectorExitMinutes >= 0) o.integer("sector_exit_minutes", f.sectorExitMinutes);
    if (f.distanceToDestinationNm >= 0) {
        o.number("distance_to_destination_nm", f.distanceToDestinationNm, 1);
    }
    if (f.predicted.valid) {
        char buf[160];
        std::snprintf(buf, sizeof buf,
                      "{\"lat\":%.6f,\"lon\":%.6f,\"altitude_ft\":%d,\"ground_speed_kt\":%d,"
                      "\"heading_deg\":%d}",
                      f.predicted.lat, f.predicted.lon, f.predicted.altitudeFt,
                      f.predicted.groundSpeedKt, f.predicted.headingDeg);
        o.raw("predicted", buf);
    }
    o.optStr("sid", f.sid)
        .optStr("star", f.star)
        .optStr("departure_runway", f.departureRunway)
        .optStr("arrival_runway", f.arrivalRunway)
        .optStr("ground_state", f.groundState);
    if (f.cleared) o.boolean("cleared", true);
    if (f.assignedHeading > 0) o.integer("assigned_heading", f.assignedHeading);
    o.optStr("direct_to", f.directTo);
    auto coordination = [](const FlightPlan::Coordination& c) {
        std::string json = "{";
        bool first = true;
        auto sep = [&] {
            if (!first) json += ',';
            first = false;
        };
        if (!c.point.empty()) {
            sep();
            json += "\"point\":";
            appendEscaped(json, c.point);
        }
        if (c.altitudeFt > 0) {
            sep();
            json += "\"altitude_ft\":" + std::to_string(c.altitudeFt);
        }
        if (c.pointState > 0) {
            sep();
            json += "\"point_state\":" + std::to_string(c.pointState);
        }
        if (c.altitudeState > 0) {
            sep();
            json += "\"altitude_state\":" + std::to_string(c.altitudeState);
        }
        return json + "}";
    };
    o.optStr("aircraft_info", f.aircraftInfo).optStr("alternate", f.alternate);
    if (f.trueAirspeedKt > 0) o.integer("true_airspeed_kt", f.trueAirspeedKt);
    o.optStr("departure_estimated", f.departureEstimated)
        .optStr("departure_actual", f.departureActual)
        .optStr("enroute_hours", f.enrouteHours)
        .optStr("enroute_minutes", f.enrouteMinutes)
        .optStr("fuel_hours", f.fuelHours)
        .optStr("fuel_minutes", f.fuelMinutes);
    if (!f.routePoints.empty()) {
        std::string json = "[";
        for (size_t i = 0; i < f.routePoints.size(); ++i) {
            const FlightPlan::RoutePoint& p = f.routePoints[i];
            if (i) json += ',';
            json += "{\"name\":";
            appendEscaped(json, p.name);
            if (!p.airway.empty()) {
                json += ",\"airway\":";
                appendEscaped(json, p.airway);
            }
            if (p.airwayClass != 0) json += ",\"airway_class\":" + std::to_string(p.airwayClass);
            if (!p.eta.empty()) {
                json += ",\"eta\":";
                appendEscaped(json, p.eta);
            }
            if (p.hasPosition && std::isfinite(p.lat) && std::isfinite(p.lon)) {
                char buf[64];
                std::snprintf(buf, sizeof buf, ",\"lat\":%.6f,\"lon\":%.6f", p.lat, p.lon);
                json += buf;
            }
            json += '}';
        }
        o.raw("route_points", json + "]");
        if (f.routeCalculatedIndex >= 0) o.integer("route_calculated_index", f.routeCalculatedIndex);
        if (f.routeAssignedIndex >= 0) o.integer("route_assigned_index", f.routeAssignedIndex);
    }
    if (!f.entry.point.empty() || f.entry.altitudeFt > 0) o.raw("entry", coordination(f.entry));
    if (!f.exit.point.empty() || f.exit.altitudeFt > 0) o.raw("exit", coordination(f.exit));
    return o.done();
}

std::string toLine(const ActiveAirports& a) {
    auto names = [](const std::vector<std::string>& v) {
        std::string json = "[";
        for (size_t i = 0; i < v.size(); ++i) {
            if (i) json += ',';
            appendEscaped(json, v[i]);
        }
        return json + "]";
    };
    std::string runways = "[";
    for (size_t i = 0; i < a.runways.size(); ++i) {
        const ActiveRunway& r = a.runways[i];
        if (i) runways += ',';
        runways += "{\"airport\":";
        appendEscaped(runways, r.airport);
        runways += ",\"runway\":";
        appendEscaped(runways, r.runway);
        runways += std::string(",\"departure\":") + (r.departure ? "true" : "false");
        runways += std::string(",\"arrival\":") + (r.arrival ? "true" : "false") + "}";
    }
    runways += "]";
    return Object("active_airports")
        .raw("departure", names(a.departure))
        .raw("arrival", names(a.arrival))
        .raw("runways", runways)
        .done();
}

std::string toLine(const Controller& c) {
    Object o("controller");
    o.str("callsign", c.callsign)
        .optStr("position_id", c.positionId)
        .number("frequency_mhz", c.frequencyMhz, 3)
        .integer("facility", c.facility)
        .optStr("name", c.name);
    if (c.ongoing) o.boolean("ongoing", true);
    return o.done();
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

std::string aselLine(const std::string& callsign) {
    return Object("asel").optStr("callsign", callsign).done();
}

std::string resultLine(std::uint64_t id, bool ok, const std::string& message) {
    return Object("result").count("id", id).boolean("ok", ok).optStr("message", message).done();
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

ParseResult parseCommand(const std::string& line, Command& out, std::string& error) {
    out = Command{};
    error.clear();
    std::map<std::string, std::string> fields;
    if (!FlatParser(line).parse(fields)) return ParseResult::Ignore;
    auto field = [&fields](const char* key) -> const std::string* {
        auto it = fields.find(key);
        return it == fields.end() ? nullptr : &it->second;
    };
    const std::string* type = field("type");
    const std::string* id = field("id");
    if (!type || *type == "hello" || !id || !unsignedNumber(*id, out.id)) {
        return ParseResult::Ignore;
    }

    const std::string* callsign = field("callsign");
    if (callsign) out.callsign = toLatin1(*callsign);

    using Kind = Command::Kind;
    if (*type == "select") {
        out.kind = Kind::Select;
    } else if (*type == "track") {
        out.kind = Kind::Track;
    } else if (*type == "release") {
        out.kind = Kind::Release;
    } else if (*type == "handoff") {
        const std::string* action = field("action");
        const std::string* to = field("to");
        if (to) out.to = toLatin1(*to);
        if (action && *action == "initiate") {
            out.kind = Kind::HandoffInitiate;
        } else if (action && *action == "accept") {
            out.kind = Kind::HandoffAccept;
        } else if (action && *action == "refuse") {
            out.kind = Kind::HandoffRefuse;
        } else {
            error = "unknown handoff action";
            return ParseResult::Invalid;
        }
    } else if (*type == "set_cleared_altitude") {
        const std::string* altitude = field("altitude_ft");
        if (!altitude || !signedNumber(*altitude, out.altitudeFt)) {
            error = "missing or invalid altitude_ft";
            return ParseResult::Invalid;
        }
        out.kind = Kind::SetClearedAltitude;
    } else if (*type == "uncorrelate") {
        out.kind = Kind::Uncorrelate;
    } else if (*type == "set_comm_type") {
        const std::string* comm = field("comm");
        if (!comm || (*comm != "v" && *comm != "r" && *comm != "t")) {
            error = "comm must be v, r or t";
            return ParseResult::Invalid;
        }
        out.text = *comm;
        out.kind = Kind::SetCommType;
    } else if (*type == "set_ground_state") {
        const std::string* state = field("state");
        static const char* const kStates[] = {"NSTS", "STUP", "PUSH", "TAXI", "DEPA"};
        bool known = false;
        for (const char* s : kStates) known = known || (state && *state == s);
        if (!known) {
            error = "unknown ground state";
            return ParseResult::Invalid;
        }
        out.text = *state;
        out.kind = Kind::SetGroundState;
    } else if (*type == "set_cleared") {
        const std::string* cleared = field("cleared");
        if (!cleared || (*cleared != "true" && *cleared != "false")) {
            error = "missing or invalid cleared";
            return ParseResult::Invalid;
        }
        out.cleared = *cleared == "true";
        out.kind = Kind::SetCleared;
    } else if (*type == "set_squawk") {
        const std::string* squawk = field("squawk");
        bool octal = squawk && squawk->size() == 4;
        for (size_t i = 0; octal && i < 4; ++i) octal = (*squawk)[i] >= '0' && (*squawk)[i] <= '7';
        if (!octal) {
            error = "a squawk is four octal digits";
            return ParseResult::Invalid;
        }
        out.text = *squawk;
        out.kind = Kind::SetSquawk;
    } else if (*type == "set_final_altitude") {
        const std::string* altitude = field("altitude_ft");
        if (!altitude || !signedNumber(*altitude, out.altitudeFt) || out.altitudeFt <= 0) {
            error = "missing or invalid altitude_ft";
            return ParseResult::Invalid;
        }
        out.kind = Kind::SetFinalAltitude;
    } else if (*type == "set_assigned_speed" || *type == "set_assigned_mach" ||
               *type == "set_assigned_heading") {
        const char* key = *type == "set_assigned_speed" ? "speed_kt"
                          : *type == "set_assigned_mach" ? "mach"
                                                         : "heading";
        const int max = *type == "set_assigned_heading" ? 360 : 999;
        const std::string* value = field(key);
        if (!value || !signedNumber(*value, out.value) || out.value < 0 || out.value > max) {
            error = std::string("missing or invalid ") + key;
            return ParseResult::Invalid;
        }
        out.kind = *type == "set_assigned_speed" ? Kind::SetAssignedSpeed
                   : *type == "set_assigned_mach" ? Kind::SetAssignedMach
                                                  : Kind::SetAssignedHeading;
    } else if (*type == "coordinate") {
        const std::string* to = field("to");
        const std::string* point = field("point");
        const std::string* altitude = field("altitude_ft");
        if (!to || to->empty() || !point || point->empty() || point->size() > 16) {
            error = "missing to or point";
            return ParseResult::Invalid;
        }
        if (altitude && (!signedNumber(*altitude, out.altitudeFt) || out.altitudeFt < 0)) {
            error = "invalid altitude_ft";
            return ParseResult::Invalid;
        }
        out.to = toLatin1(*to);
        out.text = toLatin1(*point);
        out.kind = Kind::Coordinate;
    } else if (*type == "set_strip_annotation") {
        const std::string* index = field("index");
        const std::string* text = field("text");
        if (!index || !signedNumber(*index, out.value) || out.value < 0 || out.value > 8 || !text) {
            error = "missing or invalid index or text";
            return ParseResult::Invalid;
        }
        out.text = toLatin1(*text);
        out.kind = Kind::SetStripAnnotation;
    } else if (*type == "run_plugin_function") {
        const std::string* plugin = field("plugin");
        const std::string* function = field("function");
        if (!function || !signedNumber(*function, out.value) || out.value < 0) {
            error = "missing or invalid function";
            return ParseResult::Invalid;
        }
        if (plugin) out.to = toLatin1(*plugin);
        out.kind = Kind::RunPluginFunction;
    } else if (*type == "push_strip") {
        const std::string* to = field("to");
        if (!to || to->empty()) {
            error = "missing to";
            return ParseResult::Invalid;
        }
        out.to = toLatin1(*to);
        out.kind = Kind::PushStrip;
    } else if (*type == "accept_coordination") {
        out.kind = Kind::AcceptCoordination;
    } else if (*type == "refuse_coordination") {
        out.kind = Kind::RefuseCoordination;
    } else if (*type == "correlate") {
        if (const std::string* target = field("target")) out.to = toLatin1(*target);
        out.kind = Kind::Correlate;
    } else if (*type == "set_assigned_rate") {
        const std::string* rate = field("rate_fpm");
        if (!rate || !signedNumber(*rate, out.value) || out.value < 0 || out.value > 9999) {
            error = "missing or invalid rate_fpm";
            return ParseResult::Invalid;
        }
        out.kind = Kind::SetAssignedRate;
    } else if (*type == "set_direct_to") {
        const std::string* point = field("point");
        if (!point || point->size() > 16) {
            error = "missing or invalid point";
            return ParseResult::Invalid;
        }
        out.text = toLatin1(*point);
        out.kind = Kind::SetDirectTo;
    } else if (*type == "amend_flight_plan") {
        Command::Amendment& a = out.amendment;
        auto take = [&](const char* key, bool& has, std::string& value) {
            if (const std::string* v = field(key)) {
                has = true;
                value = toLatin1(*v);
            }
        };
        take("rules", a.hasRules, a.rules);
        take("aircraft_info", a.hasAircraftInfo, a.aircraftInfo);
        take("origin", a.hasOrigin, a.origin);
        take("destination", a.hasDestination, a.destination);
        take("alternate", a.hasAlternate, a.alternate);
        take("departure_estimated", a.hasDepartureEstimated, a.departureEstimated);
        take("departure_actual", a.hasDepartureActual, a.departureActual);
        take("enroute_hours", a.hasEnrouteHours, a.enrouteHours);
        take("enroute_minutes", a.hasEnrouteMinutes, a.enrouteMinutes);
        take("fuel_hours", a.hasFuelHours, a.fuelHours);
        take("fuel_minutes", a.hasFuelMinutes, a.fuelMinutes);
        take("route", a.hasRoute, a.route);
        take("remarks", a.hasRemarks, a.remarks);
        auto number = [&](const char* key, bool& has, int& value) {
            if (const std::string* v = field(key)) {
                if (!signedNumber(*v, value) || value < 0) return false;
                has = true;
            }
            return true;
        };
        if (!number("true_airspeed_kt", a.hasTas, a.trueAirspeedKt) ||
            !number("altitude_ft", a.hasAltitude, a.altitudeFt)) {
            error = "invalid number";
            return ParseResult::Invalid;
        }
        if (a.hasRules && a.rules != "I" && a.rules != "V") {
            error = "rules must be I or V";
            return ParseResult::Invalid;
        }
        out.kind = Kind::AmendFlightPlan;
    } else if (*type == "set_scratchpad") {
        const std::string* text = field("text");
        if (text) out.text = toLatin1(*text);
        out.kind = Kind::SetScratchpad;
    } else {
        error = "unsupported command " + toLatin1(*type);
        return ParseResult::Invalid;
    }
    if (out.callsign.empty()) {
        error = "missing callsign";
        return ParseResult::Invalid;
    }
    return ParseResult::Command;
}

}  // namespace situ
