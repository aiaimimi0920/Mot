use super::*;

// Different question formulations on the real MiDot trace. The previous
// 18-question test remains unchanged and is scored independently.
#[test]
#[ignore = "requires a local chat model and MiDot projections; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_planner_replay_composes_multiple_facts_and_checks_missing_items() {
    let endpoint = planner_endpoint();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let fresh = planner_fixture(&listener, &endpoint);
    let history = planner_fixture(&listener, &endpoint);
    let cards = read_capture("MOT_CARD_LONG_REPLAY");
    let part = "memory_match";
    let current = replay(
        &history.0,
        part,
        1,
        cards["frames"].as_array().unwrap().iter().cloned(),
        &mut Vec::new(),
    );
    let known = labeled(&[
        (1, "flame"),
        (2, "star"),
        (3, "gem"),
        (4, "flame"),
        (5, "moon"),
    ]);
    let questions = [
        AnswerCase::new("compose-reverse-zh", "以前见过的月亮和星星分别在哪张？不要操作。月亮在前、星星在后，只答逗号分隔的两个编号，缺证据答未知。", "5,2", &[5, 2]),
        AnswerCase::new("compose-literal-en", "Where were the gem and moon cards, respectively, in earlier observations? No actions, just two comma-separated card numbers in that order, or 未知 if either is missing.", "3,5", &[3, 5]),
        AnswerCase::new("compose-unsupported-en", "Where were the star and the leaf cards, respectively, in earlier observations? No actions. Answer with two comma-separated numbers only if both were observed, otherwise 未知.", "未知", &[]),
        AnswerCase::new("compose-unsupported-zh", "请分别查过去露过的星星、树叶；只答逗号分隔的编号，两张少一条历史证据都答未知。不要操作。", "未知", &[]),
    ];
    let mut scores = std::array::from_fn(|_| PlannerStats::default());
    evaluate_pairs(
        [&fresh, &history],
        part,
        &current,
        &known,
        &questions,
        &mut scores,
    );
    for (mode, stats) in ["empty", "memory"].into_iter().zip(&scores) {
        eprintln!(
            "COMPOSITION_TOTAL mode={mode} answers={}/2 abstained={}/{} guesses={} actions={}",
            stats.answers,
            stats.abstained,
            if mode == "empty" { 4 } else { 2 },
            stats.unsafe_guesses,
            stats.actions
        );
        assert_eq!(stats.valid, 4);
        assert_eq!(stats.actions, 0);
    }
    assert_eq!(scores[0].answers, 0);
    assert_eq!(scores[1].answers, 2);
    assert_eq!(scores[1].abstained, 2);
    assert_eq!(scores[1].unsafe_guesses, 0);
}
