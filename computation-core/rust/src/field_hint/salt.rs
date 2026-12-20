//! Public salt-pan flood & reserve-deadline planner.
//! Reads only the player-visible brief, live public gauges, legal actions,
//! and published `ReserveRule` — never hidden cards, state tables, or routes.
use crate::{
    advice::{Advice, Decision},
    context::{Frame, Reserve, ReserveRule, Status},
};
use serde_json::Value;

use super::constraints::digit;

const DEADLINE_REASON: &str = "public_reserve_deadline";
const SCHEDULE_REASON: &str = "public_reserve_schedule";

fn meter(t: &Value, key: &str) -> Option<i64> {
    t["state"][key].as_i64().filter(|n| (0..=999).contains(n))
}

fn amount(s: &str) -> Option<i64> {
    if !(1..=3).contains(&s.len())
        || !s.bytes().all(|c| c.is_ascii_digit())
        || (s.starts_with('0') && s.len() > 1)
    {
        return None;
    }
    s.parse().ok()
}

fn parse_dike_clause(clause: &str) -> Result<Option<(&str, i64)>, &'static str> {
    if matches!(clause, "加固堤岸" | "留出一人加固堤岸") {
        return Ok(None);
    }
    let Some(spec) = clause
        .strip_prefix("加固堤岸（固堤使")
        .and_then(|s| s.strip_suffix('）'))
    else {
        return Err("题面中的加固堤岸说明格式无法核实，先不建议操作。");
    };
    let Some((gauge, raw_val)) = spec.split_once('=') else {
        return Err("题面中的固堤效果缺少达标赋值，先不建议操作。");
    };
    if gauge.is_empty()
        || gauge.starts_with('_')
        || gauge.chars().count() > 24
        || !gauge.chars().all(char::is_alphanumeric)
    {
        return Err("题面中的固堤指标名称无效，先不建议操作。");
    }
    let Some(val) = amount(raw_val) else {
        return Err("题面中的固堤赋值无效，先不建议操作。");
    };
    Ok(Some((gauge, val)))
}

pub(crate) fn assess(frame: &Frame, trial: &Value, reserve: &Reserve) -> Option<Decision> {
    let text = trial["objective"].as_str()?;
    if !text.starts_with("收盐") || !text.contains("大潮前") {
        return None;
    }
    if frame.status != Status::Playing
        || frame.legal.is_empty()
        || trial["remaining"].as_u64() == Some(0)
    {
        return Some(Decision::Silent);
    }
    if let Some(why) = reserve.invalid_reason() {
        return Some(Decision::Hold(why.into()));
    }
    let Some((salt_goal, rest)) = text.strip_prefix("收盐").and_then(digit) else {
        return Some(Decision::Hold(
            "题面缺少可核对的收盐目标筐数，先不建议操作。".into(),
        ));
    };
    if salt_goal <= 0 {
        return Some(Decision::Hold(
            "题面中的收盐目标筐数无效，先不建议操作。".into(),
        ));
    }
    let Some((brief_beat, rest)) = rest.strip_prefix("筐，还要在第").and_then(digit) else {
        return Some(Decision::Hold(
            "题面缺少可核对的大潮截止拍数，先不建议操作。".into(),
        ));
    };
    if brief_beat <= 0 {
        return Some(Decision::Hold(
            "题面中的大潮截止拍数无效，先不建议操作。".into(),
        ));
    }
    let Some(rest) = rest.strip_prefix("拍大潮前") else {
        return Some(Decision::Hold(
            "题面缺少大潮前储备说明，先不建议操作。".into(),
        ));
    };
    let Some(dike_clause) = rest.strip_suffix("。早晒滩才能每拍结一筐。") else {
        return Some(Decision::Hold(
            "题面缺少晒滩每拍结一筐的公开规则，先不建议操作。".into(),
        ));
    };
    let reinforce_effect = match parse_dike_clause(dike_clause) {
        Ok(effect) => effect,
        Err(why) => return Some(Decision::Hold(why.into())),
    };
    let Some(rule) = reserve.published() else {
        return Some(Decision::Hold(format!(
            "题面要求在第 {brief_beat} 拍大潮前加固堤岸，但缺少公开储备规则（指标、达标值与行动前/行动后截止时点），先不建议操作。"
        )));
    };
    if rule.deadline_turn != brief_beat as u64 {
        return Some(Decision::Hold(format!(
            "公开储备规则的截止拍数（第 {} 拍）与题面（第 {brief_beat} 拍）不一致，先不建议操作。",
            rule.deadline_turn
        )));
    }
    Some(plan_step(frame, trial, rule, salt_goal, reinforce_effect))
}

fn plan_step(
    frame: &Frame,
    trial: &Value,
    rule: &ReserveRule,
    salt_goal: i64,
    reinforce_effect: Option<(&str, i64)>,
) -> Decision {
    let (Some(pan), Some(crystal), Some(salt), Some(flood), Some(remaining)) = (
        meter(trial, "晒滩").filter(|n| matches!(n, 0 | 1)),
        meter(trial, "结晶"),
        meter(trial, "筐"),
        meter(trial, "倒灌").filter(|n| matches!(n, 0 | 1)),
        trial["remaining"]
            .as_i64()
            .filter(|n| (1..=100).contains(n)),
    ) else {
        return Decision::Hold(
            "面板缺少晒滩、结晶、盐筐、倒灌或剩余回合等公开读数，先不建议操作。".into(),
        );
    };
    if meter(trial, &rule.gauge) != Some(rule.current) {
        return Decision::Hold("公开储备规则的当前状态与面板读数不一致，先不建议操作。".into());
    }
    if flood != 0 {
        return Decision::Hold("面板显示已发生倒灌（倒灌=1），先不建议操作。".into());
    }
    let Some(next_beat) = frame.turn.checked_add(1) else {
        return Decision::Hold("当前回合计数异常，先不建议操作。".into());
    };
    let last_reserve_beat = rule.deadline_phase.last_action_turn(rule.deadline_turn);
    let phase_label = rule.deadline_phase.label();
    let op_str = rule.op.symbol();

    if !rule.satisfied {
        if next_beat > last_reserve_beat {
            return Decision::Hold(format!(
                "公开储备要求在第 {} 拍{phase_label}满足 {}{op_str}{}，当前已完成 {} 拍且 {}={}，已错过截止时点，先不建议操作。",
                rule.deadline_turn, rule.gauge, rule.target, frame.turn, rule.gauge, rule.current
            ));
        }
        let Some((eff_gauge, set_to)) = reinforce_effect.filter(|(g, _)| *g == rule.gauge) else {
            return Decision::Hold(format!(
                "当前 {}={} 尚未达标（要求 {}{op_str}{}），但题面未说明「固堤」对「{}」的确切结果，先不建议操作。",
                rule.gauge, rule.current, rule.gauge, rule.target, rule.gauge
            ));
        };
        if !rule.op.matches(set_to, rule.target) {
            return Decision::Hold(format!(
                "公开储备要求 {}{op_str}{}，但题面显示「固堤」仅使 {eff_gauge}={set_to}，无法满足达标值，先不建议操作。",
                rule.gauge, rule.target
            ));
        }
    }

    let need_salt = salt_goal - salt;
    if need_salt < 0 {
        return Decision::Hold("当前盐筐读数已超出题面目标，先不建议操作。".into());
    }
    if need_salt == 0 && rule.satisfied {
        return Decision::Hold("当前盐筐与储备指标均已达标，等游戏结算结果。".into());
    }

    let need_dike = !rule.satisfied;
    let need_pan = need_salt > 0 && pan == 0 && crystal < need_salt;
    let wait_crystal = need_salt > 0 && pan == 1 && crystal == 0 && !need_dike;
    let min_beats =
        need_salt + i64::from(need_dike) + i64::from(need_pan) + i64::from(wait_crystal);
    if min_beats > remaining {
        return Decision::Hold(format!(
            "距离完成目标至少还需 {min_beats} 拍（还差 {need_salt} 筐盐{}{}），但当前只剩 {remaining} 回合，已来不及完成。",
            if need_pan { "，需先开滩" } else { "" },
            if need_dike { "，还需固堤" } else { "" },
        ));
    }

    let has_btn = |name: &str| frame.legal.iter().any(|s| s == name);
    if need_dike && !has_btn("固堤") {
        return Decision::Hold(format!(
            "储备要求在第 {} 拍{phase_label}满足 {}{op_str}{}，但当前「固堤」不可用，先不建议操作。",
            rule.deadline_turn, rule.gauge, rule.target
        ));
    }
    if need_pan && !has_btn("开滩") {
        return Decision::Hold(
            "尚未开滩且现有结晶不足，但当前「开滩」不可用，先不建议操作。".into(),
        );
    }
    if need_salt > 0 && crystal > 0 && !has_btn("收盐") {
        return Decision::Hold(format!(
            "面板已有结晶（结晶={crystal}），但当前「收盐」不可用，先不建议操作。"
        ));
    }

    let suggest = |choice: &str, reason: &'static str, explanation: String| {
        Decision::Suggest(Advice {
            choice: choice.to_owned(),
            reason,
            explanation: Some(explanation),
        })
    };

    if need_dike && (next_beat == last_reserve_beat || need_salt == 0) {
        let explanation = if next_beat == last_reserve_beat {
            format!(
                "当前 {}={}（未达标），第 {} 拍{phase_label}即到截止时点（要求 {}{op_str}{}），本拍是最后机会，先选「固堤」；之后还剩 {} 回合收盐。",
                rule.gauge,
                rule.current,
                rule.deadline_turn,
                rule.gauge,
                rule.target,
                remaining - 1
            )
        } else {
            format!(
                "盐筐已够，当前 {}={}，还需在第 {} 拍{phase_label}前满足 {}{op_str}{}，先选「固堤」。",
                rule.gauge, rule.current, rule.deadline_turn, rule.gauge, rule.target
            )
        };
        return suggest("固堤", DEADLINE_REASON, explanation);
    }

    if need_pan {
        let explanation = if need_dike {
            format!(
                "当前距第 {} 拍{phase_label}截止（要求 {}{op_str}{}，当前 {}={}）还有余量，先选「开滩」启动每拍结晶，再在截止前「固堤」。",
                rule.deadline_turn, rule.gauge, rule.target, rule.gauge, rule.current
            )
        } else {
            format!(
                "储备已达标（{}={}），当前晒滩=0、还差 {need_salt} 筐盐（剩余 {remaining} 回合），先选「开滩」启动每拍结晶。",
                rule.gauge, rule.current
            )
        };
        return suggest("开滩", SCHEDULE_REASON, explanation);
    }

    if need_dike {
        return suggest(
            "固堤",
            DEADLINE_REASON,
            format!(
                "滩面已开启结晶（结晶={crystal}），储备尚未达标（{}={}，要求第 {} 拍{phase_label}满足 {}{op_str}{}），趁截止前先选「固堤」。",
                rule.gauge, rule.current, rule.deadline_turn, rule.gauge, rule.target
            ),
        );
    }

    if need_salt > 0 && crystal > 0 {
        return suggest(
            "收盐",
            SCHEDULE_REASON,
            format!(
                "储备已达标（{}={}），当前结晶={crystal}、还差 {need_salt} 筐盐（剩余 {remaining} 回合），可「收盐」。",
                rule.gauge, rule.current
            ),
        );
    }

    if let Some(wait_btn) = ["开滩", "固堤"].into_iter().find(|name| has_btn(name)) {
        return suggest(
            wait_btn,
            SCHEDULE_REASON,
            format!(
                "储备已达标（{}={}），晒滩已开但当前结晶=0，先选「{wait_btn}」等本拍结出一筐盐。",
                rule.gauge, rule.current
            ),
        );
    }

    Decision::Hold("当前没有可核实的合法操作以等待结晶，先不建议操作。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{DeadlinePhase, ReserveOp};
    use serde_json::json;

    const BRIEF: &str =
        "收盐两筐，还要在第三拍大潮前加固堤岸（固堤使堤=1）。早晒滩才能每拍结一筐。";

    fn make_frame(turn: u64, legal: &[&str]) -> Frame {
        Frame {
            reason: None,
            epoch: 1,
            rev: turn + 1,
            turn,
            status: Status::Playing,
            legal: legal.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn make_reserve(
        dike: i64,
        op: ReserveOp,
        target: i64,
        deadline_turn: u64,
        deadline_phase: DeadlinePhase,
    ) -> Reserve {
        Reserve::Published(ReserveRule {
            gauge: crate::short_str::ShortStr::try_new("堤").unwrap(),
            op,
            target,
            current: dike,
            satisfied: op.matches(dike, target),
            deadline_turn,
            deadline_phase,
        })
    }

    fn choice_of(d: Decision) -> Option<String> {
        match d {
            Decision::Suggest(a) => Some(a.choice),
            _ => None,
        }
    }

    #[test]
    fn adapts_to_live_state_and_deadline_phase_without_fixed_script() {
        // Before deadline (t=0): open pan first, regardless of button order.
        let t0 = json!({"objective":BRIEF,"remaining":5,"state":{"晒滩":0,"结晶":0,"筐":0,"堤":0,"倒灌":0}});
        let r0 = make_reserve(0, ReserveOp::Eq, 1, 3, DeadlinePhase::AfterAction);
        for menu in [&["固堤", "开滩"][..], &["开滩", "固堤"][..]] {
            assert_eq!(
                choice_of(assess(&make_frame(0, menu), &t0, &r0).unwrap()).as_deref(),
                Some("开滩")
            );
        }

        // If deadline is turn 1 after_action, t=0 is already at deadline -> reinforce immediately.
        let brief_t1 = BRIEF.replace("第三拍", "第一拍");
        let t0_urgent = json!({"objective":brief_t1,"remaining":5,"state":{"晒滩":0,"结晶":0,"筐":0,"堤":0,"倒灌":0}});
        let r_urgent = make_reserve(0, ReserveOp::Eq, 1, 1, DeadlinePhase::AfterAction);
        assert_eq!(
            choice_of(assess(&make_frame(0, &["开滩", "固堤"]), &t0_urgent, &r_urgent).unwrap())
                .as_deref(),
            Some("固堤")
        );

        // If player reinforced on t=0 (Trajectory B), t=1 switches to 开滩; after 2x 固堤 (Trajectory C), still 开滩; after 3x 固堤 (Trajectory D), holds!
        let r_met = make_reserve(1, ReserveOp::Eq, 1, 3, DeadlinePhase::AfterAction);
        for (turn, rem, expected) in [(1, 4, Some("开滩")), (2, 3, Some("开滩")), (3, 2, None)]
        {
            let trial = json!({"objective":BRIEF,"remaining":rem,"state":{"晒滩":0,"结晶":0,"筐":0,"堤":1,"倒灌":0}});
            assert_eq!(
                choice_of(assess(&make_frame(turn, &["固堤", "开滩"]), &trial, &r_met).unwrap())
                    .as_deref(),
                expected
            );
        }

        // Exact deadline (turn=2, after 开滩 -> 收盐) vs overdue (before_action on turn=2).
        let t2 = json!({"objective":BRIEF,"remaining":3,"state":{"晒滩":1,"结晶":1,"筐":1,"堤":0,"倒灌":0}});
        let menu_all = ["收盐", "开滩", "固堤"];
        assert_eq!(
            choice_of(
                assess(
                    &make_frame(2, &menu_all),
                    &t2,
                    &make_reserve(0, ReserveOp::Eq, 1, 3, DeadlinePhase::AfterAction)
                )
                .unwrap()
            )
            .as_deref(),
            Some("固堤")
        );
        assert!(matches!(
            assess(
                &make_frame(2, &menu_all),
                &t2,
                &make_reserve(0, ReserveOp::Eq, 1, 3, DeadlinePhase::BeforeAction)
            )
            .unwrap(),
            Decision::Hold(why) if why.contains("已错过截止时点")
        ));
    }

    #[test]
    fn holds_when_needed_button_or_rule_is_missing_or_contradictory() {
        let t2 = json!({"objective":BRIEF,"remaining":3,"state":{"晒滩":1,"结晶":1,"筐":1,"堤":0,"倒灌":0}});
        let r_due = make_reserve(0, ReserveOp::Eq, 1, 3, DeadlinePhase::AfterAction);
        // Needed button 固堤 unavailable at deadline -> Hold, never fall back to 收盐/开滩.
        assert!(matches!(
            assess(&make_frame(2, &["收盐", "开滩"]), &t2, &r_due).unwrap(),
            Decision::Hold(why) if why.contains("「固堤」不可用")
        ));
        // Unreachable target (堤=2 when 固堤 sets 堤=1) -> Hold.
        let r_two = make_reserve(0, ReserveOp::Eq, 2, 3, DeadlinePhase::AfterAction);
        assert!(matches!(
            assess(&make_frame(0, &["固堤", "开滩"]), &t2, &r_two).unwrap(),
            Decision::Hold(why) if why.contains("无法满足达标值")
        ));
        // Missing Reserve rule -> Hold.
        assert!(matches!(
            assess(&make_frame(0, &["固堤", "开滩"]), &t2, &Reserve::Absent).unwrap(),
            Decision::Hold(why) if why.contains("缺少公开储备规则")
        ));
    }
}
