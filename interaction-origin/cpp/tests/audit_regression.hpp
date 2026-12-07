#pragma once

#include <cassert>
#include <chrono>
#include <cstring>
#include <functional>
#include <limits>
#include "../include/g2a/http_transport.hpp"

template<class F>
void expect_origin_error(F&& fn, const std::string& code, const std::string& acceptance = "not_accepted") {
    bool caught = false;
    try { fn(); }
    catch (const g2a::OriginRequestError& error) {
        caught = true;
        assert(error.code == code);
        assert(error.acceptance == acceptance);
    }
    assert(caught);
}

inline void run_audit_regressions() {
    using namespace g2a;
    // RFC 8785 Appendix B, shared with the Godot and C# engine regressions.
    static_assert(sizeof(double) == sizeof(uint64_t) && std::numeric_limits<double>::is_iec559,
                  "JCS vectors require IEEE-754 binary64");
    const std::vector<std::pair<uint64_t, std::string>> binary64_vectors{
        {0x0000000000000000ULL, "0"}, {0x8000000000000000ULL, "0"},
        {0x0000000000000001ULL, "5e-324"}, {0x8000000000000001ULL, "-5e-324"},
        {0x7fefffffffffffffULL, "1.7976931348623157e+308"},
        {0xffefffffffffffffULL, "-1.7976931348623157e+308"},
        {0x4340000000000000ULL, "9007199254740992"},
        {0xc340000000000000ULL, "-9007199254740992"},
        {0x4430000000000000ULL, "295147905179352830000"},
        {0x44b52d02c7e14af5ULL, "9.999999999999997e+22"},
        {0x44b52d02c7e14af6ULL, "1e+23"},
        {0x44b52d02c7e14af7ULL, "1.0000000000000001e+23"},
        {0x444b1ae4d6e2ef4eULL, "999999999999999700000"},
        {0x444b1ae4d6e2ef4fULL, "999999999999999900000"},
        {0x444b1ae4d6e2ef50ULL, "1e+21"},
        {0x3eb0c6f7a0b5ed8cULL, "9.999999999999997e-7"},
        {0x3eb0c6f7a0b5ed8dULL, "0.000001"},
        {0x41b3de4355555553ULL, "333333333.3333332"},
        {0x41b3de4355555554ULL, "333333333.33333325"},
        {0x41b3de4355555555ULL, "333333333.3333333"},
        {0x41b3de4355555556ULL, "333333333.3333334"},
        {0x41b3de4355555557ULL, "333333333.33333343"},
        {0xbecbf647612f3696ULL, "-0.0000033333333333333333"},
        {0x43143ff3c1cb0959ULL, "1424953923781206.2"},
    };
    assert(binary64_vectors.size() == 24);
    for (const auto& [bits, expected] : binary64_vectors) {
        double number;
        std::memcpy(&number, &bits, sizeof(number)); // C++17 bit_cast equivalent.
        assert(jcs::canonicalize_utf8(number) == expected);
        const auto parsed = jcs::parse_strict_json(expected);
        const auto roundtrip = schema_detail::as_num(parsed);
        assert(roundtrip.has_value());
        uint64_t actual_bits;
        std::memcpy(&actual_bits, &*roundtrip, sizeof(actual_bits));
        assert(number == 0.0 ? *roundtrip == 0.0 : actual_bits == bits);
        assert(jcs::canonicalize_utf8(parsed) == expected);
    }
    const std::vector<std::pair<std::string, std::string>> numbers{
        {"1e-6", "0.000001"}, {"1e-7", "1e-7"}, {"1e21", "1e+21"},
        {"333333333.33333329", "333333333.3333333"}, {"4.50", "4.5"},
        {"2e-3", "0.002"}, {"1e20", "100000000000000000000"},
        {"9007199254740993", "9007199254740992"}, {"-0.0", "0"},
        {"5e-324", "5e-324"}, {"1.7976931348623157e308", "1.7976931348623157e+308"}
    };
    for (const auto& [raw, canonical] : numbers)
        assert(jcs::canonicalize_utf8(jcs::parse_strict_json(raw)) == canonical);
    const std::vector<std::string> invalid{
        "\"\xc0\xaf\"", "\"\xed\xa0\x80\"", "\"\xf4\x90\x80\x80\"", "\"\xe2\x28\xa1\"",
        "{\"x\":1,\"x\":2}", "1e999", std::string(130, '[') + "0" + std::string(130, ']')
    };
    for (const auto& raw : invalid) {
        bool rejected = false;
        try { (void)jcs::parse_strict_json(raw); } catch (const std::invalid_argument&) { rejected = true; }
        assert(rejected);
    }
    bool invalid_string = false;
    try { (void)jcs::canonicalize_utf8(JsonObject{{"\xed\xa0\x80", "bad"}}); }
    catch (const std::invalid_argument&) { invalid_string = true; }
    assert(invalid_string);
    assert(!schema_detail::as_int(JsonValue(9223372036854775808.0)));

    bool fail_sync = false;
    int state = 0, effects = 0, chats = 0, unknown_effects = 0;
    std::vector<JsonObject> frames;
    OriginSdk sdk("audit", [&](const std::string& operation, const JsonValue& payload) {
        if (operation == "origin.sync") {
            if (fail_sync) throw std::runtime_error("transport unavailable");
            frames.push_back(std::get<JsonObject>(payload.data));
        }
    });
    sdk.bind_actor_subject("companion");
    sdk.bind_state_module("state", [&] { return JsonObject{{"value", state}}; }, [] { return std::vector<ActiveMethodGrant>{}; });
    sdk.register_capability({"#1", "effect", "", {"companion"}, {}, false, {}, "allow"},
        [&](const std::string&, const JsonObject&, const std::string&) { ++effects; ++state; return EffectOutcome::ImmediateSucceeded(); });
    sdk.register_capability({"#2", "unknown", "", {"companion"}, {}, false, {}, "allow"},
        [&](const std::string&, const JsonObject&, const std::string&) -> EffectOutcome { ++unknown_effects; throw std::runtime_error("after effect"); });
    sdk.publish_capabilities_and_baseline();
    const auto initial_rev = std::get<int64_t>(frames.back().at("rev").data);
    ++state;
    fail_sync = true;
    try { sdk.flush_full_sync(); assert(false); } catch (const std::runtime_error&) {}
    assert(sdk.metrics().frames_synced == 1);
    fail_sync = false;
    assert(sdk.flush_dirty_sync());
    assert(std::get<int64_t>(frames.back().at("base_rev").data) == initial_rev);
    assert(std::get<int64_t>(frames.back().at("rev").data) == initial_rev + 1);

    OriginExecuteRequest request{"audit", 1, "invoke", "first", "#1", "companion", {}};
    auto bad = request; bad.slot_id = "other";
    expect_origin_error([&] { sdk.handle_origin_execute(bad); }, "not_found");
    bad = request; bad.epoch = 2;
    expect_origin_error([&] { sdk.handle_origin_execute(bad); }, "stale_context");
    bad = request; bad.kind = "unknown";
    expect_origin_error([&] { sdk.handle_origin_execute(bad); }, "invalid_request");
    fail_sync = true;
    assert(sdk.handle_origin_execute(request).state == "succeeded");
    assert(sdk.last_sync_error().has_value());
    assert(sdk.handle_origin_execute(request).state == "succeeded" && effects == 1);
    bad = request; bad.args["changed"] = true;
    expect_origin_error([&] { sdk.handle_origin_execute(bad); }, "conflict");
    fail_sync = false;
    assert(sdk.flush_dirty_sync());
    assert(!sdk.last_sync_error());
    auto unknown = request; unknown.execution_id = "unknown"; unknown.method_id = "#2";
    expect_origin_error([&] { sdk.handle_origin_execute(unknown); }, "outcome_unknown", "unknown");
    expect_origin_error([&] { sdk.handle_origin_execute(unknown); }, "outcome_unknown", "unknown");
    assert(unknown_effects == 1);
    sdk.complete_step("unknown", true, {{"reconciled", true}});
    assert(sdk.handle_origin_execute(unknown).state == "succeeded" && unknown_effects == 1);
    auto cancel = request; cancel.kind = "cancel"; cancel.execution_id = "absent";
    expect_origin_error([&] { sdk.handle_origin_execute(cancel); }, "not_found");

    OriginExecuteRequest chat{"audit", 1, "deliver_chat", "chat", {}, {},
        {{"audience", "player"}, {"text", "hello"}, {"ai_provenance", true}}};
    expect_origin_error([&] { sdk.handle_origin_execute(chat); }, "unavailable");
    sdk.bind_chat_handler([&](const std::string& audience, const std::string& text, bool ai) {
        assert(audience == "player" && text == "hello" && ai); ++chats;
    });
    assert(sdk.handle_origin_execute(chat).state == "succeeded");
    assert(sdk.handle_origin_execute(chat).state == "succeeded" && chats == 1);

    sdk.register_capability({"#3", "sustained", "", {"companion"}, {}, true, {}, "allow"},
        [](const std::string&, const JsonObject&, const std::string&) { return EffectOutcome::StartedExecuting(); });
    auto sustained = request; sustained.execution_id = "pending"; sustained.method_id = "#3";
    assert(sdk.handle_origin_execute(sustained).state == "executing");
    fail_sync = true;
    try { sdk.complete_step("pending", true); assert(false); } catch (const std::runtime_error&) {}
    try { sdk.flush_full_sync(); assert(false); } catch (const std::runtime_error&) {}
    fail_sync = false;
    sdk.flush_full_sync();
    assert(std::get<JsonArray>(frames.back().at("settled_executions").data).size() == 1);
    assert(!sdk.flush_dirty_sync());

    http::LoopbackExecuteListener listener(sdk);
    auto exchange = [&](const JsonObject& payload, const std::string& path = "/g2a/v1/origin/execute",
                        const std::string& version = "0.0.1") {
        auto socket = http::detail::connect_ipv4("127.0.0.1", listener.bound_port());
        assert(socket != http::detail::kInvalidSocket);
        const auto body = jcs::canonicalize_utf8(JsonObject{{"g2a_version", version}, {"request_id", "audit"},
            {"timestamp_ms", 1}, {"operation", "origin.execute"}, {"payload", payload}});
        const auto wire = "POST " + path + " HTTP/1.1\r\nContent-Length: " + std::to_string(body.size()) +
            "\r\nConnection: close\r\n\r\n" + body;
        assert(http::detail::send_all(socket, wire.data(), wire.size()));
        std::string leftover;
        http::detail::HttpRawMessage response;
        assert(http::detail::read_http_message(socket, leftover, response));
        http::detail::close_socket(socket);
        return response;
    };
    JsonObject payload{{"slot_id", "audit"}, {"epoch", 1}, {"kind", "invoke"}, {"execution_id", "http"},
                       {"method_id", "#1"}, {"actor", "companion"}, {"args", JsonObject{}}};
    fail_sync = true;
    auto response = exchange(payload);
    assert(response.first_line.find(" 200 ") != std::string::npos);
    assert(response.body.find("\"accepted\"") != std::string::npos);
    assert(response.body.find("\"succeeded\"") != std::string::npos);
    fail_sync = false;
    response = exchange(payload, "/wrong");
    assert(response.first_line.find(" 400 ") != std::string::npos);
    response = exchange(payload, "/g2a/v1/origin/execute", "9.0.0");
    assert(response.body.find("unsupported_version") != std::string::npos);
    payload["args"] = 2;
    response = exchange(payload);
    assert(response.first_line.find(" 400 ") != std::string::npos);
    payload["args"] = JsonObject{};
    payload["slot_id"] = "other";
    response = exchange(payload);
    assert(response.first_line.find(" 404 ") != std::string::npos);
    assert(effects == 2);

    const auto start = std::chrono::steady_clock::now();
    http::detail::SocketHandle idle;
    {
        http::LoopbackExecuteListener temporary(sdk);
        idle = http::detail::connect_ipv4("127.0.0.1", temporary.bound_port());
        assert(idle != http::detail::kInvalidSocket);
        const std::string incomplete = "POST /g2a/v1/origin/execute HTTP/1.1\r\nContent-Length: 100\r\n\r\n";
        assert(http::detail::send_all(idle, incomplete.data(), incomplete.size()));
    }
    http::detail::close_socket(idle);
    assert(std::chrono::steady_clock::now() - start < std::chrono::seconds(3));
}
