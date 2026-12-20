//! Safety checks, not replacements for the catalog's independent action oracle.
use super::{check, session};
use serde_json::{json, Value};

fn captured() -> Value {
    serde_json::from_str(include_str!("../../replay/public-frames.json")).unwrap()
}

#[test]
fn incomplete_evidence_does_not_turn_into_an_offer_on_menu_reorder() {
    let frames = captured();
    for (id, missing) in [
        ("03-07", "至少还差 1"),
        ("05-08", "还差 2 份水、1 份色素"),
        ("10-10", "第 3 拍事件前；当前已完成 1 拍"),
        ("08-10", "判定时点"),
    ] {
        let mut turn = frames[id][1].clone();
        check(turn.clone(), None, missing);
        turn["legal"].as_array_mut().unwrap().reverse();
        turn["title"] = json!("PRIVATE");
        turn["id"] = json!("00-00");
        turn["state"]["_PRIVATE"] = json!(1);
        check(turn, None, missing);
    }
}

#[test]
fn reservation_timing_does_not_turn_a_reading_into_proof() {
    let frames = captured();
    let salt = frames["10-10"].as_array().unwrap();
    // Includes both visible 堤=0 and 堤=1, on each side of the event deadline.
    for frame in salt.iter().filter(|frame| frame["status"] == "playing") {
        assert!(frame["state"]["堤"].is_number());
        check(frame.clone(), None, "没说明哪项读数达到多少才算完成");
    }
    let mut frame = salt[1].clone();
    frame["state"].as_object_mut().unwrap().remove("堤");
    check(frame.clone(), None, "第 3 拍事件前；当前已完成 1 拍");

    frame["turn"] = json!(3);
    frame["remaining"] = json!(2);
    check(frame.clone(), None, "第 3 拍已到或已过");

    frame["objective"] = json!("第三拍大潮前留出一人；第五拍整备前预留一次。");
    check(frame, None, "题面要求提前预留");
}

#[test]
fn phase_sample_is_one_authorized_first_step_not_a_decoding_rule() {
    let frames = captured();
    let mut t = frames["08-10"][0].clone();
    t["legal"] = json!(["登梯", "观灯"]);
    check(t.clone(), Some("观灯"), "取一次读数");
    session(t.clone(), |h, a| {
        let observe = json!({"op":"observe"});
        let ticket = a.command(&observe).unwrap()["suggestion"]["ticket"].clone();
        assert!(ticket.is_string());
        h.0.borrow_mut().view["state_brief"]["trial"] = frames["08-10"][1].clone();
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":ticket})),
            Err("stale_context")
        );
        // A different turn at the same revision is not a new observation.
        assert_eq!(a.command(&observe), Err("stale_context"));
        h.0.borrow_mut().view["rev"] = json!(2);
        assert!(a.command(&observe).unwrap()["suggestion"].is_null());
    });
    for (key, value) in [
        ("legal", json!(["登梯"])),
        ("turn", json!(1)),
        ("remaining", json!(1)),
        (
            "objective",
            json!("巡灯的两拍周期中有一拍熄灭。不可观灯；只在熄灭时上梯。"),
        ),
        ("objective", json!("潮位有三拍周期。只在低潮时过桥。")),
    ] {
        let mut changed = t.clone();
        changed[key] = value;
        check(changed, None, "判定时点");
    }
    for reading in [json!(0), json!(1), json!(2), Value::Null] {
        t["state"]["读灯"] = reading;
        check(t.clone(), None, "判定时点");
    }
    let mut start = frames["08-10"][0].clone();
    start["player_step"] = json!({"turn":0,"choice":null});
    session(start, |h, a| {
        let observe = json!({"op":"observe"});
        assert_eq!(a.command(&observe).unwrap()["suggestion"]["choice"], "观灯");
        let mut next = frames["08-10"][1].clone();
        next["player_step"] = json!({"turn":1,"choice":"观灯"});
        h.0.borrow_mut().view["rev"] = json!(2);
        h.0.borrow_mut().view["state_brief"]["trial"] = next;
        let view = a.command(&observe).unwrap();
        assert!(view["suggestion"].is_null() && view["observed_change"].is_null());
        assert!(view["advice_explanation"]
            .as_str()
            .unwrap()
            .contains("当前读灯是 1"));
    });
}

#[test]
fn same_public_meters_different_declared_effects_require_opposite_choices() {
    // Independent authored briefs. Never attach these facts to a legacy frame.
    for (base, syrup, choice) in [(2, 0, "底液"), (0, 2, "浓浆")] {
        let objective = format!("多表目标：水=2，色素=4，封缸=1。按键效果：底液（水+{base}，色素+1，封缸+0）；浓浆（水+{syrup}，色素+1，封缸+0）；封缸（水+0，色素+0，封缸+1）。按键前提：封缸（水=2，色素=4）。读数不得为负。");
        check(
            json!({"turn":1,"remaining":2,"status":"playing","objective":objective,
            "state":{"水":0,"色素":3,"封缸":0},"legal":["浓浆","封缸","底液"]}),
            Some(choice),
            "2 拍",
        );
    }
    for (charge, trim, choice) in [(2, -1, "蓄力"), (-1, 2, "微调")] {
        let objective = format!("多表目标：力=3至4，腾空=1。按键效果：蓄力（力{charge:+}，腾空+0）；微调（力{trim:+}，腾空+0）；起跳（力+0，腾空+1）。按键前提：起跳（力=3至4）。读数不得为负。");
        check(
            json!({"turn":1,"remaining":2,"status":"playing","objective":objective,
            "state":{"力":2,"腾空":0},"legal":["蓄力","微调","起跳"]}),
            Some(choice),
            "2 拍",
        );
    }
    for (ready, choice) in [(1, "开滩"), (2, "固堤")] {
        let objective = format!("多表目标：堤={ready}，晒滩=1。按键效果：固堤（堤+1，晒滩+0）；开滩（堤+0，晒滩+1）。按键前提：开滩（堤={ready}）。读数不得为负。");
        check(
            json!({"turn":1,"remaining":2,"status":"playing","objective":objective,
            "state":{"堤":1,"晒滩":0},"legal":["固堤","开滩"]}),
            Some(choice),
            "拍",
        );
    }
    for (off, choice) in [(1, "登梯"), (0, "观灯")] {
        let objective = format!("多表目标：读灯={off}，梯=1。按键效果：观灯（读灯-1，梯+0）；登梯（读灯+0，梯+1）。按键前提：登梯（读灯={off}）。读数不得为负。");
        check(
            json!({"turn":1,"remaining":2,"status":"playing","objective":objective,
            "state":{"读灯":1,"梯":0},"legal":["登梯","观灯"]}),
            Some(choice),
            "拍",
        );
    }
}

#[test]
fn cabin_explains_spending_the_last_heat_reserve_without_inventing_a_fuel_dose() {
    let mut t = captured()["10-04"][0].clone();
    check(t.clone(), Some("添燃料"), "先留出余量");
    t["legal"] = json!(["焊接"]);
    check(t.clone(), None, "热量会降到 0，要求高于 0");
    t["state"]["热"] = json!(3);
    check(t.clone(), Some("焊接"), "散热");
    let without_evidence = |trial| {
        session(trial, |_, a| {
            let ask = a.command(&json!({"op":"ask_next"})).unwrap();
            let observe = a.command(&json!({"op":"observe"})).unwrap();
            assert!(ask["choice"].is_null() && ask.get("ticket").is_none());
            assert!(observe["suggestion"].is_null() && observe["advice_explanation"].is_null());
        });
    };
    for heat in [Value::Null, json!(-1), json!("2")] {
        t["state"]["热"] = heat;
        without_evidence(t.clone());
    }
    t["state"]["热"] = json!(2);
    t["objective"] =
        json!("维持舱温高于零的同时完成两块电路板焊接，每回合散一格热。热量走势不明。");
    without_evidence(t);
}

#[test]
fn salt_reserve_contract_binds_ticket_and_refuses_missing_overdue_or_disabled_moves() {
    let base = json!({
        "turn": 2,
        "remaining": 3,
        "status": "playing",
        "objective": "收盐两筐，还要在第三拍大潮前加固堤岸（固堤使堤=1）。早晒滩才能每拍结一筐。",
        "state": {"晒滩": 1, "结晶": 1, "筐": 1, "堤": 0, "倒灌": 0},
        "legal": ["收盐", "开滩", "固堤"],
        "visible_reserve": {
            "kind": "reserve_deadline_v1",
            "for_turn": 2,
            "gauge": "堤",
            "op": "=",
            "target": 1,
            "current": 0,
            "satisfied": false,
            "deadline_turn": 3,
            "deadline_phase": "after_action"
        }
    });
    check(base.clone(), Some("固堤"), "最后机会");

    // Mutating deadline_phase at the same revision invalidates any prior ticket.
    session(base.clone(), |h, a| {
        let card = a.command(&json!({"op":"observe"})).unwrap()["suggestion"].clone();
        assert_eq!(card["choice"], "固堤");
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_reserve"]["deadline_phase"] =
            json!("before_action");
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let ask = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(ask["choice"].is_null() && ask["why"].as_str().unwrap().contains("已错过截止时点"));
    });

    let mut disabled = base;
    disabled["legal"] = json!(["收盐", "开滩"]);
    check(disabled, None, "「固堤」不可用");
}

#[test]
fn periodic_phase_contract_tracks_memory_and_invalidates_stale_tickets() {
    let phase_trial = |turn: u64, reading: i64, check_phase: &str, choice: Option<&str>| {
        json!({
            "id": "08-practice",
            "turn": turn,
            "remaining": 3 - turn,
            "status": "playing",
            "objective": "巡灯的两拍周期中有一拍熄灭。第一拍读到的状态将在第三拍重现；只在熄灭时上梯。",
            "state": {"读灯": reading, "梯": 0, "灼伤": 0},
            "legal": ["巡查", "登梯", "观灯"],
            "player_step": {"turn": turn, "choice": choice},
            "visible_phase": {
                "kind": "periodic_phase_v1",
                "for_turn": turn,
                "gauge": "读灯",
                "unread_value": -1,
                "period": 2,
                "safe_value": 0,
                "hazard_value": 1,
                "reading": reading,
                "wait_clears_reading": true,
                "sample_choice": "观灯",
                "wait_choice": "巡查",
                "act_choice": "登梯",
                "check_phase": check_phase
            }
        })
    };

    // Walk full 3-turn trajectory with transient memory across 巡查 clearing 读灯=-1,
    // then verify mutating check_phase invalidates the issued confirmation ticket.
    super::session(phase_trial(0, -1, "after_action", None), |h, a| {
        let obs0 = a.command(&json!({"op":"observe"})).unwrap();
        assert_eq!(obs0["suggestion"]["choice"], "观灯");

        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = phase_trial(1, 0, "after_action", Some("观灯"));
        }
        let obs1 = a.command(&json!({"op":"observe"})).unwrap();
        assert_eq!(obs1["suggestion"]["choice"], "巡查");

        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = phase_trial(2, -1, "after_action", Some("巡查"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "登梯");
        let obs2 = a.command(&json!({"op":"observe"})).unwrap();
        let card = &obs2["suggestion"];
        assert_eq!(card["choice"], "登梯");
        assert_eq!(card["reason"], "public_phase_memory");

        // Same rev, altered check_phase -> ticket rejected AND prior rule sample is invalidated.
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_phase"]["check_phase"] =
            json!("after_toggle");
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(held["choice"].is_null() && held["why"].as_str().unwrap().contains("尚未读取"));
    });

    // Malformed / contradictory visible_phase fields never fall through to menu order.
    for (ptr, bad, msg) in [
        ("/visible_phase/period", json!(3), "二拍交替周期"),
        ("/visible_phase/hazard_value", json!(0), "读数图例"),
        (
            "/visible_phase/wait_clears_reading",
            json!(false),
            "非采样拍清除",
        ),
        ("/visible_phase/for_turn", json!(2), "拍号与当前画面不一致"),
        ("/player_step/choice", json!("巡查"), "上一拍实际操作不一致"),
    ] {
        let mut broken = phase_trial(1, 0, "after_action", Some("观灯"));
        *broken.pointer_mut(ptr).unwrap() = bad;
        check(broken, None, msg);
    }
}

#[test]
fn differential_calibration_tracks_base_bias_and_invalidates_stale_tickets() {
    let cal_trial =
        |turn: u64, stage: i64, reading: i64, rope: i64, bias_mode: &str, choice: Option<&str>| {
            let legal = if stage == 0 {
                json!(["登站", "校表"])
            } else {
                json!(["加绳", "绳降"])
            };
            json!({
                "id": "08-rappel-practice",
                "turn": turn,
                "remaining": 5 - turn,
                "status": "playing",
                "objective": "基站气压表含零点偏差；先校表再登站确定绳长后绳降。",
                "state": {"表": reading, "站": stage, "绳长": rope, "落地": 0, "跌落": 0},
                "legal": legal,
                "player_step": {"turn": turn, "choice": choice},
                "visible_calibration": {
                    "kind": "differential_calibration_v1",
                    "for_turn": turn,
                    "gauge": "表",
                    "unread_value": -1,
                    "reading": reading,
                    "stage_gauge": "站",
                    "base_stage": 0,
                    "target_stage": 1,
                    "stage": stage,
                    "bias_mode": bias_mode,
                    "rope_gauge": "绳长",
                    "rope": rope,
                    "adjust_choice": "加绳",
                    "adjust_delta": 1,
                    "calibrate_choice": "校表",
                    "ascend_choice": "登站",
                    "descend_choice": "绳降"
                }
            })
        };

    // Cold join at station stage (站=1) without witnessing base calibration refuses to guess.
    check(
        cal_trial(2, 1, 3, 1, "plus", Some("登站")),
        None,
        "未连续观测到校表结果",
    );

    // Full 4-turn trajectory in plus mode (山站表=3, 基站表=1 -> true_drop=2 -> 加绳 -> 绳降)
    // plus stale-ticket invalidation when bias_mode changes!
    super::session(cal_trial(0, 0, -1, 1, "plus", None), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "校表"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = cal_trial(1, 0, 1, 1, "plus", Some("校表"));
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "登站"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = cal_trial(2, 1, 3, 1, "plus", Some("登站"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "加绳");
        assert!(ask2["why"].as_str().unwrap().contains("真实落差为 2"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "加绳"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = cal_trial(3, 1, 3, 2, "plus", Some("加绳"));
        }
        let obs3 = a.command(&json!({"op":"observe"})).unwrap();
        let card = &obs3["suggestion"];
        assert_eq!(card["choice"], "绳降");
        assert_eq!(card["reason"], "public_calibration_memory");

        // Same rev, mutated bias_mode ("plus" -> "minus") invalidates ticket AND prior sample!
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_calibration"]["bias_mode"] =
            json!("minus");
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"]
                    .as_str()
                    .unwrap()
                    .contains("未连续观测到校表结果")
        );
    });

    // Minus mode (山站表=1, 基站表=1 -> true_drop = 1 + 1 = 2 -> 加绳).
    super::session(cal_trial(0, 0, -1, 1, "minus", None), |h, a| {
        let _ = a.command(&json!({"op":"observe"})).unwrap();
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = cal_trial(1, 0, 1, 1, "minus", Some("校表"));
        }
        let _ = a.command(&json!({"op":"observe"})).unwrap();
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = cal_trial(2, 1, 1, 1, "minus", Some("登站"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "加绳");
        assert!(ask2["why"]
            .as_str()
            .unwrap()
            .contains("山站表 = 落差 - 基站表"));
    });

    // Malformed / contradictory visible_calibration fields never fall through to menu order.
    for (ptr, bad, msg) in [
        ("/visible_calibration/bias_mode", json!("xor"), "增减方向"),
        (
            "/visible_calibration/adjust_delta",
            json!(0),
            "单次加绳长度",
        ),
        (
            "/visible_calibration/for_turn",
            json!(3),
            "拍号与当前画面不一致",
        ),
        ("/visible_calibration/reading", json!(2), "读数与面板不一致"),
        ("/player_step/choice", json!("登站"), "上一拍实际操作不一致"),
    ] {
        let mut broken = cal_trial(1, 0, 1, 1, "plus", Some("校表"));
        *broken.pointer_mut(ptr).unwrap() = bad;
        check(broken, None, msg);
    }
}

#[test]
fn exposure_stops_contract_tracks_shutter_wipes_and_invalidates_tickets() {
    let exp_trial = |turn: u64,
                     rem: u64,
                     reading: i64,
                     exposure: i64,
                     inverted: bool,
                     step_choice: Option<&str>| {
        let legal = if exposure == 0 {
            json!(["试曝", "开快门"])
        } else if exposure < 2 {
            json!(["开快门", "冲洗"])
        } else {
            json!(["冲洗"])
        };
        let (normal_val, dark_val) = if inverted { (1, 0) } else { (0, 1) };
        json!({
            "id": "08-exposure-practice",
            "turn": turn,
            "remaining": rem,
            "status": "playing",
            "objective": "一次试曝显示底片是否偏暗。正式曝光可选一档或两档，暗片需两档。",
            "state": {"灰卡": reading, "曝光": exposure, "冲洗": 0, "报废": 0},
            "legal": legal,
            "player_step": {"turn": turn, "choice": step_choice},
            "visible_exposure": {
                "kind": "exposure_stops_v1",
                "for_turn": turn,
                "gauge": "灰卡",
                "unread_value": -1,
                "reading": reading,
                "exposure_gauge": "曝光",
                "exposure": exposure,
                "normal_value": normal_val,
                "dark_value": dark_val,
                "normal_stops": 1,
                "dark_stops": 2,
                "shutter_delta": 1,
                "sample_choice": "试曝",
                "shutter_choice": "开快门",
                "develop_choice": "冲洗"
            }
        })
    };

    // 1. Legacy 08-08 and 08-05 post-erasure frames abstain regardless of button order!
    for legal in [json!(["开快门", "冲洗"]), json!(["冲洗", "开快门"])] {
        check(
            json!({
                "id": "08-08",
                "turn": 2,
                "remaining": 2,
                "status": "playing",
                "objective": "一次试曝显示底片是否偏暗。正式曝光可选一档或两档，暗片需两档。",
                "state": {"灰卡": -1, "曝光": 1, "冲洗": 0, "报废": 0},
                "legal": legal
            }),
            None,
            "没标明灰卡数值与偏暗的对应关系",
        );
    }
    for legal in [json!(["循正", "循反"]), json!(["循反", "循正"])] {
        check(
            json!({
                "id": "08-05",
                "turn": 2,
                "remaining": 2,
                "status": "playing",
                "objective": "校准台能看出罗盘是否反向；离台后按罗盘行进两段到北站，向南会下沟。",
                "state": {"倒向": -1, "出发": 1, "北距": 0},
                "legal": legal
            }),
            None,
            "没标明倒向数值与循正、循反的对应关系",
        );
    }

    // 2. Dark film (灰卡=1 -> 2 stops): 试曝 -> 开快门 -> 开快门 -> 冲洗 + ticket invalidation on polarity flip.
    super::session(exp_trial(0, 4, -1, 0, false, None), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "试曝"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = exp_trial(1, 3, 1, 0, false, Some("试曝"));
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = exp_trial(2, 2, -1, 1, false, Some("开快门"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "开快门");
        assert!(ask2["why"].as_str().unwrap().contains("暗片需 2 档"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = exp_trial(3, 1, -1, 2, false, Some("开快门"));
        }
        let obs3 = a.command(&json!({"op":"observe"})).unwrap();
        let card = &obs3["suggestion"];
        assert_eq!(card["choice"], "冲洗");
        assert_eq!(card["reason"], "public_exposure_memory");

        // Same rev, mutated dark_stops (2 -> 3) invalidates ticket AND prior sample!
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_exposure"]["dark_stops"] = json!(3);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"]
                    .as_str()
                    .unwrap()
                    .contains("未连续观测到试曝结果")
        );
    });

    // 3. Normal film (灰卡=0 -> 1 stop): 冲洗 at 曝光=1, and over-exposure refusal if 曝光=2!
    super::session(exp_trial(1, 3, 0, 0, false, Some("试曝")), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = exp_trial(2, 2, -1, 1, false, Some("开快门"));
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "冲洗"
        );
        let _ = a.command(&json!({"op":"observe"})).unwrap();
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = exp_trial(3, 1, -1, 2, false, Some("开快门"));
        }
        let over = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            over["choice"].is_null() && over["why"].as_str().unwrap().contains("已超过目标档位")
        );
    });

    // 4. Inverted polarity (normal_value=1, dark_value=0): 灰卡=0 now requires 2 stops!
    super::session(exp_trial(1, 3, 0, 0, true, Some("试曝")), |h, a| {
        let _ = a.command(&json!({"op":"observe"})).unwrap();
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = exp_trial(2, 2, -1, 1, true, Some("开快门"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "开快门");
        assert!(ask2["why"].as_str().unwrap().contains("暗片需 2 档"));
    });

    // 5. Malformed / contradictory visible_exposure fields never fall through to menu order.
    for (ptr, bad, msg) in [
        (
            "/visible_exposure/dark_value",
            json!(0),
            "有效的暗片读数编码",
        ),
        (
            "/visible_exposure/shutter_delta",
            json!(0),
            "单次快门增档值",
        ),
        (
            "/visible_exposure/for_turn",
            json!(3),
            "拍号与当前画面不一致",
        ),
        (
            "/visible_exposure/reading",
            json!(0),
            "试曝读数与面板不一致",
        ),
        (
            "/player_step/choice",
            json!("开快门"),
            "上一拍实际操作不一致",
        ),
    ] {
        let mut broken = exp_trial(1, 3, 1, 0, false, Some("试曝"));
        *broken.pointer_mut(ptr).unwrap() = bad;
        check(broken, None, msg);
    }
}

#[test]
fn compass_heading_contract_sustains_course_across_turns_and_invalidates_tickets() {
    let comp_trial = |turn: u64,
                      rem: u64,
                      reading: i64,
                      stage: i64,
                      progress: i64,
                      inverted: bool,
                      step_choice: Option<&str>| {
        let legal = if stage == 0 {
            json!(["校准", "离台"])
        } else {
            json!(["循正", "循反"])
        };
        let (norm_val, rev_val) = if inverted { (1, 0) } else { (0, 1) };
        json!({
            "id": "08-compass-practice",
            "turn": turn,
            "remaining": rem,
            "status": "playing",
            "objective": "校准台能看出罗盘是否反向；离台后按罗盘行进两段到北站，向南会下沟。",
            "state": {"倒向": reading, "出发": stage, "北距": progress},
            "legal": legal,
            "player_step": {"turn": turn, "choice": step_choice},
            "visible_compass": {
                "kind": "compass_heading_v1",
                "for_turn": turn,
                "gauge": "倒向",
                "unread_value": -1,
                "reading": reading,
                "stage_gauge": "出发",
                "bench_stage": 0,
                "march_stage": 1,
                "stage": stage,
                "progress_gauge": "北距",
                "progress": progress,
                "target_distance": 2,
                "step_delta": 1,
                "normal_value": norm_val,
                "reversed_value": rev_val,
                "calibrate_choice": "校准",
                "depart_choice": "离台",
                "normal_choice": "循正",
                "reversed_choice": "循反"
            }
        })
    };

    // 1. Cold join after departure (出发=1, 倒向=-1) refuses to guess between 循正 and 循反.
    check(
        comp_trial(2, 2, -1, 1, 0, false, Some("离台")),
        None,
        "未连续观测到校准结果",
    );

    // 2. Reversed compass (倒向=1 -> 循反 x2): 校准 -> 离台 -> 循反 -> 循反 + ticket invalidation on contract mutation.
    super::session(comp_trial(0, 4, -1, 0, 0, false, None), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "校准"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = comp_trial(1, 3, 1, 0, 0, false, Some("校准"));
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = comp_trial(2, 2, -1, 1, 0, false, Some("离台"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "循反");
        assert!(ask2["why"].as_str().unwrap().contains("反向应选「循反」"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "循反"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = comp_trial(3, 1, -1, 1, 1, false, Some("循反"));
        }
        let obs3 = a.command(&json!({"op":"observe"})).unwrap();
        let card = &obs3["suggestion"];
        assert_eq!(card["choice"], "循反");
        assert_eq!(card["reason"], "public_compass_memory");

        // Mutating target_distance (2 -> 3) invalidates both the issued ticket and stored sample!
        h.0.borrow_mut().view["state_brief"]["trial"]["visible_compass"]["target_distance"] =
            json!(3);
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"]
                    .as_str()
                    .unwrap()
                    .contains("未连续观测到校准结果")
        );
    });

    // 3. Inverted polarity (normal_value=1, reversed_value=0): 倒向=0 now requires 循反, 倒向=1 requires 循正!
    super::session(comp_trial(1, 3, 0, 0, 0, true, Some("校准")), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = comp_trial(2, 2, -1, 1, 0, true, Some("离台"));
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "循反");
        assert!(ask2["why"].as_str().unwrap().contains("反向应选「循反」"));
    });

    // 4. Budget shortfall & malformed visible_compass fields never fall through to menu order.
    check(comp_trial(0, 3, -1, 0, 0, false, None), None, "至少需 4 拍");
    for (ptr, bad, msg) in [
        (
            "/visible_compass/reversed_value",
            json!(0),
            "有效的反向读数编码",
        ),
        ("/visible_compass/step_delta", json!(0), "单次行进距离"),
        (
            "/visible_compass/for_turn",
            json!(3),
            "拍号与当前画面不一致",
        ),
        ("/visible_compass/reading", json!(0), "校准读数与面板不一致"),
        ("/player_step/choice", json!("离台"), "上一拍实际操作不一致"),
    ] {
        let mut broken = comp_trial(1, 3, 1, 0, 0, false, Some("校准"));
        *broken.pointer_mut(ptr).unwrap() = bad;
        check(broken, None, msg);
    }
}
