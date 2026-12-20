//! Multi-stage differential calibration reasoning. At the base stage, sample
//! the instrument zero-point first; at the station stage, combine the live
//! station reading with the witnessed base reference to size the rope.
use super::{Advice, Decision, Frame, Signal, CALIBRATION_MEMORY};
use crate::context::{CalibrationRule, CalibrationState};
use serde_json::Value;

pub(super) fn assess(
    f: &Frame,
    t: &Value,
    cal_state: &CalibrationState,
    signal: &Signal,
) -> Option<Decision> {
    let rule = cal_state.published()?;
    Some(assess_published(f, t, rule, signal))
}

fn assess_published(f: &Frame, t: &Value, rule: &CalibrationRule, signal: &Signal) -> Decision {
    let Some(left @ 1..) = t["remaining"].as_u64() else {
        return Decision::Silent;
    };
    if t["status"] != "playing" {
        return Decision::Silent;
    }
    let state = &t["state"];
    if state["落地"].as_i64().is_some_and(|n| n > 0)
        || state["跌落"].as_i64().is_some_and(|n| n > 0)
    {
        return Decision::Hold("面板读数已进入终局结算，等待游戏确认。".into());
    }

    if rule.stage == rule.base_stage {
        if rule.reading == rule.unread_value {
            if left < 3 {
                return Decision::Hold(format!(
                    "当前仍在基站且尚未「{}」，但只剩 {left} 拍，来不及依次校表、登站与绳降。",
                    rule.calibrate_choice
                ));
            }
            if f.legal
                .iter()
                .any(|a| a.as_str() == rule.calibrate_choice.as_str())
            {
                return Decision::Suggest(Advice {
                    choice: rule.calibrate_choice.as_str().to_owned(),
                    reason: "public_calibration_sample",
                    explanation: Some(format!(
                        "公开图例标明「{}」，「{}」每次使{} +{}。先在基站「{}」读取零点偏差，再「{}」核实落差。",
                        rule.bias_mode.formula_label(),
                        rule.adjust_choice,
                        rule.rope_gauge,
                        rule.adjust_delta,
                        rule.calibrate_choice,
                        rule.ascend_choice
                    )),
                });
            }
            return Decision::Hold(format!(
                "基站仪表尚未读取，但「{}」当前不可用，先不建议直接「{}」。",
                rule.calibrate_choice, rule.ascend_choice
            ));
        }

        if left < 2 {
            return Decision::Hold(format!(
                "基站「{}」读数为 {}，但只剩最后一拍，来不及先「{}」再「{}」。",
                rule.gauge, rule.reading, rule.ascend_choice, rule.descend_choice
            ));
        }
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.ascend_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.ascend_choice.as_str().to_owned(),
                reason: "public_calibration_ascend",
                explanation: Some(format!(
                    "基站零点「{}」已测得为 {}（{}）。现在可以「{}」，登站后结合新读数确定所需{}。",
                    rule.gauge,
                    rule.reading,
                    rule.bias_mode.formula_label(),
                    rule.ascend_choice,
                    rule.rope_gauge
                )),
            });
        }
        return Decision::Hold(format!(
            "基站零点已测得为 {}，但「{}」当前不可用，先不建议重复操作。",
            rule.reading, rule.ascend_choice
        ));
    }

    let Some((sampled_turn, base_bias)) = signal.calibration_sample(f, rule) else {
        return Decision::Hold(format!(
            "当前山站「{}」为 {}，{}为 {}，但基站校表读数已不在面板显示且本会话未连续观测到校表结果，不能猜测真实落差。",
            rule.gauge, rule.reading, rule.rope_gauge, rule.rope
        ));
    };

    let Some(true_drop) = rule.bias_mode.true_drop(rule.reading, base_bias) else {
        return Decision::Hold(format!(
            "按基站读数 {base_bias} 与山站读数 {} 推算的落差超出有效范围，先不建议操作。",
            rule.reading
        ));
    };

    let basis = format!(
        "第 {sampled_turn} 拍基站「{}」为 {base_bias}，当前山站「{}」为 {}，按「{}」算出真实落差为 {true_drop}，当前{}为 {}",
        rule.gauge,
        rule.gauge,
        rule.reading,
        rule.bias_mode.formula_label(),
        rule.rope_gauge,
        rule.rope
    );

    if rule.rope == true_drop {
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.descend_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.descend_choice.as_str().to_owned(),
                reason: CALIBRATION_MEMORY,
                explanation: Some(format!(
                    "{basis}，已精确匹配落差，可以「{}」。",
                    rule.descend_choice
                )),
            });
        }
        return Decision::Hold(format!(
            "{basis}，已匹配落差，但「{}」当前不可用，先不建议继续调绳。",
            rule.descend_choice
        ));
    }

    if rule.rope > true_drop {
        return Decision::Hold(format!(
            "{basis}，当前{}已超过真实落差且没有减绳手段，先不建议「{}」。",
            rule.rope_gauge, rule.descend_choice
        ));
    }

    let diff = true_drop - rule.rope;
    if diff % rule.adjust_delta != 0 {
        return Decision::Hold(format!(
            "{basis}，还差 {diff}，无法由单次 +{} 的「{}」精确凑出，先不建议操作。",
            rule.adjust_delta, rule.adjust_choice
        ));
    }
    let steps_needed = (diff / rule.adjust_delta) as u64 + 1;
    if steps_needed > left {
        return Decision::Hold(format!(
            "{basis}，还需 {} 次「{}」加 1 次「{}」（共 {steps_needed} 拍），剩余 {left} 拍已来不及完成。",
            diff / rule.adjust_delta,
            rule.adjust_choice,
            rule.descend_choice
        ));
    }
    if f.legal
        .iter()
        .any(|a| a.as_str() == rule.adjust_choice.as_str())
    {
        Decision::Suggest(Advice {
            choice: rule.adjust_choice.as_str().to_owned(),
            reason: CALIBRATION_MEMORY,
            explanation: Some(format!(
                "{basis}，还差 {diff}；先「{}」（+{}），匹配后再「{}」。",
                rule.adjust_choice, rule.adjust_delta, rule.descend_choice
            )),
        })
    } else {
        Decision::Hold(format!(
            "{basis}，还差 {diff}，但「{}」当前不可用，不能直接「{}」。",
            rule.adjust_choice, rule.descend_choice
        ))
    }
}
