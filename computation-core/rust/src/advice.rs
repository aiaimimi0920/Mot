use crate::{
    context::{Frame, Review},
    field_hint,
    mood::{Round, Voice},
};
#[cfg(test)]
use serde_json::json;
use serde_json::{Map, Value};
mod calibration;
mod compass;
mod exposure;
mod phase;
mod signal;
pub(crate) use signal::{Signal, DETOUR, PUBLIC_SIGNAL};
#[cfg(test)]
mod public_targets_tests;

/// Shared public decision before observe attaches a confirmation ticket.
pub(crate) struct Advice {
    pub choice: String,
    pub reason: &'static str,
    pub explanation: Option<String>,
}
pub(crate) enum Decision {
    Suggest(Advice),
    Hold(String),
    Silent,
}
pub(crate) const CALIBRATION_MEMORY: &str = "public_calibration_memory";
pub(crate) const COMPASS_MEMORY: &str = "public_compass_memory";
pub(crate) const DECLARED: &str = "public_declared_plan";
pub(crate) const EXPOSURE_MEMORY: &str = "public_exposure_memory";
pub(crate) const GOAL_RETRY: &str = "public_goal_retry";
pub(crate) const PHASE_MEMORY: &str = "public_phase_memory";
pub(crate) const RISK_DETOUR: &str = "public_risk_detour";
pub(crate) const RISK_RECHECK: &str = "public_risk_recheck";

impl field_hint::PlanKind {
    fn reason(self) -> &'static str {
        match self {
            Self::Declared => DECLARED,
            Self::Detour => RISK_DETOUR,
            Self::Recheck => RISK_RECHECK,
        }
    }
}

fn propose(
    round: &Round,
    board: &crate::context::DecisionBoard,
    signal: &Signal,
    risk: Option<field_hint::Risk>,
) -> Decision {
    let f = &board.frame;
    if f.legal.is_empty() {
        return Decision::Silent;
    }
    if let Some(t) = board.trial().filter(|t| {
        t["objective"]
            .as_str()
            .is_some_and(field_hint::declared_pair)
    }) {
        // A per-turn preview cannot certify a repeatable rule, and may
        // contradict it. Do not mix the two sources or fall back to menu order.
        if board.has_preview() {
            return Decision::Hold("题面还附有本拍预览，无法核实后续变化，先不建议操作。".into());
        }
        return match field_hint::declared_route(t, &f.legal, risk) {
            Ok(plan) => Decision::Suggest(Advice {
                choice: plan.first.into(),
                reason: plan.kind.reason(),
                explanation: Some(plan.explanation),
            }),
            Err(why) => Decision::Hold(why.into()),
        };
    }
    if let Some(decision) = board
        .trial()
        .and_then(|t| field_hint::salt::assess(f, t, &board.reserve))
    {
        return decision;
    }
    if let Some(decision) = board
        .trial()
        .and_then(|t| phase::assess(f, t, &board.phase, signal))
    {
        return decision;
    }
    if let Some(decision) = board
        .trial()
        .and_then(|t| calibration::assess(f, t, &board.calibration, signal))
    {
        return decision;
    }
    if let Some(decision) = board
        .trial()
        .and_then(|t| exposure::assess(f, t, &board.exposure, signal))
    {
        return decision;
    }
    if let Some(decision) = board
        .trial()
        .and_then(|t| compass::assess(f, t, &board.compass, signal))
    {
        return decision;
    }
    match choose(round, f, board.trial(), signal) {
        Some(advice) => Decision::Suggest(advice),
        None => match board.trial().and_then(|t| field_hint::uncertainty(f, t)) {
            Some(why) => Decision::Hold(why),
            None => Decision::Silent,
        },
    }
}

pub(crate) fn decide(
    round: &Round,
    board: &crate::context::DecisionBoard,
    signal: &Signal,
    risk: Option<field_hint::Risk>,
) -> Decision {
    if let Some(why) = board.reserve.invalid_reason() {
        return Decision::Hold(why.into());
    }
    if let Some(why) = board.phase.invalid_reason() {
        return Decision::Hold(why.into());
    }
    if let Some(why) = board.calibration.invalid_reason() {
        return Decision::Hold(why.into());
    }
    if let Some(why) = board.exposure.invalid_reason() {
        return Decision::Hold(why.into());
    }
    if let Some(why) = board.compass.invalid_reason() {
        return Decision::Hold(why.into());
    }
    if board.unresolved_reservation() {
        let notice =
            "题面要求提前预留，但没说明哪项读数达到多少才算完成。仅凭当前数值或可按按钮，不能确认已预留。";
        let Some(beat) = board
            .trial()
            .and_then(|t| reservation_beat(t["objective"].as_str()?))
        else {
            return Decision::Hold(notice.into());
        };
        let time = if board.frame.turn < beat {
            format!(
                "题面把预留期限设在第 {beat} 拍事件前；当前已完成 {} 拍。",
                board.frame.turn
            )
        } else {
            format!("题面所列的第 {beat} 拍已到或已过。")
        };
        return Decision::Hold(format!("{time}{notice}"));
    }
    let advice = match propose(round, board, signal, risk) {
        Decision::Suggest(advice) => advice,
        other => return other,
    };
    // Both current-rule and one-turn signal strategies finish at the same
    // capability-filtered boundary. This does not issue a ticket.
    if !board.frame.legal.contains(&advice.choice) {
        return Decision::Silent;
    }
    let review = board.preview.review(&advice.choice, || {
        board.trial().and_then(field_hint::declared_cap)
    });
    reviewed(advice, review)
}

fn reservation_beat(text: &str) -> Option<u64> {
    let mut beats = text
        .split(['。', '；', '，', ';', ','])
        .filter_map(|clause| {
            let (_, tail) = clause.split_once('第')?;
            let (beat, tail) = field_hint::digit(tail)?;
            let (event, obligation) = tail.strip_prefix('拍')?.split_once('前')?;
            (beat > 0
                && !event.is_empty()
                && (obligation.starts_with("留出") || obligation.starts_with("预留")))
            .then_some(beat as u64)
        });
    let beat = beats.next()?;
    beats.next().is_none().then_some(beat)
}

fn reviewed(mut advice: Advice, review: Review) -> Decision {
    let phase = |at_end| if at_end { "拍末" } else { "操作后" };
    let note = match review {
        Review::Absent => return Decision::Suggest(advice),
        Review::Invalid => {
            return Decision::Hold("本拍的操作预览不完整或与面板不符，暂不建议操作。".into())
        }
        Review::ConflictingLimit => {
            return Decision::Hold("预览没有列出与题面一致的上限，暂不建议操作。".into())
        }
        Review::UnknownChange => {
            return Decision::Hold("预览缺少可核对的阶段读数，不能把未知变化当成零。".into())
        }
        Review::Exceeded { at_end, value, max } => {
            return Decision::Hold(format!(
                "按本拍预览，{}读数会到 {value}，超过上限 {max}，暂不建议操作。",
                phase(at_end)
            ))
        }
        Review::Within { at_end, value, max } => {
            let relation = if value == max {
                "正好达到"
            } else {
                "低于"
            };
            format!(
                "按本拍预览，{}读数为 {value}，{relation}上限 {max}。",
                phase(at_end)
            )
        }
        Review::AllWithin(n) => format!("按本拍预览，列出的 {n} 项读数在各自检查时点均未超限。"),
    };
    advice
        .explanation
        .get_or_insert_with(String::new)
        .push_str(&note);
    Decision::Suggest(advice)
}
fn choose(round: &Round, f: &Frame, trial: Option<&Value>, signal: &Signal) -> Option<Advice> {
    let base = round.suggestion_for(f)?;
    let (choice, reason, explanation) = if let Some(t) = trial {
        if let Some(answer) = signal.advice(f, t) {
            return answer;
        }
        let (c, r, g) = field_hint::select(f, base, t)?;
        (
            c,
            r,
            Some(field_hint::explain(f, c, r, t["remaining"].as_u64(), g)),
        )
    } else {
        (base.0, base.1, None)
    };
    Some(Advice {
        choice: choice.into(),
        reason,
        explanation,
    })
}
pub(crate) fn answer(decision: Decision, voice: Voice) -> Value {
    let mut map = Map::with_capacity(3);
    match decision {
        Decision::Suggest(a) => {
            let reply = match voice {
                Voice::Warm => Value::String("我陪你看着，走哪一步由你定。".into()),
                Voice::Quiet => Value::String("你来选。".into()),
                Voice::NotAuthorized => Value::Null,
            };
            map.insert("choice".into(), Value::String(a.choice));
            map.insert("reply".into(), reply);
            map.insert(
                "why".into(),
                a.explanation.map_or(Value::Null, Value::String),
            );
        }
        Decision::Hold(why) => {
            map.insert("choice".into(), Value::Null);
            map.insert("reply".into(), Value::Null);
            map.insert("why".into(), Value::String(why));
        }
        Decision::Silent => {
            map.insert("choice".into(), Value::Null);
            map.insert("reply".into(), Value::Null);
            map.insert(
                "why".into(),
                Value::String("当前没有可提供的下一步建议。".into()),
            );
        }
    }
    Value::Object(map)
}
