//! Author-displayed polarized film exposure legend, cross-checked against
//! live public gauges. All labels use stack `ShortStr` (`Copy`).
use super::{Frame, Status, Value};
use crate::short_str::ShortStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExposureRule {
    pub gauge: ShortStr,
    pub unread_value: i64,
    pub reading: i64,
    pub exposure_gauge: ShortStr,
    pub exposure: i64,
    pub normal_value: i64,
    pub dark_value: i64,
    pub normal_stops: i64,
    pub dark_stops: i64,
    pub shutter_delta: i64,
    pub sample_choice: ShortStr,
    pub shutter_choice: ShortStr,
    pub develop_choice: ShortStr,
}

impl ExposureRule {
    pub(crate) fn same_contract(&self, other: &Self) -> bool {
        self.gauge == other.gauge
            && self.unread_value == other.unread_value
            && self.exposure_gauge == other.exposure_gauge
            && self.normal_value == other.normal_value
            && self.dark_value == other.dark_value
            && self.normal_stops == other.normal_stops
            && self.dark_stops == other.dark_stops
            && self.shutter_delta == other.shutter_delta
            && self.sample_choice == other.sample_choice
            && self.shutter_choice == other.shutter_choice
            && self.develop_choice == other.develop_choice
    }

    pub(crate) fn required_stops(&self, sampled_reading: i64) -> Option<i64> {
        if sampled_reading == self.normal_value {
            Some(self.normal_stops)
        } else if sampled_reading == self.dark_value {
            Some(self.dark_stops)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExposureState {
    Absent,
    Invalid(&'static str),
    Published(ExposureRule),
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

impl ExposureState {
    pub(super) fn project(f: &Frame, trial: &Value, wire: &Value) -> Self {
        let Some(raw) = wire.get("visible_exposure") else {
            return Self::Absent;
        };
        if f.status != Status::Playing
            || f.legal.is_empty()
            || trial["remaining"].as_u64().is_none_or(|n| n == 0)
        {
            return Self::Absent;
        }
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("公开测光规则格式不正确，先不建议操作。");
        };
        if obj.get("kind").and_then(Value::as_str) != Some("exposure_stops_v1") {
            return Self::Invalid("公开测光规则版本不受支持，先不建议操作。");
        }
        if obj.get("for_turn").and_then(Value::as_u64) != Some(f.turn) {
            return Self::Invalid("公开测光规则的拍号与当前画面不一致，先不建议操作。");
        }
        let Some(gauge) = label_short(obj, "gauge") else {
            return Self::Invalid("公开测光规则缺少有效的试曝读数名称，先不建议操作。");
        };
        let Some(exposure_gauge) = label_short(obj, "exposure_gauge").filter(|s| *s != gauge)
        else {
            return Self::Invalid("公开测光规则缺少有效的曝光档位名称，先不建议操作。");
        };
        if obj.get("unread_value").and_then(Value::as_i64) != Some(-1) {
            return Self::Invalid("公开测光规则缺少有效的未读标记，先不建议操作。");
        }
        let Some(normal_value) = obj
            .get("normal_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("公开测光规则缺少有效的常片读数编码，先不建议操作。");
        };
        let Some(dark_value) = obj
            .get("dark_value")
            .and_then(Value::as_i64)
            .filter(|n| (0..=999).contains(n) && *n != normal_value)
        else {
            return Self::Invalid("公开测光规则缺少有效的暗片读数编码，先不建议操作。");
        };
        let Some(panel_reading) = trial["state"][gauge.as_str()]
            .as_i64()
            .filter(|&n| n == -1 || n == normal_value || n == dark_value)
        else {
            return Self::Invalid("面板试曝读数不在公开测光规则定义的范围内，先不建议操作。");
        };
        if obj.get("reading").and_then(Value::as_i64) != Some(panel_reading) {
            return Self::Invalid("公开测光规则的试曝读数与面板不一致，先不建议操作。");
        }
        let Some(panel_exposure) = trial["state"][exposure_gauge.as_str()]
            .as_i64()
            .filter(|n| (0..=999).contains(n))
        else {
            return Self::Invalid("面板缺少当前曝光档位读数，先不建议操作。");
        };
        if obj.get("exposure").and_then(Value::as_i64) != Some(panel_exposure) {
            return Self::Invalid("公开测光规则的曝光档位与面板不一致，先不建议操作。");
        }
        let Some(normal_stops) = obj
            .get("normal_stops")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开测光规则缺少有效的常片目标档位，先不建议操作。");
        };
        let Some(dark_stops) = obj
            .get("dark_stops")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n) && *n != normal_stops)
        else {
            return Self::Invalid("公开测光规则缺少有效的暗片目标档位，先不建议操作。");
        };
        let Some(shutter_delta) = obj
            .get("shutter_delta")
            .and_then(Value::as_i64)
            .filter(|n| (1..=999).contains(n))
        else {
            return Self::Invalid("公开测光规则缺少有效的单次快门增档值，先不建议操作。");
        };
        let Some(sample_choice) = label_short(obj, "sample_choice") else {
            return Self::Invalid("公开测光规则缺少有效的试曝动作名称，先不建议操作。");
        };
        let Some(shutter_choice) =
            label_short(obj, "shutter_choice").filter(|s| *s != sample_choice)
        else {
            return Self::Invalid("公开测光规则缺少有效的快门动作名称，先不建议操作。");
        };
        let Some(develop_choice) = label_short(obj, "develop_choice")
            .filter(|s| *s != sample_choice && *s != shutter_choice)
        else {
            return Self::Invalid("公开测光规则缺少有效的冲洗动作名称，先不建议操作。");
        };

        if f.turn == 0 && (panel_exposure != 0 || panel_reading != -1) {
            return Self::Invalid("公开测光规则在开局第 0 拍的状态异常，先不建议操作。");
        }
        if panel_exposure > 0 && panel_reading != -1 {
            return Self::Invalid("正式曝光开始后试曝格未清空，读数状态矛盾，先不建议操作。");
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
                        "公开测光快照中的上一拍操作标记格式或拍号不一致，先不建议操作。",
                    )
                }
                Some(Some(c))
                    if (panel_exposure == 0 && panel_reading != -1 && c != sample_choice)
                        || (panel_exposure == 0 && c == shutter_choice) =>
                {
                    return Self::Invalid(
                        "公开测光规则的阶段读数与上一拍实际操作不一致，先不建议操作。",
                    )
                }
                _ => {}
            }
        }

        Self::Published(ExposureRule {
            gauge,
            unread_value: -1,
            reading: panel_reading,
            exposure_gauge,
            exposure: panel_exposure,
            normal_value,
            dark_value,
            normal_stops,
            dark_stops,
            shutter_delta,
            sample_choice,
            shutter_choice,
            develop_choice,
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

    pub(crate) fn published(&self) -> Option<&ExposureRule> {
        match self {
            Self::Published(r) => Some(r),
            _ => None,
        }
    }
}
