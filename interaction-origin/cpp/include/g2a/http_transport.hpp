#pragma once

#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <map>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/socket.h>
#include <unistd.h>
#endif

#include "origin_sdk.hpp"

namespace g2a::http {

inline constexpr const char* kPullExecuteSentinel = "pull://origin.execute";

namespace detail {

#ifdef _WIN32
using SocketHandle = SOCKET;
inline constexpr SocketHandle kInvalidSocket = INVALID_SOCKET;
inline void close_socket(SocketHandle s) {
    if (s != INVALID_SOCKET) ::closesocket(s);
}
struct WinsockInitializer {
    WinsockInitializer() {
        WSADATA wsa{};
        (void)::WSAStartup(MAKEWORD(2, 2), &wsa);
    }
};
inline void ensure_socket_subsystem() {
    static WinsockInitializer init;
    (void)init;
}
#else
using SocketHandle = int;
inline constexpr SocketHandle kInvalidSocket = -1;
inline void close_socket(SocketHandle s) {
    if (s >= 0) ::close(s);
}
inline void ensure_socket_subsystem() {}
#endif

inline void shutdown_socket(SocketHandle s) {
    if (s == kInvalidSocket) return;
#ifdef _WIN32
    (void)::shutdown(s, SD_BOTH);
#else
    (void)::shutdown(s, SHUT_RDWR);
#endif
}

inline void set_socket_timeout(SocketHandle s) {
#ifdef _WIN32
    DWORD timeout = 5000;
#else
    timeval timeout{5, 0};
#endif
    (void)::setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&timeout), sizeof(timeout));
    (void)::setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&timeout), sizeof(timeout));
}

inline int64_t unix_ms() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::system_clock::now().time_since_epoch())
        .count();
}

inline bool constant_time_equals(const std::string& a, const std::string& b) {
    if (a.size() != b.size()) return false;
    unsigned char diff = 0;
    for (size_t i = 0; i < a.size(); ++i) {
        diff |= static_cast<unsigned char>(a[i]) ^ static_cast<unsigned char>(b[i]);
    }
    return diff == 0;
}

struct ParsedHttpUrl {
    std::string host;
    uint16_t port = 80;
    std::string base_path;
};

inline ParsedHttpUrl parse_http_url(const std::string& raw_url) {
    if (raw_url.find_first_of("\r\n\t ") != std::string::npos)
        throw std::invalid_argument("Whitespace in HTTP URL");
    std::string s = raw_url;
    while (!s.empty() && s.back() == '/') s.pop_back();
    const std::string prefix = "http://";
    if (s.rfind(prefix, 0) != 0) {
        throw std::invalid_argument("Unsupported non-http URL: " + raw_url);
    }
    std::string rest = s.substr(prefix.size());
    std::string host_port = rest;
    std::string base_path;
    size_t slash = rest.find('/');
    if (slash != std::string::npos) {
        host_port = rest.substr(0, slash);
        base_path = rest.substr(slash);
    }
    ParsedHttpUrl out;
    size_t colon = host_port.rfind(':');
    if (colon != std::string::npos) {
        out.host = host_port.substr(0, colon);
        const auto port_text = host_port.substr(colon + 1);
        unsigned int port = 0;
        auto parsed = std::from_chars(port_text.data(), port_text.data() + port_text.size(), port);
        if (parsed.ec != std::errc{} || parsed.ptr != port_text.data() + port_text.size() || port == 0 || port > 65535)
            throw std::invalid_argument("Invalid HTTP port");
        out.port = static_cast<uint16_t>(port);
    } else {
        out.host = host_port;
        out.port = 80;
    }
    if (out.host == "localhost") out.host = "127.0.0.1";
    if (out.host != "127.0.0.1") throw std::invalid_argument("HTTP transport requires loopback IPv4");
    out.base_path = std::move(base_path);
    return out;
}

inline SocketHandle connect_ipv4(const std::string& ip, uint16_t port) {
    ensure_socket_subsystem();
    SocketHandle sock = ::socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (sock == kInvalidSocket) return kInvalidSocket;
    set_socket_timeout(sock);

    int one = 1;
    (void)::setsockopt(sock, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char*>(&one), sizeof(one));

    sockaddr_in addr{};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port);
    if (::inet_pton(AF_INET, ip.c_str(), &addr.sin_addr) != 1) {
        close_socket(sock);
        return kInvalidSocket;
    }
    if (::connect(sock, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) != 0) {
        close_socket(sock);
        return kInvalidSocket;
    }
    return sock;
}

inline bool send_all(SocketHandle sock, const char* data, size_t len) {
    size_t sent = 0;
    while (sent < len) {
#ifdef _WIN32
        int n = ::send(sock, data + sent, static_cast<int>(len - sent), 0);
#else
        ssize_t n = ::send(sock, data + sent, len - sent,
#ifdef MSG_NOSIGNAL
                           MSG_NOSIGNAL
#else
                           0
#endif
        );
#endif
        if (n <= 0) return false;
        sent += static_cast<size_t>(n);
    }
    return true;
}

inline std::string to_lower_ascii(std::string s) {
    for (char& c : s) {
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
    }
    return s;
}

inline std::string trim_ascii(const std::string& s) {
    size_t a = 0;
    while (a < s.size() && (s[a] == ' ' || s[a] == '\t' || s[a] == '\r' || s[a] == '\n')) ++a;
    size_t b = s.size();
    while (b > a && (s[b - 1] == ' ' || s[b - 1] == '\t' || s[b - 1] == '\r' || s[b - 1] == '\n')) --b;
    return s.substr(a, b - a);
}

struct HttpRawMessage {
    std::string first_line;
    std::map<std::string, std::string> headers;
    std::string body;
};

inline bool read_http_message(SocketHandle sock, std::string& leftover, HttpRawMessage& out) {
    char buf[4096];
    size_t hdr_end = std::string::npos;
    while ((hdr_end = leftover.find("\r\n\r\n")) == std::string::npos) {
        if (leftover.size() > 65536) return false;
#ifdef _WIN32
        int n = ::recv(sock, buf, sizeof(buf), 0);
#else
        ssize_t n = ::recv(sock, buf, sizeof(buf), 0);
#endif
        if (n <= 0) return false;
        leftover.append(buf, static_cast<size_t>(n));
    }

    if (hdr_end > 65536) return false;
    std::string hdr_block = leftover.substr(0, hdr_end);
    leftover.erase(0, hdr_end + 4);

    out.headers.clear();
    size_t line_start = 0;
    bool first = true;
    while (line_start < hdr_block.size()) {
        size_t nl = hdr_block.find("\r\n", line_start);
        std::string ln = (nl == std::string::npos)
                             ? hdr_block.substr(line_start)
                             : hdr_block.substr(line_start, nl - line_start);
        if (first) {
            out.first_line = ln;
            first = false;
        } else {
            size_t colon = ln.find(':');
            if (colon == std::string::npos) return false;
            auto name = to_lower_ascii(trim_ascii(ln.substr(0, colon)));
            if (name.empty() || !out.headers.emplace(name, trim_ascii(ln.substr(colon + 1))).second) return false;
        }
        if (nl == std::string::npos) break;
        line_start = nl + 2;
    }

    size_t content_len = 0;
    if (out.headers.count("transfer-encoding")) return false;
    auto cl_it = out.headers.find("content-length");
    if (cl_it != out.headers.end()) {
        const auto& text = cl_it->second;
        const auto parsed = std::from_chars(text.data(), text.data() + text.size(), content_len);
        if (parsed.ec != std::errc{} || parsed.ptr != text.data() + text.size() || content_len > (4u << 20)) return false;
    }
    while (leftover.size() < content_len) {
#ifdef _WIN32
        int n = ::recv(sock, buf, sizeof(buf), 0);
#else
        ssize_t n = ::recv(sock, buf, sizeof(buf), 0);
#endif
        if (n <= 0) return false;
        leftover.append(buf, static_cast<size_t>(n));
    }
    out.body = leftover.substr(0, content_len);
    leftover.erase(0, content_len);
    return true;
}

inline OriginExecuteRequest parse_execute_payload(const JsonObject& p) {
    OriginExecuteRequest req;
    req.slot_id = std::get<std::string>(p.at("slot_id").data);
    auto epoch = schema_detail::as_int(p.at("epoch"));
    if (!epoch || *epoch < 1 || *epoch > 9007199254740991LL) throw std::invalid_argument("epoch must be a positive safe integer");
    req.epoch = *epoch;
    req.kind = std::get<std::string>(p.at("kind").data);
    req.execution_id = std::get<std::string>(p.at("execution_id").data);
    if (auto it = p.find("method_id"); it != p.end()) {
        if (!it->second.is_null()) req.method_id = std::get<std::string>(it->second.data);
    }
    if (auto it = p.find("actor"); it != p.end()) {
        if (!it->second.is_null()) req.actor = std::get<std::string>(it->second.data);
    }
    if (auto it = p.find("args"); it != p.end()) {
        req.args = std::get<JsonObject>(it->second.data);
    } else if (req.kind == "invoke" || req.kind == "deliver_chat") {
        throw std::invalid_argument("args is required");
    }
    return req;
}

} // namespace detail

// Persistent HTTP/1.1 Keep-Alive client posting Origin Interface frames to Intelligent Hub.
class HttpHubTransportClient {
public:
    explicit HttpHubTransportClient(const std::string& hub_origin_url, std::string shared_token = "")
        : parsed_(detail::parse_http_url(hub_origin_url)),
          shared_token_(std::move(shared_token)) {
        if (shared_token_.find_first_of("\r\n") != std::string::npos) throw std::invalid_argument("Invalid shared token");
    }

    ~HttpHubTransportClient() {
        std::lock_guard<std::mutex> lk(mu_);
        detail::close_socket(sock_);
        sock_ = detail::kInvalidSocket;
    }

    HttpHubTransportClient(const HttpHubTransportClient&) = delete;
    HttpHubTransportClient& operator=(const HttpHubTransportClient&) = delete;

    void post_to_hub(const std::string& operation, const JsonValue& payload) {
        std::lock_guard<std::mutex> lk(mu_);
        ++seq_;
        JsonObject env;
        env.emplace("g2a_version", std::string(OriginSdk::kWireVersion));
        env.emplace("request_id", "cpp-orig-" + std::to_string(seq_));
        env.emplace("timestamp_ms", detail::unix_ms());
        env.emplace("operation", operation);
        env.emplace("payload", payload);
        env.emplace("extensions", JsonObject{});

        std::string body = jcs::canonicalize_utf8(env);
        std::string path = parsed_.base_path + "/g2a/v1/origin";
        std::string req = "POST " + path + " HTTP/1.1\r\n"
                        + "Host: " + parsed_.host + ":" + std::to_string(parsed_.port) + "\r\n"
                        + "Content-Type: application/json\r\n"
                        + "Connection: keep-alive\r\n";
        if (!shared_token_.empty()) {
            req += "Authorization: Bearer " + shared_token_ + "\r\n";
        }
        req += "Content-Length: " + std::to_string(body.size()) + "\r\n\r\n";

        for (int attempt = 0; attempt < 2; ++attempt) {
            if (sock_ == detail::kInvalidSocket) {
                sock_ = detail::connect_ipv4(parsed_.host, parsed_.port);
                leftover_.clear();
                if (sock_ == detail::kInvalidSocket) {
                    if (attempt == 1) throw std::runtime_error("Failed to connect to Intelligent Hub");
                    continue;
                }
            }
            if (!detail::send_all(sock_, req.data(), req.size()) ||
                !detail::send_all(sock_, body.data(), body.size())) {
                detail::close_socket(sock_);
                sock_ = detail::kInvalidSocket;
                if (attempt == 1) throw std::runtime_error("Failed writing HTTP request to Hub");
                continue;
            }
            detail::HttpRawMessage resp;
            if (!detail::read_http_message(sock_, leftover_, resp)) {
                detail::close_socket(sock_);
                sock_ = detail::kInvalidSocket;
                if (attempt == 1) throw std::runtime_error("Failed reading HTTP reply from Hub");
                continue;
            }
            auto conn_it = resp.headers.find("connection");
            if (conn_it != resp.headers.end() && detail::to_lower_ascii(conn_it->second) == "close") {
                detail::close_socket(sock_);
                sock_ = detail::kInvalidSocket;
            }
            if (resp.first_line.find(" 200 ") == std::string::npos) {
                throw std::runtime_error("Hub rejected Origin frame: " + resp.first_line + " " + resp.body);
            }
            return;
        }
    }

private:
    detail::ParsedHttpUrl parsed_;
    std::string shared_token_;
    std::mutex mu_;
    detail::SocketHandle sock_ = detail::kInvalidSocket;
    std::string leftover_;
    uint64_t seq_ = 0;
};

// Persistent HTTP/1.1 Keep-Alive loopback execute listener for C++17 / Unreal Game Hosts.
class LoopbackExecuteListener {
public:
    using ExecuteFn = std::function<OriginExecuteReply(const OriginExecuteRequest&)>;
    explicit LoopbackExecuteListener(OriginSdk& sdk, uint16_t port = 0, std::string shared_token = "", ExecuteFn execute = {})
        : execute_(execute ? std::move(execute) : ExecuteFn([&sdk](const OriginExecuteRequest& req) { return sdk.handle_origin_execute(req); })),
          shared_token_(std::move(shared_token)) {
        detail::ensure_socket_subsystem();
        listen_sock_ = ::socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
        if (listen_sock_ == detail::kInvalidSocket) {
            throw std::runtime_error("Failed to create loopback TCP socket");
        }
        sockaddr_in addr{};
        addr.sin_family = AF_INET;
        addr.sin_port = htons(port);
        (void)::inet_pton(AF_INET, "127.0.0.1", &addr.sin_addr);
        if (::bind(listen_sock_, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) != 0 ||
            ::listen(listen_sock_, 16) != 0) {
            detail::close_socket(listen_sock_);
            throw std::runtime_error("Failed to bind/listen on 127.0.0.1");
        }
        sockaddr_in bound{};
#ifdef _WIN32
        int len = sizeof(bound);
#else
        socklen_t len = sizeof(bound);
#endif
        (void)::getsockname(listen_sock_, reinterpret_cast<sockaddr*>(&bound), &len);
        bound_port_ = ntohs(bound.sin_port);
        execute_url_ = "http://127.0.0.1:" + std::to_string(bound_port_) + "/g2a/v1/origin/execute";
        accept_thread_ = std::thread([this]() { accept_loop(); });
    }

    ~LoopbackExecuteListener() {
        stop_.store(true);
        detail::shutdown_socket(listen_sock_);
        detail::SocketHandle wake = detail::connect_ipv4("127.0.0.1", bound_port_);
        detail::close_socket(wake);
        if (accept_thread_.joinable()) accept_thread_.join();
        detail::close_socket(listen_sock_);
        for (auto& worker : workers_) {
            std::lock_guard<std::mutex> lock(worker->mu);
            detail::shutdown_socket(worker->socket);
        }
        for (auto& worker : workers_) if (worker->thread.joinable()) worker->thread.join();
    }

    LoopbackExecuteListener(const LoopbackExecuteListener&) = delete;
    LoopbackExecuteListener& operator=(const LoopbackExecuteListener&) = delete;

    const std::string& execute_url() const { return execute_url_; }
    uint16_t bound_port() const { return bound_port_; }

private:
    struct ClientWorker {
        std::mutex mu;
        detail::SocketHandle socket = detail::kInvalidSocket;
        std::atomic<bool> done{false};
        std::thread thread;
    };

    void accept_loop() {
        while (!stop_.load()) {
            detail::SocketHandle cli = ::accept(listen_sock_, nullptr, nullptr);
            if (cli == detail::kInvalidSocket) break;
            if (stop_.load()) {
                detail::close_socket(cli);
                break;
            }
            for (auto it = workers_.begin(); it != workers_.end();) {
                if ((*it)->done.load()) {
                    (*it)->thread.join();
                    it = workers_.erase(it);
                } else ++it;
            }
            if (workers_.size() >= 32) { detail::close_socket(cli); continue; }
            auto worker = std::make_shared<ClientWorker>();
            worker->socket = cli;
            workers_.push_back(worker);
            try {
                worker->thread = std::thread([this, worker, cli]() {
                    try { handle_client(cli); } catch (...) { /* Close malformed or interrupted connections. */ }
                    std::lock_guard<std::mutex> lock(worker->mu);
                    detail::close_socket(worker->socket);
                    worker->socket = detail::kInvalidSocket;
                    worker->done.store(true);
                });
            } catch (...) {
                detail::close_socket(cli);
                workers_.pop_back();
            }
        }
    }

    void handle_client(detail::SocketHandle cli) {
        int one = 1;
        detail::set_socket_timeout(cli);
        (void)::setsockopt(cli, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char*>(&one), sizeof(one));
        std::string leftover;
        while (!stop_.load()) {
            detail::HttpRawMessage msg;
            if (!detail::read_http_message(cli, leftover, msg)) break;
            bool want_close = false;
            if (auto it = msg.headers.find("connection"); it != msg.headers.end()) {
                want_close = (detail::to_lower_ascii(it->second) == "close");
            }

            if (!shared_token_.empty()) {
                std::string expected = "Bearer " + shared_token_;
                auto auth_it = msg.headers.find("authorization");
                if (auth_it == msg.headers.end() || !detail::constant_time_equals(auth_it->second, expected)) {
                    write_reply(cli, 401, "", "not_accepted", JsonNull{}, "unauthenticated", "Invalid Origin token", want_close);
                    if (want_close) break;
                    continue;
                }
            }

            std::string req_id;
            bool dispatched = false;
            try {
                if (msg.first_line != "POST /g2a/v1/origin/execute HTTP/1.1")
                    throw OriginRequestError("invalid_request", 400, "Expected POST /g2a/v1/origin/execute");
                JsonValue root = jcs::parse_strict_json(msg.body);
                const auto& obj = std::get<JsonObject>(root.data);
                req_id = std::get<std::string>(obj.at("request_id").data);
                if (req_id.empty()) throw std::invalid_argument("request_id is required");
                if (std::get<std::string>(obj.at("g2a_version").data) != OriginSdk::kWireVersion)
                    throw OriginRequestError("unsupported_version", 400, "Unsupported G2A version");
                if (!schema_detail::as_int(obj.at("timestamp_ms"))) throw std::invalid_argument("Invalid timestamp_ms");
                if (auto ext = obj.find("extensions"); ext != obj.end()) (void)std::get<JsonObject>(ext->second.data);
                std::string op = std::get<std::string>(obj.at("operation").data);
                if (op != "origin.execute") {
                    write_reply(cli, 400, req_id, "not_accepted", JsonNull{}, "invalid_request", "Expected origin.execute", want_close);
                } else {
                    const auto& p_obj = std::get<JsonObject>(obj.at("payload").data);
                    const auto request = detail::parse_execute_payload(p_obj);
                    dispatched = true;
                    OriginExecuteReply rep = execute_(request);
                    write_reply(cli, 200, req_id, "accepted", rep.to_json(), "", "", want_close);
                }
            } catch (const OriginRequestError& ex) {
                write_reply(cli, ex.status, req_id, ex.acceptance, JsonNull{}, ex.code, ex.what(), want_close);
            } catch (const std::exception& ex) {
                write_reply(cli, dispatched ? 504 : 400, req_id, dispatched ? "unknown" : "not_accepted",
                            JsonNull{}, dispatched ? "outcome_unknown" : "invalid_request", ex.what(), want_close);
            }
            if (want_close) break;
        }
    }

    static void write_reply(
        detail::SocketHandle cli,
        int status,
        const std::string& req_id,
        const std::string& acceptance,
        const JsonValue& result,
        const std::string& err_code,
        const std::string& err_msg,
        bool close_conn) {
        JsonObject env;
        env.emplace("g2a_version", std::string(OriginSdk::kWireVersion));
        env.emplace("request_id", req_id);
        env.emplace("timestamp_ms", detail::unix_ms());
        env.emplace("acceptance", acceptance);
        env.emplace("result", result);
        if (err_code.empty()) {
            env.emplace("error", JsonNull{});
        } else {
            JsonObject e;
            e.emplace("code", err_code);
            e.emplace("http_status", static_cast<int64_t>(status));
            e.emplace("message", err_msg);
            env.emplace("error", std::move(e));
        }
        std::string payload = jcs::canonicalize_utf8(env);
        std::string head = "HTTP/1.1 " + std::to_string(status) + (status == 200 ? " OK\r\n" : " Error\r\n")
                         + "Content-Type: application/json\r\n"
                         + "Content-Length: " + std::to_string(payload.size()) + "\r\n"
                         + "Connection: " + std::string(close_conn ? "close" : "keep-alive") + "\r\n\r\n";
        (void)detail::send_all(cli, head.data(), head.size());
        (void)detail::send_all(cli, payload.data(), payload.size());
    }

    ExecuteFn execute_;
    std::string shared_token_;
    detail::SocketHandle listen_sock_ = detail::kInvalidSocket;
    uint16_t bound_port_ = 0;
    std::string execute_url_;
    std::atomic<bool> stop_{false};
    std::thread accept_thread_;
    std::vector<std::shared_ptr<ClientWorker>> workers_;
};

// One-step RAII C++17 Origin Host managing Hub discovery, Keep-Alive transport, loopback listener, & offline teardown.
class ScopedOriginHost {
public:
    ScopedOriginHost(
        std::string slot_id,
        const std::function<void(OriginSdk&)>& setup_fn,
        const std::string& hub_origin_url = "auto",
        const std::string& fallback_url = "http://127.0.0.1:19210",
        const std::string& shared_token = "",
        std::string role_kind = "companion",
        std::string billing_mode = "player_metered") {
        std::string resolved = hub_origin_url;
        if (hub_origin_url == "auto") {
            try {
                resolved = OriginSdk::discover_local_hub_origin_url();
            } catch (...) {
                resolved = fallback_url;
            }
        }
        transport_ = std::make_unique<HttpHubTransportClient>(resolved, shared_token);
        const bool independent_npc = role_kind == "independent_npc";
        sdk_ = std::make_unique<OriginSdk>(
            std::move(slot_id),
            [this](const std::string& op, const JsonValue& p) { transport_->post_to_hub(op, p); },
            std::move(role_kind),
            std::move(billing_mode));
        sdk_->bind_actor_subject("companion");
        if (!independent_npc) sdk_->bind_actor_subject("player");
        listener_ = std::make_unique<LoopbackExecuteListener>(*sdk_, 0, shared_token);
        if (setup_fn) setup_fn(*sdk_);
        sdk_->publish_capabilities_and_baseline(listener_->execute_url());
    }

    ~ScopedOriginHost() {
        listener_.reset();
        if (sdk_) {
            try { sdk_->report_player_presence(false, 0); } catch (...) {}
        }
        sdk_.reset();
        transport_.reset();
    }

    ScopedOriginHost(const ScopedOriginHost&) = delete;
    ScopedOriginHost& operator=(const ScopedOriginHost&) = delete;

    OriginSdk& sdk() { return *sdk_; }
    const std::string& execute_url() const { return listener_->execute_url(); }

private:
    std::unique_ptr<HttpHubTransportClient> transport_;
    std::unique_ptr<OriginSdk> sdk_;
    std::unique_ptr<LoopbackExecuteListener> listener_;
};

} // namespace g2a::http
