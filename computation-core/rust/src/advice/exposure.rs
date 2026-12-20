//! Polarized film exposure reasoning. Sample the gray-card reading while
//! `曝光 == 0`, then retain that session-witnessed reading across shutter wipes
//! (`灰卡 = -1`) to size the exact exposure stops before developing (`冲洗`).
use super::{Advice, Decision, Frame, Signal, EXPOSURE_MEMORY};
use crate::context::{ExposureRule, ExposureState};
use serde_json::Value;

pub(super) fn assess(
    f: &Frame,
    t: &Value,
    exp_state: &ExposureState,
    signal: &Signal,
) -> Option<Decision> {
    let rule = exp_state.published()?;
    Some(assess_published(f, t, rule, signal))
}

fn assess_published(f: &Frame, t: &Value, rule: &ExposureRule, signal: &Signal) -> Decision {
    let Some(left @ 1..) = t["remaining"].as_u64() else {
        return Decision::Silent;
    };
    if t["status"] != "playing" {
        return Decision::Silent;
    }
    let state = &t["state"];
    if state["冲洗"].as_i64().is_some_and(|n| n > 0)
        || state["报废"].as_i64().is_some_and(|n| n > 0)
    {
        return Decision::Hold("面板读数已进入终局结算，等待游戏确认。".into());
    }

    if rule.exposure == 0 {
        if rule.reading == rule.unread_value {
            let min_target = rule.normal_stops.min(rule.dark_stops);
            let min_shutters = ((min_target + rule.shutter_delta - 1) / rule.shutter_delta) as u64;
            let min_turns = 1 + min_shutters + 1;
            if left < min_turns {
                return Decision::Hold(format!(
                    "当前尚未「{}」，但只剩 {left} 拍，来不及依次试曝、开快门与冲洗（至少需 {min_turns} 拍）。",
                    rule.sample_choice
                ));
            }
            if f.legal
                .iter()
                .any(|a| a.as_str() == rule.sample_choice.as_str())
            {
                return Decision::Suggest(Advice {
                    choice: rule.sample_choice.as_str().to_owned(),
                    reason: "public_exposure_sample",
                    explanation: Some(format!(
                        "公开图例标明「{}={} 需 {} 档，{}={} 需 {} 档」，「{}」每次使{} +{}。先「{}」确认底片明暗，再决定正式曝光档数。",
                        rule.gauge,
                        rule.normal_value,
                        rule.normal_stops,
                        rule.gauge,
                        rule.dark_value,
                        rule.dark_stops,
                        rule.shutter_choice,
                        rule.exposure_gauge,
                        rule.shutter_delta,
                        rule.sample_choice
                    )),
                });
            }
            return Decision::Hold(format!(
                "尚未读取「{}」，但「{}」当前不可用，先不建议盲目「{}」。",
                rule.gauge, rule.sample_choice, rule.shutter_choice
            ));
        }

        let Some(target) = rule.required_stops(rule.reading) else {
            return Decision::Hold("当前试曝读数无法对应公开图例的目标档位，先不建议操作。".into());
        };
        if target % rule.shutter_delta != 0 {
            return Decision::Hold(format!(
                "当前「{}」为 {}（需 {} 档），但无法由单次 +{} 的「{}」精确凑出，先不建议操作。",
                rule.gauge, rule.reading, target, rule.shutter_delta, rule.shutter_choice
            ));
        }
        let shutters = (target / rule.shutter_delta) as u64;
        let needed = shutters + 1;
        if needed > left {
            return Decision::Hold(format!(
                "当前「{}」为 {}（需 {target} 档），至少还需 {shutters} 次「{}」加 1 次「{}」（共 {needed} 拍），剩余 {left} 拍已来不及完成。",
                rule.gauge, rule.reading, rule.shutter_choice, rule.develop_choice
            ));
        }
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.shutter_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.shutter_choice.as_str().to_owned(),
                reason: "public_exposure_shutter",
                explanation: Some(format!(
                    "面板「{}」为 {}，按公开图例共需 {target} 档{}。先「{}」（+{}），再推进后续步骤。",
                    rule.gauge,
                    rule.reading,
                    rule.exposure_gauge,
                    rule.shutter_choice,
                    rule.shutter_delta
                )),
            });
        }
        return Decision::Hold(format!(
            "面板「{}」为 {}（需 {target} 档），但「{}」当前不可用，先不建议重复试曝。",
            rule.gauge, rule.reading, rule.shutter_choice
        ));
    }

    let Some((sampled_turn, sampled_reading)) = signal.exposure_sample(f, rule) else {
        return Decision::Hold(format!(
            "当前「{}」为 {}，但「{}」试曝读数已不在面板显示且本会话未连续观测到试曝结果，不能猜测所需档位。",
            rule.exposure_gauge, rule.exposure, rule.gauge
        ));
    };
    let Some(target) = rule.required_stops(sampled_reading) else {
        return Decision::Hold("观测到的试曝读数与当前公开图例不匹配，先不建议操作。".into());
    };
    let kind_label = if sampled_reading == rule.dark_value {
        "暗片"
    } else {
        "常片"
    };
    let basis = format!(
        "第 {sampled_turn} 拍「{}」为 {sampled_reading}（{kind_label}需 {target} 档），当前「{}」为 {}",
        rule.gauge, rule.exposure_gauge, rule.exposure
    );

    if rule.exposure == target {
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.develop_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.develop_choice.as_str().to_owned(),
                reason: EXPOSURE_MEMORY,
                explanation: Some(format!(
                    "{basis}，已精确达到目标档位，可以「{}」。",
                    rule.develop_choice
                )),
            });
        }
        return Decision::Hold(format!(
            "{basis}，已达目标档位，但「{}」当前不可用，先不建议继续加曝。",
            rule.develop_choice
        ));
    }

    if rule.exposure > target {
        return Decision::Hold(format!(
            "{basis}，当前{}已超过目标档位且没有减曝手段，先不建议「{}」。",
            rule.exposure_gauge, rule.develop_choice
        ));
    }

    let diff = target - rule.exposure;
    if diff % rule.shutter_delta != 0 {
        return Decision::Hold(format!(
            "{basis}，还差 {diff} 档，无法由单次 +{} 的「{}」精确凑出，先不建议操作。",
            rule.shutter_delta, rule.shutter_choice
        ));
    }
    let shutters = (diff / rule.shutter_delta) as u64;
    let needed = shutters + 1;
    if needed > left {
        return Decision::Hold(format!(
            "{basis}，还需 {shutters} 次「{}」加 1 次「{}」（共 {needed} 拍），剩余 {left} 拍已来不及完成。",
            rule.shutter_choice, rule.develop_choice
        ));
    }
    if f.legal
        .iter()
        .any(|a| a.as_str() == rule.shutter_choice.as_str())
    {
        Decision::Suggest(Advice {
            choice: rule.shutter_choice.as_str().to_owned(),
            reason: EXPOSURE_MEMORY,
            explanation: Some(format!(
                "{basis}，还差 {diff} 档；先再「{}」（+{}），到位后再「{}」。",
                rule.shutter_choice, rule.shutter_delta, rule.develop_choice
            )),
        })
    } else {
        Decision::Hold(format!(
            "{basis}，还差 {diff} 档，但「{}」当前不可用，不能直接「{}」。",
            rule.shutter_choice, rule.develop_choice
        ))
    }
}
