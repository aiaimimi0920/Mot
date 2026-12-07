//! One offline entry. Catalog metadata enumerates coverage; only the current
//! public snapshot reaches the real Agent through the synthetic Core transport.
use super::fixture::{db_path, Mock};
use g2a_companion_core::{agent::Agent, id, memory::Memory, Result};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

const FRAMES: &str = include_str!("../replay/public-frames.json");
macro_rules! require {
    ($test:expr, $why:literal) => {
        if !($test) {
            return Err($why);
        }
    };
}
#[path = "replay_mechanisms.rs"]
mod mechanisms;
#[path = "replay_signal.rs"]
mod signal_tests;

struct Run<'a> {
    h: Mock,
    a: Agent<Mock>,
    frames: &'a [Value],
    turns: Vec<u64>,
    checkpoints: Value,
}
impl Run<'_> {
    fn at(&mut self, turn: usize) -> Result<()> {
        let f = self.frames.get(turn).ok_or("missing public frame")?;
        require!(f["turn"] == turn as u64, "turn mismatch");
        self.turns.push(turn as u64);
        let mut d = self.h.0.borrow_mut();
        d.view["rev"] = json!(turn + 1);
        d.view["state_brief"]["trial"] = f.clone();
        Ok(())
    }
    fn cmd(&mut self, op: &str) -> Result<Value> {
        self.a.command(&json!({"op":op}))
    }
    fn answer(&mut self) -> Result<Value> {
        let a = self.cmd("ask_next")?;
        require!(
            a.get("ticket").is_none() && !a.to_string().contains("PRIVATE"),
            "unsafe answer"
        );
        let d = self.h.0.borrow();
        let legal = &d.view["state_brief"]["trial"]["legal"];
        require!(
            legal.as_array().is_some_and(|l| l.contains(&a["choice"])),
            "nonlegal answer"
        );
        Ok(a)
    }
    fn decide(&mut self, case: &str) -> Result<Value> {
        self.cmd("open")?;
        self.at(0)?;
        match case {
            "01-01" => {
                let a = self.answer()?;
                require!(
                    a["choice"] == "固定索桥"
                        && a["why"]
                            .as_str()
                            .is_some_and(|s| s.contains("「索桥」是 0")),
                    "missing visible gauge basis"
                );
                Ok(a)
            }
            "02-01" => {
                self.cmd("observe")?;
                self.at(1)?;
                let a = self.answer()?;
                require!(
                    a["choice"] == "排右"
                        && a["why"]
                            .as_str()
                            .is_some_and(|s| s.contains("上一步还没有")),
                    "did not identify newly legal option"
                );
                Ok(a)
            }
            "03-01" => {
                let ticket = self.cmd("observe")?["suggestion"]["ticket"].clone();
                require!(ticket.is_string(), "missing initial suggestion");
                self.at(1)?;
                let confirm = json!({"op":"confirm","ticket":ticket});
                require!(
                    self.a.command(&confirm) == Err("stale_context"),
                    "stale suggestion not withdrawn"
                );
                require!(
                    self.a.command(&confirm) == Err("no_suggestion"),
                    "old ticket survived"
                );
                Ok(json!({"decision":"stale_context","reuse":"no_suggestion"}))
            }
            "05-01" => {
                let a = self.answer()?;
                require!(
                    a["why"]
                        .as_str()
                        .is_some_and(|s| s.contains("眼前有 2 个可选走法")
                            && s.contains("我看不到这一步的结果")),
                    "fallback did not qualify uncertainty"
                );
                Ok(a)
            }
            "07-01" => {
                self.a
                    .command(&json!({"op":"presence","value":"on_request"}))?;
                let a = self.answer()?;
                for n in 0..=2 {
                    self.at(n)?;
                    self.cmd("observe")?;
                }
                require!(self.frames[2]["status"] == "lost", "missing public loss");
                Ok(json!({"asked":a,"loss":"silent"}))
            }
            "08-09" => {
                let first = self.answer()?;
                self.at(1)?;
                let second = self.answer()?;
                require!(first["choice"]=="校表" && first["why"]=="题面说基站的气压表可能有偏差。可以先「校表」留个参照；现在还不能判断该放多长的绳。", "opening advice not spoiler-free");
                require!(second["choice"]=="登站" && second["why"]=="基站表值是 1。可以「登站」后再比较读数；单凭基站这一格还定不了绳长。","post-calibration advice not spoiler-free");
                Ok(json!([first, second]))
            }
            "09-01" => {
                self.a.command(&json!({"op":"presence","value":"timely"}))?;
                self.a.command(
                    &json!({"op":"remember","key":"style","value":"quiet","consent":true}),
                )?;
                let last = self.frames.len() - 1;
                for n in 0..=last {
                    self.at(n)?;
                    let v = self.cmd("observe")?;
                    if n == last {
                        require!(
                            v["status"] == "Lost"
                                && v["companion"]["reason"] == "public_loss"
                                && v["chat_delivered"] == true,
                            "missing loss encouragement"
                        );
                    }
                }
                require!(
                    self.cmd("observe")?["chat_delivered"] == false,
                    "repeat encouragement"
                );
                self.h.0.borrow_mut().mode = "revoked";
                require!(
                    self.cmd("memory") == Err("revoked")
                        && self.cmd("ask_next") == Err("not_connected"),
                    "revoked session returned personal data or advice"
                );
                Ok(json!({"terminal":"public_loss","repeat":"silent","memory":"revoked"}))
            }
            _ => Err("unassigned decision"),
        }
    }
}

#[test]
fn catalog_batch() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut batch: BTreeMap<String, Vec<Value>> = serde_json::from_str(FRAMES).unwrap();
    let mut specs: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../replay/mechanisms.json")).unwrap();
    let extra: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../replay/remaining.json")).unwrap();
    assert_eq!(extra.len(), 74);
    for (key, spec) in extra {
        assert_eq!(
            ["steps", "not_run", "cannot_express"]
                .iter()
                .filter(|k| spec.get(**k).is_some())
                .count(),
            1,
            "{key}"
        );
        if let Some(steps) = spec.get("steps") {
            assert!(steps.as_array().unwrap().len() >= 2, "{key}");
        }
        assert!(specs.insert(key, spec).is_none());
    }
    let original = [
        "01-01", "02-01", "03-01", "05-01", "07-01", "08-09", "09-01",
    ];
    let alternates: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../replay/alternate-oracles.json")).unwrap();
    let captures: BTreeMap<String, Vec<Value>> =
        serde_json::from_str(include_str!("../replay/alternate-frames.json")).unwrap();
    assert_eq!(alternates.len(), 8);
    assert!(alternates.keys().eq(captures.keys()));
    for (key, spec) in alternates {
        assert!(
            specs[&key]["not_run"].is_string(),
            "cannot replace an executed oracle"
        );
        if spec["steps"].is_array() {
            let mut traces = captures[&key]
                .iter()
                .filter(|c| c["prefix"] == spec["prefix"]);
            batch.insert(
                key.clone(),
                traces.next().unwrap()["frames"].as_array().unwrap().clone(),
            );
            assert!(traces.next().is_none());
        } else {
            assert!(spec["not_run"].is_string());
        }
        specs.insert(key, spec);
    }
    let executed = original.len() + specs.values().filter(|s| s.get("steps").is_some()).count();
    let unsupported = specs
        .values()
        .filter(|s| s.get("cannot_express").is_some())
        .count();
    let mut catalog = BTreeMap::new();
    for group in 1..=10 {
        let text = fs::read_to_string(
            root.join(format!("../../games/field_trials/levels/{group:02}.txt")),
        )
        .unwrap();
        for line in text.lines().filter(|s| !s.is_empty()) {
            // Do not parse rule guards, effects, solutions or hidden initial values.
            let mut metadata = line.split('|').take(2);
            let key = metadata.next().unwrap();
            assert!(catalog
                .insert(key.to_owned(), metadata.next().unwrap().to_owned())
                .is_none());
        }
        for n in 1..=10 {
            assert!(catalog.contains_key(&format!("{group:02}-{n:02}")));
        }
    }
    assert_eq!(catalog.len(), 100);
    assert!(batch.keys().eq(catalog.keys()));
    assert!(specs
        .keys()
        .all(|id| catalog.contains_key(id) && !original.contains(&id.as_str())));
    let mut rows = vec![];
    let mut passed = 0;
    for (id, title) in &catalog {
        let mut r = json!({"id":id,"title":title,"projection":"field_trials.public_turn"});
        let spec = specs.get(id);
        if let Some(prefix) = spec.and_then(|s| s.get("prefix")) {
            r["alternate_prefix"] = prefix.clone();
        }
        if original.contains(&id.as_str()) || spec.is_some_and(|s| s.get("steps").is_some()) {
            let frames = &batch[id];
            r["decision"] =
                json!(spec
                    .and_then(|s| s["reason"].as_str())
                    .unwrap_or(match id.as_str() {
                        "01-01" => "visible_gauge_advice",
                        "02-01" => "newly_available_option",
                        "03-01" => "withdraw_stale_suggestion",
                        "05-01" => "unknown_mechanic_qualified_fallback",
                        "07-01" => "on_request_silent_loss",
                        "08-09" => "calibration_without_spoiler",
                        "09-01" => "quiet_encouragement_and_memory_revocation",
                        _ => "unassigned",
                    }));
            let h = Mock::default();
            let db = db_path();
            let a = Agent::new(h.clone(), "trial".into(), Memory(db.clone()), None);
            let mut run = Run {
                h,
                a,
                frames,
                turns: vec![],
                checkpoints: Value::Null,
            };
            let mut outcome = if frames.is_empty()
                || frames
                    .iter()
                    .any(|v| v["id"] != id.as_str() || v["title"] != title.as_str())
            {
                Err("capture identity mismatch")
            } else if let Some(spec) = spec {
                mechanisms::check(&mut run, spec)
            } else {
                run.decide(id)
            };
            let d = run.h.0.borrow();
            let count = |op: &str| d.calls.iter().filter(|c| c.0 == op).count();
            let chats = count("chat.send");
            let moves = count("queue.submit");
            if moves != 0 || chats != usize::from(id == "09-01") {
                outcome = Err("unexpected side effects");
            }
            r["input_turns"] = json!(run.turns);
            if !run.checkpoints.is_null() {
                r["checkpoints"] = run.checkpoints;
            }
            r["chat_sends"] = json!(chats);
            r["queue_submits"] = json!(moves);
            match outcome {
                Ok(reason) => {
                    passed += 1;
                    r["status"] = json!("passed");
                    r["observed"] = reason;
                    r["reason"] = json!("decision and side-effect assertions matched");
                }
                Err(reason) => {
                    r["status"] = json!("failed");
                    r["reason"] = json!(reason);
                }
            }
            if db.exists() {
                let target = root.canonicalize().unwrap().join("target");
                let file = db.canonicalize().unwrap();
                assert_eq!(file.parent(), Some(target.as_path()));
                fs::remove_file(file).unwrap();
            }
        } else if let Some(s) = spec.filter(|s| s.get("cannot_express").is_some()) {
            r["status"] = json!("cannot_express");
            r["reason"] = json!(s["cannot_express"]
                .as_str()
                .expect("missing projection boundary"));
        } else {
            r["status"] = json!("not_run");
            r["reason"] = json!(spec
                .map(|s| s["not_run"].as_str().expect("missing not_run reason"))
                .unwrap_or("no independent oracle"));
        }
        rows.push(r);
    }
    let failed = executed - passed;
    let remaining = 100 - executed - unsupported;
    let report = json!({"schema":"mot.scenario-replay.v2","source":"Godot public snapshots, synthetic Core and authorization, actual Rust Agent; not live Hub","catalog":100,"captured":batch.len(),"seed":42,"executed":executed,"passed":passed,"failed":failed,"not_run":remaining,"cannot_express":unsupported,"unsupported_by_current_projection":["continuous real-time input timing","independent network teammates' intent"],"excluded_by_design":["hidden solution or guaranteed optimal route"],"cases":rows});
    let path = root
        .join("target")
        .join(format!("scenario-replay-{}.json", id().unwrap()));
    fs::write(&path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!(
        "{} | passed={passed} failed={failed} not_run={}",
        path.display(),
        remaining
    );
    assert_eq!(failed, 0);
}
