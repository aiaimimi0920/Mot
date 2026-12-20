//! Author-displayed differential sensor calibration legend, cross-checked
//! against live public gauges. All labels use stack `ShortStr` (`Copy`).
use super::{Frame, Status, Value};
use crate::short_str::ShortStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BiasMode {
    Plus,
    Minus,
}

impl BiasMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "plus" => Some(Self::Plus),
            "minus" => Some(Self::Minus),
            _ => None,
        }
    }

    pub(crate) fn formula_label(self) -> &'static str {
        match self {
            Self::Plus => "山站表 = 落差 + 基站表",
            Self::Minus => "山站表 = 落差 - 基站表",
        }
    }

    pub(crate) fn true_drop(self, station_reading: i64, base_bias: i64) -> Option<i64> {
        match self {
            Self::Plus => station_reading.checked_sub(base_bias),
            Self::Minus => station_reading.checked_add(base_bias),
        }
        .filter(|&d| (0..=999).contains(&d))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CalibrationRule {
    pub gauge: ShortStr,
    pub unread_value: i64,
    pub reading: i64,
    pub stage_gauge: ShortStr,
    pub base_stage: i64,
    pub target_stage: i64,
    pub stage: i64,
    pub bias_mode: BiasMode,
    pub rope_gauge: ShortStr,
    pub rope: i64,
    pub adjust_choice: ShortStr,
    pub adjust_delta: i64,
    pub calibrate_choice: ShortStr,
    pub ascend_choice: ShortStr,
    pub descend_choice: ShortStr,
}

impl CalibrationRule {
    pub(crate) fn same_contract(&self, other: &Self) -> bool {
        self.gauge == other.gauge
            && self.unread_value == other.unread_value
            && self.stage_gauge == other.stage_gauge
            && self.base_stage == other.base_stage
            && self.target_stage == other.target_stage
            && self.bias_mode == other.bias_mode
            && self.rope_gauge == other.rope_gauge
            && self.adjust_choice == other.adjust_choice
            && self.adjust_delta == other.adjust_delta
            && self.calibrate_choice == other.calibrate_choice
            && self.ascend_choice == other.ascend_choice
            && self.descend_choice == other.descend_choice
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CalibrationState {
    Absent,
    Invalid(&'static str),
    Published(CalibrationRule),
}

fn label_short(obj: &serde_json::Map<String, Value>, key: &str) -> Option<ShortStr> {
    let s = obj.get(key)?.as_str()?;
    if s.is_empty()
        || s.starts_with('_')
        || s.chars().count() > 24
        || !s.chars().all(char::is_alphanumeric)
    {
        return None;
    }
    ShortStr::try_new(s)
}

impl CalibrationState {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_calibration") else {
            return Self::Absent;
        };
        if f.status != Status::Playing
            || f.legal.is_empty()
            || trial["remaining"].as_u64().is_none_or(|n| n == 0)
        {
            return Self::Absent;
        }
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("公开校准规则格式不正确，先不建议操作。");
        };
        if obj.get("kind").and_then(Value::as_str) != Some("differential_calibration_v1") {
            return Self::Invalid("公开校准规则版本不受支持，先不建议操作。");
        }
        if obj.get("for_turn").and_then(Value::as_u64) != Some(f.turn) {
            return Self::Invalid("公开校准规则的拍号与当前画面不一致，先不建议操作。");
        }
        let Some(gauge) = label_short(obj, "gauge") else {
            return Self::Invalid("公开校准规则缺少有效的仪表名称，先不建议操作。");
        };
        let Some(stage_gauge) = label_short(obj, "stage_gauge").filter(|s| *s != gauge) else {
            return Self::Invalid("公开校准规则缺少有效的阶段指标名称，先不建议操作。");
        };
        let Some(rope_gauge) =
            label_short(obj, "rope_gauge").filter(|s| *s != gauge && *s != stage_gauge)
        else {
            return Self::Invalid("公开校准规则缺少有效的绳长指标名称，先不建议操作。");
        };
        if obj.get("unread_value").and_then(Value::as_i64) != Some(-1) {
            return Self::Invalid("公开校准规则缺少有效的未读标记，先不建议操作。");
        }
        let Some(panel_reading) = trial["state"][gauge.as_str()]
            .as_i64()
            .filter(|n| (-1..=999).contains(n))
        else {
            return Self::Invalid("面板缺少校准仪表的当前公开读数，先不建议操作。");
        };
        if obj.get("reading").and_then(Value::as_i64) != Some(panel_reading) {
            return Self::Invalid("公开校准规则的仪表读数与面板不一致，先不建议操作。");
        }
        let Some(base_stage) = obj
            .get("base_stage")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("公开校准规则缺少有效的基站阶段标记，先不建议操作。");
        };
        let Some(target_stage) = obj
            .get("target_stage")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n) && *n != base_stage)
        else {
            return Self::Invalid("公开校准规则缺少有效的山站阶段标记，先不建议操作。");
        };
        let Some(panel_stage) = trial["state"][stage_gauge.as_str()]
            .as_i64()
            .filter(|&s| s == base_stage || s == target_stage)
        else {
            return Self::Invalid("面板阶段读数不在公开校准规则定义的范围内，先不建议操作。");
        };
        if obj.get("stage").and_then(Value::as_i64) != Some(panel_stage) {
            return Self::Invalid("公开校准规则的当前阶段与面板不一致，先不建议操作。");
        }
        let Some(bias_mode) = obj
            .get("bias_mode")
            .and_then(Value::as_str)
            .and_then(BiasMode::parse)
        else {
            return Self::Invalid("公开校准规则没说明基站偏差的增减方向，先不建议操作。");
        };
        let Some(panel_rope) = trial["state"][rope_gauge.as_str()]
            .as_i64()
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("面板缺少当前绳长读数，先不建议操作。");
        };
        if obj.get("rope").and_then(Value::as_i64) != Some(panel_rope) {
            return Self::Invalid("公开校准规则的绳长读数与面板不一致，先不建议操作。");
        }
        let Some(adjust_delta) = obj
            .get("adjust_delta")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开校准规则缺少有效的单次加绳长度，先不建议操作。");
        };
        let Some(calibrate_choice) = label_short(obj, "calibrate_choice") else {
            return Self::Invalid("公开校准规则缺少有效的校表动作名称，先不建议操作。");
        };
        let Some(ascend_choice) =
            label_short(obj, "ascend_choice").filter(|s| *s != calibrate_choice)
        else {
            return Self::Invalid("公开校准规则缺少有效的登站动作名称，先不建议操作。");
        };
        let Some(adjust_choice) = label_short(obj, "adjust_choice")
            .filter(|s| *s != calibrate_choice && *s != ascend_choice)
        else {
            return Self::Invalid("公开校准规则缺少有效的调绳动作名称，先不建议操作。");
        };
        let Some(descend_choice) = label_short(obj, "descend_choice")
            .filter(|s| *s != calibrate_choice && *s != ascend_choice && *s != adjust_choice)
        else {
            return Self::Invalid("公开校准规则缺少有效的绳降动作名称，先不建议操作。");
        };

        if f.turn == 0 && (panel_stage != base_stage || panel_reading != -1) {
            return Self::Invalid("公开校准规则在开局第 0 拍的状态异常，先不建议操作。");
        }
        if panel_stage == target_stage && panel_reading == -1 {
            return Self::Invalid("到达山站后仪表仍为未读标记，无法核实读数，先不建议操作。");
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
                        "公开校准快照中的上一拍操作标记格式或拍号不一致，先不建议操作。",
                    )
                }
                Some(Some(c))
                    if (panel_stage == base_stage
                        && panel_reading != -1
                        && c != calibrate_choice)
                        || (panel_stage == base_stage && c == ascend_choice) =>
                {
                    return Self::Invalid(
                        "公开校准规则的阶段读数与上一拍实际操作不一致，先不建议操作。",
                    )
                }
                _ => {}
            }
        }

        Self::Published(CalibrationRule {
            gauge,
            unread_value: -1,
            reading: panel_reading,
            stage_gauge,
            base_stage,
            target_stage,
            stage: panel_stage,
            bias_mode,
            rope_gauge,
            rope: panel_rope,
            adjust_choice,
            adjust_delta,
            calibrate_choice,
            ascend_choice,
            descend_choice,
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

    pub(crate) fn published(&self) -> Option<&CalibrationRule> {
        match self {
            Self::Published(r) => Some(r),
            _ => None,
        }
    }
}
