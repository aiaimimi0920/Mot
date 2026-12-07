use super::*;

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
