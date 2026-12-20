//! Small recognizers for *public* quantities and dependencies. No catalog,
//! level identifiers, action queue, future frames or private effect tables.
use serde_json::Value;

type Pick<'a> = (&'a str, &'static str, (&'static str, i64));
// None: no applicable rule; Some(None): applicable, but no supported choice.
pub(super) fn decide<'a>(legal: &'a [String], trial: &Value) -> Option<Option<Pick<'a>>> {
    let text = trial["objective"].as_str()?;
    let gauge = |k: &str| trial["state"][k].as_i64().filter(|v| (0..=999).contains(v));
    let turns = || {
        trial["remaining"]
            .as_i64()
            .filter(|v| (1..=100).contains(v))
    };
    let pick = |name: &str, why, basis| {
        legal
            .iter()
            .find(|s| s.as_str() == name)
            .map(|s| (s.as_str(), why, basis))
    };
    // Field Trials resolves one legal operation, then the beat's environment.
    // Only the immediately pending beat gives a one-operation reservation.
    let last_action_before = |event: i64| {
        let completed = trial["turn"].as_u64()?;
        Some(completed.checked_add(1)? == u64::try_from(event).ok()?)
    };

    // Only the hold edge has a known displacement. Don't assign step sizes
    // to movement labels or compute a route from unobserved effects.
    if let Some(tail) = text.strip_prefix("镜子下一拍复制你上一拍的增量。要让双方在同一拍同时到第")
    {
        let Some((goal, "格。")) = digit(tail) else {
            return Some(None);
        };
        let Some(me) = gauge("我") else {
            return Some(None);
        };
        // Extra public gauges may qualify the copy (direction, obstacles,
        // pause, etc.). Don't silently interpret an extended ruleset.
        if !trial["state"]
            .as_object()?
            .keys()
            .all(|k| matches!(k.as_str(), "我" | "影" | "上步" | "本步"))
        {
            return Some(None);
        }
        if me == goal {
            return Some((|| {
                let peer = gauge("影")?;
                let delta = gauge("上步")?;
                turns()?;
                if trial["status"] != "playing" || peer == goal || peer + delta != goal {
                    return None;
                }
                pick("停步", "public_delayed_meeting", ("上步", delta))
            })());
        }
    } else if ["我", "影", "上步"]
        .iter()
        .all(|k| trial["state"].get(*k).is_some())
    {
        // The readings alone are not a next-turn contract. Don't fall through
        // to a recommendation merely because hold is the first legal button.
        return Some(None);
    }

    if text.contains("拍风压测试") {
        let schedule = text
            .strip_prefix('第')
            .and_then(digit)
            .and_then(|(change, rest)| {
                let (test, tail) = digit(rest.strip_prefix("拍风向变，第")?)?;
                (change > 0
                    && change < test
                    && tail == "拍风压测试。转篷须先松绳，测试时还须重新拉紧。")
                    .then_some(test)
            });
        let Some(due) = schedule.and_then(last_action_before) else {
            return Some(None);
        };
        if due {
            return Some((|| {
                turns()?;
                let wind = gauge("风向")?;
                if trial["status"] != "playing"
                    || gauge("破损")? != 0
                    || gauge("朝向")? != wind
                    || gauge("绳紧")? != 0
                {
                    return None;
                }
                pick("拉紧", "public_test_due", ("绳紧", 0))
            })());
        }
    }

    if text.contains("拍塌方把你送回最近的营标") {
        let schedule = (|| {
            let (event, tail) = digit(text.strip_prefix('第')?)?;
            let (limit, tail) = digit(tail.strip_prefix("拍塌方把你送回最近的营标；需在")?)?;
            let (goal, tail) = digit(tail.strip_prefix("拍内到里程")?)?;
            let remaining = turns()?;
            (tail == "。"
                && event > 0
                && event < limit
                && goal > 0
                && trial["status"] == "playing"
                && trial["turn"].as_i64()? == limit - remaining)
                .then_some((last_action_before(event)?, goal))
        })();
        let Some((due, goal)) = schedule else {
            return Some(None);
        };
        if due {
            return Some((|| {
                let pos = gauge("里程")?;
                if pos == 0 || pos >= goal || gauge("营标")? != 0 {
                    return None;
                }
                pick("立标", "public_marker_due", ("里程", pos))
            })());
        }
    }

    // Trigger maintenance by the current load, not by the lifetime total or
    // the mere presence of the maintenance button. Do not forecast water yield.
    if let Some(rule) = text.strip_prefix("过滤网处理") {
        return Some((|| {
            let (limit, tail) = digit(rule)?;
            let (cost, tail) = digit(tail.strip_prefix("桶后堵塞，反冲用掉")?)?;
            let (goal, tail) = digit(tail.strip_prefix("桶清水但清除堵塞。累计处理")?)?;
            let (load, done, stock) = (gauge("堵度")?, gauge("处理")?, gauge("净水")?);
            let time = turns()?;
            if tail != "桶。"
                || limit == 0
                || cost == 0
                || load > limit
                || load > done
                || done >= goal
            {
                return None;
            }
            if load < limit {
                pick("过滤", "public_filter_below_limit", ("堵度", load))
            } else if stock >= cost && time > 1 {
                pick("反冲", "public_filter_at_limit", ("堵度", load))
            } else {
                None
            }
        })());
    }

    // An exact, monotone target. Read both increments AND the target from
    // the brief, not from action order or a lookup of winning trajectories.
    for (target_clause, gauge_name, unit, actions) in [
        ("校到", "钟针", "格", ["快拨", "慢拨"]),
        ("棋台宽", "石位", "格", ["短推", "长推"]),
    ] {
        if !text.contains(target_clause) || !actions.iter().all(|a| text.contains(a)) {
            continue;
        }
        return Some((|| {
            let target = number_after(text, target_clause)?;
            let step = |a: &str| {
                let tail = text.split_once(a)?.1;
                let (n, rest) = digit(tail)?;
                (n > 0 && rest.starts_with(unit)).then_some(n)
            };
            let deltas = [step(actions[0])?, step(actions[1])?];
            let pos = gauge(gauge_name)?;
            let budget = turns()?;
            let allowed = std::array::from_fn::<_, 2, _>(|i| {
                legal
                    .iter()
                    .find(|s| s.as_str() == actions[i])
                    .map(|s| (s.as_str(), deltas[i]))
            });
            let min = allowed.iter().flatten().map(|x| x.1).min()?;
            let max = allowed.iter().flatten().map(|x| x.1).max()?;
            for (a, d) in allowed.into_iter().flatten() {
                let left = target - pos - d;
                // Only currently permitted increments enter this bounded check.
                if left >= 0
                    && (0..budget.min(left / min + 1)).any(|k| {
                        let extra = left - k * min;
                        extra == 0
                            || (max > min
                                && extra > 0
                                && extra % (max - min) == 0
                                && extra / (max - min) <= k)
                    })
                {
                    return Some((a, "public_budget", (gauge_name, pos)));
                }
            }
            None
        })());
    }

    // Resource floor plus mandatory outstanding work. If spending now would
    // strand the remaining work, prefer replenishment; never invent its yield.
    if text.contains("生态水")
        && text.contains("完成两项")
        && text.contains("发电一次耗")
        && text.contains("灌溉一次耗")
    {
        return Some((|| {
            let floor = number_after(text, "保留")?;
            let water = gauge("水")?;
            let job = |action, meter, cost_clause| {
                let cost = number_after(text, cost_clause)?;
                Some((gauge(meter)? == 0).then_some((action, cost)))
            };
            let needs = [
                job("灌溉", "田", "灌溉一次耗")?,
                job("发电", "电", "发电一次耗")?,
            ];
            let time = turns()?;
            let n = needs.iter().flatten().count() as i64;
            if n == 0 || time < n {
                return None;
            }
            if water < floor + needs.iter().flatten().map(|x| x.1).sum::<i64>() {
                return (time > n)
                    .then(|| pick("接雨", "public_budget", ("水", water)))
                    .flatten();
            }
            needs
                .into_iter()
                .flatten()
                .find_map(|(a, _)| pick(a, "public_budget", ("水", water)))
        })());
    }

    // Paired gauges with symmetric controls. Compare only explicitly paired
    // actions; do not infer arbitrary lever effects from the first legal item.
    for (goal, labels, actions) in [
        ("力矩要平衡", ["左矩", "右矩"], ["放左块", "放右块"]),
        ("各铺", ["左", "右"], ["左铺", "右铺"]),
        ("两个压力都须达到", ["甲台", "乙台"], ["压甲", "压乙"]),
    ] {
        if text.contains(goal) {
            let [Some(l), Some(r)] = labels.map(gauge) else {
                return Some(None);
            };
            if l != r {
                let i = usize::from(l > r);
                return Some(pick(actions[i], "public_balance", (labels[i], l.min(r))));
            }
        }
    }
    // Exact nonlinear capacitor target: `+1` (`手摇`) and `*2` (`倍压`), then `点灯`
    // once `电量` equals the stated target. Never fall through to menu order when
    // already overcharged or short of turns.
    if let Some(rest) = text.strip_prefix("电容要充至") {
        return Some((|| {
            let (target, tail) = digit(rest)?;
            if tail != "再放电点亮信标。倍压器翻倍，手摇只加一。"
                || target <= 0
                || trial["status"] != "playing"
            {
                return None;
            }
            let charge = gauge("电量")?;
            let lamp = gauge("灯")?;
            let budget = turns()?;
            if lamp != 0 || charge > target {
                return None;
            }
            if charge == target {
                return pick("点灯", "public_finish", ("电量", charge));
            }
            let can_add = legal.iter().any(|a| a == "手摇");
            let can_mul = legal.iter().any(|a| a == "倍压");
            let min_charge_steps = |start_c: i64| -> Option<i64> {
                if start_c > target {
                    return None;
                }
                if start_c == target {
                    return Some(0);
                }
                let mut dist = [-1i8; 10];
                let mut q = [0usize; 10];
                dist[start_c as usize] = 0;
                q[0] = start_c as usize;
                let (mut head, mut tail_idx) = (0usize, 1usize);
                while head < tail_idx {
                    let cur = q[head];
                    head += 1;
                    let d = dist[cur];
                    let nexts = [
                        can_add.then_some(cur + 1),
                        (can_mul && cur > 0).then_some(cur * 2),
                    ];
                    for nxt in nexts.into_iter().flatten() {
                        if nxt <= target as usize && dist[nxt] < 0 {
                            dist[nxt] = d + 1;
                            if nxt == target as usize {
                                return Some(i64::from(d + 1));
                            }
                            q[tail_idx] = nxt;
                            tail_idx += 1;
                        }
                    }
                }
                None
            };
            let mut best: Option<(&str, i64)> = None;
            for item in legal {
                let next_c = match item.as_str() {
                    "手摇" => charge + 1,
                    "倍压" if charge > 0 => charge * 2,
                    _ => continue,
                };
                if let Some(rem_steps) = min_charge_steps(next_c) {
                    let total = 1 + rem_steps + 1;
                    if total <= budget && best.is_none_or(|(_, b)| total < b) {
                        best = Some((item.as_str(), total));
                    }
                }
            }
            let (choice, _) = best?;
            Some((choice, "public_short_plan", ("电量", charge)))
        })());
    }

    // Public instrument -> next phase. Only interpret a binary reading
    // while the acquisition control itself is still offered. Do not predict
    // the later branch, interpret a forgotten reading, or name its answer.
    for (rule, read, meter, advance, phase) in [
        ("穿雾后碑文不可见", "擦碑", "碑文", "入雾", "雾"),
        ("离台后按罗盘行进", "校准", "倒向", "离台", "出发"),
        ("正式曝光可选", "试曝", "灰卡", "开快门", "曝光"),
        ("维修前需恢复供水", "测压", "压力", "通水", "隔离"),
    ] {
        if text.contains(rule) && legal.iter().any(|s| s == read) {
            let active = if phase == "隔离" { 1 } else { 0 };
            let Some(phase_value) = gauge(phase).filter(|n| *n <= 1) else {
                return Some(None);
            };
            if phase_value != active {
                continue;
            }
            match trial["state"][meter].as_i64() {
                Some(n @ (0 | 1)) => return Some(pick(advance, "public_reading", (meter, n))),
                Some(-1) => return Some(pick(read, "public_prerequisite", (meter, -1))),
                _ => return Some(None),
            }
        }
    }
    None
}

// These briefs use single-digit counts. Reject longer/unknown numerals;
// do not silently interpret "二十" as two.
pub(crate) fn digit(s: &str) -> Option<(i64, &str)> {
    let c = s.chars().next()?;
    let n = match c {
        '两' => 2,
        c => "零一二三四五六七八九".chars().position(|v| v == c)? as i64,
    };
    let tail = &s[c.len_utf8()..];
    (!tail.starts_with(|c: char| "十百千万零一二三四五六七八九两".contains(c))).then_some((n, tail))
}
fn number_after(s: &str, prefix: &str) -> Option<i64> {
    digit(s.split_once(prefix)?.1).map(|v| v.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn delayed_partner_meets_only_on_the_projected_turn() {
        let mut t = json!({"objective":"镜子下一拍复制你上一拍的增量。要让双方在同一拍同时到第五格。",
            "state":{"我":5,"影":2,"上步":3},"status":"playing","remaining":1});
        let mask = ["迈步".into(), "停步".into()];
        assert_eq!(decide(&mask, &t).flatten().map(|p| p.0), Some("停步"));
        assert_eq!(decide(&mask[..1], &t), Some(None));
        for delta in [json!(2), json!(4), Value::Null] {
            t["state"]["上步"] = delta;
            assert_eq!(decide(&mask, &t), Some(None));
        }
    }
    #[test]
    fn exact_target_tracks_changed_public_costs_and_time_not_identity() {
        let mask = ["慢拨".into(), "快拨".into()];
        let mut v = json!({"objective":"每次快拨四格或慢拨两格。校到六。","state":{"钟针":2},"remaining":1});
        assert_eq!(decide(&mask, &v).unwrap().unwrap().0, "快拨");
        assert_eq!(decide(&mask[..1], &v), Some(None));
        v["remaining"] = json!(2);
        assert_eq!(decide(&mask[..1], &v).unwrap().unwrap().0, "慢拨");
        v["objective"] = json!("每次快拨四格或慢拨两格。校到六十。");
        assert_eq!(decide(&mask, &v), Some(None));
    }
    #[test]
    fn replenishment_also_costs_a_turn() {
        let mask = ["接雨".into(), "灌溉".into(), "发电".into()];
        let mut v = json!({"objective":"发电一次耗三水，灌溉一次耗一水。完成两项且保留两格生态水。","state":{"田":0,"电":0,"水":5},"remaining":2});
        assert_eq!(decide(&mask, &v), Some(None));
        v["remaining"] = json!(3);
        assert_eq!(decide(&mask, &v).unwrap().unwrap().0, "接雨");
        v["state"]["田"] = json!(1);
        assert_eq!(decide(&mask, &v).unwrap().unwrap().0, "发电");
    }

    #[test]
    fn capacitor_doubler_plans_exact_target_and_refuses_overcharge() {
        let brief4 = "电容要充至四再放电点亮信标。倍压器翻倍，手摇只加一。";
        let btns = ["倍压".into(), "手摇".into()];
        let mk = |obj: &str, c: i64, rem: i64| json!({"objective": obj, "status": "playing", "remaining": rem, "state": {"电量": c, "灯": 0}});
        // At 电量=2, rem=3 for target=4 -> 倍压 (2 turns) beats 手摇 (3 turns) regardless of order.
        assert_eq!(
            decide(&["手摇".into(), "倍压".into()], &mk(brief4, 2, 3))
                .unwrap()
                .unwrap()
                .0,
            "倍压"
        );
        // At 电量=3, rem=2 for target=4 -> uniquely 手摇 (avoids 倍压 -> 6 overcharge!).
        assert_eq!(decide(&btns, &mk(brief4, 3, 2)).unwrap().unwrap().0, "手摇");
        // At 电量=5 (overcharged) or insufficient turns -> abstains (`Some(None)`).
        assert_eq!(decide(&btns, &mk(brief4, 5, 2)), Some(None));
        assert_eq!(decide(&btns, &mk(brief4, 1, 2)), Some(None));
        // At 电量=4 -> requires 点灯 in legal menu.
        assert_eq!(decide(&btns, &mk(brief4, 4, 1)), Some(None));
        assert_eq!(
            decide(
                &["倍压".into(), "手摇".into(), "点灯".into()],
                &mk(brief4, 4, 1)
            )
            .unwrap()
            .unwrap()
            .0,
            "点灯"
        );
        // Dynamic target=6 at 电量=2, rem=3 -> uniquely 手摇 (2->3->6->点灯 = 3 turns; 倍压 2->4 needs 4!).
        let brief6 = "电容要充至六再放电点亮信标。倍压器翻倍，手摇只加一。";
        assert_eq!(decide(&btns, &mk(brief6, 2, 3)).unwrap().unwrap().0, "手摇");
    }
}
