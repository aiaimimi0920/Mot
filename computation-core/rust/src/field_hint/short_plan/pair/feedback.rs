//! A single observation point, not a policy tree. Keep the shared route as
//! the fallback; uncertainty must never create a route or extend its deadline.
use super::{model::Readings, search::Route, Model, PlanKind, Risk};

pub(super) fn choose<'a>(
    model: &Model<'a>,
    legal: &[String],
    time: i64,
    declared: Route<'a>,
    risk: &Risk,
) -> Option<(Route<'a>, PlanKind)> {
    let shared = model.paths(
        legal,
        &risk.excluded,
        time,
        [None, Some((risk.button, risk.residual))],
    )?;
    if shared == declared {
        return Some((declared, PlanKind::Declared));
    }
    if declared.first == risk.button
        && shared.first != declared.first
        && declared.turns < shared.turns
        && risk.excluded.is_empty()
        && can_recheck(model, legal, risk, declared.turns, shared.turns)
    {
        return Some((declared, PlanKind::Recheck));
    }
    Some((shared, PlanKind::Detour))
}

fn can_recheck(model: &Model, legal: &[String], risk: &Risk, nominal: i64, fallback: i64) -> bool {
    let Some(turn) = model.turn.checked_add(1) else {
        return false;
    };
    let Some(action) = model.actions.iter().find(|a| a.name == risk.button) else {
        return false;
    };
    let Some((normal, events)) = model.settle(action, model.start) else {
        return false;
    };
    let Some(drift) = risk
        .residual
        .project(normal, events, model.window_mask(turn))
    else {
        return false;
    };
    // No information gain if the branch changed or the two outcomes coincide.
    if normal == drift || drift == model.start || !model.allowed(turn, &drift) {
        return false;
    }

    // At first detection, matching the fallback in the worse case suffices.
    // Once confirmed again, require a strict saving even if the offset persists.
    let drift_budget = fallback - 1 - i64::from(!risk.newly_detected);
    recover(model, legal, turn, drift, drift_budget, Some(risk.button))
        && recover(model, legal, turn, normal, nominal - 1, None)
}

fn recover(
    model: &Model,
    legal: &[String],
    turn: u64,
    start: Readings,
    time: i64,
    avoid: Option<&str>,
) -> bool {
    if model.finished(&start) {
        return true;
    }
    if time <= 0 {
        return false;
    }
    // A real replan sees a fresh menu. Don't depend on regaining a lost
    // button later, or repeating the uncertain button after another offset.
    let mut excluded = [""; super::model::MAX_ACTIONS];
    let mut len = 0usize;
    for a in &model.actions {
        if Some(a.name) == avoid || !a.available(&start) {
            excluded[len] = a.name;
            len += 1;
        }
    }
    model
        .paths_from((start, turn), legal, &excluded[..len], time, [None], false)
        .is_some()
}
