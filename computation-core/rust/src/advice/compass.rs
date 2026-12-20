//! Distorted compass navigation reasoning. Sample the compass polarity on the
//! calibration bench (`出发 == bench_stage`), then retain that session-witnessed
//! reading across departure (`倒向 = -1`) to sustain the exact heading to the goal.
use super::{Advice, Decision, Frame, Signal, COMPASS_MEMORY};
use crate::context::{CompassRule, CompassState};
use serde_json::Value;

pub(super) fn assess(
    f: &Frame,
    t: &Value,
    comp_state: &CompassState,
    signal: &Signal,
) -> Option<Decision> {
    let rule = comp_state.published()?;
    Some(assess_published(f, t, rule, signal))
}

fn assess_published(f: &Frame, t: &Value, rule: &CompassRule, signal: &Signal) -> Decision {
    let Some(left @ 1..) = t["remaining"].as_u64() else {
        return Decision::Silent;
    };
    if t["status"] != "playing" {
        return Decision::Silent;
    }
    if rule.progress < 0 || rule.progress >= rule.target_distance {
        return Decision::Hold("面板读数已进入终局结算，等待游戏确认。".into());
    }

    let diff = rule.target_distance - rule.progress;
    if diff % rule.step_delta != 0 {
        return Decision::Hold(format!(
            "当前距「{}={}」还差 {diff}，无法由每段 +{} 的行进精确到达，先不建议操作。",
            rule.progress_gauge, rule.target_distance, rule.step_delta
        ));
    }
    let march_steps = (diff / rule.step_delta) as u64;

    if rule.stage == rule.bench_stage {
        if rule.reading == rule.unread_value {
            let min_turns = 2 + march_steps;
            if left < min_turns {
                return Decision::Hold(format!(
                    "当前尚未「{}」，但只剩 {left} 拍，来不及依次校准、离台与行进 {march_steps} 段（至少需 {min_turns} 拍）。",
                    rule.calibrate_choice
                ));
            }
            if f.legal
                .iter()
                .any(|a| a.as_str() == rule.calibrate_choice.as_str())
            {
                return Decision::Suggest(Advice {
                    choice: rule.calibrate_choice.as_str().to_owned(),
                    reason: "public_compass_calibrate",
                    explanation: Some(format!(
                        "公开图例标明「{}={} 选{}，{}={} 选{}」，目标「{}={}」（每段 +{}）。先「{}」读取罗盘极性，再离台行进。",
                        rule.gauge,
                        rule.normal_value,
                        rule.normal_choice,
                        rule.gauge,
                        rule.reversed_value,
                        rule.reversed_choice,
                        rule.progress_gauge,
                        rule.target_distance,
                        rule.step_delta,
                        rule.calibrate_choice
                    )),
                });
            }
            return Decision::Hold(format!(
                "尚未读取「{}」，但「{}」当前不可用，先不建议盲目「{}」。",
                rule.gauge, rule.calibrate_choice, rule.depart_choice
            ));
        }

        let Some(march_btn) = rule.required_choice(rule.reading) else {
            return Decision::Hold("当前罗盘读数无法对应公开图例的行进动作，先不建议操作。".into());
        };
        let needed = 1 + march_steps;
        if left < needed {
            return Decision::Hold(format!(
                "当前「{}」为 {}（离台后应选「{march_btn}」），至少还需 1 次「{}」加 {march_steps} 次「{march_btn}」（共 {needed} 拍），剩余 {left} 拍已来不及到达。",
                rule.gauge, rule.reading, rule.depart_choice
            ));
        }
        if f.legal
            .iter()
            .any(|a| a.as_str() == rule.depart_choice.as_str())
        {
            return Decision::Suggest(Advice {
                choice: rule.depart_choice.as_str().to_owned(),
                reason: "public_compass_depart",
                explanation: Some(format!(
                    "面板「{}」为 {}，按公开图例离台后应选「{march_btn}」。先「{}」，随后行进 {march_steps} 段至「{}={}」。",
                    rule.gauge,
                    rule.reading,
                    rule.depart_choice,
                    rule.progress_gauge,
                    rule.target_distance
                )),
            });
        }
        return Decision::Hold(format!(
            "面板「{}」为 {}，但「{}」当前不可用，先不建议重复「{}」。",
            rule.gauge, rule.reading, rule.depart_choice, rule.calibrate_choice
        ));
    }

    let Some((sampled_turn, sampled_reading)) = signal.compass_sample(f, rule) else {
        return Decision::Hold(format!(
            "当前已离台（「{}={}」），但「{}」读数已不在面板显示且本会话未连续观测到校准结果，不能猜测行进方向。",
            rule.stage_gauge, rule.stage, rule.gauge
        ));
    };
    let Some(march_btn) = rule.required_choice(sampled_reading) else {
        return Decision::Hold("观测到的罗盘读数与当前公开图例不匹配，先不建议操作。".into());
    };
    let polarity_label = if sampled_reading == rule.reversed_value {
        "反向"
    } else {
        "正向"
    };
    let basis = format!(
        "第 {sampled_turn} 拍「{}」为 {sampled_reading}（{polarity_label}应选「{march_btn}」），当前「{}」为 {}/{}",
        rule.gauge, rule.progress_gauge, rule.progress, rule.target_distance
    );

    if march_steps > left {
        return Decision::Hold(format!(
            "{basis}，还需 {march_steps} 次「{march_btn}」才能到北站，剩余 {left} 拍已来不及完成。"
        ));
    }
    if f.legal.iter().any(|a| a.as_str() == march_btn.as_str()) {
        Decision::Suggest(Advice {
            choice: march_btn.as_str().to_owned(),
            reason: COMPASS_MEMORY,
            explanation: Some(format!(
                "{basis}，还差 {diff}（{march_steps} 段），继续「{march_btn}」（+{}）。",
                rule.step_delta
            )),
        })
    } else {
        Decision::Hold(format!(
            "{basis}，但「{march_btn}」当前不可用，不能改选相反方向（向南会下沟）。"
        ))
    }
}
