//! Author-displayed reserve target and deadline timing, cross-checked against
//! the live public gauges. Never derived from hidden game cards or routes.
use super::{Frame, Status, Value};
use crate::short_str::ShortStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveOp {
    Eq,
    Ge,
    Gt,
    Ne,
}

impl ReserveOp {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "=" => Some(Self::Eq),
            ">=" => Some(Self::Ge),
            ">" => Some(Self::Gt),
            "!" | "!=" => Some(Self::Ne),
            _ => None,
        }
    }

    pub(crate) fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ge => ">=",
            Self::Gt => ">",
            Self::Ne => "!=",
        }
    }

    pub(crate) fn matches(self, value: i64, target: i64) -> bool {
        match self {
            Self::Eq => value == target,
            Self::Ge => value >= target,
            Self::Gt => value > target,
            Self::Ne => value != target,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeadlinePhase {
    BeforeAction,
    AfterAction,
}

impl DeadlinePhase {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "before_action" => Some(Self::BeforeAction),
            "after_action" => Some(Self::AfterAction),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::BeforeAction => "行动前",
            Self::AfterAction => "行动后",
        }
    }

    pub(crate) fn last_action_turn(self, deadline_turn: u64) -> u64 {
        match self {
            Self::AfterAction => deadline_turn,
            Self::BeforeAction => deadline_turn.saturating_sub(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReserveRule {
    pub gauge: ShortStr,
    pub op: ReserveOp,
    pub target: i64,
    pub current: i64,
    pub satisfied: bool,
    pub deadline_turn: u64,
    pub deadline_phase: DeadlinePhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reserve {
    Absent,
    Invalid(&'static str),
    Published(ReserveRule),
}

fn valid_gauge_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('_')
        && s.chars().count() <= 24
        && s.chars().all(char::is_alphanumeric)
}

impl Reserve {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_reserve") else {
            return Self::Absent;
        };
        if f.status != Status::Playing
            || f.legal.is_empty()
            || trial["remaining"].as_u64().is_none_or(|n| n == 0)
        {
            return Self::Absent;
        }
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("公开储备规则格式不正确，先不建议操作。");
        };
        let Some(gauge) = obj
            .get("gauge")
            .and_then(Value::as_str)
            .filter(|s| valid_gauge_name(s))
            .and_then(ShortStr::try_new)
        else {
            return Self::Invalid("公开储备规则缺少有效的指标名称，先不建议操作。");
        };
        let Some(panel_current) = trial["state"][gauge.as_str()]
            .as_i64()
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("面板缺少储备指标的当前公开读数，先不建议操作。");
        };
        let Some(op) = obj
            .get("op")
            .and_then(Value::as_str)
            .and_then(ReserveOp::parse)
        else {
            return Self::Invalid(
                "公开储备规则缺少可核对的达标条件（比较符或达标值），先不建议操作。",
            );
        };
        let Some(target) = obj
            .get("target")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid(
                "公开储备规则缺少可核对的达标条件（比较符或达标值），先不建议操作。",
            );
        };
        let Some(deadline_turn) = obj
            .get("deadline_turn")
            .and_then(Value::as_u64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开储备规则缺少有效的截止拍数，先不建议操作。");
        };
        let Some(deadline_phase) = obj
            .get("deadline_phase")
            .and_then(Value::as_str)
            .and_then(DeadlinePhase::parse)
        else {
            return Self::Invalid("公开储备规则没说明截止按行动前还是行动后计算，先不建议操作。");
        };
        if obj.get("for_turn").and_then(Value::as_u64) != Some(f.turn) {
            return Self::Invalid("公开储备规则的拍号与当前画面不一致，先不建议操作。");
        }
        let expected_satisfied = op.matches(panel_current, target);
        if obj.get("current").and_then(Value::as_i64) != Some(panel_current)
            || obj.get("satisfied").and_then(Value::as_bool) != Some(expected_satisfied)
        {
            return Self::Invalid("公开储备规则的当前状态与面板读数不一致，先不建议操作。");
        }
        if obj.len() != 9 || obj.get("kind").and_then(Value::as_str) != Some("reserve_deadline_v1")
        {
            return Self::Invalid("公开储备规则版本或字段格式不正确，先不建议操作。");
        }
        Self::Published(ReserveRule {
            gauge,
            op,
            target,
            current: panel_current,
            satisfied: expected_satisfied,
            deadline_turn,
            deadline_phase,
        })
    }

    pub(crate) fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    pub(crate) fn is_invalid(&self) -> bool {
        matches!(self, Self::Invalid(_))
    }

    pub(crate) fn invalid_reason(&self) -> Option<&'static str> {
        match self {
            Self::Invalid(why) => Some(why),
            _ => None,
        }
    }

    pub(crate) fn published(&self) -> Option<&ReserveRule> {
        match self {
            Self::Published(rule) => Some(rule),
            _ => None,
        }
    }
}
