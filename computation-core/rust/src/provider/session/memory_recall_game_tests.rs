use super::super::reaction_tests::{fixture, push_context};
use super::super::*;
use std::{collections::BTreeSet, net::TcpListener};

fn rewards(memories: &[String]) -> BTreeSet<(u64, u64)> {
    memories
        .iter()
        .flat_map(|text| {
            let record: Value = serde_json::from_str(text).unwrap();
            record["seen"]["chests"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|chest| {
                    (
                        chest["chest_number"].as_u64().unwrap(),
                        chest["reward_yuan"].as_u64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn projected(epoch: u64, rev: u64, state: &Value) -> Value {
    let room = state["stage_id"].as_str().unwrap();
    json!({
        "epoch": epoch, "rev": rev, "state_brief": state,
        "allowed_timeline_tags": [format!("world:{room}")],
    })
}

#[test]
#[ignore = "requires fresh local MiDot snapshots; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_recall_game_replay_preserves_distinct_discoveries() {
    let path =
        std::env::var_os("MOT_CHEST_MEMORY_REPLAY").expect("MOT_CHEST_MEMORY_REPLAY not set");
    let capture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let downlink = provider.relay.subscribe_downlink("hub");
    let ns = session.lock().unwrap().namespace.clone();
    for (key, epoch, expected_count) in [("golden_rounds", 1, 43), ("silver_rounds", 2, 1)] {
        let rounds = capture[key].as_array().unwrap();
        assert_eq!(rounds.len(), expected_count);
        for (index, round) in rounds.iter().enumerate() {
            for (phase, state) in ["before", "after"].into_iter().enumerate() {
                let rev = (index * 2 + phase + 1) as u64;
                let ctx = projected(epoch, rev, &round[state]);
                // Use quiet pushes: exercise real passive persistence without any planner call.
                push_context(&provider, &format!("replay:{epoch}:{rev}"), ctx);
            }
        }
    }

    let current = projected(3, 1, &capture["current"]);
    push_context(&provider, "replay:golden-reset", current.clone());
    let tags = extract_allowed_timeline_tags(&current);
    let baseline = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 3, &tags, 24);
    let all = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 3, &tags, 96);
    assert_eq!(all.len(), 43);
    assert_eq!(rewards(&all), BTreeSet::from([(1, 10), (2, 100), (3, 1)]));
    let actual = provider.compose_epoch_memories(
        &session,
        &ns,
        3,
        &current,
        &[],
        &HashSet::new(),
        Some("开价值最高的宝箱"),
    );
    let baseline_rewards = rewards(&baseline);
    let actual_rewards = rewards(&actual);
    eprintln!("CHEST_MEMORY_REPLAY recency={baseline_rewards:?} production={actual_rewards:?}");
    assert_eq!(baseline_rewards, BTreeSet::from([(1, 10), (3, 1)]));
    assert_eq!(actual_rewards, rewards(&all));
    assert!(actual.len() <= 24);
    assert!(actual.iter().map(String::len).sum::<usize>() <= 12 * 1024);
    assert_eq!(actual.last(), all.last());

    let other = projected(4, 1, &capture["other_room"]);
    push_context(&provider, "replay:silver-reset", other.clone());
    let other_memories = provider.compose_epoch_memories(
        &session,
        &ns,
        4,
        &other,
        &[],
        &HashSet::new(),
        Some("开价值最高的宝箱"),
    );
    assert_eq!(other_memories.len(), 1);
    assert_eq!(rewards(&other_memories), BTreeSet::from([(2, 10)]));
    assert_eq!(session.lock().unwrap().cumulative_usage.billable_calls, 0);
    assert!(downlink.try_recv().is_err());
}
