//! A public phase proposes at most one action. Its lower bound includes
//! necessary follow-up work, not a forecast of the result or a queued tail.
use super::{journey, Hint, Value};

type Names = &'static [&'static str];
type Basis = (&'static str, i64);
const INVALID: &str = "阶段读数不完整或相互矛盾，暂不建议操作。";
const UNKNOWN: &str = "题面没有给出能核实的阶段顺序，先不建议操作。";

pub(super) fn flag(t: &Value, names: Names) -> Option<Basis> {
    let mut keys = names.iter().filter(|k| t["state"].get(**k).is_some());
    let label = *keys.next()?;
    let n = t["state"][label].as_i64()?;
    (keys.next().is_none() && matches!(n, 0 | 1)).then_some((label, n))
}

pub(super) struct Step {
    names: Names,
    reason: &'static str,
    basis: Basis,
    minimum: u64,
}

impl Step {
    pub(super) fn new(names: Names, reason: &'static str, basis: Basis, minimum: u64) -> Self {
        Self {
            names,
            reason,
            basis,
            minimum,
        }
    }

    pub(super) fn pair(ready: bool, basis: Basis, prepare: Names, use_it: Names) -> Self {
        if ready {
            Self::new(use_it, "public_stage_ready", basis, 1)
        } else {
            Self::new(prepare, "public_stage_missing", basis, 2)
        }
    }

    pub(super) fn choose(self, mask: &[String], left: u64) -> Result<Hint<'_>, &'static str> {
        if left < self.minimum {
            return Err(match (self.minimum, self.reason) {
                (3, "public_journey_prepare") => "准备、出发和收尾至少还需 3 拍，剩余回合不足。",
                (2, "public_journey_depart") => "出发后还要收尾，至少还需 2 拍，剩余回合不足。",
                (2, _) => "完成当前准备和后续操作至少还需 2 拍，剩余回合不足。",
                _ => "剩余回合不足，先不建议操作。",
            });
        }
        let mut matches = mask.iter().filter(|s| self.names.contains(&s.as_str()));
        let (Some(name), None) = (matches.next(), matches.next()) else {
            return Err("当前阶段没有唯一可用的操作，先不跳到下一阶段。");
        };
        Ok((name, self.reason, Some(self.basis)))
    }
}

// A valid position may still forbid acting. In particular a stranded
// journey has evidence for a transition but not for a return trip.
pub(crate) struct Plan {
    pub(crate) at: Option<Checkpoint>,
    pub(super) next: Result<Step, &'static str>,
}

impl Plan {
    pub(super) fn unknown() -> Self {
        Self::stop(UNKNOWN)
    }

    fn stop(why: &'static str) -> Self {
        Self {
            at: None,
            next: Err(why),
        }
    }
}

fn winch(t: &Value, text: &str) -> Option<Plan> {
    let rule = text.replace("压下闸柄", "压闸").replace("起吊", "提升");
    if rule != "一人压闸，另一人提升；闸只维持一次提升，连拉会滑到底。" {
        return Some(Plan::unknown());
    }
    let basis = flag(t, &["压闸", "闸已压下"])?;
    let state = t["state"].as_object()?;
    match state.len() {
        1 => {}
        2 => {
            state.get("高度")?.as_u64()?;
        }
        _ => return None,
    }
    let ready = basis.1 == 1;
    Some(Plan {
        at: Some(Checkpoint::Winch(ready)),
        next: Ok(Step::pair(
            ready,
            basis,
            &["压柄", "压下手柄"],
            &["拉盘", "提升"],
        )),
    })
}

fn rework(t: &Value, text: &str) -> Option<Plan> {
    let (item, tail) = super::super::digit(text.strip_prefix("质检把第")?)?;
    if item == 0 || tail != "件标为返工件，普通装箱不会消除标记，错装无法追回。"
    {
        return Some(Plan::unknown());
    }
    let s = &t["state"];
    if s.as_object()?.len() != 4 || s["拒收"] != 0 || s["装箱"] != 0 {
        return None;
    }
    // Never assign effects to processing an intermediate item.
    if s["生产"].as_i64()? != item {
        return Some(Plan::stop(
            "还不能核实题面指定的那件货，先不建议复检或装箱。",
        ));
    }
    let mark = s["返工"].as_i64()?;
    if mark != 0 && mark != item {
        return None;
    }
    let clear = mark == 0;
    Some(Plan {
        at: Some(Checkpoint::Rework(clear)),
        next: Ok(Step::pair(clear, ("返工", mark), &["复检"], &["装箱"])),
    })
}

// None is reserved for unrelated tasks. An unverified variant must not
// fall through to a menu-order guess, even when only one action is legal.
pub(crate) fn read(t: &Value, text: &str) -> Option<Plan> {
    let parsed = if text.contains("单向闸") || text.contains("联票") {
        journey::read(t, text)
    } else if text.contains("一人压") || text.contains("连拉会滑到底") {
        winch(t, text)
    } else if text.contains("质检把第") || text.contains("返工件") {
        rework(t, text)
    } else {
        return None;
    };
    Some(parsed.unwrap_or_else(|| Plan::stop(INVALID)))
}

pub(in crate::field_hint) fn plan<'a>(
    mask: &'a [String],
    t: &Value,
    text: &str,
) -> Option<Result<Hint<'a>, &'static str>> {
    let plan = read(t, text)?;
    Some(
        plan.next
            .and_then(|step| step.choose(mask, t["remaining"].as_u64().ok_or(INVALID)?)),
    )
}

// History keeps only the public checkpoint, never a button or a ticket.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Checkpoint {
    Journey(journey::Milestone),
    Winch(bool),
    Rework(bool),
}

impl Checkpoint {
    pub(crate) fn transition<S: AsRef<str>>(self, before: Self, net: &[(S, i128)]) -> &'static str {
        use Checkpoint::*;
        match (before, self) {
            (Journey(old), Journey(now)) => now.transition(old),
            (Winch(false), Winch(true)) => "本拍结算后闸已压下，下一次提升前的条件已满足。",
            (Winch(true), Winch(false))
                if net.iter().any(|(k, d)| k.as_ref() == "高度" && *d > 0) =>
            {
                "本拍结算后高度上升，闸已松开。再次提升前要重新压闸。"
            }
            (Winch(true), Winch(false)) => "本拍结算后闸已松开，不能确认高度上升。",
            (Rework(false), Rework(true)) => "本拍结算后返工标记已清除，尚未装箱。",
            (Rework(true), Rework(false)) => "返工标记再次出现，先别装箱。",
            _ => "本拍结算后，所处阶段没有变化。",
        }
    }
}
