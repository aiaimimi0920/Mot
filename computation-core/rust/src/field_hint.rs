use crate::context::Frame;
use serde_json::Value;
mod buffer;
mod constraints;
#[cfg(test)]
mod evidence_tests;
mod exchange;
mod final_beat;
mod finish;
mod recipe;
mod repair;
mod routing;
pub(crate) mod salt;
mod short_plan;
mod standby;
mod transfer;
pub(crate) use constraints::digit;
pub(crate) use repair::RepairWatch;
pub(crate) use short_plan::estimate::{Estimate, Forecast};
pub(crate) use short_plan::pair::{
    declared_route, observation as pair_observation, recognizes as declared_pair, retry_tail,
    route as pair_route, Gap, Goal, PanelProjection, PlanKind, Residual, Risk,
};
pub(crate) use short_plan::priority::declared_cap;
pub(crate) use transfer::stages::{read as stage_plan, Checkpoint};

// Explain only refusals we can identify from the same public predicates as
// the selector. A missing grant or terminal board is not a missing effect.
pub(crate) fn uncertainty(f: &Frame, t: &Value) -> Option<String> {
    let text = t["objective"].as_str()?;
    if f.legal.is_empty() || t["status"] != "playing" || t["remaining"].as_u64()? == 0 {
        return None;
    }
    let only_jump = matches!(f.legal.as_slice(), [choice] if choice == "起跳");
    if only_jump || transfer::unknown_adjustment(&f.legal, t, text) {
        if let Some((lo, hi)) = transfer::platform(text) {
            let adjustment = if only_jump {
                ""
            } else {
                "；题面没标明各按钮会改变多少力度"
            };
            match transfer::grounded_force(t) {
                Some(force) if force < lo => {
                    return Some(format!(
                    "当前力度是 {force}，平台范围是 {lo}–{hi}，至少还差 {}。先别起跳{adjustment}。",
                    lo - force
                ))
                }
                Some(force) if force > hi => {
                    return Some(format!(
                    "当前力度是 {force}，平台范围是 {lo}–{hi}，至少要减 {}。先别起跳{adjustment}。",
                    force - hi
                ))
                }
                None => {
                    return Some(format!(
                        "平台范围是 {lo}–{hi}，但当前力度或落地状态无法确认，先别起跳。"
                    ))
                }
                _ => {}
            }
        }
    }
    if f.legal.iter().any(|a| a == "封缸") {
        if let Some(reason) = finish::excess_dose(t, text) {
            return Some(reason);
        }
    }
    if finish::missing_dose(t, text) {
        let (water, pigment) = finish::order(text)?;
        let w = t["state"]["水"].as_i64()?;
        let p = t["state"]["色素"].as_i64()?;
        return Some(format!(
            "离订单还差 {} 份水、{} 份色素，先别封缸。题面没标明各配料会增加多少，不能确定该加哪种。",
            water - w,
            pigment - p
        ));
    }
    if let Some(reason) = short_plan::priority::cabin_hold(&f.legal, t, text) {
        return Some(reason);
    }
    if let Some(Err(reason)) = transfer::stages::plan(&f.legal, t, text) {
        return Some(reason.to_owned());
    }
    if let Some(rest) = text.strip_prefix("电容要充至") {
        if let Some((target, "再放电点亮信标。倍压器翻倍，手摇只加一。")) = constraints::digit(rest)
        {
            if let (Some(charge), Some(0), Some(left)) = (
                t["state"]["电量"]
                    .as_i64()
                    .filter(|n| (0..=999).contains(n)),
                t["state"]["灯"].as_i64(),
                t["remaining"].as_u64(),
            ) {
                if charge > target {
                    return Some(format!(
                        "当前电量是 {charge}，已超过题面要求的 {target}，且没有降压手段，先不建议继续操作。"
                    ));
                }
                if charge == target && !f.legal.iter().any(|a| a == "点灯") {
                    return Some(format!(
                        "当前电量已达 {target}，但「点灯」当前不可用，先不建议继续蓄电。"
                    ));
                }
                return Some(format!(
                    "当前电量是 {charge}，剩余 {left} 回合内按当前可用按钮无法凑准 {target} 并点亮信标，先不建议操作。"
                ));
            }
        }
    }
    if text.starts_with("擦亮碑面读路标(") && t["state"]["雾"].as_i64() == Some(1) {
        return Some(
            "穿雾后碑文已不可见；当前缺少可核实的碑文读数或对应岔路不可用，不能盲选岔路。".into(),
        );
    }
    if text.starts_with("管路有一处漏点。隔离左路后测压：")
        && t["state"]["隔离"].as_i64() == Some(0)
        && t["state"]["压力"].as_i64() == Some(-1)
    {
        return Some(
            "当前压力读数未显示；缺少可核实的测压依据或剩余回合不足以重新隔左测压，不能盲目维修。"
                .into(),
        );
    }
    if text.contains("气压表") && text.contains("偏差") && text.contains("绳长") {
        if t["state"]["站"].as_i64() == Some(1) {
            if let (Some(n), Some(rope)) = (
                t["state"]["表"].as_i64().filter(|n| (0..=999).contains(n)),
                t["state"]["绳长"]
                    .as_i64()
                    .filter(|n| (0..=999).contains(n)),
            ) {
                return Some(format!(
                    "山站表值是 {n}，当前绳长为 {rope}。题面没标明基站偏差的增减方向及单次加绳长度，不能单凭山站读数确定绳长。"
                ));
            }
        }
    }
    if text.contains("一次试曝显示底片是否偏暗") && text.contains("正式曝光可选")
    {
        if let Some(exp) = t["state"]["曝光"].as_i64().filter(|n| *n >= 1) {
            return Some(format!(
                "当前曝光为 {exp} 档，灰卡读数已不再显示；题面没标明灰卡数值与偏暗的对应关系，不能确定继续开快门还是直接冲洗。"
            ));
        }
        return Some("当前无法完成试曝核对底片明暗，先不建议盲目曝光。".into());
    }
    if text.contains("校准台能看出罗盘是否反向") && text.contains("离台后按罗盘行进")
    {
        if t["state"]["出发"].as_i64() == Some(1) {
            return Some(
                "离台后倒向读数已不可见，且题面没标明倒向数值与循正、循反的对应关系，不能盲选行进方向。"
                    .into(),
            );
        }
        return Some("当前无法在校准台核实罗盘方向，先不建议盲目离台。".into());
    }
    last_beat(t).then(|| "只剩最后一拍。题面没给足结算依据，我不能确认按哪个能完成目标。".into())
}

fn last_beat(trial: &Value) -> bool {
    trial["status"] == "playing" && trial["remaining"].as_u64() == Some(1)
}

/// Local, session-only: never infer a preference or write it to the memory DB.
#[derive(Default)]
pub(crate) struct Pace {
    refusals: Option<(u64, u8, u64)>,
}
impl Pace {
    pub fn decline(&mut self, epoch: u64, turn: u64) {
        let n = self.refusals.filter(|x| x.0 == epoch).map_or(0, |x| x.1);
        self.refusals = Some((epoch, n.saturating_add(1), turn));
    }
    pub fn resting(&self, epoch: u64, turn: u64) -> bool {
        self.refusals
            .is_some_and(|(e, n, t)| e == epoch && n >= 2 && turn.saturating_sub(t) <= 2)
    }
}

/// The action comes from the already scope/schema-filtered mask. No rule card,
/// hidden gauges, action effects, or arbitrary objective text enter the prose.
pub(crate) fn select<'a>(
    f: &'a Frame,
    fallback: (&'a str, &'static str),
    trial: &Value,
) -> Option<(&'a str, &'static str, Option<(&'static str, i64)>)> {
    // A legal button (including a newly unlocked one) is not evidence that
    // the public prerequisite has been met. Never reconstruct unseen effects.
    let objective = trial["objective"].as_str().unwrap_or("");
    if let Some(decision) = exchange::pick(&f.legal, trial, objective) {
        return decision.map(|choice| (choice, "public_coproduct_recovery", None));
    }
    if let Some(decision) = recipe::pick(&f.legal, trial, objective) {
        return decision.map(|choice| (choice, "public_recipe_split", None));
    }
    if let Some(decision) = standby::pick(&f.legal, trial, objective) {
        return decision.map(|choice| {
            (
                choice,
                if objective.match_indices("须先").any(|(idx, prefix)| {
                    objective[idx + prefix.len()..]
                        .strip_prefix(choice)
                        .is_some_and(|tail| tail.starts_with('；'))
                }) {
                    "public_standby_prime"
                } else {
                    "public_standby_ready"
                },
                None,
            )
        });
    }
    if objective.contains("只容") && objective.contains("交替进排") {
        return buffer::pick(objective, trial, &f.legal);
    }
    if objective.contains("挂重") && objective.contains("制动") {
        let (goal, tail) = constraints::digit(objective.strip_prefix("带邮袋滑到山下，挂重恰好")?)?;
        let s = &trial["state"];
        let weight = s["挂重"].as_u64()?;
        if tail != "格时制动有效。"
            || trial["status"] != "playing"
            || s["失控"] != 0
            || s["高度"].as_u64()? == 0
            || s["邮袋"] != 1
        {
            return None;
        }
        let turns = trial["remaining"].as_u64()?;
        let deficit = (goal as u64).checked_sub(weight)?;
        let name = if deficit == 0 && turns > 0 {
            "放索"
        } else if deficit > 0 && turns > 1 {
            "系砝码"
        } else {
            return None;
        };
        let choice = f.legal.iter().find(|a| a.as_str() == name)?;
        return Some((choice, "public_brake_load", Some(("挂重", weight as i64))));
    }
    if let Some(decision) = finish::select(&f.legal, trial, objective) {
        return decision;
    }
    if let Some(decision) = transfer::select(&f.legal, trial, objective) {
        return decision;
    }
    if let Some(decision) = routing::select(&f.legal, trial, objective) {
        return decision;
    }
    if let Some(decision) = short_plan::priority::select(&f.legal, trial, objective) {
        return decision.map(|(choice, reason, gauge)| (choice, reason, Some(gauge)));
    }
    if let Some(decision) = short_plan::approach::select(&f.legal, trial, objective) {
        return decision.map(|(action, basis)| (action, "public_approach", Some(basis)));
    }
    if let Some(decision) = short_plan::retrieval::select(&f.legal, trial, objective) {
        return decision.map(|(action, gauge)| (action, "public_retrieval", Some(gauge)));
    }
    if let Some(decision) = short_plan::decide(&f.legal, trial) {
        return decision.map(|(choice, gauge)| (choice, "public_short_plan", Some(gauge)));
    }
    if let Some(decision) = constraints::decide(&f.legal, trial) {
        return decision.map(|(choice, reason, gauge)| (choice, reason, Some(gauge)));
    }
    if objective.contains("测深回波0代表浅矿、1代表需先延长钻杆") {
        let echo = trial["state"]["回波"].as_i64()?;
        let rod = trial["state"]["杆"].as_i64()?;
        let name = match (echo, rod) {
            (-1, 0 | 1) => "测深",
            (1, 0) => "加杆",
            (0, 0) | (1, 1) => "钻取",
            _ => return None,
        };
        let choice = f.legal.iter().find(|s| s.as_str() == name)?;
        return Some((choice, "public_prerequisite", Some(("回波", echo))));
    }
    for (warning, gauge, unmet, safe) in [
        ("接地前通电会烧丝", "接地", 0, "接地线"),
        ("必须先卸载再换保险丝", "卡住", 1, "卸载"),
    ] {
        if objective.contains(warning) {
            let value = trial["state"][gauge]
                .as_i64()
                .filter(|v| matches!(v, 0 | 1))?;
            if value == unmet {
                let choice = f.legal.iter().find(|s| s.as_str() == safe)?;
                return Some((choice, "public_prerequisite", Some((gauge, value))));
            }
        }
    }
    // The player-facing brief itself warns about the base instrument's offset.
    // Never infer the platform distance or propose a winning rope length.
    if trial["objective"]
        .as_str()
        .is_some_and(|s| s.contains("气压表") && s.contains("偏差") && s.contains("绳长"))
    {
        if trial["state"]["站"].as_i64() == Some(0) {
            if let Some(n) = trial["state"]["表"]
                .as_i64()
                .filter(|n| (-1..=999).contains(n))
            {
                let (name, why) = if n < 0 {
                    ("校表", "public_calibration")
                } else {
                    ("登站", "public_reference")
                };
                if let Some(choice) = f.legal.iter().find(|s| s.as_str() == name) {
                    return Some((choice, why, Some(("表", n))));
                }
            }
        }
        return None;
    }
    if (objective.contains("一次试曝显示底片是否偏暗") && objective.contains("正式曝光可选"))
        || (objective.contains("校准台能看出罗盘是否反向")
            && objective.contains("离台后按罗盘行进"))
    {
        return None;
    }
    // Only a fallback remains. Neither list order, unlocking nor a label
    // overlap establishes an action's effect relative to a stated bound.
    if last_beat(trial) {
        return final_beat::choose(&f.legal, trial, objective)
            .map(|(choice, reason, reading)| (choice, reason, Some(reading)));
    }
    if f.legal.len() > 1 && has_quantity_bound(objective) {
        return None;
    }
    if fallback.1 != "newly_available_choice" && f.legal.len() > 1 {
        for gauge in ["索桥", "体力", "木材", "库存", "水位", "绳"] {
            if let Some(n) = trial["state"][gauge]
                .as_i64()
                .filter(|n| (-999..=999).contains(n))
            {
                if let Some(choice) = f.legal.iter().find(|s| s.contains(gauge)) {
                    return Some((choice, "visible_gauge_choice", Some((gauge, n))));
                }
            }
        }
    }
    Some((fallback.0, fallback.1, None))
}

// Recognize a bound, not its value or an action cost. Do not borrow a
// numeral from another clause; no game, gauge or action vocabulary needed.
fn has_quantity_bound(text: &str) -> bool {
    text.split(['，', '。', '；', '：', ',', '.', ';', ':'])
        .any(|clause| {
            ["至少", "最多"].iter().any(|op| {
                clause.split_once(op).is_some_and(|(_, tail)| {
                    tail.chars()
                        .any(|c| c.is_ascii_digit() || "零一二两三四五六七八九十百千万".contains(c))
                })
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Status;
    use serde_json::json;

    #[test]
    fn incomplete_public_rules_explain_the_gap_without_inventing_action_effects() {
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 1,
            status: Status::Playing,
            reason: None,
            legal: vec!["起跳".into(), "微调".into(), "蓄力".into()],
        };
        let mut t = json!({"objective":"起跳时蓄力决定落点，三至四为平台，落空结束。",
            "remaining":3,"status":"playing","state":{"力":2}});
        let low = uncertainty(&f, &t).unwrap();
        assert!(low.contains("还差 1") && low.contains("先别起跳"));
        f.legal.reverse();
        assert_eq!(uncertainty(&f, &t).unwrap(), low);
        t["state"]["力"] = json!(6);
        assert!(uncertainty(&f, &t).unwrap().contains("至少要减 2"));
        t["state"]["力"] = json!(4);
        assert!(uncertainty(&f, &t).is_none());
        t["state"]["力"] = Value::Null;
        assert!(uncertainty(&f, &t).unwrap().contains("无法确认"));

        f.legal = vec!["封缸".into(), "底液".into(), "浓浆".into()];
        t = json!({"objective":"染料浓度是色素与水的比例，订单需要两份水配四份色素。",
            "remaining":3,"status":"playing","state":{"水":0,"色素":3,"封缸":0}});
        let incomplete = uncertainty(&f, &t).unwrap();
        assert!(incomplete.contains("还差 2 份水、1 份色素") && incomplete.contains("先别封缸"));
        f.legal.reverse();
        assert_eq!(uncertainty(&f, &t).unwrap(), incomplete);
        t["state"]["水"] = json!(2);
        t["state"]["色素"] = json!(4);
        assert!(uncertainty(&f, &t).is_none());
        t["state"]["水"] = Value::Null;
        assert!(uncertainty(&f, &t).is_none());
    }

    #[test]
    fn cleared_review_mark_releases_only_the_identified_batch() {
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 3,
            status: Status::Playing,
            reason: None,
            legal: vec!["复检".into(), "装箱".into()],
        };
        let rule = "质检把第三件标为返工件，普通装箱不会消除标记，错装无法追回。";
        let mut t =
            json!({"objective":rule,"remaining":2,"state":{"生产":3,"返工":0,"装箱":0,"拒收":0}});
        let ask = |f: &Frame, t: &Value| {
            select(f, ("复检", "first_current_legal_choice"), t).map(|a| a.0.to_owned())
        };
        assert_eq!(ask(&f, &t).as_deref(), Some("装箱"));
        f.legal.reverse();
        t["state"]["返工"] = json!(3);
        assert_eq!(ask(&f, &t).as_deref(), Some("复检"));
        t["objective"] = json!(rule.replace("第三件", "第四件"));
        assert_eq!(ask(&f, &t), None);
        t["objective"] = json!(rule);
        t["state"]["返工"] = json!(4); // cannot identify a fourth item among three
        assert_eq!(ask(&f, &t), None);
        t["state"].as_object_mut().unwrap().remove("返工");
        assert_eq!(ask(&f, &t), None);
        t["state"]["返工"] = json!(0);
        f.legal.retain(|s| s != "装箱");
        assert_eq!(ask(&f, &t), None);
    }
    #[test]
    fn filter_maintenance_depends_on_public_load_cost_and_work_left() {
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 0,
            status: Status::Playing,
            reason: None,
            legal: vec!["反冲".into(), "过滤".into()],
        };
        let rule = "过滤网处理四桶后堵塞，反冲用掉两桶清水但清除堵塞。累计处理六桶。";
        let mut t = json!({"objective":rule,"remaining":4,"state":{"堵度":3,"净水":2,"处理":4}});
        let pick = |f: &Frame, t: &Value| {
            select(f, ("反冲", "first_current_legal_choice"), t).map(|a| a.0.to_owned())
        };
        assert_eq!(pick(&f, &t).as_deref(), Some("过滤"));
        t["objective"] = json!(rule.replace("四桶后", "三桶后"));
        f.legal.reverse();
        assert_eq!(pick(&f, &t).as_deref(), Some("反冲"));
        t["state"]["净水"] = json!(1);
        assert_eq!(pick(&f, &t), None);
        t["state"]["净水"] = json!(2);
        t["remaining"] = json!(1);
        assert_eq!(pick(&f, &t), None);
        t["remaining"] = json!(4);
        t["state"]["处理"] = json!(6);
        assert_eq!(pick(&f, &t), None);
        t["state"]["处理"] = json!(2); // since last cleaning cannot exceed lifetime total
        assert_eq!(pick(&f, &t), None);
        t["state"]["处理"] = json!(4);
        t["state"].as_object_mut().unwrap().remove("堵度");
        assert_eq!(pick(&f, &t), None);
        t["state"]["堵度"] = json!(0);
        f.legal.retain(|a| a != "过滤");
        assert_eq!(pick(&f, &t), None);
    }
    #[test]
    fn route_commit_depends_on_public_deadlines_and_current_options() {
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 0,
            status: Status::Playing,
            reason: None,
            legal: vec!["过岔".into(), "拨岔".into(), "候车".into()],
        };
        let mut t = json!({"objective":"旧线第二拍封闭，调度员可在道岔前转到新线。车头第三拍进站。",
            "turn":0,"remaining":4,"state":{"过岔":0,"新线":0,"封闭":0,"延误":0}});
        let answer = |f: &Frame, t: &Value| {
            select(f, ("过岔", "first_current_legal_choice"), t).map(|a| a.0.to_owned())
        };
        assert_eq!(answer(&f, &t).as_deref(), Some("拨岔"));
        f.legal.reverse();
        t["state"]["新线"] = json!(1);
        assert_eq!(answer(&f, &t).as_deref(), Some("过岔"));
        t["state"]["新线"] = json!(0);
        let rule = t["objective"].as_str().unwrap().to_owned();
        t["objective"] = json!(rule.replace("第二拍", "第四拍"));
        assert_eq!(answer(&f, &t).as_deref(), Some("过岔"));
        t["objective"] = json!(rule.replace("第二拍", "第三拍"));
        assert_eq!(answer(&f, &t), None); // simultaneous events: order unknown
        t["objective"] = json!(rule);
        f.legal.retain(|s| s != "拨岔");
        assert_eq!(answer(&f, &t), None); // no first-legal fallback
        f.legal.push("拨岔".into());
        t["state"]["过岔"] = json!(1);
        assert_eq!(answer(&f, &t), None); // too late to switch
        t["state"]["过岔"] = Value::Null;
        assert_eq!(answer(&f, &t), None);
    }
    #[test]
    fn drill_requires_public_depth_and_matching_rod() {
        let f = Frame {
            epoch: 1,
            rev: 2,
            turn: 1,
            status: Status::Playing,
            reason: None,
            legal: vec!["钻取".into()],
        };
        for (echo, rod, allow) in [
            (Value::Null, json!(0), false),
            (json!(2), json!(0), false),
            (json!(1), Value::Null, false),
            (json!(-1), json!(0), false),
            (json!(1), json!(0), false),
            (json!(0), json!(1), false),
            (json!(0), json!(0), true),
            (json!(1), json!(1), true),
        ] {
            let t = json!({"objective":"测深回波0代表浅矿、1代表需先延长钻杆","state":{"回波":echo,"杆":rod}});
            assert_eq!(
                select(&f, ("钻取", "first_current_legal_choice"), &t).is_some(),
                allow
            );
        }
    }

    #[test]
    fn warning_without_public_evidence_or_permitted_prerequisite_abstains() {
        let mut f = Frame {
            epoch: 1,
            rev: 1,
            turn: 0,
            status: Status::Playing,
            reason: None,
            legal: vec!["送电".into()],
        };
        let t = json!({"objective":"接地前通电会烧丝","state":{"接地":0}});
        assert!(select(&f, ("送电", "first_current_legal_choice"), &t).is_none());
        f.legal.push("接地线".into());
        for missing in [Value::Null, json!("?"), json!(2)] {
            let mut unknown = t.clone();
            unknown["state"]["接地"] = missing;
            assert!(select(&f, ("送电", "newly_available_choice"), &unknown).is_none());
        }
        let mut satisfied = t;
        satisfied["state"]["接地"] = json!(1);
        assert_eq!(
            select(&f, ("送电", "newly_available_choice"), &satisfied)
                .unwrap()
                .0,
            "送电"
        );
    }
}
pub(crate) fn explain(
    f: &Frame,
    choice: &str,
    reason: &str,
    remaining: Option<u64>,
    gauge: Option<(&str, i64)>,
) -> String {
    if reason == "public_coproduct_recovery" {
        return format!("两边都还没备够。按面板说明，交换能把另一边需要的那份留下，直接排掉就用不上了。要不要试试「{choice}」？一次能补多少，还得看下一拍。");
    }
    if reason == "public_recipe_split" {
        return format!("按面板配方，一种材料已经备齐，另一种正好还缺两份。现在有原料，可以考虑「{choice}」，再看新读数。");
    }
    if reason == "public_standby_ready" {
        return format!(
            "备用泵已引水，主泵还没到吸空的桶数，不必再准备一次。可以考虑「{choice}」。"
        );
    }
    if reason == "public_standby_prime" {
        return format!("备用泵还没引水；趁主泵仍可用，可以先「{choice}」。");
    }
    if let Some((label, n)) = gauge {
        if let Some(note) = transfer::journey::explain(reason, label, n, choice) {
            return note;
        }
        let basis = match reason {
            "public_heat_ready" => "当前炉火已到烧制下限，等下去还会降温",
            "public_heat_low" => "还没到烧制下限，有煤可补，添完再核对火候",
            "public_heat_margin" => "只算每拍散热，余热能覆盖待做的板数；焊接本身是否耗热还要核对",
            "public_heat_reserve" => "按待做板数扣完散热就守不住温度下限，先留出余量",
            "public_soil_moist" => "已有这回合生长需要的水，不必冒险再浇",
            "public_soil_dry" => "现在缺水，先确认一次浇水不会超过烂根上限",
            "public_keep_stock" => "还没超过留种下限，先别急着捕",
            "public_stock_surplus" => "扣除留种数后的余量已覆盖捕获缺口，先确认单次捕量不超过余量",
            "public_move_first" => "还没到目标格，冻结只管这一拍；先移动再核对位置",
            "public_at_marker" => "正好到了要标定的格子，不必继续移动",
            "public_peak_gap" => "按当前水位加上洪峰涨幅，堤还不够高；这拍加固未必就能挡住",
            "public_required_load" => "还有必需品没装，先核对单件重量，确认不超重再动手",
            "public_load_complete" => "两项数量都已备齐，当前总重没有超限",
            "public_required_exhibit" => "要保护的展品还没入柜，先核对它的重量，确认不超重再动手",
            "public_buffer_empty" => "缓冲区没有可排出的存量；先确认单次进量能放下",
            "public_buffer_full" => "缓冲区已到题面容量，继续进料没有空位，先向下游排出",
            "public_buffer_stock" => "缓冲区已经有存量，可以先向下游排出，不用猜一次能进多少",
            "public_finish" => "当前读数已满足题面给的收尾条件，不必继续准备",
            "public_final_floor" => "升降台已到题面要求的楼层，现在可以下台",
            "public_final_mark" => "另一座封印已经解除，脉冲已冷却，先处理剩下的封印",
            "public_final_medicine" => "水已够配药，只剩一拍，不必继续收露",
            "public_final_return" => "货已经卸空，题面还要求把同一个空箱送回仓库",
            "public_retrieval" if n == 0 => "还没拿到要带回的东西，现在不宜空手返程",
            "public_retrieval" => "要带回的东西已经拿到了，不必再取一次",
            "public_fill" => "可以按公开桶容量先备水，再按新读数核对封桶条件",
            "public_stage_missing" => "题面要求的准备还没完成，先别用后面的操作",
            "public_stage_ready" => "题面要求的准备已经完成，不必再做一次",
            "public_aligned" => "这个包裹的颜色与当前闸板方向相符",
            "public_misaligned" => "这个包裹的颜色与当前闸板方向不同",
            "public_weight" => "按题面给出的左箱读数对应关系，可以决定送哪一箱",
            "public_route_closing" => "旧线会在进站前封闭，要改线就得在过岔之前",
            "public_next_bend" => "下一格的弯向已标明，手势只管这一拍",
            "public_brake_load" if choice == "放索" => "已经带上邮袋，挂重正好符合制动条件",
            "public_brake_load" => "已经带上邮袋，但挂重还没达到制动要求",
            "public_route_open" => "按公开时刻，车头先到站，旧线才封闭，不必为这次封线改道",
            "public_route_selected" => "已经选了新线，不必再拨一次道岔",
            "public_unweighed" => "还没有左箱读数，先称重再决定送哪一箱",
            "public_short_plan" if label == "左" && matches!(choice, "双联" | "单联") => {
                "按题面的翻板规则，剩余回合内有办法让两块板按要求一明一暗"
            }
            "public_short_plan" if label == "左" => {
                "按当前库存和每次能运的箱数，剩余回合内有办法让两仓均衡"
            }
            "public_short_plan" if label == "电量" => {
                "按题面的手摇加一与倍压翻倍规则，剩余回合内能凑准目标电量点亮信标"
            }
            "public_short_plan" => "按题面的等待和消耗算，剩余回合还容得下收尾",
            "public_delayed_meeting" => {
                "你已经在目标格；按当前题面，若影子下一拍照原样复制这个增量，就会与你会合"
            }
            "public_test_due" => "下一拍就是风压测试，朝向已对准风向，题面要求测试时拉紧绳子",
            "public_marker_due" => {
                "这拍操作后就会塌方，题面说会退回营标；趁还能立标，先保住已走的这段"
            }
            "public_approach" => "按当前位置和准备状态，先顾及题面标出的那一段；这只是眼前一步",
            "public_budget" => "按题面给出的消耗和剩余回合，这一步仍留有余量",
            "public_filter_below_limit" => "滤网还没到堵塞阈值，不必花净水反冲",
            "public_filter_at_limit" => "滤网已到堵塞阈值，现有净水够反冲，之后还有时间继续过滤",
            "public_balance" => "按题面的两侧要求，这一步能补较少的一侧",
            "public_reading" => "这次读数已可见，不必再花一拍重复读取",
            _ => "",
        };
        if !basis.is_empty() {
            return format!("面板上「{label}」是 {n}。{basis}，可以考虑「{choice}」。");
        }
    }
    if let ("public_prerequisite", Some((label, n))) = (reason, gauge) {
        return format!(
            "面板上「{label}」是 {n}。题面提醒有先后顺序，可以先「{choice}」，不用急着按其他按钮。"
        );
    }
    if reason == "public_calibration" {
        return format!("题面说基站的气压表可能有偏差。可以先「{choice}」留个参照；现在还不能判断该放多长的绳。");
    }
    if let ("public_reference", Some((_, n))) = (reason, gauge) {
        return format!(
            "基站表值是 {n}。可以「{choice}」后再比较读数；单凭基站这一格还定不了绳长。"
        );
    }
    let basis = if f.legal.len() == 1 {
        "现在能选的只有这一项".to_owned()
    } else if reason == "newly_available_choice" {
        "上一步还没有这个选项".to_owned()
    } else if let Some((label, n)) = gauge {
        format!("面板上「{label}」是 {n}，有个选项正好和它有关")
    } else {
        format!("眼前有 {} 个可选走法", f.legal.len())
    };
    let time = remaining
        .filter(|n| *n <= 999)
        .map_or(String::new(), |n| format!("，还剩 {n} 回合"));
    format!("{basis}{time}。可以试试「{choice}」；我看不到这一步的结果。")
}
