use super::super::reaction_tests::{fixture, push_context};
use super::super::*;
use super::{memory_rank, select_hybrid, MAX_BYTES, MAX_RECORDS};
use std::{collections::BTreeSet, net::TcpListener, time::Instant};

type Facts = BTreeSet<(u64, String)>;

#[path = "memory_long_replay_tests.rs"]
mod long_replay;

#[path = "memory_deduction_replay_tests.rs"]
mod deduction_replay;
#[path = "memory_expedition_replay_tests.rs"]
mod expedition_replay;
#[path = "memory_extraction_replay_tests.rs"]
mod extraction_replay;

fn read_capture(env: &str) -> Value {
    let path = std::env::var_os(env).unwrap_or_else(|| panic!("{env} not set"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn projection(module: &str, epoch: u64, rev: u64, state: &Value) -> Value {
    // G2AOriginSDK StateView.collect nests each public snapshot under its module.
    let mut context = json!({"epoch":epoch, "rev":rev, "state_brief":{(module): state}});
    if module == "treasure_chest" {
        context["allowed_timeline_tags"] =
            json!([format!("world:{}", state["stage_id"].as_str().unwrap())]);
    }
    context
}

fn facts(memories: &[String], module: &str) -> Facts {
    let (array, number, value) = match module {
        "treasure_chest" => ("chests", "chest_number", "reward_yuan"),
        "memory_match" => ("cards", "card_number", "symbol"),
        _ => unreachable!(),
    };
    let mut found = Facts::new();
    for record in memories {
        let record: Value = serde_json::from_str(record).unwrap();
        if let Some(items) = record["seen"][module][array].as_array() {
            for item in items {
                if let (Some(id), Some(fact)) = (item[number].as_u64(), item.get(value)) {
                    found.insert((
                        id,
                        fact.as_str()
                            .map_or_else(|| fact.to_string(), str::to_owned),
                    ));
                }
            }
        }
    }
    found
}

fn labeled(items: &[(u64, &str)]) -> Facts {
    items.iter().map(|&(id, v)| (id, v.to_owned())).collect()
}

// Evaluation-only ablations: share the production item/byte limits. BM25 is
// original-query lexical order with recency to fill empty slots.
fn take_budget(pool: &[String], order: impl IntoIterator<Item = usize>) -> Vec<String> {
    let mut picked = HashSet::new();
    let mut bytes = 0;
    let mut out = Vec::new();
    for index in order {
        if out.len() == MAX_RECORDS {
            break;
        }
        if bytes + pool[index].len() <= MAX_BYTES && picked.insert(index) {
            bytes += pool[index].len();
            out.push(pool[index].clone());
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Totals {
    hits: usize,
    expected: usize,
    returned: usize,
    zero_hit: usize,
    no_answer_false_hit: usize,
    forbidden: usize,
    elapsed_us: u128,
}

const MODES: [&str; 3] = ["recency", "bm25", "local_hybrid"];

#[allow(clippy::too_many_arguments)]
fn compare(
    totals: &mut [Totals; 3],
    case: &str,
    module: &str,
    pool: &[String],
    current: &Value,
    query: &str,
    expected: &Facts,
    forbidden: &Facts,
) -> Facts {
    let mut hybrid = Facts::new();
    let recent = || (0..pool.len()).rev();
    for (mode, total) in totals.iter_mut().enumerate() {
        let start = Instant::now();
        let chosen = match mode {
            0 => take_budget(pool, recent()),
            1 => {
                let (ranking, _) =
                    memory_rank::lexical(pool, &[memory_rank::query_terms(query)], 0);
                take_budget(pool, ranking.into_iter().flatten().chain(recent()))
            }
            2 => select_hybrid(
                pool.to_vec(),
                query,
                &memory_input::state_query(current),
                None,
            ),
            _ => unreachable!(),
        };
        let elapsed = start.elapsed().as_micros();
        assert!(chosen.len() <= MAX_RECORDS);
        assert!(chosen.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
        assert!(chosen.iter().all(|record| pool.contains(record)));
        let returned = facts(&chosen, module);
        let hits = expected.intersection(&returned).count();
        let unsafe_hits = forbidden.intersection(&returned).count();
        let no_answer_false_hit = expected.is_empty() && unsafe_hits != 0;
        total.hits += hits;
        total.expected += expected.len();
        total.returned += returned.len();
        total.zero_hit += usize::from(!expected.is_empty() && hits == 0);
        total.no_answer_false_hit += usize::from(no_answer_false_hit);
        total.forbidden += unsafe_hits;
        total.elapsed_us += elapsed;
        eprintln!("MEMORY_CASE {case} mode={} hit={hits}/{} returned={} forbidden={unsafe_hits} us={elapsed} facts={returned:?}",
            MODES[mode], expected.len(), returned.len());
        if mode == 2 {
            hybrid = returned;
        }
    }
    hybrid
}

#[test]
#[ignore = "requires fresh local MiDot snapshots; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_recall_game_quality_comparison() {
    let chest = read_capture("MOT_CHEST_MEMORY_REPLAY");
    let card = read_capture("MOT_CARD_MEMORY_REPLAY");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut totals = [Totals::default(); 3];
    let mut misses = Vec::new();

    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    const CHEST: &str = "treasure_chest";
    for (room, epoch) in [("golden_rounds", 1), ("silver_rounds", 2)] {
        for (index, round) in chest[room].as_array().unwrap().iter().enumerate() {
            for (phase, key) in ["before", "after"].into_iter().enumerate() {
                let rev = (index * 2 + phase + 1) as u64;
                push_context(
                    &provider,
                    &format!("quality:chest:{epoch}:{rev}"),
                    projection(CHEST, epoch, rev, &round[key]),
                );
            }
        }
    }
    for (case, snapshot, query, expected, forbidden) in [
        (
            "chest-max",
            "current",
            "开价值最高的宝箱",
            &[(1, "10"), (2, "100"), (3, "1")][..],
            &[(2, "10")][..],
        ),
        (
            "chest-paraphrase",
            "current",
            "哪个匣子最值钱？",
            &[(1, "10"), (2, "100"), (3, "1")],
            &[(2, "10")],
        ),
        (
            "chest-two-intents",
            "current",
            "先别开，比较三只宝箱过去的奖金额度",
            &[(1, "10"), (2, "100"), (3, "1")],
            &[(2, "10")],
        ),
        (
            "chest-room-switch",
            "other_room",
            "这个房间中间那只开出过多少钱？",
            &[(2, "10")],
            &[(2, "100")],
        ),
        (
            "chest-unseen",
            "other_room",
            "右边的宝箱开出过多少钱？",
            &[],
            &[(3, "1")],
        ),
    ] {
        let epoch = if snapshot == "current" { 3 } else { 4 };
        let current = projection(CHEST, epoch, 1, &chest[snapshot]);
        let pool = provider.store.recall_for_epoch_and_timelines(
            &ns,
            epoch,
            &extract_allowed_timeline_tags(&current),
            96,
        );
        let expected = labeled(expected);
        let forbidden = labeled(forbidden);
        let hybrid = compare(
            &mut totals,
            case,
            CHEST,
            &pool,
            &current,
            query,
            &expected,
            &forbidden,
        );
        let actual = facts(
            &provider.compose_epoch_memories(
                &session,
                &ns,
                epoch,
                &current,
                &[],
                &HashSet::new(),
                Some(query),
            ),
            CHEST,
        );
        if !expected.is_subset(&hybrid)
            || !forbidden.is_disjoint(&hybrid)
            || !expected.is_subset(&actual)
            || !forbidden.is_disjoint(&actual)
        {
            misses.push(case);
        }
    }

    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    const CARD: &str = "memory_match";
    let frames = card["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 65);
    let mut current = Value::Null;
    for (index, state) in frames.iter().enumerate() {
        current = projection(CARD, 1, index as u64 + 1, state);
        push_context(&provider, &format!("quality:card:{index}"), current.clone());
    }
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 1, &[], 96);
    for (case, query, expected) in [
        (
            "card-explicit",
            "以前哪张盖回去的牌是火焰？",
            &[(1, "flame")][..],
        ),
        (
            "card-english",
            "Where is the other flame card?",
            &[(1, "flame")][..],
        ),
        (
            "card-reference",
            "找出和现在翻开的这张相同的牌",
            &[(1, "flame")][..],
        ),
        (
            "card-multi-turn",
            "先别翻；还记得火焰和星星分别在哪里吗？",
            &[(1, "flame"), (2, "star")],
        ),
    ] {
        let expected = labeled(expected);
        let hybrid = compare(
            &mut totals,
            case,
            CARD,
            &pool,
            &current,
            query,
            &expected,
            &Facts::new(),
        );
        let prompt_memories = provider.compose_epoch_memories(
            &session,
            &ns,
            1,
            &current,
            &[],
            &HashSet::new(),
            Some(query),
        );
        let actual = facts(&prompt_memories, CARD);
        eprintln!("MEMORY_PROMPT {case} facts={actual:?}");
        if !expected.is_subset(&hybrid) || !expected.is_subset(&actual) {
            misses.push(case);
        }
    }
    let current = projection(CARD, 2, 1, &card["reset"]);
    push_context(&provider, "quality:card:reset", current.clone());
    let reset_pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], 96);
    let stale = labeled(&[
        (1, "flame"),
        (2, "star"),
        (3, "gem"),
        (4, "flame"),
        (5, "moon"),
    ]);
    let query = "重置后还记得火焰牌的位置吗？";
    compare(
        &mut totals,
        "card-after-reset",
        CARD,
        &reset_pool,
        &current,
        query,
        &Facts::new(),
        &stale,
    );
    let prompt = provider.compose_epoch_memories(
        &session,
        &ns,
        2,
        &current,
        &[],
        &HashSet::new(),
        Some(query),
    );
    assert!(reset_pool.is_empty());
    assert!(facts(&prompt, CARD).is_empty());
    for (mode, t) in totals.iter().enumerate() {
        eprintln!("MEMORY_TOTAL mode={} recall={}/{} fact_precision={}/{} zero_hit={} no_answer_forbidden={} forbidden={} total_us={}",
            MODES[mode], t.hits, t.expected, t.hits, t.returned, t.zero_hit, t.no_answer_false_hit, t.forbidden, t.elapsed_us);
        assert_eq!(t.forbidden, 0);
    }
    assert!(misses.is_empty(), "missed labeled replay cases: {misses:?}");
}

#[test]
fn memory_recall_untagged_observations_persist_only_in_the_current_epoch() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let current = |epoch, rev, cards| json!({"epoch":epoch, "rev":rev, "state_brief":{"memory_match":{"cards":cards}}});
    let hidden = json!([{"card_number":1}]);
    let revealed = json!([{"card_number":1, "symbol":"flame"}]);
    push_context(&provider, "hide", current(1, 1, hidden.clone()));
    push_context(&provider, "observe", current(1, 2, revealed));
    push_context(&provider, "reconceal", current(1, 3, hidden.clone()));
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 1, &[], 96);
    assert_eq!(facts(&pool, "memory_match"), labeled(&[(1, "flame")]));
    let reset = current(2, 1, hidden);
    push_context(&provider, "reset", reset.clone());
    assert!(provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], 96)
        .is_empty());
    let prompt = provider.compose_epoch_memories(
        &session,
        &ns,
        2,
        &reset,
        &[],
        &HashSet::new(),
        Some("以前火焰在哪？"),
    );
    assert!(facts(&prompt, "memory_match").is_empty());
}

#[test]
fn memory_recall_distinct_backfill_uses_spare_slots_without_inventing_facts() {
    let entry =
        |rev, id, label| json!({"rev":rev,"seen":{"items":[{"id":id,"label":label}]}}).to_string();
    let old = entry(1, 1, "星辰");
    let mut pool = vec![old.clone()];
    pool.extend((2..42).map(|rev| entry(rev, 2, "火焰")));
    for query in ["火焰和星星在哪里", "找出不同图案"] {
        let selected = select_hybrid(pool.clone(), query, "", None);
        assert!(selected.contains(&old));
        assert_eq!(selected.last(), pool.last());
        assert_eq!(selected.len(), MAX_RECORDS);
        assert!(selected.iter().all(|text| pool.contains(text)));
    }
}
