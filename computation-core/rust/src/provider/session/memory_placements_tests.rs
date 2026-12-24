use super::super::super::reaction_tests::{context, fixture};
use super::*;
use serde_json::json;
use std::net::TcpListener;

#[path = "memory_placement_focus_tests.rs"]
mod focus_tests;
#[path = "memory_placement_order_tests.rs"]
mod order_tests;

fn focused_placements(
    rows: &[String],
    query: &str,
    current: &serde_json::Value,
    epoch: u64,
) -> Option<Vec<String>> {
    super::focused_placements(rows, query, current, epoch).map(|focus| focus.rows)
}

fn tile(rev: usize, id: usize) -> String {
    let (symbol, name) = if id == 2 {
        ("river", "河流")
    } else {
        ("pine", "松树")
    };
    json!({"rev":rev,"seen":{"map":{
        "tiles":[{"tile_number":id,"row":1,"col":id,"symbol":symbol,"name_zh":name}],
        "highlight":{"tile_number":id,"symbol":symbol}
    }}})
    .to_string()
}

fn rows() -> Vec<String> {
    (1..=12).map(|rev| tile(rev, 1 + (rev - 1) % 3)).collect()
}

fn board(revisions: usize) -> (serde_json::Value, Vec<String>) {
    let history = (1..=revisions)
        .map(|rev| {
            let id = if rev == revisions {
                3
            } else {
                1 + (rev - 1) % 2
            };
            tile(rev, id).replace("\"row\":1", "\"row\":1,\"state\":\"revealed\"")
        })
        .collect();
    let current = json!({"epoch":1,"rev":revisions,"state_brief":{"map":{
        "tiles":[
            {"tile_number":1,"row":1,"col":1,"state":"hidden"},
            {"tile_number":2,"row":1,"col":2,"state":"hidden"},
            {"tile_number":3,"row":1,"col":3,"state":"revealed","symbol":"pine","name_zh":"松树"}
        ],
        "currently_open_tile":{"tile_number":3,"row":1,"col":3,"symbol":"pine","name_zh":"松树"}
    }}});
    (current, history)
}

#[test]
#[ignore = "manual release benchmark including storage, hot window and prompt assembly"]
fn perf_memory_placement_composition_192() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let (current, history) = board(192);
    for row in &history {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "", "passive", row)
            .unwrap()
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 1;
        s.last_known_epoch = 1;
        s.last_known_rev = 192;
        s.epoch_observations = history[172..]
            .iter()
            .map(|v| serde_json::from_str(v).unwrap())
            .collect();
    }
    let compose = |q| {
        service.compose_epoch_memories(
            &session,
            &ns,
            1,
            &current,
            &[],
            &Default::default(),
            Some(q),
        )
    };
    for (name, q) in [
        ("memory-placement-192", "Where is the other pine tile?"),
        ("memory-ambiguous-192", "松树在哪？"),
    ] {
        let result = compose(q);
        assert!(result.contains(&history[190]));
        eprintln!("{name} records={}", result.len());
        crate::provider::perf::measure(name, 80, || {
            std::hint::black_box(compose(q));
        });
    }
}

#[test]
fn memory_placements_preserve_both_same_name_objects_and_all_original_endpoints() {
    let history = rows();
    for query in [
        "松树在哪？",
        "Where is the other pine tile?",
        "What position was the river at?",
        "找出松树和河流的两个位置",
    ] {
        let mut prompt = history.clone();
        compact_placements(&mut prompt, query);
        assert_eq!(prompt, [&history[..3], &history[9..]].concat(), "{query}");
    }
    for query in [
        "",
        "云朵在哪？",
        "松树出现了几次？",
        "第二次松树在哪？",
        "移动松树，河流在哪？",
        "松树在哪？再翻开它",
        "找出松树和云朵的两个位置",
        "Where was pine before the river?",
    ] {
        let mut prompt = history.clone();
        compact_placements(&mut prompt, query);
        assert_eq!(prompt, history, "{query}");
    }
}

#[test]
fn memory_placements_reject_conflicts_even_after_many_repeats() {
    let original = rows();
    let last = original.last().unwrap();
    for change in [
        last.replace("\"rev\":12", "\"rev\":11"),
        last.replace("\"rev\":12", "\"rev\":1"),
        last.replace("\"rev\":12", "\"rev\":012"),
        last.replace("\"seen\":", "\"timeline\":\"next\",\"seen\":"),
        last.replace("\"col\":3", "\"col\":4"),
        last.replace("pine", "oak"),
        last.replace("tiles", "objects"),
        tile(12, 4).replace("\"col\":4", "\"col\":1"),
        tile(12, 4).replacen("\"tile_number\":4", "\"tile_number\":1", 1),
        tile(12, 4).replace("\"highlight\":", "\"events\":[],\"highlight\":"),
        "dialogue or unstructured context".into(),
    ] {
        let mut mixed = original.clone();
        *mixed.last_mut().unwrap() = change;
        let mut prompt = mixed.clone();
        compact_placements(&mut prompt, "松树在哪？");
        assert_eq!(prompt, mixed);
    }
}

#[test]
fn memory_placements_merge_hot_before_compacting_without_mutating_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let history = rows();
    for row in &history[..9] {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "", "passive", row)
            .unwrap()
            .unwrap();
    }
    {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 1;
        s.epoch_observations = history[6..]
            .iter()
            .map(|v| serde_json::from_str(v).unwrap())
            .collect();
    }
    let compose = |epoch, query| {
        service.compose_epoch_memories(
            &session,
            &ns,
            epoch,
            &context(7, 0),
            &[],
            &Default::default(),
            Some(query),
        )
    };
    assert_eq!(
        compose(1, "河流在哪？"),
        [&history[..3], &history[9..]].concat()
    );
    assert_eq!(compose(1, "河流出现了几次？"), history);
    let dialogue = {
        let mut s = session.lock().unwrap();
        let (generation, reset) = (s.goal_generation, s.dialogue_reset);
        s.commit_dialogue(
            generation,
            1,
            reset,
            "上个问题",
            "completed",
            "上个回答",
            None,
        );
        s.recall_dialogue(1).unwrap()
    };
    let mut followup = compose(1, "松树在哪？");
    assert_eq!(followup.pop(), Some(dialogue));
    assert_eq!(followup, [&history[..3], &history[9..]].concat());
    assert!(compose(2, "河流在哪？").is_empty());
    assert_eq!(session.lock().unwrap().epoch_observations.len(), 6);
    assert_eq!(
        service
            .store
            .recall_for_epoch_and_timelines(&ns, 1, &[], 384),
        history[..9]
    );
}
