#pragma once

#include "origin_types.hpp"

namespace g2a::target_detail {

inline constexpr size_t kMaxCandidateTargets = 24;

inline double parse_anchor_meters(const std::optional<std::string>& anchor) {
    if (!anchor || anchor->empty()) return 1e9;
    std::string s = *anchor;
    while (!s.empty() && std::isspace(static_cast<unsigned char>(s.back()))) s.pop_back();
    if (s.empty() || s.back() != 'm') return 1e9;
    s.pop_back();
    size_t sp = s.rfind(' ');
    std::string tok = (sp == std::string::npos) ? s : s.substr(sp + 1);
    try {
        size_t idx = 0;
        double d = std::stod(tok, &idx);
        return (idx == tok.size() && std::isfinite(d)) ? d : 1e9;
    } catch (...) {
        return 1e9;
    }
}

inline bool contains_pointed_ci(const std::optional<std::string>& anchor) {
    if (!anchor) return false;
    std::string low;
    low.reserve(anchor->size());
    for (char c : *anchor) {
        low.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(c))));
    }
    return low.find("pointed") != std::string::npos;
}

inline std::vector<TargetCandidate> prioritize_targets(const std::vector<TargetCandidate>& raw) {
    std::map<std::string, TargetCandidate> dedup;
    for (const auto& t : raw) {
        auto it = dedup.find(t.target_id);
        if (it == dedup.end() || t.readiness == "ready") {
            dedup[t.target_id] = t;
        }
    }
    std::vector<TargetCandidate> ordered;
    ordered.reserve(dedup.size());
    for (auto& kv : dedup) ordered.push_back(std::move(kv.second));

    std::sort(ordered.begin(), ordered.end(), [](const TargetCandidate& a, const TargetCandidate& b) {
        int a_alert = (a.alert_tag && !a.alert_tag->empty()) ? 0 : 1;
        int b_alert = (b.alert_tag && !b.alert_tag->empty()) ? 0 : 1;
        if (a_alert != b_alert) return a_alert < b_alert;
        int a_pt = contains_pointed_ci(a.player_anchor) ? 0 : 1;
        int b_pt = contains_pointed_ci(b.player_anchor) ? 0 : 1;
        if (a_pt != b_pt) return a_pt < b_pt;
        int a_rdy = (a.readiness == "ready") ? 0 : 1;
        int b_rdy = (b.readiness == "ready") ? 0 : 1;
        if (a_rdy != b_rdy) return a_rdy < b_rdy;
        const double a_distance = parse_anchor_meters(a.actor_anchor);
        const double b_distance = parse_anchor_meters(b.actor_anchor);
        if (a_distance != b_distance) return a_distance < b_distance;
        return a.target_id < b.target_id;
    });

    if (ordered.size() > kMaxCandidateTargets) {
        ordered.resize(kMaxCandidateTargets);
    }
    return ordered;
}

inline void merge_grant(
    std::map<std::pair<std::string, std::string>, ActiveMethodGrant>& grants,
    const ActiveMethodGrant& incoming) {
    std::pair<std::string, std::string> key{incoming.method_id, incoming.actor};
    auto it = grants.find(key);
    if (it != grants.end()) {
        std::vector<TargetCandidate> combined = it->second.targets;
        combined.insert(combined.end(), incoming.targets.begin(), incoming.targets.end());
        auto prioritized = prioritize_targets(combined);
        bool any_ready = (it->second.readiness == "ready") || (incoming.readiness == "ready");
        for (const auto& t : prioritized) {
            if (t.readiness == "ready") {
                any_ready = true;
                break;
            }
        }
        it->second = ActiveMethodGrant{
            incoming.method_id,
            incoming.actor,
            any_ready ? "ready" : "staged",
            std::move(prioritized),
        };
    } else {
        grants[key] = ActiveMethodGrant{
            incoming.method_id,
            incoming.actor,
            incoming.readiness,
            prioritize_targets(incoming.targets),
        };
    }
}


} // namespace g2a::target_detail
