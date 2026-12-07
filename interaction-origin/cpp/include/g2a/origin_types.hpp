#pragma once

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdlib>
#include <deque>
#include <fstream>
#include <functional>
#include <map>
#include <mutex>
#include <optional>
#include <sstream>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "jcs.hpp"

#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wmaybe-uninitialized"
#endif

namespace g2a {

struct CapabilityEntry {
    std::string method_id;
    std::string name;
    std::string description;
    std::vector<std::string> permitted_actors;
    JsonObject params_schema;
    bool sustained = false;
    std::vector<std::string> risk_flags;
    std::string default_policy = "allow";

    JsonValue to_json() const {
        JsonArray actors_arr, flags_arr;
        for (const auto& a : permitted_actors) actors_arr.emplace_back(a);
        for (const auto& r : risk_flags) flags_arr.emplace_back(r);
        return JsonObject{
            {"method_id", method_id},
            {"name", name},
            {"description", description},
            {"permitted_actors", actors_arr},
            {"params_schema", params_schema},
            {"sustained", sustained},
            {"risk_flags", flags_arr},
            {"default_policy", default_policy},
        };
    }
};

struct TargetCandidate {
    std::string target_id;
    std::string label;
    std::string readiness; // "ready" | "staged"
    std::optional<std::string> prerequisite_hint;
    std::optional<std::string> actor_anchor;
    std::optional<std::string> player_anchor;
    std::optional<std::string> alert_tag;

    JsonValue to_json() const {
        JsonObject o{
            {"target_id", target_id},
            {"label", label},
            {"readiness", readiness},
        };
        if (prerequisite_hint) o["prerequisite_hint"] = *prerequisite_hint;
        if (actor_anchor) o["actor_anchor"] = *actor_anchor;
        if (player_anchor) o["player_anchor"] = *player_anchor;
        if (alert_tag) o["alert_tag"] = *alert_tag;
        return o;
    }
};

struct ActiveMethodGrant {
    std::string method_id;
    std::string actor;
    std::string readiness;
    std::vector<TargetCandidate> targets;

    JsonValue to_json() const {
        JsonArray t_arr;
        for (const auto& t : targets) t_arr.push_back(t.to_json());
        return JsonObject{
            {"method_id", method_id},
            {"actor", actor},
            {"readiness", readiness},
            {"targets", t_arr},
        };
    }
};

struct OriginExecuteRequest {
    std::string slot_id;
    int64_t epoch = 1;
    std::string kind = "invoke"; // "invoke" | "cancel" | "deliver_chat"
    std::string execution_id;
    std::optional<std::string> method_id;
    std::optional<std::string> actor;
    JsonObject args;
};

struct OriginExecuteReply {
    std::string execution_id;
    std::string state; // "executing" | "succeeded" | "failed" | "cancelled"
    std::optional<JsonObject> effect_summary;
    std::optional<std::string> failure_reason;

    JsonValue to_json() const {
        JsonObject o{
            {"execution_id", execution_id},
            {"state", state},
        };
        if (effect_summary) o["effect_summary"] = *effect_summary;
        if (failure_reason) o["failure_reason"] = *failure_reason;
        return o;
    }
};

class OriginRequestError : public std::runtime_error {
public:
    OriginRequestError(std::string code, int status, std::string message, std::string acceptance = "not_accepted")
        : std::runtime_error(std::move(message)), code(std::move(code)), status(status), acceptance(std::move(acceptance)) {}
    std::string code;
    int status;
    std::string acceptance;
};

struct EffectOutcome {
    std::string kind; // "succeeded" | "failed" | "executing"
    JsonObject summary;
    std::string failure_reason;
    std::function<void()> cancel_fn;

    static EffectOutcome ImmediateSucceeded(JsonObject s = {}) { return {"succeeded", std::move(s), "", nullptr}; }
    static EffectOutcome ImmediateFailed(std::string reason) { return {"failed", {}, std::move(reason), nullptr}; }
    static EffectOutcome StartedExecuting(std::function<void()> cancel = nullptr) { return {"executing", {}, "", std::move(cancel)}; }
};

class SchemaBuilder {
public:
    explicit SchemaBuilder(bool allow_additional = false) : allow_additional_(allow_additional) {}

    static SchemaBuilder object(bool allow_additional = false) { return SchemaBuilder(allow_additional); }

    SchemaBuilder& string_field(
        const std::string& name,
        bool required = true,
        std::optional<int64_t> min_len = std::nullopt,
        std::optional<int64_t> max_len = std::nullopt) {
        JsonObject spec{{"type", "string"}};
        if (min_len) spec["minLength"] = *min_len;
        if (max_len) spec["maxLength"] = *max_len;
        return add_prop(name, std::move(spec), required);
    }

    SchemaBuilder& string_enum(const std::string& name, const std::vector<std::string>& values, bool required = true) {
        JsonArray arr;
        for (const auto& v : values) arr.emplace_back(v);
        return add_prop(name, JsonObject{{"type", "string"}, {"enum", std::move(arr)}}, required);
    }

    SchemaBuilder& integer_field(
        const std::string& name,
        bool required = true,
        std::optional<int64_t> min_val = std::nullopt,
        std::optional<int64_t> max_val = std::nullopt) {
        JsonObject spec{{"type", "integer"}};
        if (min_val) spec["minimum"] = *min_val;
        if (max_val) spec["maximum"] = *max_val;
        return add_prop(name, std::move(spec), required);
    }

    SchemaBuilder& number_field(
        const std::string& name,
        bool required = true,
        std::optional<double> min_val = std::nullopt,
        std::optional<double> max_val = std::nullopt) {
        JsonObject spec{{"type", "number"}};
        if (min_val) spec["minimum"] = *min_val;
        if (max_val) spec["maximum"] = *max_val;
        return add_prop(name, std::move(spec), required);
    }

    SchemaBuilder& boolean_field(const std::string& name, bool required = false) {
        return add_prop(name, JsonObject{{"type", "boolean"}}, required);
    }

    SchemaBuilder& string_array(
        const std::string& name,
        bool required = false,
        std::optional<int64_t> min_items = std::nullopt,
        std::optional<int64_t> max_items = std::nullopt) {
        JsonObject spec{{"type", "array"}, {"items", JsonObject{{"type", "string"}}}};
        if (min_items) spec["minItems"] = *min_items;
        if (max_items) spec["maxItems"] = *max_items;
        return add_prop(name, std::move(spec), required);
    }

    SchemaBuilder& object_field(const std::string& name, JsonObject child_schema, bool required = false) {
        return add_prop(name, std::move(child_schema), required);
    }

    SchemaBuilder& allow_additional(bool allow = true) {
        allow_additional_ = allow;
        return *this;
    }

    JsonObject build() const {
        JsonArray req_arr;
        for (const auto& r : required_) req_arr.emplace_back(r);
        return JsonObject{
            {"type", "object"},
            {"required", std::move(req_arr)},
            {"additionalProperties", allow_additional_},
            {"properties", properties_},
        };
    }

private:
    SchemaBuilder& add_prop(const std::string& name, JsonObject spec, bool required) {
        properties_[name] = std::move(spec);
        if (required && std::find(required_.begin(), required_.end(), name) == required_.end()) {
            required_.push_back(name);
        }
        return *this;
    }

    JsonObject properties_;
    std::vector<std::string> required_;
    bool allow_additional_ = false;
};

struct Pose3D {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
    double yaw_deg = 0.0;

    double distance_to(const Pose3D& o) const {
        double dx = o.x - x, dy = o.y - y, dz = o.z - z;
        return std::sqrt(dx * dx + dy * dy + dz * dz);
    }

    // Formats a 360-degree yaw-relative player deictic anchor ("ahead 2.4m", "front-right 4.0m", "pointed_ray 3.1m").
    std::string format_player_deictic_anchor(const Pose3D& target, bool is_pointed = false) const {
        double dist = distance_to(target);
        char dist_buf[32];
        std::snprintf(dist_buf, sizeof(dist_buf), "%.1fm", dist);
        if (is_pointed) return std::string("pointed_ray ") + dist_buf;
        double dx = target.x - x;
        double dz = target.z - z;
        if (dx * dx + dz * dz < 1e-6) return std::string("here ") + dist_buf;
        constexpr double kRadToDeg = 180.0 / 3.14159265358979323846;
        double world_deg = std::atan2(dx, dz) * kRadToDeg;
        double rel = std::fmod(world_deg - yaw_deg, 360.0);
        if (rel > 180.0) rel -= 360.0;
        else if (rel <= -180.0) rel += 360.0;

        const char* sector = "behind";
        if (rel >= -22.5 && rel <= 22.5) sector = "ahead";
        else if (rel > 22.5 && rel <= 67.5) sector = "front-right";
        else if (rel > 67.5 && rel <= 112.5) sector = "right";
        else if (rel > 112.5 && rel <= 157.5) sector = "back-right";
        else if (rel >= -67.5 && rel < -22.5) sector = "front-left";
        else if (rel >= -112.5 && rel < -67.5) sector = "left";
        else if (rel >= -157.5 && rel < -112.5) sector = "back-left";
        return std::string(sector) + " " + dist_buf;
    }
};

namespace schema_detail {

inline std::optional<double> as_num(const JsonValue& v) {
    if (const auto* iv = std::get_if<int64_t>(&v.data)) return static_cast<double>(*iv);
    if (const auto* fv = std::get_if<double>(&v.data)) return *fv;
    return std::nullopt;
}

inline std::optional<int64_t> as_int(const JsonValue& v) {
    if (const auto* iv = std::get_if<int64_t>(&v.data)) return *iv;
    if (const auto* fv = std::get_if<double>(&v.data)) {
        if (std::isfinite(*fv) && std::floor(*fv) == *fv &&
            *fv >= -9223372036854775808.0 && *fv < 9223372036854775808.0) return static_cast<int64_t>(*fv);
    }
    return std::nullopt;
}

inline std::string check_bounds(const std::string& name, double val, const JsonObject& spec) {
    if (auto it = spec.find("minimum"); it != spec.end()) {
        if (auto m = as_num(it->second); m && val < *m) return "below_minimum:" + name;
    }
    if (auto it = spec.find("maximum"); it != spec.end()) {
        if (auto m = as_num(it->second); m && val > *m) return "above_maximum:" + name;
    }
    if (auto it = spec.find("exclusiveMinimum"); it != spec.end()) {
        if (auto m = as_num(it->second); m && val <= *m) return "below_exclusive_minimum:" + name;
    }
    if (auto it = spec.find("exclusiveMaximum"); it != spec.end()) {
        if (auto m = as_num(it->second); m && val >= *m) return "above_exclusive_maximum:" + name;
    }
    return "";
}

inline std::string validate_object(const JsonObject& args, const JsonObject& schema, const std::string& prefix, int depth);

inline std::string validate_field(const std::string& name, const JsonValue& val, const JsonObject& spec, int depth) {
    if (depth > 16) return "schema_depth_exceeded";
    auto t_it = spec.find("type");
    if (t_it == spec.end()) return "";
    const auto* ptype = std::get_if<std::string>(&t_it->second.data);
    if (!ptype) return "";

    if (*ptype == "string") {
        const auto* s = std::get_if<std::string>(&val.data);
        if (!s) return "invalid_type:" + name;
        const auto units = jcs::utf8_to_utf16_units(*s);
        const auto length = std::count_if(units.begin(), units.end(), [](uint16_t unit) {
            return unit < 0xDC00 || unit > 0xDFFF;
        });
        if (auto it = spec.find("minLength"); it != spec.end()) {
            if (auto ml = as_int(it->second); ml && length < *ml) return "min_length:" + name;
        }
        if (auto it = spec.find("maxLength"); it != spec.end()) {
            if (auto ml = as_int(it->second); ml && length > *ml) return "max_length:" + name;
        }
        if (auto it = spec.find("enum"); it != spec.end()) {
            if (const auto* arr = std::get_if<JsonArray>(&it->second.data)) {
                bool matched = false;
                for (const auto& e : *arr) {
                    if (const auto* es = std::get_if<std::string>(&e.data); es && *es == *s) {
                        matched = true;
                        break;
                    }
                }
                if (!matched) return "invalid_enum:" + name;
            }
        }
    } else if (*ptype == "boolean") {
        if (!std::holds_alternative<bool>(val.data)) return "invalid_type:" + name;
    } else if (*ptype == "integer") {
        auto iv = as_int(val);
        if (!iv) return "invalid_type:" + name;
        return check_bounds(name, static_cast<double>(*iv), spec);
    } else if (*ptype == "number") {
        auto fv = as_num(val);
        if (!fv || !std::isfinite(*fv)) return "invalid_type:" + name;
        return check_bounds(name, *fv, spec);
    } else if (*ptype == "array") {
        const auto* arr = std::get_if<JsonArray>(&val.data);
        if (!arr) return "invalid_type:" + name;
        if (auto it = spec.find("minItems"); it != spec.end()) {
            if (auto mi = as_int(it->second); mi && static_cast<int64_t>(arr->size()) < *mi) return "min_items:" + name;
        }
        if (auto it = spec.find("maxItems"); it != spec.end()) {
            if (auto ma = as_int(it->second); ma && static_cast<int64_t>(arr->size()) > *ma) return "max_items:" + name;
        }
        if (auto it = spec.find("items"); it != spec.end()) {
            if (const auto* item_spec = std::get_if<JsonObject>(&it->second.data)) {
                for (size_t i = 0; i < arr->size(); ++i) {
                    std::string err = validate_field(name + "[" + std::to_string(i) + "]", (*arr)[i], *item_spec, depth + 1);
                    if (!err.empty()) return err;
                }
            }
        }
    } else if (*ptype == "object") {
        const auto* sub = std::get_if<JsonObject>(&val.data);
        if (!sub) return "invalid_type:" + name;
        return validate_object(*sub, spec, name, depth + 1);
    }
    return "";
}

inline std::string validate_object(const JsonObject& args, const JsonObject& schema, const std::string& prefix, int depth) {
    if (depth > 16) return "schema_depth_exceeded";
    if (schema.empty()) return "";
    if (auto req_it = schema.find("required"); req_it != schema.end()) {
        if (const auto* req_arr = std::get_if<JsonArray>(&req_it->second.data)) {
            for (const auto& item : *req_arr) {
                if (const auto* k = std::get_if<std::string>(&item.data)) {
                    if (args.find(*k) == args.end()) {
                        return "missing_required_arg:" + (prefix.empty() ? *k : prefix + "." + *k);
                    }
                }
            }
        }
    }
    if (auto prop_it = schema.find("properties"); prop_it != schema.end()) {
        if (const auto* props = std::get_if<JsonObject>(&prop_it->second.data)) {
            bool no_extra = false;
            if (auto ap_it = schema.find("additionalProperties"); ap_it != schema.end()) {
                if (const auto* b = std::get_if<bool>(&ap_it->second.data)) no_extra = (*b == false);
            }
            if (no_extra) {
                for (const auto& [k, _] : args) {
                    if (props->find(k) == props->end()) {
                        return "unexpected_arg:" + (prefix.empty() ? k : prefix + "." + k);
                    }
                }
            }
            for (const auto& [k, v] : args) {
                if (auto s_it = props->find(k); s_it != props->end()) {
                    if (const auto* spec = std::get_if<JsonObject>(&s_it->second.data)) {
                        std::string qual = prefix.empty() ? k : prefix + "." + k;
                        std::string err = validate_field(qual, v, *spec, depth + 1);
                        if (!err.empty()) return err;
                    }
                }
            }
        }
    }
    return "";
}

} // namespace schema_detail

using TransportPostFn = std::function<void(const std::string& operation, const JsonValue& payload)>;
using DomainEffectFn = std::function<EffectOutcome(const std::string& actor, const JsonObject& args, const std::string& exec_id)>;
using ChatDeliveryFn = std::function<void(const std::string& audience, const std::string& text, bool verified_ai)>;


} // namespace g2a

#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC diagnostic pop
#endif
