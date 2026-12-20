use super::{check, load, water, Value};
use std::{path::Path, process::Command};

// This is an opt-in author UI -> synthetic Core -> real Agent contract test.
// The ordinary suite does not require Godot and still exercises both pairs.
#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn author_control_text_and_trial_snapshot_match_before_the_agent_reads_them() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let log = root.join(format!(
        "target/effect-panel-{}.log",
        g2a_companion_core::id().unwrap()
    ));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .arg("--headless")
        .arg("--log-file")
        .arg(log)
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/effect_panel.gd"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && !stderr.contains("SCRIPT ERROR"),
        "{stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("EFFECT_PANEL "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let expected = [
        (
            load(2),
            "操作后检查：重量上限 3",
            "装重箱 · 操作后 重量 +2",
            Some("装重箱"),
            "正好达到上限 3",
        ),
        (
            load(3),
            "操作后检查：重量上限 3",
            "装重箱 · 操作后 重量 +3",
            None,
            "操作后读数会到 4",
        ),
        (
            water("action"),
            "操作后检查：水上限 3",
            "进水 · 操作后 水 +2",
            None,
            "超过上限 3",
        ),
        (
            water("end"),
            "拍末检查：水上限 3",
            "进水 · 操作后 水 +2",
            Some("进水"),
            "拍末读数为 3",
        ),
    ];
    assert_eq!(rows.len(), expected.len(), "{stderr}");
    for (row, (trial, limit, change, choice, why)) in rows.into_iter().zip(expected) {
        let label = row["label"].as_str().unwrap();
        assert!(label.contains(limit) && label.contains(change), "{label}");
        if trial["state"]["水"].is_number() {
            assert!(label.contains("进水 · 拍末 水 -1"), "{label}");
        }
        assert_eq!(row["trial"], trial);
        check(row["trial"].clone(), choice, why);
    }
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn author_recipe_doses_drive_read_only_advice() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .arg("--headless")
        .arg("--log-file")
        .arg(root.join(format!(
            "target/recipe-panel-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/recipe_panel.gd"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && !stderr.contains("SCRIPT ERROR"),
        "{stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("RECIPE_PANEL "))
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let expected = [
        ("normal", 0, 3, Some("底液"), "2 拍"),
        ("swapped", 0, 3, Some("浓浆"), "2 拍"),
        ("missing", 0, 3, None, "还差 2 份水、1 份色素"),
        ("ready", 2, 4, Some("封缸"), "1 拍"),
    ];
    assert_eq!(rows.len(), expected.len(), "{stderr}");
    for (row, (mode, water, pigment, choice, why)) in rows.into_iter().zip(expected) {
        assert_eq!(row["mode"], mode);
        let trial = &row["trial"];
        assert_eq!(row["visible_brief"], trial["objective"]);
        assert_eq!(
            row["visible_readings"],
            format!("水：{water}，色素：{pigment}，封缸：0")
        );
        assert_eq!(
            trial["state"],
            serde_json::json!({"水":water,"色素":pigment,"封缸":0})
        );
        let brief = trial["objective"].as_str().unwrap();
        match mode {
            "missing" => assert!(!brief.contains("按键效果")),
            "swapped" => assert!(brief.contains("底液（水+0") && brief.contains("浓浆（水+2")),
            _ => assert!(brief.contains("底液（水+2") && brief.contains("浓浆（水+0")),
        }
        super::session(trial.clone(), |_, agent| {
            let answer = agent
                .command(&serde_json::json!({"op":"ask_next"}))
                .unwrap();
            assert_eq!(answer["choice"], serde_json::json!(choice), "{answer}");
            assert!(answer.get("ticket").is_none());
            assert!(answer["why"].as_str().unwrap().contains(why), "{answer}");
        });
    }
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_hall_recipe_uses_the_same_rules_for_buttons_and_advice() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (swapped, choice) in [(false, "底液"), (true, "浓浆")] {
        let mut godot =
            Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"));
        godot
            .args(["--headless", "--quit-after", "5", "--log-file"])
            .arg(root.join(format!(
                "target/recipe-lesson-{}.log",
                g2a_companion_core::id().unwrap()
            )))
            .arg("--path")
            .arg(root.join("../../games/field_trials"))
            .arg("--script")
            .arg(root.join("tests/replay/recipe_lesson_probe.gd"))
            .args(["--", "--recipe-practice"]);
        if swapped {
            godot.arg("--recipe-swapped");
        }
        let output = godot.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success()
                && !stderr.contains("SCRIPT ERROR")
                && stdout.lines().any(|line| line == "RECIPE_LESSON_PASS"),
            "{stderr}"
        );
        let rows: Vec<Value> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("RECIPE_LESSON "))
            .map(|row| serde_json::from_str(row).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        for (sentence, explanation) in
            [("", "未找到"), ("满足前提后开放：底液。", "不完整或有冲突")]
        {
            let mut trial = rows[0].clone();
            trial["objective"] = trial["objective"]
                .as_str()
                .unwrap()
                .replace("满足前提后开放：封缸。", sentence)
                .into();
            super::session(trial, |_, agent| {
                let answer = agent
                    .command(&serde_json::json!({"op":"ask_next"}))
                    .unwrap();
                assert!(answer["choice"].is_null(), "{answer}");
                assert!(
                    answer["why"].as_str().unwrap().contains(explanation),
                    "{answer}"
                );
            });
        }
        // A missing move whose public requirements already hold is not an unlock.
        let mut unavailable = rows[1].clone();
        unavailable["legal"] = serde_json::json!(["浓浆", "底液"]);
        super::session(unavailable, |_, agent| {
            let answer = agent
                .command(&serde_json::json!({"op":"ask_next"}))
                .unwrap();
            assert!(answer["choice"].is_null(), "{answer}");
            assert!(answer.get("ticket").is_none());
        });
        for (trial, expected, why) in [(&rows[0], choice, "2 拍"), (&rows[1], "封缸", "1 拍")] {
            super::session(trial.clone(), |_, agent| {
                let answer = agent
                    .command(&serde_json::json!({"op":"ask_next"}))
                    .unwrap();
                assert_eq!(answer["choice"], expected, "{answer}");
                assert!(answer.get("ticket").is_none());
                assert!(answer["why"].as_str().unwrap().contains(why), "{answer}");
            });
        }
    }
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn the_last_beat_can_win_but_does_not_override_a_public_failure() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "5", "--log-file"])
        .arg(root.join(format!(
            "target/final-beat-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/final_beat_probe.gd"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "DEADLINE_CASE_PASS"),
        "{stderr}"
    );
    let rows: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("DEADLINE_CASE "))
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[2]["trial"], rows[3]["trial"]);
    let cases = [
        ("cap", "won", Some("封缸"), Some("1 拍")),
        ("visible_loss", "lost", None, Some("未找到")),
        ("hidden_win", "won", None, Some("只剩最后一拍")),
        ("hidden_loss", "lost", None, Some("只剩最后一拍")),
    ];
    let mut answers = Vec::new();
    for (row, (name, outcome, choice, why)) in rows.into_iter().zip(cases) {
        assert_eq!(row["name"], name);
        assert_eq!(row["outcome"], outcome);
        assert_eq!(row["trial"]["remaining"], 1);
        assert_eq!(row["trial"]["legal"], serde_json::json!(["封缸", "等待"]));
        super::session(row["trial"].clone(), |_, agent| {
            let answer = agent
                .command(&serde_json::json!({"op":"ask_next"}))
                .unwrap();
            assert_eq!(answer["choice"], serde_json::json!(choice), "{answer}");
            assert!(answer.get("ticket").is_none());
            if let Some(why) = why {
                assert!(answer["why"].as_str().unwrap().contains(why), "{answer}");
            }
            answers.push(answer);
        });
    }
    assert_eq!(answers[2], answers[3]);
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn explicit_photo_reset_rule_drives_each_read_only_step() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "5", "--log-file"])
        .arg(root.join(format!(
            "target/photo-transfer-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/photo_transfer_probe.gd"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "PHOTO_TRANSFER_PASS"),
        "{stderr}\n{stdout}"
    );
    let expected = [
        ("legacy", None),
        ("hidden", None),
        ("short", None),
        ("masked", None),
        ("step0", Some("发电")),
        ("step1", Some("发电")),
        ("step2", Some("静候")),
        ("step3", Some("拍摄")),
        ("step4", Some("拍摄")),
        ("step5", Some("拍摄")),
    ];
    let rows: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("PHOTO_CASE "))
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), expected.len(), "{stdout}");
    for (row, (name, expected_choice)) in rows.into_iter().zip(expected) {
        assert_eq!(row["name"], name);
        super::session(row["trial"].clone(), |_, agent| {
            let ask = agent
                .command(&serde_json::json!({"op":"ask_next"}))
                .unwrap();
            let watch = agent.command(&serde_json::json!({"op":"observe"})).unwrap();
            assert_eq!(
                ask["choice"],
                serde_json::json!(expected_choice),
                "{name}: {ask}"
            );
            assert!(ask.get("ticket").is_none());
            if expected_choice.is_some() {
                assert_eq!(watch["suggestion"]["choice"], ask["choice"]);
                assert_eq!(watch["suggestion"]["explanation"], ask["why"]);
            } else {
                assert!(watch["suggestion"].is_null(), "{name}: {watch}");
            }
        });
    }
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_rendezvous_respects_the_charged_battery_quantity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "5", "--log-file"])
        .arg(root.join(format!(
            "target/rendezvous-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/rendezvous_probe.gd"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "RENDEZVOUS_PASS"),
        "{stderr}\n{stdout}"
    );
    let rows: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("RENDEZVOUS_CASE "))
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["state"]["备电"], 2);
    for (i, expected) in [Some("备电"), Some("等待"), Some("换电")]
        .into_iter()
        .enumerate()
    {
        let mut cases = vec![(rows[i].clone(), expected)];
        if i == 1 {
            for (stock, choice) in [
                (serde_json::json!(0), Some("备电")),
                (Value::Null, None),
                (serde_json::json!(-1), None),
                (serde_json::json!("2"), None),
            ] {
                let mut trial = rows[i].clone();
                trial["state"]["备电"] = stock;
                cases.push((trial, choice));
            }
        }
        if i == 2 {
            for (key, value) in [
                ("legal", serde_json::json!(["等待", "备电"])),
                ("legal", serde_json::json!(["换电", "备电"])),
                ("state", serde_json::json!({"机位":2,"机电":1,"备电":0})),
                ("state", serde_json::json!({"机位":3,"机电":1,"备电":2})),
                ("state", serde_json::json!({"机位":2,"机电":1,"备电":"2"})),
            ] {
                let mut trial = rows[i].clone();
                trial[key] = value;
                let only_prepared_swap = trial["legal"] == serde_json::json!(["换电", "备电"]);
                cases.push((trial, only_prepared_swap.then_some("换电")));
            }
        }
        for (trial, choice) in cases {
            super::session(trial, |_, agent| {
                let ask = agent
                    .command(&serde_json::json!({"op":"ask_next"}))
                    .unwrap();
                let observe = agent.command(&serde_json::json!({"op":"observe"})).unwrap();
                assert_eq!(ask["choice"], serde_json::json!(choice), "{i}: {ask}");
                assert!(ask.get("ticket").is_none());
                assert_eq!(observe["suggestion"]["choice"], ask["choice"]);
            });
        }
    }
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_salt_practice_adapts_to_snapshots_deadlines_missing_rules_and_hint_only() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::HashMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/salt-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/salt_lesson_probe.gd"))
        .args(["--", "--salt-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "SALT_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );

    let mut snaps: HashMap<String, Value> = HashMap::new();
    for line in stdout
        .lines()
        .filter_map(|l| l.strip_prefix("SALT_LESSON "))
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap().to_owned();
        if let Some(ui) = row["ui"].as_str().filter(|s| !s.is_empty()) {
            let r = &row["trial"]["visible_reserve"];
            assert!(
                ui.contains(&format!(
                    "储备：{}{}={}",
                    r["gauge"].as_str().unwrap(),
                    if r["op"] == "=" {
                        ""
                    } else {
                        r["op"].as_str().unwrap()
                    },
                    r["target"]
                )) || ui.contains(&format!(
                    "储备：{}{}{}",
                    r["gauge"].as_str().unwrap(),
                    r["op"].as_str().unwrap(),
                    r["target"]
                )),
                "{name}: {ui}"
            );
        }
        assert!(snaps.insert(name, row["trial"].clone()).is_none());
    }

    let check_hint_only = |label: &str, trial: Value, choice: Option<&str>, expected_why: &str| {
        super::session(trial.clone(), |h, agent| {
            let ask = agent.command(&json!({"op":"ask_next"})).unwrap();
            assert_eq!(ask["choice"], json!(choice), "{label}: {ask}");
            assert!(ask.get("ticket").is_none(), "{label}: {ask}");
            assert!(
                ask["why"].as_str().unwrap().contains(expected_why),
                "{label}: expected '{expected_why}' in {ask}"
            );
            let watch = agent.command(&json!({"op":"observe"})).unwrap();
            if choice.is_some() {
                assert_eq!(watch["suggestion"]["choice"], ask["choice"], "{label}");
                assert_eq!(watch["suggestion"]["explanation"], ask["why"], "{label}");
            } else {
                assert!(watch["suggestion"].is_null(), "{label}: {watch}");
            }
            assert!(
                !h.0.borrow()
                    .calls
                    .iter()
                    .any(|(op, _)| op.starts_with("queue.") || op == "chat.send"),
                "{label}: unexpected side-effect calls"
            );
        });

        // Explicit read_only policy also never mints tickets or submits actions.
        let ro_hub = Mock::default();
        {
            let mut d = ro_hub.0.borrow_mut();
            d.auth["frozen_scope"]["allow_chat"] = json!(false);
            d.auth["frozen_scope"]["permitted_methods"] = json!({});
            seal(&mut d.auth);
            d.view["active_methods"] = json!([]);
            d.view["state_brief"]["trial"] = trial;
        }
        let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
            .local_policy(true, false);
        ro_agent.command(&json!({"op":"open"})).unwrap();
        let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
        assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
        let ro_obs = ro_agent.command(&json!({"op":"observe"})).unwrap();
        assert!(ro_obs["suggestion"].is_null());
        assert!(ro_hub
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    };

    // 1. Legacy 10-10 control stays abstaining without guessing a threshold.
    check_hint_only(
        "legacy_t0",
        snaps["legacy_t0"].clone(),
        None,
        "没说明哪项读数达到多少才算完成",
    );
    check_hint_only(
        "legacy_t1",
        snaps["legacy_t1"].clone(),
        None,
        "没说明哪项读数达到多少才算完成",
    );

    // 2. Sufficient public info: advice adapts dynamically across Route A, Route B, 2x 固堤, and 3x 固堤.
    check_hint_only(
        "route_a_t0",
        snaps["route_a_t0"].clone(),
        Some("开滩"),
        "还有余量",
    );
    check_hint_only(
        "route_a_t1",
        snaps["route_a_t1"].clone(),
        Some("固堤"),
        "趁截止前",
    );
    check_hint_only(
        "route_a_t2",
        snaps["route_a_t2"].clone(),
        Some("收盐"),
        "储备已达标",
    );
    check_hint_only(
        "route_a_t3",
        snaps["route_a_t3"].clone(),
        Some("收盐"),
        "还差 1 筐盐",
    );
    check_hint_only(
        "route_a_t4",
        snaps["route_a_t4"].clone(),
        None,
        "没有可提供的下一步建议",
    );

    check_hint_only(
        "route_b_t1",
        snaps["route_b_t1"].clone(),
        Some("开滩"),
        "储备已达标",
    );
    check_hint_only(
        "route_b_t2",
        snaps["route_b_t2"].clone(),
        Some("收盐"),
        "储备已达标",
    );
    check_hint_only(
        "route_b_t3",
        snaps["route_b_t3"].clone(),
        Some("收盐"),
        "还差 1 筐盐",
    );

    check_hint_only(
        "two_dike_t2",
        snaps["two_dike_t2"].clone(),
        Some("开滩"),
        "剩余 3 回合",
    );
    check_hint_only(
        "three_dike_t3",
        snaps["three_dike_t3"].clone(),
        None,
        "只剩 2 回合",
    );
    check_hint_only(
        "three_dike_t5",
        snaps["three_dike_t5"].clone(),
        None,
        "没有可提供的下一步建议",
    );

    // 3. Before deadline / exact deadline / overdue.
    check_hint_only(
        "exact_deadline_t2",
        snaps["exact_deadline_t2"].clone(),
        Some("固堤"),
        "最后机会",
    );
    check_hint_only(
        "urgent_t0",
        snaps["urgent_t0"].clone(),
        Some("固堤"),
        "最后机会",
    );
    check_hint_only(
        "at_before_action_t1",
        snaps["at_before_action_t1"].clone(),
        Some("固堤"),
        "最后机会",
    );
    check_hint_only(
        "overdue_before_action_t0",
        snaps["overdue_before_action_t0"].clone(),
        None,
        "已错过截止时点",
    );
    check_hint_only(
        "overdue_lost_t3",
        snaps["overdue_lost_t3"].clone(),
        None,
        "没有可提供的下一步建议",
    );

    let mut overdue_playing = snaps["exact_deadline_t2"].clone();
    overdue_playing["turn"] = json!(3);
    overdue_playing["remaining"] = json!(2);
    overdue_playing["visible_reserve"]["for_turn"] = json!(3);
    check_hint_only(
        "overdue_playing_t3",
        overdue_playing,
        None,
        "已错过截止时点",
    );

    // 4. Missing or erroneous rules: explain what is missing/conflicting, never recommend a button.
    let mut no_reserve = snaps["route_a_t0"].clone();
    no_reserve
        .as_object_mut()
        .unwrap()
        .remove("visible_reserve");
    check_hint_only("missing_reserve", no_reserve, None, "缺少公开储备规则");

    let mut no_dike_effect = snaps["route_a_t0"].clone();
    no_dike_effect["objective"] = json!(no_dike_effect["objective"]
        .as_str()
        .unwrap()
        .replace("（固堤使堤=1）", ""));
    check_hint_only(
        "missing_dike_effect",
        no_dike_effect,
        None,
        "未说明「固堤」对「堤」的确切结果",
    );

    check_hint_only(
        "unreachable_target_t0",
        snaps["unreachable_target_t0"].clone(),
        None,
        "无法满足达标值",
    );

    for (case_name, pointer, bad_val, expected_msg) in [
        (
            "missing_gauge",
            "/visible_reserve/gauge",
            json!(""),
            "缺少有效的指标名称",
        ),
        (
            "unknown_gauge",
            "/visible_reserve/gauge",
            json!("人"),
            "缺少储备指标的当前公开读数",
        ),
        (
            "bad_op",
            "/visible_reserve/op",
            json!("~"),
            "缺少可核对的达标条件",
        ),
        (
            "bad_target",
            "/visible_reserve/target",
            json!(-1),
            "缺少可核对的达标条件",
        ),
        (
            "bad_deadline_turn",
            "/visible_reserve/deadline_turn",
            json!(0),
            "缺少有效的截止拍数",
        ),
        (
            "bad_phase",
            "/visible_reserve/deadline_phase",
            json!("tide"),
            "没说明截止按行动前还是行动后计算",
        ),
        (
            "wrong_for_turn",
            "/visible_reserve/for_turn",
            json!(2),
            "拍号与当前画面不一致",
        ),
        (
            "wrong_current",
            "/visible_reserve/current",
            json!(1),
            "当前状态与面板读数不一致",
        ),
        (
            "wrong_satisfied",
            "/visible_reserve/satisfied",
            json!(true),
            "当前状态与面板读数不一致",
        ),
        (
            "conflicting_beat",
            "/visible_reserve/deadline_turn",
            json!(2),
            "截止拍数（第 2 拍）与题面（第 3 拍）不一致",
        ),
    ] {
        let mut broken = snaps["route_a_t0"].clone();
        *broken.pointer_mut(pointer).unwrap() = bad_val;
        check_hint_only(case_name, broken, None, expected_msg);
    }

    // 5. Suggested button unavailable / zero remaining turns / paused grant.
    let mut no_pan_btn = snaps["route_a_t0"].clone();
    no_pan_btn["legal"] = json!(["固堤"]);
    check_hint_only("unavailable_open_pan", no_pan_btn, None, "「开滩」不可用");

    let mut no_dike_btn = snaps["exact_deadline_t2"].clone();
    no_dike_btn["legal"] = json!(["开滩", "收盐"]);
    check_hint_only("unavailable_reinforce", no_dike_btn, None, "「固堤」不可用");

    let mut no_harvest_btn = snaps["route_a_t2"].clone();
    no_harvest_btn["legal"] = json!(["开滩", "固堤"]);
    check_hint_only(
        "unavailable_harvest",
        no_harvest_btn,
        None,
        "「收盐」不可用",
    );

    let mut zero_rem = snaps["route_a_t0"].clone();
    zero_rem["remaining"] = json!(0);
    check_hint_only("zero_remaining", zero_rem, None, "没有可提供的下一步建议");

    super::session(snaps["route_a_t0"].clone(), |h, a| {
        h.0.borrow_mut().view["active_methods"] = json!([]);
        let ask = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(ask["choice"].is_null());
        assert!(a.command(&json!({"op":"observe"})).unwrap()["suggestion"].is_null());
    });
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_lamp_practice_infers_safe_beat_across_polarities_memory_and_hint_only() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/lamp-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/lamp_lesson_probe.gd"))
        .args(["--", "--lamp-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "LAMP_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("LAMP_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    let check_hint_only =
        |case_name: &str, trial: Value, expected_choice: Option<&str>, why_fragment: &str| {
            super::session(trial.clone(), |h, a| {
                let ask = a.command(&json!({"op":"ask_next"})).unwrap();
                assert_eq!(
                    ask["choice"],
                    json!(expected_choice),
                    "[{case_name}] ask_next={ask}"
                );
                assert!(ask.get("ticket").is_none());
                assert!(
                    ask["why"].as_str().unwrap().contains(why_fragment),
                    "[{case_name}] why={} did not contain {why_fragment:?}",
                    ask["why"]
                );
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
            });
            let ro_hub = Mock::default();
            {
                let mut d = ro_hub.0.borrow_mut();
                d.auth["frozen_scope"]["allow_chat"] = json!(false);
                d.auth["frozen_scope"]["permitted_methods"] = json!({});
                seal(&mut d.auth);
                d.view["active_methods"] = json!([]);
                d.view["state_brief"]["trial"] = trial;
            }
            let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
                .local_policy(true, false);
            ro_agent.command(&json!({"op":"open"})).unwrap();
            let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
            assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
            let ro_obs = ro_agent.command(&json!({"op":"observe"})).unwrap();
            assert!(ro_obs["suggestion"].is_null());
            assert!(ro_hub
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
        };

    // 1. Legacy 08-10 samples once at t0, then abstains at t1 because polarity & check timing are missing.
    check_hint_only(
        "legacy_t0",
        snaps["legacy_t0"].clone(),
        Some("观灯"),
        "周期只能说明何时重复",
    );
    check_hint_only(
        "legacy_t1_zero",
        snaps["legacy_t1_zero"].clone(),
        None,
        "题面没说明哪一档是熄灭",
    );
    check_hint_only(
        "legacy_t1_one",
        snaps["legacy_t1_one"].clone(),
        None,
        "题面没说明哪一档是熄灭",
    );

    // 2. Seed_one (读灯=1 at t1): immediate safe window on beat 2 -> 登梯 -> won.
    check_hint_only(
        "fast_t0",
        snaps["fast_t0"].clone(),
        Some("观灯"),
        "确认相位",
    );
    check_hint_only(
        "fast_t1",
        snaps["fast_t1"].clone(),
        Some("登梯"),
        "安全窗口",
    );
    check_hint_only(
        "fast_t2_won",
        snaps["fast_t2_won"].clone(),
        None,
        "没有可提供的下一步建议",
    );

    // 3. Polarity flip (--lamp-inverted) and check_phase flip (after_toggle) on the same 读灯=1 turn: both wait via 巡查!
    check_hint_only(
        "inverted_t1",
        snaps["inverted_t1"].clone(),
        Some("巡查"),
        "危险相位",
    );
    check_hint_only(
        "after_toggle_t1",
        snaps["after_toggle_t1"].clone(),
        Some("巡查"),
        "危险相位",
    );

    // 4. Resample path (读灯=1 directly visible at t2) vs cold join on cleared 读灯=-1 at t2 vs observed session across 巡查!
    check_hint_only(
        "resample_t2",
        snaps["resample_t2"].clone(),
        Some("登梯"),
        "安全窗口",
    );
    check_hint_only(
        "patrol_t2_cold",
        snaps["patrol_t2"].clone(),
        None,
        "尚未读取",
    );

    super::session(snaps["patrol_t0"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "观灯"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["patrol_t1"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "巡查"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["patrol_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "登梯");
        assert!(ask2["why"].as_str().unwrap().contains("清回未读"));
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 5. Disabled climb button at safe window holds instead of picking 巡查/观灯 on the last beat.
    let mut no_climb = snaps["fast_t1"].clone();
    no_climb["legal"] = json!(["观灯", "巡查"]);
    check_hint_only("unavailable_climb", no_climb, None, "「登梯」当前不可用");
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_jump_practice_plans_unlock_and_set_latch_while_legacy_abstains() {
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/jump-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/jump_lesson_probe.gd"))
        .args(["--", "--jump-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "JUMP_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("JUMP_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    // Legacy 03-07 at 力=2 abstains without guessing adjustment magnitudes.
    check(
        snaps["legacy_t1"].clone(),
        None,
        "没标明各按钮会改变多少力度",
    );

    // Normal (+2/+0, -1/+0, +0/=1): 蓄力 -> 蓄力 -> 起跳
    check(snaps["norm_t0"].clone(), Some("蓄力"), "3 拍");
    check(snaps["norm_t1"].clone(), Some("蓄力"), "2 拍");
    check(snaps["norm_t2"].clone(), Some("起跳"), "1 拍");
    super::session(snaps["norm_won"].clone(), |_, a| {
        assert!(a.command(&serde_json::json!({"op":"ask_next"})).unwrap()["choice"].is_null());
    });

    // Heavy overshoot (+5/+0, locked -1/+0, +0/=1): plans through unlock 蓄力 -> 微调 -> 起跳
    check(snaps["heavy_t0"].clone(), Some("蓄力"), "3 拍");
    check(snaps["heavy_t1"].clone(), Some("微调"), "2 拍");
    check(snaps["heavy_t2"].clone(), Some("起跳"), "1 拍");
    super::session(snaps["heavy_won"].clone(), |_, a| {
        assert!(a.command(&serde_json::json!({"op":"ask_next"})).unwrap()["choice"].is_null());
    });
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_rappel_practice_calibrates_drop_across_polarities_memory_and_hint_only() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/rappel-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/rappel_lesson_probe.gd"))
        .args(["--", "--rappel-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "RAPPEL_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("RAPPEL_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    let check_hint_only =
        |case_name: &str, trial: Value, expected_choice: Option<&str>, why_fragment: &str| {
            super::session(trial.clone(), |h, a| {
                let ask = a.command(&json!({"op":"ask_next"})).unwrap();
                assert_eq!(
                    ask["choice"],
                    json!(expected_choice),
                    "[{case_name}] ask_next={ask}"
                );
                assert!(ask.get("ticket").is_none());
                assert!(
                    ask["why"].as_str().unwrap().contains(why_fragment),
                    "[{case_name}] why={} did not contain {why_fragment:?}",
                    ask["why"]
                );
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
            });
            let ro_hub = Mock::default();
            {
                let mut d = ro_hub.0.borrow_mut();
                d.auth["frozen_scope"]["allow_chat"] = json!(false);
                d.auth["frozen_scope"]["permitted_methods"] = json!({});
                seal(&mut d.auth);
                d.view["active_methods"] = json!([]);
                d.view["state_brief"]["trial"] = trial;
            }
            let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
                .local_policy(true, false);
            ro_agent.command(&json!({"op":"open"})).unwrap();
            let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
            assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
            let ro_obs = ro_agent.command(&json!({"op":"observe"})).unwrap();
            assert!(ro_obs["suggestion"].is_null());
            assert!(ro_hub
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
        };

    // 1. Legacy 08-09 suggests 校表 then 登站 at 站=0, and abstains at 站=1 because bias sign & rope step are unstated.
    check_hint_only(
        "legacy_t0",
        snaps["legacy_t0"].clone(),
        Some("校表"),
        "可能有偏差",
    );
    check_hint_only(
        "legacy_t1",
        snaps["legacy_t1"].clone(),
        Some("登站"),
        "基站表值是",
    );
    check_hint_only(
        "legacy_t2_station",
        snaps["legacy_t2_station"].clone(),
        None,
        "没标明基站偏差的增减方向及单次加绳长度",
    );

    // 2. Cold join at 站=1 without witnessing 校表 refuses to guess true drop.
    check_hint_only(
        "plus_d1_t2_cold",
        snaps["plus_d1_t2"].clone(),
        None,
        "未连续观测到校表结果",
    );

    // 3. Plus mode, bias=1, true_drop=1 (station 表=2 -> 2-1=1 == 绳长 -> immediate 绳降!).
    super::session(snaps["plus_d1_t0"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "校表"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["plus_d1_t1"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "登站"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["plus_d1_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "绳降");
        assert!(ask2["why"].as_str().unwrap().contains("真实落差为 1"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "绳降"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = snaps["plus_d1_won"].clone();
        }
        let ask3 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(ask3["choice"].is_null());
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 4. Plus mode, bias=1, true_drop=2 (station 表=3 -> 加绳 then 绳降) + disabled 加绳 refusal.
    super::session(snaps["plus_d2_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "登站"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["plus_d2_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "加绳");
        assert!(ask2["why"].as_str().unwrap().contains("真实落差为 2"));

        // Disabled 加绳 holds instead of descending with short rope!
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["绳降"]);
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"].as_str().unwrap().contains("「加绳」当前不可用")
        );

        // Restore legal menu and observe t2 before advancing to t3!
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["加绳", "绳降"]);
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "加绳"
        );

        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["plus_d2_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "绳降"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 5. Minus mode (--rappel-minus: 山站表=1, 基站表=1 -> true_drop = 1 + 1 = 2 -> 加绳 then 绳降!).
    super::session(snaps["minus_d2_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "登站"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["minus_d2_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "加绳");
        assert!(ask2["why"]
            .as_str()
            .unwrap()
            .contains("山站表 = 落差 - 基站表"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "加绳"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["minus_d2_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "绳降"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_charge_practice_plans_multiplier_and_legacy_avoids_overcharge() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/charge-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/charge_lesson_probe.gd"))
        .args(["--", "--charge-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "CHARGE_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("CHARGE_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    let check_hint_only =
        |case_name: &str, trial: Value, expected_choice: Option<&str>, why_fragment: &str| {
            super::session(trial.clone(), |h, a| {
                let ask = a.command(&json!({"op":"ask_next"})).unwrap();
                assert_eq!(
                    ask["choice"],
                    json!(expected_choice),
                    "[{case_name}] ask_next={ask}"
                );
                assert!(ask.get("ticket").is_none());
                assert!(
                    ask["why"].as_str().unwrap().contains(why_fragment),
                    "[{case_name}] why={} did not contain {why_fragment:?}",
                    ask["why"]
                );
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
            });
            let ro_hub = Mock::default();
            {
                let mut d = ro_hub.0.borrow_mut();
                d.auth["frozen_scope"]["allow_chat"] = json!(false);
                d.auth["frozen_scope"]["permitted_methods"] = json!({});
                seal(&mut d.auth);
                d.view["active_methods"] = json!([]);
                d.view["state_brief"]["trial"] = trial;
            }
            let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
                .local_policy(true, false);
            ro_agent.command(&json!({"op":"open"})).unwrap();
            let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
            assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
            assert!(ro_hub
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
        };

    // 1. Legacy 02-04: exact planning avoids overcharge at 电量=3 and abstains when overcharged at 电量=5!
    let mut e2 = snaps["legacy_t1_e2"].clone();
    e2["legal"] = json!(["手摇", "倍压"]);
    check_hint_only("legacy_e2", e2, Some("倍压"), "倍压翻倍");

    let mut e3 = snaps["legacy_t2_e3"].clone();
    e3["legal"] = json!(["倍压", "手摇"]);
    check_hint_only("legacy_e3_no_explode", e3, Some("手摇"), "手摇加一");

    check_hint_only(
        "legacy_e4_light",
        snaps["legacy_t3_e4"].clone(),
        Some("点灯"),
        "满足题面给的收尾条件",
    );
    check_hint_only(
        "legacy_e5_over",
        snaps["legacy_over_e5"].clone(),
        None,
        "已超过题面要求的 4",
    );

    // 2. Practice x2 (电=1 -> 目标=6 in 4 turns: at 电=2 with 3 turns left, must pick 手摇 -> 3 -> 倍压 -> 6 -> 点灯!).
    check_hint_only(
        "double_t1_e2",
        snaps["double_t1_e2"].clone(),
        Some("手摇"),
        "3 拍",
    );
    check_hint_only(
        "double_t2_e3",
        snaps["double_t2_e3"].clone(),
        Some("倍压"),
        "2 拍",
    );
    check_hint_only(
        "double_t3_e6",
        snaps["double_t3_e6"].clone(),
        Some("点灯"),
        "1 拍",
    );
    check_hint_only(
        "double_won",
        snaps["double_won"].clone(),
        None,
        "没有可提供的下一步建议",
    );

    // 3. Practice x3 (--charge-triple: 电=1 -> 目标=6 in 3 turns: 手摇 -> 倍压(*3) -> 点灯!).
    check_hint_only(
        "triple_t0_e1",
        snaps["triple_t0_e1"].clone(),
        Some("手摇"),
        "3 拍",
    );
    check_hint_only(
        "triple_t1_e2",
        snaps["triple_t1_e2"].clone(),
        Some("倍压"),
        "2 拍",
    );
    check_hint_only(
        "triple_t2_e6",
        snaps["triple_t2_e6"].clone(),
        Some("点灯"),
        "1 拍",
    );
    check_hint_only(
        "triple_won",
        snaps["triple_won"].clone(),
        None,
        "没有可提供的下一步建议",
    );
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_exposure_practice_sizes_stops_across_polarities_and_hint_only() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/exposure-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/exposure_lesson_probe.gd"))
        .args(["--", "--exposure-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "EXPOSURE_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("EXPOSURE_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            if let Some(ui) = row["ui"].as_str().filter(|s| !s.is_empty()) {
                assert!(ui.contains("测光：灰卡="), "{name}: {ui}");
            }
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    let check_hint_only =
        |case_name: &str, trial: Value, expected_choice: Option<&str>, why_fragment: &str| {
            super::session(trial.clone(), |h, a| {
                let ask = a.command(&json!({"op":"ask_next"})).unwrap();
                assert_eq!(
                    ask["choice"],
                    json!(expected_choice),
                    "[{case_name}] ask_next={ask}"
                );
                assert!(ask.get("ticket").is_none());
                assert!(
                    ask["why"].as_str().unwrap().contains(why_fragment),
                    "[{case_name}] why={} did not contain {why_fragment:?}",
                    ask["why"]
                );
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
            });
            let ro_hub = Mock::default();
            {
                let mut d = ro_hub.0.borrow_mut();
                d.auth["frozen_scope"]["allow_chat"] = json!(false);
                d.auth["frozen_scope"]["permitted_methods"] = json!({});
                seal(&mut d.auth);
                d.view["active_methods"] = json!([]);
                d.view["state_brief"]["trial"] = trial;
            }
            let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
                .local_policy(true, false);
            ro_agent.command(&json!({"op":"open"})).unwrap();
            let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
            assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
            let ro_obs = ro_agent.command(&json!({"op":"observe"})).unwrap();
            assert!(ro_obs["suggestion"].is_null());
            assert!(ro_hub
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
        };

    // 1. Legacy 08-08 and 08-05 abstain after the reading is wiped on real Godot snapshots!
    check_hint_only(
        "legacy_0808_t0",
        snaps["legacy_0808_t0"].clone(),
        Some("试曝"),
        "先后顺序",
    );
    check_hint_only(
        "legacy_0808_t1",
        snaps["legacy_0808_t1"].clone(),
        Some("开快门"),
        "不必再花一拍重复读取",
    );
    check_hint_only(
        "legacy_0808_t2_wiped",
        snaps["legacy_0808_t2_wiped"].clone(),
        None,
        "没标明灰卡数值与偏暗的对应关系",
    );
    check_hint_only(
        "legacy_0805_t0",
        snaps["legacy_0805_t0"].clone(),
        Some("校准"),
        "先后顺序",
    );
    check_hint_only(
        "legacy_0805_t1",
        snaps["legacy_0805_t1"].clone(),
        Some("离台"),
        "不必再花一拍重复读取",
    );
    check_hint_only(
        "legacy_0805_t2_wiped",
        snaps["legacy_0805_t2_wiped"].clone(),
        None,
        "没标明倒向数值与循正、循反的对应关系",
    );

    // 2. Cold join at 曝光=1 without witnessing 试曝 refuses to guess required stops.
    check_hint_only(
        "std_r0_t2_cold",
        snaps["std_r0_t2"].clone(),
        None,
        "未连续观测到试曝结果",
    );

    // 3. Standard polarity, 灰卡=0 -> 1 stop -> immediate 冲洗 at 曝光=1 -> won!
    super::session(snaps["std_r0_t0"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "试曝"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["std_r0_t1"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["std_r0_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "冲洗");
        assert!(ask2["why"].as_str().unwrap().contains("常片需 1 档"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "冲洗"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = snaps["std_r0_won"].clone();
        }
        assert!(a.command(&json!({"op":"ask_next"})).unwrap()["choice"].is_null());
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 4. Standard polarity, 灰卡=1 -> 2 stops -> 开快门 twice then 冲洗 + disabled 开快门 refusal.
    super::session(snaps["std_r1_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["std_r1_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "开快门");
        assert!(ask2["why"].as_str().unwrap().contains("暗片需 2 档"));

        // Disabled 开快门 holds instead of developing under-exposed film!
        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["冲洗"]);
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"]
                    .as_str()
                    .unwrap()
                    .contains("「开快门」当前不可用")
        );

        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["开快门", "冲洗"]);
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["std_r1_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "冲洗"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 5. Inverted polarity (--exposure-inverted: 0=dark->2 stops, 1=normal->1 stop).
    super::session(snaps["inv_r0_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["inv_r0_t2"].clone();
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
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["inv_r0_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "冲洗"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    super::session(snaps["inv_r1_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "开快门"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["inv_r1_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "冲洗");
        assert!(ask2["why"].as_str().unwrap().contains("常片需 1 档"));
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });
}

#[test]
#[ignore = "set MOT_EFFECTS_GODOT to a local Godot 4 executable"]
fn real_compass_practice_navigates_both_polarities_and_hint_only() {
    use crate::suites::fixture::{db_path, seal, Mock};
    use g2a_companion_core::{agent::Agent, memory::Memory};
    use serde_json::json;
    use std::collections::BTreeMap;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("MOT_EFFECTS_GODOT").expect("MOT_EFFECTS_GODOT"))
        .args(["--headless", "--quit-after", "10", "--log-file"])
        .arg(root.join(format!(
            "target/compass-lesson-{}.log",
            g2a_companion_core::id().unwrap()
        )))
        .arg("--path")
        .arg(root.join("../../games/field_trials"))
        .arg("--script")
        .arg(root.join("tests/replay/compass_lesson_probe.gd"))
        .args(["--", "--compass-practice"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success()
            && !stderr.contains("SCRIPT ERROR")
            && stdout.lines().any(|line| line == "COMPASS_LESSON_PASS"),
        "{stderr}\n{stdout}"
    );
    let mut snaps = BTreeMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("COMPASS_LESSON ") {
            let row: Value = serde_json::from_str(rest).unwrap();
            let name = row["name"].as_str().unwrap().to_owned();
            if let Some(ui) = row["ui"].as_str().filter(|s| !s.is_empty()) {
                assert!(ui.contains("罗盘：倒向="), "{name}: {ui}");
            }
            assert!(snaps.insert(name, row["trial"].clone()).is_none());
        }
    }

    let check_hint_only =
        |case_name: &str, trial: Value, expected_choice: Option<&str>, why_fragment: &str| {
            super::session(trial.clone(), |h, a| {
                let ask = a.command(&json!({"op":"ask_next"})).unwrap();
                assert_eq!(
                    ask["choice"],
                    json!(expected_choice),
                    "[{case_name}] ask_next={ask}"
                );
                assert!(ask.get("ticket").is_none());
                assert!(
                    ask["why"].as_str().unwrap().contains(why_fragment),
                    "[{case_name}] why={} did not contain {why_fragment:?}",
                    ask["why"]
                );
                assert!(h
                    .0
                    .borrow()
                    .calls
                    .iter()
                    .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
            });
            let ro_hub = Mock::default();
            {
                let mut d = ro_hub.0.borrow_mut();
                d.auth["frozen_scope"]["allow_chat"] = json!(false);
                d.auth["frozen_scope"]["permitted_methods"] = json!({});
                seal(&mut d.auth);
                d.view["active_methods"] = json!([]);
                d.view["state_brief"]["trial"] = trial;
            }
            let mut ro_agent = Agent::new(ro_hub.clone(), "trial".into(), Memory(db_path()), None)
                .local_policy(true, false);
            ro_agent.command(&json!({"op":"open"})).unwrap();
            let ro_ask = ro_agent.command(&json!({"op":"ask_next"})).unwrap();
            assert!(ro_ask["choice"].is_null() && ro_ask.get("ticket").is_none());
            let ro_obs = ro_agent.command(&json!({"op":"observe"})).unwrap();
            assert!(ro_obs["suggestion"].is_null());
            assert!(ro_hub
                .0
                .borrow()
                .calls
                .iter()
                .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
        };

    // 1. Legacy 08-05 abstains after departure wipes 倒向 to -1.
    check_hint_only(
        "legacy_0805_t0",
        snaps["legacy_0805_t0"].clone(),
        Some("校准"),
        "先后顺序",
    );
    check_hint_only(
        "legacy_0805_t1",
        snaps["legacy_0805_t1"].clone(),
        Some("离台"),
        "不必再花一拍重复读取",
    );
    check_hint_only(
        "legacy_0805_t2_wiped",
        snaps["legacy_0805_t2_wiped"].clone(),
        None,
        "没标明倒向数值与循正、循反的对应关系",
    );

    // 2. Cold join after departure refuses to guess heading.
    check_hint_only(
        "std_r0_t2_cold",
        snaps["std_r0_t2"].clone(),
        None,
        "未连续观测到校准结果",
    );

    // 3. Standard polarity, 倒向=0 -> 循正 twice -> won!
    super::session(snaps["std_r0_t0"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "校准"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["std_r0_t1"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["std_r0_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "循正");
        assert!(ask2["why"].as_str().unwrap().contains("正向应选「循正」"));
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "循正"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(5);
            d.view["state_brief"]["trial"] = snaps["std_r0_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "循正"
        );
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "循正"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(6);
            d.view["state_brief"]["trial"] = snaps["std_r0_won"].clone();
        }
        assert!(a.command(&json!({"op":"ask_next"})).unwrap()["choice"].is_null());
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 4. Standard polarity, 倒向=1 -> 循反 twice + disabled 循反 refusal (never falls back to 循正!).
    super::session(snaps["std_r1_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["std_r1_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "循反");
        assert!(ask2["why"].as_str().unwrap().contains("反向应选「循反」"));

        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["循正"]);
        let held = a.command(&json!({"op":"ask_next"})).unwrap();
        assert!(
            held["choice"].is_null()
                && held["why"].as_str().unwrap().contains("「循反」当前不可用")
        );

        h.0.borrow_mut().view["state_brief"]["trial"]["legal"] = json!(["循正", "循反"]);
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "循反"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["std_r1_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "循反"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    // 5. Inverted polarity (--compass-inverted: 0=reversed->循反, 1=normal->循正).
    super::session(snaps["inv_r0_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["inv_r0_t2"].clone();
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
            d.view["rev"] = json!(4);
            d.view["state_brief"]["trial"] = snaps["inv_r0_t3"].clone();
        }
        assert_eq!(
            a.command(&json!({"op":"ask_next"})).unwrap()["choice"],
            "循反"
        );
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });

    super::session(snaps["inv_r1_t1"].clone(), |h, a| {
        assert_eq!(
            a.command(&json!({"op":"observe"})).unwrap()["suggestion"]["choice"],
            "离台"
        );
        {
            let mut d = h.0.borrow_mut();
            d.view["rev"] = json!(3);
            d.view["state_brief"]["trial"] = snaps["inv_r1_t2"].clone();
        }
        let ask2 = a.command(&json!({"op":"ask_next"})).unwrap();
        assert_eq!(ask2["choice"], "循正");
        assert!(ask2["why"].as_str().unwrap().contains("正向应选「循正」"));
        assert!(h
            .0
            .borrow()
            .calls
            .iter()
            .all(|(op, _)| !op.starts_with("queue.") && op != "chat.send"));
    });
}
