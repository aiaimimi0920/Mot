use crate::context::Frame;
use serde_json::Value;
mod buffer;
mod constraints;
#[cfg(test)]
mod evidence_tests;
mod exchange;
mod finish;
mod recipe;
mod repair;
mod routing;
mod short_plan;
mod standby;
mod transfer;
pub(crate) use repair::RepairWatch;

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
                if objective.contains(&format!("须先{choice}；")) {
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
        && trial["state"]["站"].as_i64() == Some(0)
    {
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
    // Only a fallback remains. Neither list order, unlocking nor a label
    // overlap establishes an action's effect relative to a stated bound.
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
        let basis = match reason {
            "public_buffer_empty" => "缓冲区没有可排出的存量；先确认单次进量能放下",
            "public_buffer_full" => "缓冲区已到题面容量，继续进料没有空位，先向下游排出",
            "public_buffer_stock" => "缓冲区已经有存量，可以先向下游排出，不用猜一次能进多少",
            "public_finish" => "当前读数已满足题面给的收尾条件，不必继续准备",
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
