use super::*;

#[test]
fn surface_progress_needs_a_witness_not_a_high_reading_or_a_previous_question() {
    let rule = "往返各三段，水下每拍耗氧。在水面可换大瓶但也占一拍。";
    for boundary in [
        "adjacent",
        "only_asked",
        "same",
        "lower",
        "different_trip",
        "counter",
        "no_time",
        "missing",
        "no_prepare",
        "no_dive",
        "epoch",
        "gap",
        "revoked",
    ] {
        let h = Mock::default();
        let db = db_path();
        let mut a = Agent::new(h.clone(), "trial".into(), Memory(db.clone()), None)
            .local_policy(false, false);
        let mut panel = json!({"turn":4,"remaining":7,"objective":rule,"status":"playing",
            "legal":["潜","换瓶"],"state":{"氧":5,"深度":0,"标记":0}});
        if boundary == "no_prepare" {
            panel["legal"] = json!(["潜"]);
        }
        if boundary == "no_time" {
            panel["remaining"] = json!(6);
        }
        let set = |t: &Value, epoch, rev| {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(epoch);
            d.view["rev"] = json!(rev);
            d.view["state_brief"]["trial"] = t.clone();
        };
        let ask = json!({"op":"ask_next"});
        let observe = json!({"op":"observe"});
        a.command(&json!({"op":"open"})).unwrap();
        set(&panel, 1, 8);
        assert!(a.command(&ask).unwrap()["choice"].is_null());
        if boundary != "only_asked" {
            assert!(a.command(&observe).unwrap()["suggestion"].is_null());
        }
        panel["turn"] = json!(5);
        panel["remaining"] = json!(6);
        panel["state"]["氧"] = json!(9);
        panel["legal"] = json!(["换瓶", "潜"]);
        match boundary {
            "same" => panel["state"]["氧"] = json!(5),
            "lower" => panel["state"]["氧"] = json!(4),
            "different_trip" => panel["objective"] = json!(rule.replace('三', "二")),
            "counter" => panel["remaining"] = json!(7),
            "no_time" => panel["remaining"] = json!(5),
            "missing" => panel["state"]["标记"] = Value::Null,
            "no_dive" => panel["legal"] = json!(["换瓶"]),
            "gap" => panel["turn"] = json!(6),
            "revoked" => {
                h.0.borrow_mut().mode = "revoked";
                assert_eq!(a.command(&ask), Err("revoked"));
                h.0.borrow_mut().mode = "success";
                a.command(&json!({"op":"open"})).unwrap();
            }
            _ => {}
        }
        set(&panel, if boundary == "epoch" { 2 } else { 1 }, 9);
        let answer = a.command(&ask).unwrap();
        let card = a.command(&observe).unwrap()["suggestion"].clone();
        assert_eq!(a.command(&observe).unwrap()["suggestion"], card);
        assert_eq!(card["choice"], answer["choice"], "{boundary}");
        if boundary == "adjacent" {
            assert_eq!(answer["choice"], "潜");
            let why = answer["why"].as_str().unwrap();
            assert!(why.contains("从 5 升到 9") && why.contains("没标明"));
            assert_eq!(answer["why"], card["explanation"]);
            panel["turn"] = json!(6);
            panel["remaining"] = json!(5);
            set(&panel, 1, 10);
            assert!(a.command(&ask).unwrap()["choice"].is_null());
        } else {
            assert!(card.is_null(), "{boundary}: {card}");
        }
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|c| c.0 != "queue.submit" && c.0 != "chat.send"));
        assert!(!db.exists());
    }
}

#[test]
fn transient_signal_requires_an_adjacent_authorized_observation() {
    let batch: BTreeMap<String, Vec<Value>> = serde_json::from_str(FRAMES).unwrap();
    let samples = &batch["08-07"];
    for boundary in [
        "adjacent",
        "opposite",
        "restart",
        "expired",
        "epoch",
        "revoked",
        "not_permitted",
        "missing",
    ] {
        let h = Mock::default();
        let path = db_path();
        let agent = || {
            Agent::new(h.clone(), "trial".into(), Memory(path.clone()), None)
                .local_policy(false, false)
        };
        let mut a = agent();
        let cmd = |a: &mut Agent<Mock>, op| a.command(&json!({"op":op}));
        let set = |t: Value, epoch, rev| {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(epoch);
            d.view["rev"] = json!(rev);
            d.view["state_brief"]["trial"] = t;
        };
        cmd(&mut a, "open").unwrap();
        let mut source = samples[1].clone();
        // Counterfactual binary reading, not a second live Godot capture.
        if boundary == "opposite" {
            source["state"]["笛"] = json!(0);
        }
        set(source, 1, 2);
        cmd(&mut a, "observe").unwrap();
        let mut next = samples[2].clone();
        if boundary == "expired" {
            next["turn"] = json!(3);
        }
        if boundary == "missing" {
            next["state"].as_object_mut().unwrap().remove("笛");
        }
        if boundary == "not_permitted" {
            next["legal"] = json!(["靠零"]);
        }
        set(next, if boundary == "epoch" { 2 } else { 1 }, 3);
        if boundary == "restart" {
            drop(a);
            a = agent();
            cmd(&mut a, "open").unwrap();
        }
        if boundary == "revoked" {
            h.0.borrow_mut().mode = "revoked";
            assert_eq!(cmd(&mut a, "ask_next"), Err("revoked"));
            assert_eq!(cmd(&mut a, "ask_next"), Err("not_connected"));
            h.0.borrow_mut().mode = "success";
            cmd(&mut a, "open").unwrap();
            // Get past the quiet reauthorization baseline; still no old reading.
            assert!(cmd(&mut a, "observe").unwrap()["suggestion"].is_null());
        }
        let reply = cmd(&mut a, "ask_next").unwrap();
        match boundary {
            "adjacent" | "opposite" => {
                assert_eq!(
                    reply["choice"],
                    if boundary == "opposite" {
                        "靠零"
                    } else {
                        "靠一"
                    }
                );
                assert!(reply["why"].as_str().unwrap().contains("回合 1"));
            }
            _ => {
                assert!(reply["choice"].is_null(), "{boundary}: {reply}");
                assert!(!reply.to_string().contains("上一拍"));
            }
        }
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|c| c.0 != "queue.submit" && c.0 != "chat.send"));
        assert!(!path.exists());
    }
}

#[test]
fn signpost_and_valve_decode_public_legends_across_erasure_and_recheck_tickets() {
    // 1. Signpost (08-01): normal `(0西1东)` vs reversed `(0东1西)`, cold join refusal, and ticket recheck.
    for (legend, bit, expected) in [
        ("0西1东", 0, "走西"),
        ("0西1东", 1, "走东"),
        ("0东1西", 0, "走东"),
        ("0东1西", 1, "走西"),
    ] {
        let obj = format!("擦亮碑面读路标({legend})，穿雾后碑文不可见。只能选一次岔路。");
        let h = Mock::default();
        let path = db_path();
        let mut a =
            Agent::new(h.clone(), "trial".into(), Memory(path), None).local_policy(false, false);
        a.command(&json!({"op":"open"})).unwrap();

        // Cold join at 雾=1 with 碑文=-1 must abstain rather than guess 50/50!
        {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(1);
            d.view["rev"] = json!(2);
            d.view["state_brief"]["trial"] = json!({
                "turn": 2, "remaining": 2, "status": "playing", "objective": obj,
                "state": {"碑文": -1, "雾": 1, "出口": -1, "抵达": 0, "迷失": 0},
                "legal": ["走西", "走东"]
            });
        }
        let cold = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(cold["choice"].is_null() && cold["why"].as_str().unwrap().contains("不能盲选岔路"));

        // Witness on new epoch: turn 1 (`雾=0, 碑文=bit`) -> turn 2 (`雾=1, 碑文=-1`).
        {
            let mut d = h.0.borrow_mut();
            d.view["epoch"] = json!(2);
            d.view["rev"] = json!(1);
            d.view["state_brief"]["trial"] = json!({
                "turn": 1, "remaining": 3, "status": "playing", "objective": obj,
                "state": {"碑文": bit, "雾": 0, "出口": -1, "抵达": 0, "迷失": 0},
                "legal": ["擦碑", "入雾"]
            });
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "入雾"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(2);
            d.view["state_brief"]["trial"] = json!({
                "turn": 2, "remaining": 2, "status": "playing", "objective": obj,
                "state": {"碑文": -1, "雾": 1, "出口": -1, "抵达": 0, "迷失": 0},
                "legal": ["走东", "走西"]
            });
        }
        let obs = a.command(&json!({"op":"observe"})).unwrap();
        let card = &obs["suggestion"];
        assert_eq!(card["choice"], expected);
        assert_eq!(card["reason"], "public_signal");

        // Mutating legend at same rev invalidates confirmation ticket (`stale_context`).
        let flipped = if legend == "0西1东" {
            "0东1西"
        } else {
            "0西1东"
        };
        h.0.borrow_mut().view["state_brief"]["trial"]["objective"] = json!(format!(
            "擦亮碑面读路标({flipped})，穿雾后碑文不可见。只能选一次岔路。"
        ));
        assert_eq!(
            a.command(&json!({"op":"confirm","ticket":card["ticket"]})),
            Err("stale_context")
        );
    }

    // 2. Valve (08-04): opening picks 隔左 regardless of menu order; turn 3 decodes witnessed pressure; cold join abstains.
    let obj_valve = "管路有一处漏点。隔离左路后测压：零为右路漏，一为左路漏。维修前需恢复供水。";
    let h = Mock::default();
    let mut a =
        Agent::new(h.clone(), "trial".into(), Memory(db_path()), None).local_policy(false, false);
    a.command(&json!({"op":"open"})).unwrap();
    {
        let mut d = h.0.borrow_mut();
        d.view["epoch"] = json!(1);
        d.view["rev"] = json!(1);
        d.view["state_brief"]["trial"] = json!({
            "turn": 0, "remaining": 5, "status": "playing", "objective": obj_valve,
            "state": {"隔离": 0, "压力": -1, "修左": -1, "误修": 0},
            "legal": ["修左", "修右", "隔左"]
        });
    }
    assert_eq!(
        a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
        "隔左"
    );
    // Cold join at turn 3 (`remaining=2 < 4`) without witnessed pressure abstains!
    {
        let mut d = h.0.borrow_mut();
        d.view["rev"] = json!(2);
        d.view["state_brief"]["trial"]["turn"] = json!(3);
        d.view["state_brief"]["trial"]["remaining"] = json!(2);
    }
    let cold_valve = a.command(&json!({"op":"ask_next"})).unwrap();
    assert!(
        cold_valve["choice"].is_null()
            && cold_valve["why"].as_str().unwrap().contains("不能盲目维修")
    );

    // Witnessed pressure=0 (`右路漏` -> `修右`) on epoch 2:
    {
        let mut d = h.0.borrow_mut();
        d.view["epoch"] = json!(2);
        d.view["rev"] = json!(1);
        d.view["state_brief"]["trial"] = json!({
            "turn": 2, "remaining": 3, "status": "playing", "objective": obj_valve,
            "state": {"隔离": 1, "压力": 0, "修左": -1, "误修": 0},
            "legal": ["测压", "通水"]
        });
    }
    assert_eq!(
        a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
        "通水"
    );
    {
        let mut d = h.0.borrow_mut();
        d.view["rev"] = json!(2);
        d.view["state_brief"]["trial"] = json!({
            "turn": 3, "remaining": 2, "status": "playing", "objective": obj_valve,
            "state": {"隔离": 0, "压力": -1, "修左": -1, "误修": 0},
            "legal": ["修左", "修右", "隔左"]
        });
    }
    let ask_repair = a.command(&json!({"op":"ask_next"})).unwrap();
    assert_eq!(ask_repair["choice"], "修右");
}
