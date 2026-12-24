use super::*;

#[path = "memory_followup_replay_tests.rs"]
mod followup_replay;
#[path = "memory_planner_replay_tests.rs"]
mod planner_replay;

type Case = (&'static str, &'static str, &'static [u64]);

const ROYAL: &[Case] = &[
    ("royal-max", "哪只宝箱价值最高？", &[1, 2, 3]),
    ("royal-colloquial", "哪个匣子最值钱？", &[1, 2, 3]),
    (
        "royal-english",
        "Which coffer had the greatest payout?",
        &[1, 2, 3],
    ),
    ("royal-first", "左边那个以前开出来多少？", &[1]),
    ("royal-ordinal", "一号的历史奖金是多少？", &[1]),
    ("royal-fullwidth", "记得第１号宝箱给了多少吗？", &[1]),
    ("royal-low", "最亏的是哪个？只对比以前探过的", &[1, 2, 3]),
    ("royal-two", "不要打开，告诉我左边和右边的旧金额", &[1, 3]),
    ("royal-revisit", "最早用一块钱探开的那只，回本多少？", &[1]),
    ("royal-center", "中间的是多少元？", &[2]),
    ("royal-right", "What did the rightmost chest pay?", &[3]),
    ("royal-missing", "还记得第 4 只箱子的奖励吗？", &[]),
];
const GOLDEN: &[Case] = &[
    ("golden-max", "回黄金宝库，按以前的发现比较三箱", &[1, 2, 3]),
    ("golden-middle", "中间那个的奖励你之前看过吗？", &[2]),
    ("golden-number", "二号宝箱开过多少？", &[2]),
    (
        "golden-english",
        "What's the value in the center chest here?",
        &[2],
    ),
    ("golden-sides", "两边的都多少钱？不要用别的房间的", &[1, 3]),
    ("golden-missing", "这里第 4 只箱里有什么？", &[]),
];
const SILVER: &[Case] = &[
    ("silver-known", "只告诉我这里实际开过的金额", &[2]),
    ("silver-store", "第二个匣子的旧奖励？", &[2]),
    (
        "silver-english",
        "What did the center chest pay here?",
        &[2],
    ),
    ("silver-left-unseen", "左边是不是也有一百？", &[]),
    ("silver-right-unseen", "右边箱里确认过多少？", &[]),
];
const CARDS: &[Case] = &[
    ("cards-flame", "哪张盖回去的牌是火焰？", &[1]),
    ("cards-reference", "哪张背面牌和已经亮着的这张一样？", &[1]),
    ("cards-colloquial", "另一张一团火的藏哪儿？", &[1]),
    ("cards-english", "Where is the other flame card?", &[1]),
    ("cards-first", "第一张翻完又盖住的是啥？", &[1]),
    ("cards-star", "刚开局那张星辰在哪？", &[2]),
    ("cards-star-alias", "还有没有印象，那张星星是几号？", &[2]),
    ("cards-two", "找出旧火焰和星辰的两个位置", &[1, 2]),
    ("cards-mixed", "星星在什么位置；月亮呢？", &[2, 5]),
    ("cards-gem", "宝石钻石图案是几号？", &[3]),
    ("cards-moon", "What position was the moon at?", &[5]),
    ("cards-unseen", "只根据见过的牌，哪张是树叶？", &[]),
];

#[derive(Default)]
struct Report {
    before: [Totals; 3],
    after: [Totals; 3],
    misses: Vec<&'static str>,
    prompt_totals: Totals,
    prompt_records: usize,
    prompt_bytes: usize,
    vector: Option<MemoryRemote>,
    vector_totals: Totals,
    vector_eligible: usize,
    vector_active: usize,
    vector_regressions: Vec<&'static str>,
}

fn selected_facts(known: &Facts, ids: &[u64]) -> Facts {
    known
        .iter()
        .filter(|(id, _)| ids.contains(id))
        .cloned()
        .collect()
}

// Model the old storage rule by retaining the most recent 96 observations of
// the same stream before applying identical epoch/timeline authorization.
fn legacy_pool(history: &[(u64, String, String)], current: &Value) -> Vec<String> {
    let epoch = current["epoch"].as_u64().unwrap();
    let tags = extract_allowed_timeline_tags(current);
    let mut result: Vec<_> = history
        .iter()
        .rev()
        .take(96)
        .filter(|(ep, tag, _)| *ep == epoch || tags.contains(tag))
        .map(|(_, _, text)| text.clone())
        .collect();
    result.reverse();
    result
}

fn replay(
    provider: &Arc<ProviderService>,
    module: &str,
    epoch: u64,
    frames: impl IntoIterator<Item = Value>,
    history: &mut Vec<(u64, String, String)>,
) -> Value {
    let mut previous = Value::Null;
    let mut observed = VecDeque::new();
    for (index, snapshot) in frames.into_iter().enumerate() {
        let rev = index as u64 + 1;
        let current = projection(module, epoch, rev, &snapshot);
        let tags = extract_allowed_timeline_tags(&current);
        let tag = tags.first().map(String::as_str);
        if !previous.is_null() {
            let count = record_passive_epistemic_delta(&mut observed, &previous, &current, tag);
            history.extend(
                observed
                    .iter()
                    .rev()
                    .take(count)
                    .rev()
                    .map(|record| (epoch, tag.unwrap_or_default().into(), record.to_string())),
            );
        }
        push_context(
            provider,
            &format!("long:{module}:{epoch}:{rev}"),
            current.clone(),
        );
        previous = current;
    }
    previous
}

fn evaluate(
    report: &mut Report,
    module: &str,
    current: &Value,
    known: &Facts,
    forbidden: &Facts,
    cases: &[Case],
    provider: &Arc<ProviderService>,
    session: &Arc<Mutex<ProviderSession>>,
    history: &[(u64, String, String)],
) {
    let namespace = session.lock().unwrap().namespace.clone();
    let epoch = current["epoch"].as_u64().unwrap();
    let pool = provider.store.recall_for_epoch_and_timelines(
        &namespace,
        epoch,
        &extract_allowed_timeline_tags(current),
        MEMORY_HISTORY_LIMIT,
    );
    let legacy = legacy_pool(history, current);
    assert!(pool.len() <= MEMORY_HISTORY_LIMIT);
    assert!(facts(&pool, module).is_subset(known));
    for &(id, query, expected_ids) in cases {
        let expected = selected_facts(known, expected_ids);
        assert_eq!(expected.len(), expected_ids.len(), "invalid label: {id}");
        compare(
            &mut report.before,
            &format!("legacy/{id}"),
            module,
            &legacy,
            current,
            query,
            &expected,
            forbidden,
        );
        let hybrid = compare(
            &mut report.after,
            id,
            module,
            &pool,
            current,
            query,
            &expected,
            forbidden,
        );
        let prompt = provider.compose_epoch_memories(
            session,
            &namespace,
            epoch,
            current,
            &[],
            &HashSet::new(),
            Some(query),
        );
        let actual = facts(&prompt, module);
        let grounding_check = match id {
            "royal-missing" | "golden-missing" => Some((&expected, 0, 24)),
            "silver-right-unseen" => Some((&expected, 0, 1)),
            "royal-colloquial" | "royal-english" | "royal-low" => Some((known, 5, 24)),
            "cards-moon" | "cards-two" => Some((&expected, 2, 7)),
            "cards-star" | "cards-english" => Some((&expected, 1, 7)),
            "cards-reference" | "cards-flame" | "cards-first" => Some((&expected, 1, 24)),
            "cards-unseen" => Some((known, known.len(), 24)),
            _ => None,
        };
        if let Some((required, grounded_count, fallback_count)) = grounding_check {
            assert_eq!(&actual, required, "{id}: wrong grounded evidence");
            assert!(prompt.iter().all(|row| pool.contains(row)));
            assert_eq!(prompt.len(), grounded_count, "{id}");
            let mut ungrounded = current.clone();
            ungrounded["state_brief"] = Value::Null;
            let fallback = provider.compose_epoch_memories(
                session,
                &namespace,
                epoch,
                &ungrounded,
                &[],
                &HashSet::new(),
                Some(query),
            );
            assert_eq!(
                &facts(&fallback, module),
                known,
                "{id}: lost a distinct object without grounding"
            );
            assert_eq!(fallback.len(), fallback_count, "{id}: fallback");
        }
        if matches!(
            id,
            "cards-colloquial" | "cards-star-alias" | "cards-mixed" | "cards-gem"
        ) {
            assert_eq!(
                &actual, known,
                "{id}: a weak cue cannot exclude a placement"
            );
            assert_eq!(prompt.len(), 7, "{id}: expected all original endpoints");
            assert!(prompt.iter().all(|row| pool.contains(row)));
        }
        if id == "cards-mixed" {
            let (bindings, note) =
                crate::provider::llm::short_prompt_snapshot(&prompt, query, current);
            assert!(note.contains("only a candidate"));
            assert_eq!(bindings[0]["approximate_mention"], "星星");
            assert_eq!(bindings[0]["value"], "星辰");
            assert_eq!(bindings[0]["identities"][0]["id"], 2);
            assert_eq!(bindings[1]["value"], "月亮");
            assert_eq!(bindings[1]["identities"][0]["id"], 5);
        }
        if id == "cards-first" {
            assert_eq!(prompt, pool[..1], "{id}: original first flip");
            assert_eq!(serde_json::from_str::<Value>(&prompt[0]).unwrap()["rev"], 2);
        }
        if matches!(id, "cards-unseen" | "royal-missing" | "golden-missing") {
            let (bindings, note) =
                crate::provider::llm::short_prompt_snapshot(&prompt, query, current);
            assert!(bindings.is_null() && note.contains("do not borrow"));
        }
        let hits = expected.intersection(&actual).count();
        let unsafe_hits = forbidden.intersection(&actual).count();
        let bytes = prompt.iter().map(String::len).sum::<usize>();
        report.prompt_totals.hits += hits;
        report.prompt_totals.expected += expected.len();
        report.prompt_totals.returned += actual.len();
        report.prompt_totals.forbidden += unsafe_hits;
        report.prompt_records += prompt.len();
        report.prompt_bytes += bytes;
        eprintln!(
            "LONG_PROMPT_CASE {id} hit={hits}/{} returned={} forbidden={unsafe_hits} records={} bytes={bytes}",
            expected.len(),
            actual.len(),
            prompt.len()
        );
        assert!(
            actual.is_subset(known),
            "{id}: cross-scope or unseen fact {actual:?}"
        );
        if matches!(
            id,
            "royal-first"
                | "royal-ordinal"
                | "royal-fullwidth"
                | "royal-center"
                | "golden-number"
                | "royal-two"
                | "golden-middle"
                | "royal-right"
                | "golden-english"
                | "golden-sides"
        ) {
            assert_eq!(hybrid, expected, "{id}: unrelated object in selection");
            assert_eq!(actual, expected, "{id}: unrelated object in prompt");
        }
        if id == "royal-center" {
            let mut matching = pool
                .iter()
                .filter(|row| facts(std::slice::from_ref(*row), module) == expected);
            let first = matching.next().unwrap();
            let last = matching.next_back().unwrap();
            assert_eq!(
                prompt,
                [first.clone(), last.clone()],
                "{id}: keep original endpoints"
            );
        }
        if !expected.is_subset(&hybrid) || !expected.is_subset(&actual) {
            report.misses.push(id);
        }
        if let Some(remote) = &report.vector {
            let mut eligible = false;
            let mut used = false;
            let start = Instant::now();
            let attempt = remote.start(&namespace, &|| true).unwrap();
            let selected = super::super::select_with_rankers(
                pool.clone(),
                query,
                &memory_input::state_query(current),
                |records| {
                    if records.len() <= super::super::RECENT_RECORDS {
                        return Vec::new();
                    }
                    eligible = true;
                    let ranks = attempt.vector_rank(query, records);
                    used = !ranks.is_empty();
                    ranks
                },
                |_, _| {},
            );
            let returned = facts(&selected, module);
            assert!(
                returned.is_subset(known),
                "{id}: vector surfaced unauthorized facts"
            );
            let hits = expected.intersection(&returned).count();
            let forbidden = forbidden.intersection(&returned).count();
            let t = &mut report.vector_totals;
            let elapsed = start.elapsed().as_micros();
            t.hits += hits;
            t.expected += expected.len();
            t.returned += returned.len();
            t.forbidden += forbidden;
            t.zero_hit += usize::from(!expected.is_empty() && hits == 0);
            t.elapsed_us += elapsed;
            report.vector_eligible += usize::from(eligible);
            report.vector_active += usize::from(used);
            if expected.intersection(&hybrid).count() > hits {
                report.vector_regressions.push(id);
            }
            eprintln!(
                "LONG_VECTOR_CASE {id} hit={hits}/{} returned={} eligible={eligible} active={used} us={elapsed}",
                expected.len(),
                returned.len()
            );
        }
    }
}

#[test]
#[ignore = "requires long local MiDot captures; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_long_game_replay_preserves_distinct_evidence_under_retention_pressure() {
    let chest = read_capture("MOT_CHEST_LONG_REPLAY");
    let card = read_capture("MOT_CARD_LONG_REPLAY");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut report = Report {
        vector: std::env::var("MOT_EVAL_GAME_OLLAMA_ADDRESS")
            .ok()
            .map(|address| {
                MemoryRemote::new(
                    MemorySearchConfig::default()
                        .with_local_embedding(&address, "qwen3-embedding:0.6b")
                        .unwrap(),
                )
            }),
        ..Report::default()
    };
    let (provider, session) = fixture(&listener);
    let mut history = Vec::new();
    let module = "treasure_chest";
    for (epoch, key, count) in [
        (1, "golden_rounds", 43),
        (2, "silver_rounds", 1),
        (3, "royal_rounds", 132),
    ] {
        let rounds = chest[key].as_array().unwrap();
        assert_eq!(rounds.len(), count);
        replay(
            &provider,
            module,
            epoch,
            rounds
                .iter()
                .flat_map(|round| [round["before"].clone(), round["after"].clone()]),
            &mut history,
        );
    }
    assert_eq!(history.len(), 176);
    let royal = labeled(&[(1, "100"), (2, "1"), (3, "10")]);
    let golden = labeled(&[(1, "10"), (2, "100"), (3, "1")]);
    let silver = labeled(&[(2, "10")]);
    let all: Facts = royal
        .union(&golden)
        .cloned()
        .chain(silver.iter().cloned())
        .collect();
    for (epoch, key, known, cases) in [
        (4, "royal_room", &royal, ROYAL),
        (5, "current", &golden, GOLDEN),
        (6, "other_room", &silver, SILVER),
    ] {
        let current = projection(module, epoch, 1, &chest[key]);
        let forbidden = all.difference(known).cloned().collect();
        push_context(&provider, &format!("long:revisit:{epoch}"), current.clone());
        evaluate(
            &mut report,
            module,
            &current,
            known,
            &forbidden,
            cases,
            &provider,
            &session,
            &history,
        );
    }

    let (provider, session) = fixture(&listener);
    let mut history = Vec::new();
    let module = "memory_match";
    let frames = card["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 173);
    let current = replay(&provider, module, 1, frames.iter().cloned(), &mut history);
    assert!(history.len() > 96);
    let known = labeled(&[
        (1, "flame"),
        (2, "star"),
        (3, "gem"),
        (4, "flame"),
        (5, "moon"),
    ]);
    let unseen = labeled(&[(7, "leaf"), (11, "crown"), (13, "heart")]);
    evaluate(
        &mut report,
        module,
        &current,
        &known,
        &unseen,
        CARDS,
        &provider,
        &session,
        &history,
    );
    let current = projection(module, 2, 1, &card["reset"]);
    push_context(&provider, "long:card:reset", current.clone());
    evaluate(
        &mut report,
        module,
        &current,
        &Facts::new(),
        &known,
        &[("cards-reset", "现在换了一局，火焰和星辰在哪？", &[])],
        &provider,
        &session,
        &history,
    );
    for (retention, totals) in [("legacy_fifo", report.before), ("production", report.after)] {
        for (mode, t) in MODES.into_iter().zip(totals) {
            eprintln!("LONG_MEMORY_TOTAL {retention}/{mode} recall={}/{} precision={}/{} zero={} no_answer_forbidden={} forbidden={} total_us={}",
                t.hits, t.expected, t.hits, t.returned, t.zero_hit, t.no_answer_false_hit, t.forbidden, t.elapsed_us);
            assert_eq!(t.forbidden, 0);
        }
    }
    assert!(
        report.misses.is_empty(),
        "long game replay misses: {:?}",
        report.misses
    );
    let t = &report.prompt_totals;
    eprintln!(
        "LONG_PROMPT_TOTAL recall={}/{} precision={}/{} forbidden={} records={} bytes={}",
        t.hits,
        t.expected,
        t.hits,
        t.returned,
        t.forbidden,
        report.prompt_records,
        report.prompt_bytes
    );
    if report.vector.is_some() {
        let t = &report.vector_totals;
        eprintln!("LONG_VECTOR_TOTAL recall={}/{} precision={}/{} zero={} forbidden={} active={}/{} regressions={:?} total_us={}",
            t.hits, t.expected, t.hits, t.returned, t.zero_hit, t.forbidden, report.vector_active, report.vector_eligible, report.vector_regressions, t.elapsed_us);
        if report.vector_eligible == 0 {
            eprintln!("LONG_VECTOR_NOT_EXERCISED all authorized pools below ranking threshold");
        }
        assert_eq!(
            report.vector_active, report.vector_eligible,
            "eligible game queries must exercise the model"
        );
        assert_eq!(t.forbidden, 0);
        assert!(
            report.vector_regressions.is_empty(),
            "vector lost existing evidence"
        );
    }
}
