//! Author-displayed distorted compass navigation legend, cross-checked against
//! live public gauges. All labels use stack `ShortStr` (`Copy`).
use super::{Frame, Status, Value};
use crate::short_str::ShortStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CompassRule {
    pub gauge: ShortStr,
    pub unread_value: i64,
    pub reading: i64,
    pub stage_gauge: ShortStr,
    pub bench_stage: i64,
    pub march_stage: i64,
    pub stage: i64,
    pub progress_gauge: ShortStr,
    pub progress: i64,
    pub target_distance: i64,
    pub step_delta: i64,
    pub normal_value: i64,
    pub reversed_value: i64,
    pub calibrate_choice: ShortStr,
    pub depart_choice: ShortStr,
    pub normal_choice: ShortStr,
    pub reversed_choice: ShortStr,
}

impl CompassRule {
    pub(crate) fn same_contract(&self, other: &Self) -> bool {
        self.gauge == other.gauge
            && self.unread_value == other.unread_value
            && self.stage_gauge == other.stage_gauge
            && self.bench_stage == other.bench_stage
            && self.march_stage == other.march_stage
            && self.progress_gauge == other.progress_gauge
            && self.target_distance == other.target_distance
            && self.step_delta == other.step_delta
            && self.normal_value == other.normal_value
            && self.reversed_value == other.reversed_value
            && self.calibrate_choice == other.calibrate_choice
            && self.depart_choice == other.depart_choice
            && self.normal_choice == other.normal_choice
            && self.reversed_choice == other.reversed_choice
    }

    pub(crate) fn required_choice(&self, sampled_reading: i64) -> Option<ShortStr> {
        if sampled_reading == self.normal_value {
            Some(self.normal_choice)
        } else if sampled_reading == self.reversed_value {
            Some(self.reversed_choice)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompassState {
    Absent,
    Invalid(&'static str),
    Published(CompassRule),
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

impl CompassState {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_compass") else {
            return Self::Absent;
        };
        if f.status != Status::Playing
            || f.legal.is_empty()
            || trial["remaining"].as_u64().is_none_or(|n| n == 0)
        {
            return Self::Absent;
        }
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("公开罗盘规则格式不正确，先不建议操作。");
        };
        if obj.get("kind").and_then(Value::as_str) != Some("compass_heading_v1") {
            return Self::Invalid("公开罗盘规则版本不受支持，先不建议操作。");
        }
        if obj.get("for_turn").and_then(Value::as_u64) != Some(f.turn) {
            return Self::Invalid("公开罗盘规则的拍号与当前画面不一致，先不建议操作。");
        }
        let Some(gauge) = label_short(obj, "gauge") else {
            return Self::Invalid("公开罗盘规则缺少有效的校准读数名称，先不建议操作。");
        };
        let Some(stage_gauge) = label_short(obj, "stage_gauge").filter(|s| *s != gauge) else {
            return Self::Invalid("公开罗盘规则缺少有效的离台状态名称，先不建议操作。");
        };
        let Some(progress_gauge) =
            label_short(obj, "progress_gauge").filter(|s| *s != gauge && *s != stage_gauge)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的行进距离名称，先不建议操作。");
        };
        if obj.get("unread_value").and_then(Value::as_i64) != Some(-1) {
            return Self::Invalid("公开罗盘规则缺少有效的未读标记，先不建议操作。");
        }
        let Some(normal_value) = obj
            .get("normal_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("公开罗盘规则缺少有效的正向读数编码，先不建议操作。");
        };
        let Some(reversed_value) = obj
            .get("reversed_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n) && *n != normal_value)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的反向读数编码，先不建议操作。");
        };
        let Some(panel_reading) = trial["state"][gauge.as_str()]
            .as_i64()
            .filter(|&n| n == -1 || n == normal_value || n == reversed_value)
        else {
            return Self::Invalid("面板罗盘读数不在公开罗盘规则定义的范围内，先不建议操作。");
        };
        if obj.get("reading").and_then(Value::as_i64) != Some(panel_reading) {
            return Self::Invalid("公开罗盘规则的校准读数与面板不一致，先不建议操作。");
        }
        let Some(bench_stage) = obj
            .get("bench_stage")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("公开罗盘规则缺少有效的校准台阶段值，先不建议操作。");
        };
        let Some(march_stage) = obj
            .get("march_stage")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n) && *n != bench_stage)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的行进阶段值，先不建议操作。");
        };
        let Some(panel_stage) = trial["state"][stage_gauge.as_str()]
            .as_i64()
            .filter(|&n| n == bench_stage || n == march_stage)
        else {
            return Self::Invalid("面板离台阶段读数不在公开罗盘规则定义的范围内，先不建议操作。");
        };
        if obj.get("stage").and_then(Value::as_i64) != Some(panel_stage) {
            return Self::Invalid("公开罗盘规则的阶段值与面板不一致，先不建议操作。");
        }
        let Some(panel_progress) = trial["state"][progress_gauge.as_str()]
            .as_i64()
            .filter(|n| (-999..=999).contains(n))
        else {
            return Self::Invalid("面板缺少当前行进距离读数，先不建议操作。");
        };
        if obj.get("progress").and_then(Value::as_i64) != Some(panel_progress) {
            return Self::Invalid("公开罗盘规则的行进距离与面板不一致，先不建议操作。");
        }
        let Some(target_distance) = obj
            .get("target_distance")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开罗盘规则缺少有效的目标距离，先不建议操作。");
        };
        let Some(step_delta) = obj
            .get("step_delta")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开罗盘规则缺少有效的单次行进距离，先不建议操作。");
        };
        let Some(calibrate_choice) = label_short(obj, "calibrate_choice") else {
            return Self::Invalid("公开罗盘规则缺少有效的校准动作名称，先不建议操作。");
        };
        let Some(depart_choice) =
            label_short(obj, "depart_choice").filter(|s| *s != calibrate_choice)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的离台动作名称，先不建议操作。");
        };
        let Some(normal_choice) = label_short(obj, "normal_choice")
            .filter(|s| *s != calibrate_choice && *s != depart_choice)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的正向行进动作名称，先不建议操作。");
        };
        let Some(reversed_choice) = label_short(obj, "reversed_choice")
            .filter(|s| *s != calibrate_choice && *s != depart_choice && *s != normal_choice)
        else {
            return Self::Invalid("公开罗盘规则缺少有效的反向行进动作名称，先不建议操作。");
        };

        if f.turn == 0 && (panel_stage != bench_stage || panel_reading != -1 || panel_progress != 0)
        {
            return Self::Invalid("公开罗盘规则在开局第 0 拍的状态异常，先不建议操作。");
        }
        if panel_stage == bench_stage && panel_progress != 0 {
            return Self::Invalid("尚未离台但行进距离不为零，读数状态矛盾，先不建议操作。");
        }
        if panel_stage == march_stage && panel_reading != -1 {
            return Self::Invalid("离台后罗盘校准格未清空，读数状态矛盾，先不建议操作。");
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
                        "公开罗盘快照中的上一拍操作标记格式或拍号不一致，先不建议操作。",
                    )
                }
                Some(Some(c))
                    if (panel_stage == bench_stage
                        && ((panel_reading != -1 && c != calibrate_choice)
                            || c == depart_choice
                            || c == normal_choice
                            || c == reversed_choice))
                        || (panel_stage == march_stage && c == calibrate_choice) =>
                {
                    return Self::Invalid(
                        "公开罗盘规则的阶段读数与上一拍实际操作不一致，先不建议操作。",
                    )
                }
                _ => {}
            }
        }

        Self::Published(CompassRule {
            gauge,
            unread_value: -1,
            reading: panel_reading,
            stage_gauge,
            bench_stage,
            march_stage,
            stage: panel_stage,
            progress_gauge,
            progress: panel_progress,
            target_distance,
            step_delta,
            normal_value,
            reversed_value,
            calibrate_choice,
            depart_choice,
            normal_choice,
            reversed_choice,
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

    pub(crate) fn published(&self) -> Option<&CompassRule> {
        match self {
            Self::Published(r) => Some(r),
            _ => None,
        }
    }
}
