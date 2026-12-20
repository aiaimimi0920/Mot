//! Author-displayed periodic phase legend and check timing, cross-checked
//! against the live public gauges. Never derived from hidden game cards.
use super::{Frame, Status, Value};
use crate::short_str::ShortStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhaseTiming {
    AfterAction,
    AfterToggle,
}

impl PhaseTiming {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "after_action" => Some(Self::AfterAction),
            "after_toggle" => Some(Self::AfterToggle),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::AfterAction => "行动后（切换前）",
            Self::AfterToggle => "切换后（拍末）",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PhaseRule {
    pub gauge: ShortStr,
    pub unread_value: i64,
    pub period: u64,
    pub safe_value: i64,
    pub hazard_value: i64,
    pub reading: i64,
    pub sample_choice: ShortStr,
    pub wait_choice: Option<ShortStr>,
    pub act_choice: ShortStr,
    pub check_phase: PhaseTiming,
}

impl PhaseRule {
    pub(crate) fn opposite(&self, value: i64) -> Option<i64> {
        if value == self.safe_value {
            Some(self.hazard_value)
        } else if value == self.hazard_value {
            Some(self.safe_value)
        } else {
            None
        }
    }

    /// Given a pre-toggle sample `sampled_value` taken during `sampled_beat`
    /// (`0`-indexed, shown on panel at `turn == sampled_beat + 1`), return the
    /// phase value that `act_choice` encounters on `current_turn`.
    pub(crate) fn active_value_at(
        &self,
        sampled_beat: u64,
        sampled_value: i64,
        current_turn: u64,
    ) -> Option<i64> {
        let elapsed = current_turn.checked_sub(sampled_beat).filter(|&d| d > 0)?;
        let other = self.opposite(sampled_value)?;
        let pre_toggle = if elapsed % 2 == 0 {
            sampled_value
        } else {
            other
        };
        match self.check_phase {
            PhaseTiming::AfterAction => Some(pre_toggle),
            PhaseTiming::AfterToggle => self.opposite(pre_toggle),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhaseState {
    Absent,
    Invalid(&'static str),
    Published(PhaseRule),
}

fn valid_label(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('_')
        && s.chars().count() <= 24
        && s.chars().all(char::is_alphanumeric)
}

impl PhaseState {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_phase") else {
            return Self::Absent;
        };
        if f.status != Status::Playing
            || f.legal.is_empty()
            || trial["remaining"].as_u64().is_none_or(|n| n == 0)
        {
            return Self::Absent;
        }
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("公开相位规则格式不正确，先不建议操作。");
        };
        let Some(gauge) = obj
            .get("gauge")
            .and_then(Value::as_str)
            .filter(|s| valid_label(s))
            .and_then(ShortStr::try_new)
        else {
            return Self::Invalid("公开相位规则缺少有效的读数名称，先不建议操作。");
        };
        let Some(panel_reading) = trial["state"][gauge.as_str()]
            .as_i64()
            .filter(|n| (-1..=999).contains(n))
        else {
            return Self::Invalid("面板缺少相位读数的当前公开值，先不建议操作。");
        };
        if obj.get("unread_value").and_then(Value::as_i64) != Some(-1) {
            return Self::Invalid("公开相位规则缺少有效的未读标记，先不建议操作。");
        }
        if obj.get("period").and_then(Value::as_u64) != Some(2) {
            return Self::Invalid("公开相位规则仅支持已核实的二拍交替周期，先不建议操作。");
        }
        let Some(safe_value) = obj
            .get("safe_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("公开相位规则缺少区分安全与危险的读数图例，先不建议操作。");
        };
        let Some(hazard_value) = obj
            .get("hazard_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n) && *n != safe_value)
        else {
            return Self::Invalid("公开相位规则缺少区分安全与危险的读数图例，先不建议操作。");
        };
        let Some(check_phase) = obj
            .get("check_phase")
            .and_then(Value::as_str)
            .and_then(PhaseTiming::parse)
        else {
            return Self::Invalid("公开相位规则没说明判定按行动后还是切换后计算，先不建议操作。");
        };
        let Some(sample_choice) = obj
            .get("sample_choice")
            .and_then(Value::as_str)
            .filter(|s| valid_label(s))
            .and_then(ShortStr::try_new)
        else {
            return Self::Invalid("公开相位规则缺少有效的采样动作名称，先不建议操作。");
        };
        let Some(act_choice) = obj
            .get("act_choice")
            .and_then(Value::as_str)
            .filter(|s| valid_label(s) && *s != sample_choice.as_str())
            .and_then(ShortStr::try_new)
        else {
            return Self::Invalid("公开相位规则缺少有效的执行动作名称，先不建议操作。");
        };
        let wait_choice = match obj.get("wait_choice") {
            Some(Value::Null) => None,
            Some(Value::String(s))
                if valid_label(s)
                    && s.as_str() != sample_choice.as_str()
                    && s.as_str() != act_choice.as_str() =>
            {
                let Some(w) = ShortStr::try_new(s) else {
                    return Self::Invalid("公开相位规则的等待动作配置不正确，先不建议操作。");
                };
                Some(w)
            }
            _ => return Self::Invalid("公开相位规则的等待动作配置不正确，先不建议操作。"),
        };
        if obj.get("wait_clears_reading").and_then(Value::as_bool) != Some(true) {
            return Self::Invalid(
                "公开相位规则未保证非采样拍清除旧读数，无法确认读数所属拍号，先不建议操作。",
            );
        }
        if obj.get("for_turn").and_then(Value::as_u64) != Some(f.turn) {
            return Self::Invalid("公开相位规则的拍号与当前画面不一致，先不建议操作。");
        }
        if obj.get("reading").and_then(Value::as_i64) != Some(panel_reading)
            || (panel_reading != -1 && panel_reading != safe_value && panel_reading != hazard_value)
        {
            return Self::Invalid("公开相位规则的当前读数与面板或图例不一致，先不建议操作。");
        }
        if f.turn == 0 && panel_reading != -1 {
            return Self::Invalid("公开相位规则在开局第 0 拍已带有上一拍读数，先不建议操作。");
        }
        if let Some(step_raw) = wire.get("player_step") {
            let parsed = step_raw.as_object().and_then(|step| {
                if step.len() != 2 || step.get("turn")?.as_u64()? != f.turn {
                    return None;
                }
                match step.get("choice")? {
                    Value::Null => Some(None),
                    Value::String(c) if f.turn > 0 && !c.is_empty() => Some(Some(c.as_str())),
                    _ => None,
                }
            });
            match parsed {
                None => {
                    return Self::Invalid(
                        "公开相位快照中的上一拍操作标记格式或拍号不一致，先不建议操作。",
                    )
                }
                Some(Some(c))
                    if (panel_reading != -1 && c != sample_choice)
                        || (panel_reading == -1 && c == sample_choice) =>
                {
                    return Self::Invalid("公开相位读数与上一拍实际操作不一致，先不建议操作。");
                }
                _ => {}
            }
        }
        if obj.len() != 13 || obj.get("kind").and_then(Value::as_str) != Some("periodic_phase_v1") {
            return Self::Invalid("公开相位规则版本或字段格式不正确，先不建议操作。");
        }
        Self::Published(PhaseRule {
            gauge,
            unread_value: -1,
            period: 2,
            safe_value,
            hazard_value,
            reading: panel_reading,
            sample_choice,
            wait_choice,
            act_choice,
            check_phase,
        })
    }

    pub(crate) fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    pub(crate) fn invalid_reason(&self) -> Option<&'static str> {
        match self {
            Self::Invalid(why) => Some(why),
            _ => None,
        }
    }

    pub(crate) fn published(&self) -> Option<&PhaseRule> {
        match self {
            Self::Published(rule) => Some(rule),
            _ => None,
        }
    }
}
