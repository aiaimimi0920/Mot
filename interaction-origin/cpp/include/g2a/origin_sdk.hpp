#pragma once

#include "origin_types.hpp"
#include "origin_targets.hpp"

#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wmaybe-uninitialized"
#endif

namespace g2a {

// Header-only C++17 Interaction Origin SDK for Unreal Engine & Custom C++ Game Hosts (G2A V0.0.1).
class OriginSdk {
public:
    static constexpr const char* kWireVersion = "0.0.1";
    static constexpr size_t kMaxCandidateTargets = target_detail::kMaxCandidateTargets;
    static constexpr size_t kMaxExecutionLedger = 512;

    OriginSdk(
        std::string slot_id,
        TransportPostFn transport,
        std::string role_kind = "companion",
        std::string billing_mode = "player_metered",
        std::string room_id = "",
        std::string faction_id = "")
        : slot_id_(std::move(slot_id)),
          role_kind_(std::move(role_kind)),
          billing_mode_(std::move(billing_mode)),
          room_id_(std::move(room_id)),
          faction_id_(std::move(faction_id)),
          transport_(std::move(transport)) {}

    static std::string discover_local_hub_origin_url(const std::string& explicit_manifest_path = "") {
        std::string path = explicit_manifest_path;
        if (path.empty()) {
            if (const char* env = std::getenv("G2A_HUB_RUNTIME_FILE"); env && *env) {
                path = env;
            } else if (const char* local_app = std::getenv("LOCALAPPDATA"); local_app && *local_app) {
                path = std::string(local_app) + "\\G2A\\hub.runtime.json";
            } else if (const char* home = std::getenv("HOME"); home && *home) {
                path = std::string(home) + "/.g2a/hub.runtime.json";
            }
        }
        std::ifstream ifs(path);
        if (!ifs) throw std::runtime_error("Local Hub runtime manifest not found: " + path);
        std::ostringstream ss;
        ss << ifs.rdbuf();
        JsonValue root = jcs::parse_strict_json(ss.str());
        const auto* obj = std::get_if<JsonObject>(&root.data);
        if (!obj || obj->find("origin_url") == obj->end()) {
            throw std::runtime_error("Missing origin_url in Hub runtime manifest");
        }
        return std::get<std::string>(obj->at("origin_url").data);
    }

    void register_capability(CapabilityEntry def, DomainEffectFn handler) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (role_kind_ == "independent_npc") {
            def.permitted_actors.erase(
                std::remove(def.permitted_actors.begin(), def.permitted_actors.end(), "player"),
                def.permitted_actors.end());
        }
        std::string id = def.method_id;
        capabilities_[id] = {std::move(def), std::move(handler)};
    }

    void bind_actor_subject(const std::string& actor) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        actors_[actor] = true;
    }

    void bind_chat_handler(ChatDeliveryFn handler) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        chat_handler_ = std::move(handler);
    }

    // An accepted effect remains accepted when publishing its follow-up view fails.
    std::optional<std::string> last_sync_error() const {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        return last_sync_error_;
    }

    void bind_state_module(
        const std::string& name,
        std::function<JsonObject()> snapshot_fn,
        std::function<std::vector<ActiveMethodGrant>()> grants_fn) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        modules_[name] = {std::move(snapshot_fn), std::move(grants_fn)};
    }

    void attach_extension_data(const std::string& extension_name, JsonObject data, bool flush = false) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        extensions_data_[extension_name] = std::move(data);
        if (flush) flush_dirty_sync(false);
    }

    void attach_visual_frame(JsonObject visual_ref, bool flush = false) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        visual_ref_ = std::move(visual_ref);
        if (flush) flush_dirty_sync(false);
    }

    void attach_audio_segment(JsonObject audio_ref, bool flush = false) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        audio_ref_ = std::move(audio_ref);
        if (flush) flush_dirty_sync(false);
    }

    void set_allowed_timeline_tags(std::vector<std::string> tags, bool flush = false) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        allowed_timeline_tags_ = std::move(tags);
        if (flush) flush_dirty_sync(true);
    }

    struct OriginMetrics {
        int64_t frames_synced = 0;
        int64_t zero_change_skips = 0;
        int64_t steps_executed = 0;
        int64_t steps_settled_batch = 0;
        int64_t steps_cancelled = 0;
    };

    OriginMetrics metrics() const {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        return metrics_;
    }

    void publish_capabilities_and_baseline(
        const std::string& execute_url = "",
        bool disabled = false,
        int64_t max_sessions = 0,
        int64_t shared_cooldown_ms = 0,
        const std::vector<std::string>& allowlisted_cores = {},
        const std::string& allowlist_criteria_url = "") {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        JsonArray defs;
        for (const auto& [_, reg] : capabilities_) {
            defs.push_back(reg.def.to_json());
        }
        std::string cap_digest = jcs::digest_sha256("g2a.cap.v1", defs);
        JsonObject cap_payload{
            {"slot_id", slot_id_},
            {"role_kind", role_kind_},
            {"billing_mode", billing_mode_},
            {"origin_execute_url", execute_url},
            {"capability_table_digest", cap_digest},
            {"capabilities", defs},
        };
        if (disabled) cap_payload["disabled"] = true;
        if (max_sessions > 0) cap_payload["max_sessions"] = max_sessions;
        if (shared_cooldown_ms > 0) cap_payload["shared_cooldown_ms"] = shared_cooldown_ms;
        if (!allowlisted_cores.empty()) {
            JsonArray allow_arr;
            for (const auto& c : allowlisted_cores) allow_arr.emplace_back(c);
            cap_payload["allowlisted_cores"] = std::move(allow_arr);
        }
        if (!allowlist_criteria_url.empty()) cap_payload["allowlist_criteria_url"] = allowlist_criteria_url;
        if (!room_id_.empty()) cap_payload["room_id"] = room_id_;
        if (!faction_id_.empty()) cap_payload["faction_id"] = faction_id_;
        last_cap_payload_ = cap_payload;
        transport_("origin.capabilities", cap_payload);
        flush_full_sync();
    }

    bool flush_dirty_sync(bool significant_event = false) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (sync_in_progress_) return false;
        if (!sync_enabled_ && pending_settled_.empty()) return false;
        if (full_sync_required_) { flush_full_sync(); return true; }
        SyncGuard guard(sync_in_progress_);

        auto [brief, grants] = collect_view();
        JsonObject ext_obj;
        for (const auto& [k, v] : extensions_data_) ext_obj.emplace(k, v);
        JsonValue digest_doc = build_digest_doc(brief, ext_obj);
        std::string brief_digest = jcs::digest_sha256("g2a.brief.v1", digest_doc);

        std::map<std::pair<std::string, std::string>, std::string> cur_canon;
        JsonArray upserted, removed;
        for (const auto& [key, g] : grants) {
            JsonValue g_json = g.to_json();
            std::string canon = jcs::canonicalize_utf8(g_json);
            cur_canon[key] = canon;
            auto it = last_sent_methods_.find(key);
            if (it == last_sent_methods_.end() || it->second != canon) {
                upserted.push_back(std::move(g_json));
            }
        }
        for (const auto& [key, _] : last_sent_methods_) {
            if (cur_canon.find(key) == cur_canon.end()) {
                JsonObject rem_entry;
                rem_entry.emplace("method_id", key.first);
                rem_entry.emplace("actor", key.second);
                removed.emplace_back(std::move(rem_entry));
            }
        }

        std::vector<OriginExecuteReply> settled_backup = pending_settled_;
        JsonArray settled_arr;
        for (const auto& s : pending_settled_) settled_arr.push_back(s.to_json());

        if (brief_digest == last_brief_digest_ && upserted.empty() && removed.empty() && settled_arr.empty()) {
            metrics_.zero_change_skips++;
            return false;
        }

        int64_t prev_rev = current_rev_;

        JsonObject frame{
            {"slot_id", slot_id_},
            {"epoch", current_epoch_},
            {"rev", prev_rev + 1},
            {"base_rev", prev_rev},
            {"mode", "delta"},
            {"significant_event", significant_event},
            {"state_brief", brief},
            {"upserted_methods", upserted},
            {"removed_methods", removed},
            {"settled_executions", settled_arr},
        };
        append_optional_sync_fields(frame, std::move(ext_obj));
        try {
            transport_("origin.sync", frame);
        } catch (const std::exception& ex) {
            std::string msg(ex.what());
            if (msg.find("stale_context") != std::string::npos || msg.find(" 409 ") != std::string::npos || msg.find("not_found") != std::string::npos) {
                if (last_cap_payload_.has_value()) {
                    transport_("origin.capabilities", *last_cap_payload_);
                }
                guard.release();
                flush_full_sync();
                return true;
            }
            throw;
        }
        current_rev_ = prev_rev + 1;
        last_brief_digest_ = std::move(brief_digest);
        last_sent_methods_ = std::move(cur_canon);
        pending_settled_.erase(pending_settled_.begin(), pending_settled_.begin() + settled_backup.size());
        last_sync_error_.reset();
        metrics_.frames_synced++;
        return true;
    }

    void flush_full_sync() {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (sync_in_progress_) throw std::logic_error("Reentrant full sync");
        SyncGuard guard(sync_in_progress_);
        auto [brief, grants] = collect_view();
        const int64_t next_rev = current_rev_ + 1;
        JsonObject ext_obj;
        for (const auto& [k, v] : extensions_data_) ext_obj.emplace(k, v);
        std::string next_digest = jcs::digest_sha256("g2a.brief.v1", build_digest_doc(brief, ext_obj));
        std::map<std::pair<std::string, std::string>, std::string> next_methods;
        JsonArray upserted;
        for (const auto& [key, g] : grants) {
            JsonValue g_json = g.to_json();
            next_methods[key] = jcs::canonicalize_utf8(g_json);
            upserted.push_back(std::move(g_json));
        }
        std::vector<OriginExecuteReply> settled_backup = pending_settled_;
        JsonArray settled_arr;
        for (const auto& s : pending_settled_) settled_arr.push_back(s.to_json());

        JsonObject frame{
            {"slot_id", slot_id_},
            {"epoch", current_epoch_},
            {"rev", next_rev},
            {"mode", "full"},
            {"significant_event", true},
            {"state_brief", brief},
            {"upserted_methods", upserted},
            {"removed_methods", JsonArray{}},
            {"settled_executions", settled_arr},
        };
        append_optional_sync_fields(frame, std::move(ext_obj));
        transport_("origin.sync", frame);
        current_rev_ = next_rev;
        last_brief_digest_ = std::move(next_digest);
        last_sent_methods_ = std::move(next_methods);
        pending_settled_.erase(pending_settled_.begin(), pending_settled_.begin() + settled_backup.size());
        last_sync_error_.reset();
        full_sync_required_ = false;
        metrics_.frames_synced++;
    }

    OriginExecuteReply handle_origin_execute(const OriginExecuteRequest& req) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (req.slot_id != slot_id_) throw OriginRequestError("not_found", 404, "Unknown slot");
        if (req.execution_id.empty()) throw OriginRequestError("invalid_request", 400, "execution_id is required");
        if (req.epoch != current_epoch_) throw OriginRequestError("stale_context", 409, "Invalid epoch");
        if (req.kind != "invoke" && req.kind != "cancel" && req.kind != "deliver_chat")
            throw OriginRequestError("invalid_request", 400, "Unknown execute kind");
        if (req.kind == "cancel") {
            return cancel_in_flight_step(req.execution_id);
        }
        const std::string fingerprint = jcs::canonicalize_utf8(JsonObject{
            {"epoch", req.epoch}, {"kind", req.kind}, {"method_id", req.method_id.value_or("")},
            {"actor", req.actor.value_or("")}, {"args", req.args}});
        auto led_it = ledger_.find(req.execution_id);
        if (led_it != ledger_.end()) {
            if (request_fingerprints_.at(req.execution_id) != fingerprint)
                throw OriginRequestError("conflict", 409, "execution_id reused with different content");
            if (unknown_outcomes_.count(req.execution_id))
                throw OriginRequestError("outcome_unknown", 504, "Effect outcome requires reconciliation", "unknown");
            return led_it->second;
        }
        DomainEffectFn handler;
        if (in_flight_.size() + unknown_outcomes_.size() >= kMaxExecutionLedger)
            throw OriginRequestError("resource_limit", 429, "Execution ledger is full");
        if (req.kind == "deliver_chat") {
            if (!chat_handler_) throw OriginRequestError("unavailable", 503, "No chat handler registered");
            auto audience = req.args.find("audience"), text = req.args.find("text"), provenance = req.args.find("ai_provenance");
            if (audience == req.args.end() || text == req.args.end() || provenance == req.args.end() ||
                !std::holds_alternative<std::string>(audience->second.data) ||
                !std::holds_alternative<std::string>(text->second.data) ||
                !std::holds_alternative<bool>(provenance->second.data) || !std::get<bool>(provenance->second.data))
                throw OriginRequestError("invalid_request", 400, "Chat requires audience, text and trusted ai_provenance");
            handler = [this](const std::string&, const JsonObject& args, const std::string&) {
                chat_handler_(std::get<std::string>(args.at("audience").data), std::get<std::string>(args.at("text").data), true);
                return EffectOutcome::ImmediateSucceeded();
            };
        } else {
            if (!req.method_id || req.method_id->empty() || !req.actor || req.actor->empty()) {
                throw OriginRequestError("invalid_request", 400, "method_id and actor are required");
            }
            auto cap_it = capabilities_.find(*req.method_id);
            if (cap_it == capabilities_.end()) throw OriginRequestError("invalid_arguments", 400, "Unknown method_id");
            const auto& allowed = cap_it->second.def.permitted_actors;
            if (std::find(allowed.begin(), allowed.end(), *req.actor) == allowed.end()) {
                throw OriginRequestError("permission_denied", 403, "Actor not permitted");
            }
            if (actors_.find(*req.actor) == actors_.end()) throw OriginRequestError("not_found", 404, "Actor subject not present");
            std::string schema_err = schema_detail::validate_object(req.args, cap_it->second.def.params_schema, "", 0);
            if (!schema_err.empty()) {
                throw OriginRequestError("invalid_arguments", 400, schema_err);
            }
            handler = cap_it->second.handler;
        }

        metrics_.steps_executed++;
        request_fingerprints_[req.execution_id] = fingerprint;
        store_ledger_reply({req.execution_id, "executing", std::nullopt, std::nullopt});
        EffectOutcome out;
        try {
            out = handler(req.actor.value_or(""), req.args, req.execution_id);
            if (out.kind != "succeeded" && out.kind != "failed" && out.kind != "executing")
                throw std::logic_error("Invalid EffectOutcome kind");
            (void)jcs::canonicalize_utf8(out.summary);
            (void)jcs::canonicalize_utf8(out.failure_reason);
        } catch (...) {
            unknown_outcomes_[req.execution_id] = true;
            throw OriginRequestError("outcome_unknown", 504, "Effect handler did not report a terminal outcome", "unknown");
        }
        if (out.kind == "executing") {
            in_flight_[req.execution_id] = std::move(out.cancel_fn);
            OriginExecuteReply rep{req.execution_id, "executing", std::nullopt, std::nullopt};
            store_ledger_reply(rep);
            return rep;
        }
        OriginExecuteReply rep{
            req.execution_id,
            out.kind,
            out.kind == "succeeded" ? std::optional<JsonObject>(out.summary) : std::nullopt,
            out.kind == "failed" ? std::optional<std::string>(out.failure_reason) : std::nullopt,
        };
        store_ledger_reply(rep);
        flush_after_execution();
        return rep;
    }

    void complete_step(const std::string& execution_id, bool succeeded, JsonObject summary = {}, std::string reason = "") {
        complete_steps_batch({{execution_id, succeeded, std::move(summary), std::move(reason)}});
    }

    struct StepSettlement {
        std::string execution_id;
        bool succeeded = true;
        JsonObject summary;
        std::string reason;
    };

    size_t complete_steps_batch(const std::vector<StepSettlement>& settlements) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        size_t count = 0;
        for (const auto& s : settlements) {
            if (!in_flight_.count(s.execution_id) && !unknown_outcomes_.count(s.execution_id)) continue;
            (void)jcs::canonicalize_utf8(s.summary);
            (void)jcs::canonicalize_utf8(s.reason);
            in_flight_.erase(s.execution_id);
            unknown_outcomes_.erase(s.execution_id);
            OriginExecuteReply rep{
                s.execution_id,
                s.succeeded ? "succeeded" : "failed",
                s.succeeded ? std::optional<JsonObject>(s.summary) : std::nullopt,
                s.succeeded ? std::nullopt : std::optional<std::string>(s.reason),
            };
            store_ledger_reply(rep);
            pending_settled_.push_back(std::move(rep));
            ++count;
        }
        if (count > 0) {
            metrics_.steps_settled_batch += static_cast<int64_t>(count);
            flush_dirty_sync(false);
        }
        return count;
    }

    OriginExecuteReply cancel_in_flight_step(const std::string& execution_id) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (unknown_outcomes_.count(execution_id))
            throw OriginRequestError("outcome_unknown", 504, "Effect outcome requires reconciliation", "unknown");
        auto it = in_flight_.find(execution_id);
        if (it != in_flight_.end()) {
            auto fn = it->second;
            try { if (fn) fn(); }
            catch (...) {
                unknown_outcomes_[execution_id] = true;
                throw OriginRequestError("outcome_unknown", 504, "Cancellation outcome requires reconciliation", "unknown");
            }
            in_flight_.erase(execution_id);
            metrics_.steps_cancelled++;
            OriginExecuteReply rep{execution_id, "cancelled", std::nullopt, "cancelled_by_hub"};
            store_ledger_reply(rep);
            pending_settled_.push_back(rep);
            flush_after_execution();
            return rep;
        }
        auto led_it = ledger_.find(execution_id);
        if (led_it != ledger_.end()) {
            if (unknown_outcomes_.count(execution_id))
                throw OriginRequestError("outcome_unknown", 504, "Effect outcome requires reconciliation", "unknown");
            return led_it->second;
        }
        throw OriginRequestError("not_found", 404, "Unknown execution");
    }

    void advance_epoch() {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        current_epoch_++;
        current_rev_ = 0;
        full_sync_required_ = true;
        last_sent_methods_.clear();
        cancel_all_in_flight("epoch_advanced");
        flush_full_sync();
    }

    void report_player_command(const std::string& command_text) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        flush_dirty_sync(true);
        transport_("origin.player_event", JsonObject{
            {"slot_id", slot_id_},
            {"kind", "player_command"},
            {"text", command_text},
        });
    }

    void report_player_presence(bool online, int64_t remaining_online_humans = 0) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        sync_enabled_ = online || remaining_online_humans > 0;
        transport_("origin.player_event", JsonObject{
            {"slot_id", slot_id_},
            {"kind", "presence_changed"},
            {"online", online},
            {"remaining_online_humans", remaining_online_humans},
        });
    }

    void report_emergency_stop() {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        cancel_all_in_flight("player_emergency_stop");
        flush_dirty_sync(false);
        transport_("origin.player_event", JsonObject{
            {"slot_id", slot_id_},
            {"kind", "emergency_stop"},
        });
    }

    void report_queue_approval(
        const std::string& session_id,
        const std::string& queue_id,
        const std::string& queue_digest,
        const std::string& fingerprint,
        bool approved) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        transport_("origin.player_event", JsonObject{
            {"slot_id", slot_id_},
            {"kind", "queue_approval"},
            {"session_id", session_id},
            {"queue_id", queue_id},
            {"queue_digest", queue_digest},
            {"fingerprint", fingerprint},
            {"approved", approved},
        });
    }

    void report_npc_host_handoff(const std::string& new_player_id) {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        if (role_kind_ != "independent_npc" || billing_mode_ != "player_metered") {
            throw std::logic_error("host_handoff is only permitted on player_metered independent_npc slots");
        }
        if (new_player_id.empty()) {
            throw std::invalid_argument("new_player_id is required");
        }
        cancel_all_in_flight("npc_host_handoff");
        sync_enabled_ = true;
        flush_dirty_sync(false);
        transport_("origin.player_event", JsonObject{
            {"slot_id", slot_id_},
            {"kind", "host_handoff"},
            {"new_player_id", new_player_id},
        });
    }

    CapabilityEntry get_capability(const std::string& id) const {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        return capabilities_.at(id).def;
    }

    bool is_step_in_flight(const std::string& execution_id) const {
        std::lock_guard<std::recursive_mutex> lk(mu_);
        return in_flight_.find(execution_id) != in_flight_.end();
    }

    class StepExecutionToken {
    public:
        StepExecutionToken(OriginSdk* sdk, std::string execution_id)
            : sdk_(sdk), execution_id_(std::move(execution_id)) {}

        const std::string& execution_id() const { return execution_id_; }
        bool is_in_flight() const { return sdk_ && sdk_->is_step_in_flight(execution_id_); }
        void complete_succeeded(JsonObject summary = {}) const {
            if (sdk_) sdk_->complete_step(execution_id_, true, std::move(summary), "");
        }
        void complete_failed(const std::string& reason) const {
            if (sdk_) sdk_->complete_step(execution_id_, false, JsonObject{}, reason);
        }

    private:
        OriginSdk* sdk_;
        std::string execution_id_;
    };

    StepExecutionToken make_step_token(const std::string& execution_id) {
        return StepExecutionToken(this, execution_id);
    }

private:
    struct SyncGuard {
        bool& active;
        explicit SyncGuard(bool& value) : active(value) { active = true; }
        void release() { active = false; }
        ~SyncGuard() { active = false; }
    };

    void flush_after_execution() {
        try { flush_dirty_sync(false); }
        catch (const std::exception& ex) { last_sync_error_ = ex.what(); }
        catch (...) { last_sync_error_ = "Unknown sync transport error"; }
    }

    struct RegCap {
        CapabilityEntry def;
        DomainEffectFn handler;
    };
    struct StateMod {
        std::function<JsonObject()> snapshot_fn;
        std::function<std::vector<ActiveMethodGrant>()> grants_fn;
    };

    void store_ledger_reply(const OriginExecuteReply& rep) {
        if (ledger_.find(rep.execution_id) == ledger_.end()) {
            ledger_order_.push_back(rep.execution_id);
        }
        ledger_[rep.execution_id] = rep;
        size_t guard = ledger_order_.size();
        while (ledger_.size() > kMaxExecutionLedger && guard-- > 0) {
            std::string oldest = std::move(ledger_order_.front());
            ledger_order_.pop_front();
            if (in_flight_.find(oldest) != in_flight_.end() || unknown_outcomes_.count(oldest)) {
                ledger_order_.push_back(std::move(oldest));
            } else {
                ledger_.erase(oldest);
                request_fingerprints_.erase(oldest);
            }
        }
    }

    void cancel_all_in_flight(const std::string& reason) {
        std::vector<std::string> active;
        active.reserve(in_flight_.size());
        for (const auto& kv : in_flight_) active.push_back(kv.first);
        bool unresolved = false;
        for (const auto& exec_id : active) {
            auto it = in_flight_.find(exec_id);
            if (it == in_flight_.end()) continue;
            if (unknown_outcomes_.count(exec_id)) { unresolved = true; continue; }
            auto fn = it->second;
            try { if (fn) fn(); }
            catch (...) { unknown_outcomes_[exec_id] = true; unresolved = true; continue; }
            in_flight_.erase(exec_id);
            OriginExecuteReply rep{exec_id, "cancelled", std::nullopt, reason};
            store_ledger_reply(rep);
            pending_settled_.push_back(std::move(rep));
        }
        if (unresolved) throw OriginRequestError("outcome_unknown", 504, "Some cancellations require reconciliation", "unknown");
    }

    std::pair<JsonObject, std::map<std::pair<std::string, std::string>, ActiveMethodGrant>> collect_view() {
        JsonObject brief;
        std::map<std::pair<std::string, std::string>, ActiveMethodGrant> grants;
        for (const auto& [name, mod] : modules_) {
            brief[name] = mod.snapshot_fn();
            for (const auto& g : mod.grants_fn()) {
                target_detail::merge_grant(grants, g);
            }
        }
        return {std::move(brief), std::move(grants)};
    }

    std::string slot_id_;
    std::string role_kind_;
    std::string billing_mode_;
    std::string room_id_;
    std::string faction_id_;
    TransportPostFn transport_;
    ChatDeliveryFn chat_handler_;
    mutable std::recursive_mutex mu_;

    int64_t current_epoch_ = 1;
    int64_t current_rev_ = 0;
    bool sync_enabled_ = true;
    bool sync_in_progress_ = false;
    bool full_sync_required_ = true;

    JsonValue build_digest_doc(const JsonObject& brief, const JsonObject& ext_obj) const {
        if (ext_obj.empty() && !visual_ref_ && !audio_ref_ && !allowed_timeline_tags_) {
            return brief;
        }
        JsonObject combined;
        combined.emplace("brief", brief);
        if (!ext_obj.empty()) combined.emplace("ext", ext_obj);
        if (visual_ref_) combined.emplace("visual", *visual_ref_);
        if (audio_ref_) combined.emplace("audio", *audio_ref_);
        if (allowed_timeline_tags_) {
            JsonArray arr;
            for (const auto& t : *allowed_timeline_tags_) arr.emplace_back(t);
            combined.emplace("timelines", std::move(arr));
        }
        return combined;
    }

    void append_optional_sync_fields(JsonObject& frame, JsonObject&& ext_obj) const {
        if (visual_ref_) frame.emplace("visual_ref", *visual_ref_);
        if (audio_ref_) frame.emplace("audio_ref", *audio_ref_);
        if (allowed_timeline_tags_) {
            JsonArray arr;
            for (const auto& t : *allowed_timeline_tags_) arr.emplace_back(t);
            frame.emplace("allowed_timeline_tags", std::move(arr));
        }
        if (!ext_obj.empty()) frame.emplace("extensions_data", std::move(ext_obj));
    }

    std::map<std::string, RegCap> capabilities_;
    std::map<std::string, bool> actors_;
    std::map<std::string, StateMod> modules_;
    std::map<std::string, JsonObject> extensions_data_;
    std::optional<JsonObject> visual_ref_;
    std::optional<JsonObject> audio_ref_;
    std::optional<std::vector<std::string>> allowed_timeline_tags_;
    OriginMetrics metrics_;
    std::map<std::string, std::function<void()>> in_flight_;
    std::map<std::string, OriginExecuteReply> ledger_;
    std::map<std::string, std::string> request_fingerprints_;
    std::map<std::string, bool> unknown_outcomes_;
    std::deque<std::string> ledger_order_;
    std::vector<OriginExecuteReply> pending_settled_;
    std::map<std::pair<std::string, std::string>, std::string> last_sent_methods_;
    std::string last_brief_digest_;
    std::optional<JsonObject> last_cap_payload_;
    std::optional<std::string> last_sync_error_;
};

} // namespace g2a

#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC diagnostic pop
#endif
