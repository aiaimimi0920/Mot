//! A repeating signal establishes a period, not the polarity of a reading
//! or the time at which an action is checked. Don't spend the last turns
//! repeating a sample, or let menu order authorize a phase-sensitive action.
use super::{Advice, Decision, Frame, Signal, PHASE_MEMORY};
use crate::context::{PhaseRule, PhaseState};
use serde_json::Value;

pub(crate) fn lamp(text: &str) -> bool {
    let rule = text
        .strip_prefix("巡灯的两拍周期中有一拍熄灭。")
        .and_then(|s| s.strip_suffix("只在熄灭时上梯。"));
    matches!(rule, Some("" | "第一拍读到的状态将在第三拍重现；"))
}

pub(super) fn assess(
    f: &Frame,
    t: &Value,
    phase_state: &PhaseState,
    signal: &Signal,
) -> Option<Decision> {
    if let Some(rule) = phase_state.published() {
        return Some(assess_published(f, t, rule, signal));
    }
    let text = t["objective"].as_str()?;
    let gated = text.split(['。', '；', '，', ';', ',']).any(|s| {
        s.split_once("只在")
            .and_then(|(_, clause)| clause.split_once('时'))
            .is_some_and(|(condition, action)| !condition.is_empty() && !action.is_empty())
    });
    if !gated || !text.contains("周期") {
        return None;
    }
    let Some(left @ 1..) = t["remaining"].as_u64() else {
        return Some(Decision::Silent);
    };
    if t["status"] != "playing" {
        return Some(Decision::Silent);
    }
    let state = &t["state"];
    if lamp(text)
        && f.turn == 0
        && left > 1
        && state["读灯"] == -1
        && state["梯"] == 0
        && state["灼伤"] == 0
        && f.legal.iter().any(|a| a == "观灯")
    {
        return Some(Decision::Suggest(Advice {
            choice: "观灯".into(),
            reason: "public_phase_sample",
            explanation: Some(
                "先「观灯」取一次读数。周期只能说明何时重复，不能单独确定登梯时机。".into(),
            ),
        }));
    }
    if lamp(text) {
        if let Some(n @ (0 | 1)) = state["读灯"].as_i64() {
            return Some(Decision::Hold(format!(
                "当前读灯是 {n}。题面没说明哪一档是熄灭，也没说明登梯的判定时点，先不建议上梯。"
            )));
        }
    }
    Some(Decision::Hold(
        "还不能确认读数对应的状态和操作判定时点。只知道周期，不足以判断这一拍能不能操作。".into(),
    ))
}

fn assess_published(f: &Frame, t: &Value, rule: &PhaseRule, signal: &Signal) -> Decision {
    let Some(left @ 1..) = t["remaining"].as_u64() else {
        return Decision::Silent;
    };
    if t["status"] != "playing" {
        return Decision::Silent;
    }
    let state = &t["state"];
    if state["灼伤"].as_i64().is_some_and(|n| n > 0) || state["梯"].as_i64().is_some_and(|n| n > 0)
    {
        return Decision::Hold("面板读数已进入终局结算，等待游戏确认。".into());
    }
    let sample = if rule.reading != rule.unread_value && f.turn >= 1 {
        Some((f.turn - 1, rule.reading, false))
    } else {
        signal
            .phase_sample(f, rule)
            .map(|(beat, val)| (beat, val, true))
    };

    let Some((sampled_beat, sampled_value, from_memory)) = sample else {
        if left <= 1 {
            return Decision::Hold(format!(
                "当前「{}」尚未读取，且只剩最后一拍，来不及先「{}」再「{}」；不能盲目操作。",
                rule.gauge, rule.sample_choice, rule.act_choice
            ));
        }
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.sample_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.sample_choice.as_str().to_owned(),
                reason: "public_phase_sample",
                explanation: Some(format!(
                    "当前「{}」尚未读取。公开图例标明 {}=安全、{}=危险（{}判定），先「{}」确认相位，再决定何时「{}」。",
                    rule.gauge,
                    rule.safe_value,
                    rule.hazard_value,
                    rule.check_phase.label(),
                    rule.sample_choice,
                    rule.act_choice
                )),
            });
        }
        return Decision::Hold(format!(
            "当前「{}」尚未读取，但采样动作「{}」当前不可用，先不建议操作。",
            rule.gauge, rule.sample_choice
        ));
    };

    let Some(active) = rule.active_value_at(sampled_beat, sampled_value, f.turn) else {
        return Decision::Hold("无法从公开相位读数核实本拍状态，先不建议操作。".into());
    };
    let basis = if from_memory {
        format!(
            "第 {} 拍采样「{}」为 {}（当前面板已清回未读），按 {} 拍交替与{}判定",
            sampled_beat + 1,
            rule.gauge,
            sampled_value,
            rule.period,
            rule.check_phase.label()
        )
    } else {
        format!(
            "上一拍「{}」读数为 {}，按 {} 拍交替与{}判定",
            rule.gauge,
            sampled_value,
            rule.period,
            rule.check_phase.label()
        )
    };

    if active == rule.safe_value {
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.act_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.act_choice.as_str().to_owned(),
                reason: if from_memory {
                    PHASE_MEMORY
                } else {
                    "public_phase_window"
                },
                explanation: Some(format!(
                    "{basis}，本拍处于安全窗口（{}={}），可以「{}」。",
                    rule.gauge, rule.safe_value, rule.act_choice
                )),
            });
        }
        return Decision::Hold(format!(
            "{basis}，本拍处于安全窗口，但「{}」当前不可用，先不建议其他操作。",
            rule.act_choice
        ));
    }

    if left <= 1 {
        return Decision::Hold(format!(
            "{basis}，本拍处于危险相位（{}={}），且只剩最后一拍，等不到下一拍安全窗口，先不建议「{}」。",
            rule.gauge, rule.hazard_value, rule.act_choice
        ));
    }
    let wait_btn = rule
        .wait_choice
        .as_deref()
        .filter(|w| f.legal.iter().any(|a| a == *w))
        .or_else(|| {
            f.legal
                .iter()
                .find(|a| a.as_str() == rule.sample_choice.as_str())
                .map(String::as_str)
        });
    if let Some(wait_btn) = wait_btn {
        Decision::Suggest(Advice {
            choice: wait_btn.to_owned(),
            reason: if from_memory {
                PHASE_MEMORY
            } else {
                "public_phase_wait"
            },
            explanation: Some(format!(
                "{basis}，本拍处于危险相位（{}={}），不能「{}」；先「{wait_btn}」过渡一拍，下一拍进入安全窗口。",
                rule.gauge, rule.hazard_value, rule.act_choice
            )),
        })
    } else {
        Decision::Hold(format!(
            "{basis}，本拍处于危险相位，且没有可用的等待或重采样动作，先不建议操作。"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{DecisionBoard, Scope};
    use serde_json::json;

    fn make_scope(choices: &[&str]) -> (Scope, String) {
        use g2a_origin::jcs::{digest_sha256, parse_strict_json};
        let caps = json!([{
            "method_id": "#40",
            "name": "trial_action",
            "permitted_actors": ["player"],
            "default_policy": "confirm",
            "params_schema": {
                "type": "object",
                "required": ["choice"],
                "additionalProperties": false,
                "properties": {"choice": {"type": "string", "enum": choices}}
            }
        }]);
        let cap_digest =
            digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap()).unwrap();
        let frozen = json!({
            "core_id": "c", "player_id": "p", "game_instance_id": "g",
            "slot_id": "trial", "role_kind": "companion", "billing_mode": "player",
            "allow_chat": true, "allow_audio": false, "allow_visual": false,
            "capability_table_digest": cap_digest,
            "permitted_methods": { "#40": ["player"] }
        });
        let scope_digest = digest_sha256(
            "g2a.scope.v1",
            &parse_strict_json(&frozen.to_string()).unwrap(),
        )
        .unwrap();
        let auth = json!({
            "session_id": "s",
            "scope_digest": scope_digest,
            "capability_table_digest": cap_digest,
            "frozen_scope": frozen,
            "capability_table": caps
        });
        (Scope::authorized("trial", &auth).unwrap(), cap_digest)
    }

    fn lamp_wire(
        cap_digest: &str,
        turn: u64,
        rev: u64,
        rem: u64,
        reading: i64,
        safe_val: i64,
        hazard_val: i64,
        check_phase: &str,
        legal: &[&str],
    ) -> Value {
        json!({
            "slot_id": "trial",
            "capability_table_digest": cap_digest,
            "epoch": 1,
            "rev": rev,
            "active_methods": [{"method_id": "#40", "actor": "player", "readiness": "ready", "targets": []}],
            "state_brief": {
                "trial": {
                    "id": "08-practice",
                    "turn": turn,
                    "remaining": rem,
                    "status": "playing",
                    "objective": "巡灯的两拍周期中有一拍熄灭。第一拍读到的状态将在第三拍重现；只在熄灭时上梯。",
                    "state": {"读灯": reading, "梯": 0, "灼伤": 0},
                    "legal": legal,
                    "visible_phase": {
                        "kind": "periodic_phase_v1",
                        "for_turn": turn,
                        "gauge": "读灯",
                        "unread_value": -1,
                        "period": 2,
                        "safe_value": safe_val,
                        "hazard_value": hazard_val,
                        "reading": reading,
                        "wait_clears_reading": true,
                        "sample_choice": "观灯",
                        "wait_choice": "巡查",
                        "act_choice": "登梯",
                        "check_phase": check_phase
                    }
                }
            }
        })
    }

    #[test]
    fn published_phase_adapts_to_polarity_timing_and_adjacent_memory() {
        let (scope, digest) = make_scope(&["观灯", "巡查", "登梯"]);
        let mut sig = Signal::default();

        // Turn 0 unread -> sample first.
        let b0 = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                0,
                1,
                3,
                -1,
                0,
                1,
                "after_action",
                &["登梯", "巡查", "观灯"],
            ),
        )
        .unwrap();
        let Decision::Suggest(a0) =
            assess(&b0.frame, b0.trial().unwrap(), &b0.phase, &sig).unwrap()
        else {
            panic!("expected sample advice");
        };
        assert_eq!(a0.choice, "观灯");

        // Turn 1 reading=1:
        // - normal (0=safe, 1=hazard, after_action) -> beat 1 is safe -> 登梯
        // - inverted (1=safe, 0=hazard, after_action) -> beat 1 is hazard -> 巡查
        // - after_toggle (0=safe, 1=hazard, after_toggle) -> beat 1 post-toggle is 1 (hazard) -> 巡查
        let b1_norm = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                1,
                2,
                2,
                1,
                0,
                1,
                "after_action",
                &["巡查", "登梯", "观灯"],
            ),
        )
        .unwrap();
        let Decision::Suggest(a1_norm) = assess(
            &b1_norm.frame,
            b1_norm.trial().unwrap(),
            &b1_norm.phase,
            &sig,
        )
        .unwrap() else {
            panic!("expected climb advice");
        };
        assert_eq!(a1_norm.choice, "登梯");

        let b1_inv = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                1,
                2,
                2,
                1,
                1,
                0,
                "after_action",
                &["登梯", "巡查", "观灯"],
            ),
        )
        .unwrap();
        let Decision::Suggest(a1_inv) =
            assess(&b1_inv.frame, b1_inv.trial().unwrap(), &b1_inv.phase, &sig).unwrap()
        else {
            panic!("expected wait advice");
        };
        assert_eq!(a1_inv.choice, "巡查");

        let b1_toggle = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                1,
                2,
                2,
                1,
                0,
                1,
                "after_toggle",
                &["登梯", "巡查", "观灯"],
            ),
        )
        .unwrap();
        let Decision::Suggest(a1_tog) = assess(
            &b1_toggle.frame,
            b1_toggle.trial().unwrap(),
            &b1_toggle.phase,
            &sig,
        )
        .unwrap() else {
            panic!("expected wait advice under after_toggle");
        };
        assert_eq!(a1_tog.choice, "巡查");

        // Adjacent memory across 巡查 clearing 读灯 to -1:
        let b1_zero = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                1,
                2,
                2,
                0,
                0,
                1,
                "after_action",
                &["登梯", "巡查", "观灯"],
            ),
        )
        .unwrap();
        sig.observe_board(&b1_zero, b1_zero.trial().unwrap());
        let b2_cleared = DecisionBoard::project(
            &scope,
            &lamp_wire(
                &digest,
                2,
                3,
                1,
                -1,
                0,
                1,
                "after_action",
                &["巡查", "观灯", "登梯"],
            ),
        )
        .unwrap();
        // Cold signal holds, observed signal recommends 登梯 with PHASE_MEMORY.
        assert!(matches!(
            assess(
                &b2_cleared.frame,
                b2_cleared.trial().unwrap(),
                &b2_cleared.phase,
                &Signal::default()
            ),
            Some(Decision::Hold(_))
        ));
        let Decision::Suggest(a2_mem) = assess(
            &b2_cleared.frame,
            b2_cleared.trial().unwrap(),
            &b2_cleared.phase,
            &sig,
        )
        .unwrap() else {
            panic!("expected memory-backed climb advice");
        };
        assert_eq!(a2_mem.choice, "登梯");
        assert_eq!(a2_mem.reason, PHASE_MEMORY);
    }
}
