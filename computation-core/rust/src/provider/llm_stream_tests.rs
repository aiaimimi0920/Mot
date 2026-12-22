use super::*;

fn replay(payload: &str, ends: &[usize]) -> (Vec<Value>, Vec<String>, usize) {
    let mut live = LiveStepStream::default();
    let mut steps = Vec::new();
    let mut replies = Vec::new();
    let mut closures = 0;
    for &end in ends {
        live.emit_progress(
            &payload[..end],
            32,
            |value| Ok(expand_step_element(value)),
            |event| match event {
                StreamPlanEvent::Steps(batch) => steps.extend(batch),
                StreamPlanEvent::StepsClosed(batch) => {
                    closures += 1;
                    steps.extend(batch);
                }
                _ => panic!("unexpected stream event"),
            },
            |text| replies.push(text.to_owned()),
        );
    }
    (steps, replies, closures)
}

#[test]
fn stream_fields_ignore_nested_decoys_and_survive_every_split() {
    let head =
        " \n<think>{\"reply_text\":\"假\",\"steps\":[]}</think>\n<think>二</think> ```JSON\n";
    let meta = r#""meta":[{"reply_text":"错","steps":[]},"steps","reply_text","a\\\"b"]"#;
    let steps = r##""st\u0065ps" : [ ["#01","player",{"text":"中\\\"文]"}] ]"##;
    let reply = r#""repl\u0079_text" : "  先\"看\"\n再走😀  ""#;
    for (a, b) in [(steps, reply), (reply, steps)] {
        let raw = format!("{head}{{{meta}, {a}, {b}}}\n```");
        let expected = (
            vec![json!({"method_id":"#01","actor":"player","args":{"text":"中\\\"文]"}})],
            vec!["先\"看\"\n再走😀".to_owned()],
            1,
        );
        let ends: Vec<_> = raw
            .char_indices()
            .map(|(i, _)| i)
            .chain([raw.len()])
            .collect();
        assert_eq!(replay(&raw, &ends), expected);
        for &split in &ends {
            assert_eq!(
                replay(&raw, &[split, split, raw.len()]),
                expected,
                "split {split}"
            );
        }
    }
}

#[test]
fn stream_fields_never_emit_partial_or_extra_replies() {
    for raw in [
        r#"<think>{"reply_text":"not public"}"#,
        r#"{"steps":[],"reply_text":"  "}"#,
        r#"{"reply_text":null,"reply_text":"ignored"}"#,
        r#"{"reply_text":"truncated\""#,
        r#"{"reply_text":"invalid\q"}"#,
        r#"{"text":"\q","reply_text":"after invalid string"}"#,
        "{\"text\":\"bad\nline\",\"reply_text\":\"after control\"}",
        r#"{"meta":"\uD800","reply_text":"after unpaired surrogate"}"#,
        r#"{"reply_text":" ","reply_text":"duplicate"}"#,
        r#"{"history":{"reply_text":"nested"}}{"reply_text":"trailing"}"#,
    ] {
        let ends: Vec<_> = raw
            .char_indices()
            .map(|(i, _)| i)
            .chain([raw.len()])
            .collect();
        assert!(replay(raw, &ends).1.is_empty(), "{raw}");
    }
}

#[test]
fn unfinished_thinking_cannot_be_recovered_as_a_final_plan() {
    let idea = r##"{"steps":[["#01","player",{}]],"reply_text":"private draft"}"##;
    for prefix in ["<think>", " <think>one</think>\n<think>draft: "] {
        let raw = format!("{prefix}{idea}");
        assert_eq!(replay(&raw, &[raw.len()]), (vec![], vec![], 0));
        let result = parse_plan_decision(
            &raw,
            &[json!({"method_id":"#01","params_schema":{"type":"object"}})],
            &json!({"permitted_methods":{"#01":["player"]}}),
            &json!({"active_methods":[{"method_id":"#01","actor":"player","readiness":"ready"}]}),
            1,
            None,
            UsageMetrics::default(),
        );
        assert!(matches!(result, Err(e) if e == "ai_plan_not_json: unclosed <think> block"));
    }
}

#[test]
fn early_and_final_replies_share_a_unicode_character_budget() {
    let expected = format!("{}😀", "界".repeat(399));
    let raw = json!({"steps":[],"reply_text":format!("  {expected}不能多发  ")}).to_string();
    let (_, early, _) = replay(&raw, &[raw.len(), raw.len()]);
    let final_plan = parse_plan_decision(
        &raw,
        &[],
        &Value::Null,
        &Value::Null,
        1,
        None,
        UsageMetrics::default(),
    )
    .unwrap();
    assert_eq!(final_plan.reply_text.as_deref(), Some(expected.as_str()));
    assert_eq!(early, [expected]);
    // The generic snapshot API has no planner-specific text budget.
    assert_eq!(
        try_extract_completed_json_string_field(&raw, "reply_text")
            .unwrap()
            .chars()
            .count(),
        404
    );
}

#[test]
fn reply_is_available_at_its_last_quote_even_when_steps_still_follow() {
    let mut live = LiveStepStream::default();
    let partial = r#"{"reply_text":"你好\uD83D\uDE00"#;
    let mut replies = Vec::new();
    for buf in ["  \n\t", partial, &format!("{partial}\"")] {
        live.emit_progress(
            buf,
            4,
            |_| unreachable!(),
            |_| unreachable!(),
            |s| replies.push(s.to_owned()),
        );
        assert_eq!(replies.len(), usize::from(buf.ends_with('"')));
    }
    assert_eq!(replies, ["你好😀"]);
    assert_eq!(
        try_extract_completed_json_string_field(
            r#"{"nested":{"field":"no"},"field":" yes "}"#,
            "field"
        )
        .as_deref(),
        Some("yes")
    );
}

#[test]
fn held_turns_never_publish_an_early_reply_and_no_budget_skips_expansion() {
    let raw = r##"{"steps":[["#01","player",{}]],"reply_text":"must wait"}"##;
    for cap in [0, 4] {
        let mut live = LiveStepStream::new(true);
        let mut closures = 0;
        for _ in 0..2 {
            live.emit_progress(raw, cap, |v| {
                assert_ne!(cap, 0);
                Ok(expand_step_element(v))
            }, |event| {
                assert!(matches!(event, StreamPlanEvent::StepsClosed(batch) if batch.len() == usize::from(cap != 0)));
                closures += 1;
            }, |_| panic!("reply must wait for final validation"));
        }
        assert!(!live.early_fired);
        assert_eq!(closures, 1);
    }
}

#[test]
fn reaching_the_cap_skips_later_expansions_but_not_a_later_reply() {
    let first = r##"{"steps":[["#01","player",{},3],["#02","player",{}]]"##;
    let mut live = LiveStepStream::default();
    let mut replies = Vec::new();
    let mut count = 0;
    for buf in [first, &format!(r#"{first},"reply_text":"ready"}}"#)] {
        live.emit_progress(
            buf,
            2,
            |value| {
                count += 1;
                Ok(expand_step_element(value))
            },
            |event| {
                assert!(matches!(event, StreamPlanEvent::StepsClosed(batch) if batch.len() == 2))
            },
            |text| replies.push(text.to_string()),
        );
    }
    assert_eq!(count, 1);
    assert_eq!(replies, ["ready"]);
}

#[test]
fn null_reply_keeps_scanning_for_actions_but_bad_strings_stop_both_fields() {
    let steps = r##""steps":[["#01","player",{}]]"##;
    for (meta, expected) in [(r#""reply_text":null"#, 1), (r#""text":"\x""#, 0)] {
        let raw = format!("{{{meta},{steps}}}");
        let (batch, replies, closures) = replay(&raw, &(0..=raw.len()).collect::<Vec<_>>());
        assert!(replies.is_empty());
        assert_eq!(batch.len(), expected);
        assert_eq!(closures, expected);
    }
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_stream_progress() {
    let step = r##"["#01","player",{"label":"north","count":2}]"##;
    let actions = vec![step; 16].join(",");
    for (name, raw, iterations) in [
        (
            "short",
            format!(r#"{{"steps":[{step}],"reply_text":"ready"}}"#),
            2000,
        ),
        (
            "steps-first",
            format!(r#"{{"steps":[{actions}],"reply_text":"ready"}}"#),
            100,
        ),
        (
            "steps-last",
            format!(
                r#"{{"plan_summary":"{}","reply_text":"ready","steps":[{step}]}}"#,
                "check path; ".repeat(256)
            ),
            80,
        ),
    ] {
        let ends: Vec<_> = (8..raw.len()).step_by(8).chain([raw.len()]).collect();
        let (steps, replies, closed) = replay(&raw, &ends);
        assert_eq!(steps.len(), if name == "steps-first" { 16 } else { 1 });
        assert_eq!(replies, ["ready"]);
        assert_eq!(closed, 1);
        crate::provider::perf::measure(name, iterations, || {
            std::hint::black_box(replay(&raw, &ends));
        });
    }
}
