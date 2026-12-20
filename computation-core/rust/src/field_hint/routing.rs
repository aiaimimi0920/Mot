//! Compare a current public reading to its *declared* reference, not to a
//! presumed first button, remembered direction, or next parcel in a sequence.
use super::constraints::digit;
use serde_json::Value;

type Answer<'a> = (&'a str, &'static str, Option<(&'static str, i64)>);
pub(super) fn select<'a>(
    mask: &'a [String],
    t: &Value,
    objective: &str,
) -> Option<Option<Answer<'a>>> {
    // Keep legacy snapshots without these fields usable, but an explicitly
    // stopped or exhausted board must never reuse the previous legal mask.
    let inactive =
        t.get("status").is_some_and(|s| s != "playing") || t["remaining"].as_u64() == Some(0);
    if inactive
        && ["小车持续向前", "旧线第", "红蓝包裹", "一箱装镜片"]
            .iter()
            .any(|prefix| objective.starts_with(prefix))
    {
        return Some(None);
    }
    let state = &t["state"];
    let bit = |key: &str| state[key].as_i64().filter(|b| matches!(b, 0 | 1));
    let pick = |name, reason, gauge| {
        mask.iter()
            .find(|s| s.as_str() == name)
            .map(|s| (s.as_str(), reason, Some(gauge)))
    };
    // Known family, incomplete contract => no advice (not first-legal).
    if objective.starts_with("小车持续向前") {
        return Some((|| {
            let pos = state["车格"].as_u64()?;
            if t["status"] != "playing" || bit("脱轨")? != 0 || t["remaining"].as_u64()? == 0 {
                return None;
            }
            let bends = objective
                .strip_prefix("小车持续向前，")?
                .strip_suffix("。指挥员手势只保持一拍。")?;
            // Index only explicitly described cells. A gap does not establish
            // a straight segment, and a previous gesture is not a new command.
            let mut directions = [None; 10]; // digit() accepts single-digit public counts
            for bend in bends.split('、') {
                let (cell, turn) = digit(bend.strip_prefix('第')?)?;
                let direction = match turn {
                    "格左弯" => "向左",
                    "格右弯" => "向右",
                    _ => return None,
                };
                if cell == 0 || directions[cell as usize].replace(direction).is_some() {
                    return None;
                }
            }
            let next = usize::try_from(pos.checked_add(1)?).ok()?;
            pick(
                (*directions.get(next)?)?,
                "public_next_bend",
                ("车格", pos as i64),
            )
        })());
    }
    if let Some(schedule) = objective.strip_prefix("旧线第") {
        return Some((|| {
            let (closure, tail) = digit(schedule)?;
            let tail = tail.strip_prefix("拍封闭，调度员可在道岔前转到新线。车头第")?;
            let (arrival, tail) = digit(tail)?;
            let turn = t["turn"].as_i64().filter(|n| *n >= 0)?;
            let remaining = t["remaining"].as_i64()?;
            let new_line = bit("新线")?;
            if tail != "拍进站。"
                || closure == 0
                || arrival <= turn
                || remaining < arrival - turn
                || bit("过岔")? != 0
                || bit("延误")? != 0
                || bit("封闭")? != i64::from(turn >= closure)
            {
                return None;
            }
            // Compare public deadlines before the irreversible crossing. If
            // equal, the brief doesn't say which event resolves first.
            let (action, why) = if new_line == 1 {
                ("过岔", "public_route_selected")
            } else if closure > arrival {
                ("过岔", "public_route_open")
            } else if closure < arrival && arrival - turn >= 2 {
                ("拨岔", "public_route_closing")
            } else {
                return None;
            };
            pick(action, why, ("新线", new_line))
        })());
    }
    let decoded = if objective.starts_with("红蓝包裹") {
        (|| {
            if objective != "红蓝包裹交替到达；闸板方向决定当前包裹去向，错投一次即退件。"
                || bit("错投")? != 0
            {
                return None;
            }
            let parcel = bit("蓝包")?;
            Some((
                parcel,
                bit("蓝向")?,
                ["翻板", "保持"],
                ["public_misaligned", "public_aligned"],
                "蓝包",
            ))
        })()
    } else if objective.starts_with("一箱装镜片") {
        let route = || {
            let rest = objective.strip_prefix("一箱装镜片，另一箱为配重。秤左箱：读数")?;
            let (lens, rest) = digit(rest)?;
            let (weight, rest) = digit(rest.strip_prefix("是镜片，")?)?;
            if rest != "是配重；送镜片进暗房。"
                || lens + weight != 1
                || bit("碎片")? != 0
                || state["送左"].as_i64() != Some(-1)
            {
                return None;
            }
            Some((
                state["秤"].as_i64()?,
                lens,
                ["送右", "送左"],
                ["public_weight"; 2],
                "秤",
            ))
        };
        route()
    } else {
        return None;
    };
    let Some((read, reference, choices, reasons, label)) = decoded else {
        return Some(None);
    };
    Some(match read {
        -1 => pick("称左", "public_unweighed", (label, read)),
        0 | 1 => {
            let i = usize::from(read == reference);
            pick(choices[i], reasons[i], (label, read))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn gesture_follows_the_next_declared_bend_or_abstains() {
        use crate::context::{Frame, Status};
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 3,
            status: Status::Playing,
            reason: None,
            legal: vec!["向左".into(), "向右".into()],
        };
        let rule = "小车持续向前，第四格右弯、第五格左弯。指挥员手势只保持一拍。";
        let mut t =
            json!({"status":"playing","objective":rule,"remaining":3,"state":{"车格":3,"脱轨":0}});
        let ask = |f: &Frame, t: &Value| {
            super::super::select(f, ("向左", "first_current_legal_choice"), t)
                .map(|x| x.0.to_owned())
        };
        assert_eq!(ask(&f, &t).as_deref(), Some("向右"));
        t["objective"] = json!(rule.replace("第四格右弯", "第四格左弯"));
        assert_eq!(ask(&f, &t).as_deref(), Some("向左"));
        t["objective"] = json!(rule.replace("第五格", "第四格"));
        assert_eq!(ask(&f, &t), None);
        t["objective"] = json!(rule);
        f.legal.retain(|s| s != "向右");
        assert_eq!(ask(&f, &t), None);
        f.legal.push("向右".into());
        for pos in [Value::Null, json!(1), json!(5)] {
            t["state"]["车格"] = pos;
            assert_eq!(ask(&f, &t), None);
        }
        t["state"]["车格"] = json!(3);
        t["status"] = json!("won");
        assert_eq!(ask(&f, &t), None);
    }
    #[test]
    fn stopped_or_exhausted_routing_never_reuses_old_buttons() {
        let mask = ["保持".into(), "翻板".into()];
        let rule = "红蓝包裹交替到达；闸板方向决定当前包裹去向，错投一次即退件。";
        let mut t = json!({"status":"playing","remaining":1,"state":{"蓝包":0,"蓝向":0,"错投":0}});
        assert_eq!(select(&mask, &t, rule).unwrap().unwrap().0, "保持");
        for phase in ["won", "lost", "paused"] {
            t["status"] = json!(phase);
            assert_eq!(select(&mask, &t, rule), Some(None));
            assert_eq!(select(&mask, &t, "无关任务"), None);
        }
        t["status"] = json!("playing");
        t["remaining"] = json!(0);
        assert_eq!(select(&mask, &t, rule), Some(None));
    }

    #[test]
    fn parcel_uses_both_current_bits_not_turn_parity() {
        let mask = ["翻板".into(), "保持".into()];
        let rule = "红蓝包裹交替到达；闸板方向决定当前包裹去向，错投一次即退件。";
        for (parcel, gate, want) in [
            (0, 0, "保持"),
            (0, 1, "翻板"),
            (1, 0, "翻板"),
            (1, 1, "保持"),
        ] {
            let mut t = json!({"id":"其他","turn":4,"state":{"蓝包":parcel,"蓝向":gate,"错投":0}});
            assert_eq!(select(&mask, &t, rule).unwrap().unwrap().0, want);
            t["state"]["蓝向"] = Value::Null;
            assert!(select(&mask, &t, rule).unwrap().is_none());
        }
    }
    #[test]
    fn reversed_legend_reverses_choice_unknown_does_not_dispatch() {
        let mask = ["送右".into(), "称左".into(), "送左".into()];
        let t = json!({"state":{"秤":1,"送左":-1,"碎片":0}});
        let a = "一箱装镜片，另一箱为配重。秤左箱：读数一是镜片，零是配重；送镜片进暗房。";
        let b = "一箱装镜片，另一箱为配重。秤左箱：读数零是镜片，一是配重；送镜片进暗房。";
        assert_eq!(select(&mask, &t, a).unwrap().unwrap().0, "送左");
        assert_eq!(select(&mask, &t, b).unwrap().unwrap().0, "送右");
        assert!(select(&mask[..2], &t, a).unwrap().is_none());
        assert!(select(&mask, &t, &a.replace("零是配重", "一是配重"))
            .unwrap()
            .is_none());
        let mut v = t;
        v["state"]["秤"] = json!(-1);
        assert_eq!(select(&mask, &v, a).unwrap().unwrap().0, "称左");
        v["state"]["秤"] = json!(2);
        assert!(select(&mask, &v, a).unwrap().is_none());
    }
}
