use crate::{
    context::Frame,
    field_hint,
    mood::{Round, Voice},
};
use serde_json::{json, Value};
mod signal;
pub(crate) use signal::Signal;
#[cfg(test)]
mod public_targets_tests;

/// Shared public decision before observe attaches a confirmation ticket.
pub(crate) struct Advice {
    pub choice: String,
    pub reason: &'static str,
    pub explanation: Option<String>,
}
pub(crate) fn decide(
    round: &Round,
    board: &crate::context::DecisionBoard,
    signal: &Signal,
) -> Option<Advice> {
    if board.unresolved_reservation() {
        return None;
    }
    let advice = choose(round, &board.frame, board.trial(), signal)?;
    // Both current-rule and one-turn signal strategies finish at the same
    // capability-filtered boundary. This does not issue a ticket.
    board.frame.legal.contains(&advice.choice).then_some(advice)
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
pub(crate) fn answer(advice: Option<&Advice>, voice: Voice) -> Value {
    match advice {
        Some(a) => json!({"choice":a.choice,"why":a.explanation,"reply":match voice {
            Voice::Warm=>Some("我陪你看着，走哪一步由你定。"),
            Voice::Quiet=>Some("你来选。"),
            Voice::NotAuthorized=>None,
        }}),
        None => json!({"choice":null,"why":"当前没有可提供的下一步建议。","reply":null}),
    }
}
