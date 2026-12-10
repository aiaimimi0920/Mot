use super::super::reaction_tests::{context, fixture, push_context};
use super::*;
use serde_json::{json, Value};
use std::net::TcpListener;

fn noise_records(clue: &str) -> Vec<String> {
    std::iter::once(clue.to_owned())
        .chain((0..40).map(|i| format!("weather observation {i}")))
        .collect()
}

fn bulky_records(clue: &str) -> Vec<String> {
    std::iter::once(clue.to_owned())
        .chain((0..40).map(|i| format!("{}{:04}", "晴".repeat(1022), i)))
        .collect()
}

#[test]
fn memory_recall_repetition_cannot_hide_late_query_terms() {
    for (prefix, clue, query) in [
        ("go ", "amber key opens the northern gate", "amber key"),
        ("看看", "蓝色钥匙藏在北边石像下面", "蓝色钥匙"),
    ] {
        let records = noise_records(clue);
        let repeated = format!("{}{query}", prefix.repeat(150));
        assert_eq!(
            select(records.clone(), Some(&repeated)),
            select(records, Some(query)),
            "repeated terms must not crowd out a distinct query within the character budget"
        );
    }
}

#[test]
fn memory_recall_long_recent_records_leave_room_for_relevant_history() {
    let clue = "蓝色钥匙藏在北边石像下面";
    let records = bulky_records(clue);
    let latest = records.last().unwrap().clone();
    let recalled = select(records, Some("蓝色钥匙"));
    assert!(recalled.contains(&latest), "preserve newest evidence");
    assert!(
        recalled.contains(&clue.to_owned()),
        "recent records must not consume the whole byte budget"
    );
    assert!(recalled.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
    assert!(recalled.len() <= MAX_RECORDS);
}

#[test]
fn memory_recall_compose_handles_repeated_state_and_large_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let clue = "蓝色钥匙藏在北边石像下面";
    for text in bulky_records(clue) {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 2, "", "passive", &text)
            .unwrap();
    }
    // Repeated visible words must not hide the last visible entity.
    let mut state: Vec<_> = (0..4).map(|_| json!("看看".repeat(60))).collect();
    state.push(json!("蓝色钥匙"));
    let mut ctx = context(7, 0);
    ctx["state_brief"] = json!(state);
    let recalled =
        service.compose_epoch_memories(&session, &ns, 2, &ctx, &[], &HashSet::new(), None);
    assert!(recalled.contains(&clue.to_owned()));
    assert!(recalled.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
}

#[test]
fn memory_recall_full_names_keep_four_requested_sightings_under_pressure() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let write = |namespace, epoch, timeline, text: &str| {
        service
            .store
            .append_memory_with_id(
                namespace, "tenant", "player", "slot", epoch, timeline, "passive", text,
            )
            .unwrap();
    };
    let entries = [
        ("黄铜门票", "门票", "藏在黄玻璃罩下"),
        ("地下仓库", "仓库", "走北边铁梯"),
        ("渡口绳索", "绳索", "上面系着方形木坠"),
        ("备用圆盘", "圆盘", "柜台底部有暗格"),
    ];
    let padding = "record ".repeat(160);
    let mut wanted = Vec::new();
    let mut decoys = Vec::new();
    for (i, (full, short, note)) in entries.into_iter().enumerate() {
        let row = |rev, id, name, note| {
            json!({"rev":rev,"seen":{"findings":[{"id":id,"name":name,"note":note,"detail":padding}]}})
                .to_string()
        };
        let direct = row(i * 2 + 1, i * 2 + 1, full, note);
        let unrelated = row(i * 2 + 2, i * 2 + 2, short, "与维修无关的展品");
        write(&ns, 2, "", &direct);
        write(&ns, 2, "", &unrelated);
        wanted.push(direct);
        decoys.push(unrelated);
    }
    // Repetitions in plain-text notices win lexical ranking but do not
    // attest to any of the four requested objects.
    for i in 0..30 {
        write(
            &ns,
            2,
            "",
            &format!(
                "公告 {i}：{} {padding}",
                "黄铜门票、地下仓库、渡口绳索、备用圆盘。".repeat(5)
            ),
        );
    }
    write(&ns, 1, "hidden", "黄铜门票 hidden-branch-evidence");
    let recalled = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &context(50, 0),
        &[],
        &HashSet::new(),
        Some("按顺序回顾黄铜门票、地下仓库、渡口绳索、备用圆盘。"),
    );
    let hits = wanted.iter().filter(|row| recalled.contains(row)).count();
    let false_hits = decoys.iter().filter(|row| recalled.contains(row)).count();
    assert_eq!((hits, false_hits), (4, 0));
    assert!(recalled
        .iter()
        .all(|row| !row.contains("hidden-branch-evidence")));
    assert!(recalled.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
}

#[test]
fn memory_recall_scoped_aliases_do_not_displace_other_requested_objects() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let padding = "record ".repeat(160);
    let named = |rev, id, name, note| {
        json!({"rev":rev,"seen":{"findings":[{"id":id,"name":name,"note":note,"detail":padding}]}})
            .to_string()
    };
    let write = |epoch, timeline, text: &str| {
        service
            .store
            .append_memory_with_id(
                &ns, "tenant", "player", "slot", epoch, timeline, "passive", text,
            )
            .unwrap();
    };
    let wanted = [
        named(1, "hatch_a", "琥珀舱门", "unlock with the brass crank"),
        named(3, "case_b", "蓝布盒", "under the eastern table"),
        named(4, "bell_c", "白铜铃", "in the third drawer"),
        named(5, "dial_d", "潮汐刻度盘", "measure at low tide"),
    ];
    let alias_only = named(2, "hatch_a", "渡讯牌", "inventory reference number");
    write(2, "", &wanted[0]);
    write(2, "", &alias_only);
    for text in &wanted[1..] {
        write(2, "", text);
    }
    let stale = named(1, "dial_d", "潮汐刻度盘", "forbidden-branch-value");
    write(1, "hidden", &stale);
    for i in 0..30 {
        write(
            2,
            "",
            &format!(
                "公告 {i}：{} {padding}",
                "琥珀舱门 渡讯牌 蓝布盒 白铜铃 潮汐刻度盘。".repeat(5)
            ),
        );
    }

    let recalled = service.compose_epoch_memories(
        &session,
        &ns,
        2,
        &context(50, 0),
        &[],
        &HashSet::new(),
        Some("回顾琥珀舱门（也叫渡讯牌）、蓝布盒、白铜铃和潮汐刻度盘。"),
    );
    let hits = wanted
        .iter()
        .filter(|entry| recalled.contains(entry))
        .count();
    assert_eq!(
        (hits, recalled.contains(&alias_only)),
        (4, false),
        "inventory identifier must not take a second scarce slot from a named object"
    );
    assert!(!recalled.contains(&stale));
    assert!(recalled.len() <= MAX_RECORDS);
    assert!(recalled.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
}

#[test]
fn memory_recall_long_distinct_history_keeps_old_authorized_evidence() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let store = &service.store;
    let write = |namespace, epoch, timeline, kind, value: &str| {
        store
            .append_memory_with_id(
                namespace, "tenant", "player", "slot", epoch, timeline, kind, value,
            )
            .unwrap()
            .unwrap()
    };
    // Both same-epoch untagged and explicitly active cross-epoch evidence
    // must survive a genuinely distinct stream, not just repeated snapshots.
    let cases = [
        (2, "", "铜钥匙", "北墙的铜钥匙能打开旧画室"),
        (1, "observatory", "银星罗盘", "银星罗盘指向左侧楼梯"),
        (2, "", "药剂配方", "药剂配方需要月露和红藻"),
        (1, "observatory", "石碑暗号", "石碑暗号是星月交替"),
        (
            2,
            "",
            "emerald cache",
            "emerald cache is beneath the bridge",
        ),
        (
            1,
            "observatory",
            "valve sequence",
            "valve sequence is blue red green",
        ),
        (2, "", "黑曜棋子", "黑曜棋子被放在右侧"),
        (1, "observatory", "雪狐印记", "雪狐印记藏在石门背面"),
    ];
    for (i, (epoch, tag, _, clue)) in cases.iter().enumerate() {
        write(
            &ns,
            *epoch,
            tag,
            "passive",
            &json!({"rev":i+1,"seen":{"items":[{"item_id":i+1,"note":clue}]}}).to_string(),
        );
    }
    // A newer batch larger than the old window, all legitimately different
    // and in the same namespace, but not authorized in this epoch.
    for i in 0..112 {
        write(
            &ns,
            1,
            "private-room",
            "passive",
            &format!("copper clues in private-room hidden-observation-{i}"),
        );
    }
    let tags = vec!["observatory".to_owned()];
    let authorized = store.recall_for_epoch_and_timelines(&ns, 2, &tags, 1);
    assert_eq!(authorized.len(), 1);
    assert!(authorized[0].contains("雪狐印记藏在石门背面"));
    assert!(store
        .recall_for_epoch_and_timelines(&ns, 2, &tags, 0)
        .is_empty());
    // More than 96 *authorized* distractors must not push the target facts
    // outside of the local ranking stage.
    for i in 0..128 {
        write(
            &ns,
            2,
            "",
            "passive",
            &json!({"rev":121+i,"seen":{"weather":[{"phenomenon_id":i+1,"temperature":i}]}})
                .to_string(),
        );
    }
    write("other-player", 2, "", "passive", "铜钥匙 other-player-fact");
    let id = write(&ns, 2, "", "outcome", "铜钥匙 current-goal-outcome");
    let excluded = HashSet::from([id]);
    let latest = write(&ns, 2, "", "passive", "latest authorized observation");
    assert!(latest > id);

    let mut ctx = context(250, 0);
    ctx["allowed_timeline_tags"] = json!(["observatory"]);
    let kept = store.recall_recent(&ns, 512);
    let candidates = store.recall_excluding_outcomes(&ns, 2, &tags, 512, Some(&excluded));
    let forbidden = |text: &String| {
        text.contains("hidden-observation")
            || text.contains("other-player-fact")
            || text.contains("current-goal-outcome")
    };
    assert!(!candidates.iter().any(forbidden));
    let mut hits = [0; 3];
    for (_, _, query, clue) in cases {
        let output =
            service.compose_epoch_memories(&session, &ns, 2, &ctx, &[], &excluded, Some(query));
        for (i, stage) in [&kept, &candidates, &output].into_iter().enumerate() {
            hits[i] += usize::from(stage.iter().any(|text| text.contains(clue)));
        }
        assert!(output.len() <= MAX_RECORDS);
        assert!(output.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
        assert!(output
            .iter()
            .any(|text| text == "latest authorized observation"));
        assert!(!output.iter().any(forbidden));
    }
    assert_eq!(hits, [8, 8, 8], "retained / authorized candidates / prompt");
}

#[test]
fn memory_recall_recovers_batch_discoveries_beyond_the_session_window() {
    let labels = [
        "赤铜罗盘",
        "幽蓝灯油",
        "辉石钥匙",
        "雪狐印章",
        "crimson draught",
        "ivory astrolabe",
        "opal whistle",
        "maple talisman",
        "cerulean blade",
        "granite sundial",
    ];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let state = |rev, items: &[Value]| {
        json!({"epoch":1, "rev":rev, "allowed_timeline_tags":["archive"],
            "state_brief":{"satchel":{"items":items}}})
    };
    let items: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let note = if i < 6 {
                String::new()
            } else {
                "旧库房登记。".repeat(9)
            };
            json!({"item_id":i+1, "label":label, "amount":i+11, "note":note})
        })
        .collect();
    for (rev, batch) in [
        (1, &[][..]),
        (2, &items[..6]), // More than four keyed changes.
        (3, &[][..]),
        (4, &items[6..]), // Fewer changes, but together oversize.
    ] {
        push_context(&service, &format!("burst:{rev}"), state(rev, batch));
    }
    for rev in 5..=136 {
        let frame = json!({"epoch":1, "rev":rev, "allowed_timeline_tags":["archive"],
            "state_brief":{"readings":[{"reading_id":rev, "label":"weather report"}]}});
        push_context(&service, &format!("burst:{rev}"), frame);
    }
    assert!(session
        .lock()
        .unwrap()
        .epoch_observations
        .iter()
        .all(|record| record["seen"]["satchel"].is_null()));
    let mut current = state(1, &[]);
    current["epoch"] = json!(2);
    push_context(&service, "burst:revisit", current.clone());
    let tags = vec!["archive".to_owned()];
    let stored = service
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &tags, MEMORY_HISTORY_LIMIT);
    let mut hits = [0; 2];
    let cases: &[(&str, &[usize])] = &[
        ("以前赤铜罗盘有多少个？", &[0]),
        ("找一下当时的幽蓝灯油", &[1]),
        ("辉石钥匙存了几把", &[2]),
        ("记录里的雪狐印章存量", &[3]),
        ("How much crimson draught was found?", &[4]),
        ("Do we have the ivory astrolabe?", &[5]),
        ("How many opal whistles were found?", &[6]),
        ("How many maple talismans did we pick up?", &[7]),
        ("Was there a cerulean blade in the old cache?", &[8]),
        ("What quantity of granite sundials was seen?", &[9]),
        ("幽蓝灯油有多少；what about the cerulean blade?", &[1, 8]),
        ("opal whistle, granite sundial: quantities please", &[6, 9]),
    ];
    let has_fact = |records: &[String], i: usize| {
        records.iter().any(|text| {
            let row: Value = serde_json::from_str(text).unwrap();
            row["seen"]["satchel"]["items"]
                .as_array()
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item["item_id"] == i + 1
                            && item["label"] == labels[i]
                            && item["amount"] == i + 11
                    })
                })
        })
    };
    for &(query, targets) in cases {
        let prompt = service.compose_epoch_memories(
            &session,
            &ns,
            2,
            &current,
            &[],
            &HashSet::new(),
            Some(query),
        );
        for &i in targets {
            hits[0] += usize::from(has_fact(&stored, i));
            hits[1] += usize::from(has_fact(&prompt, i));
        }
    }
    current["allowed_timeline_tags"] = json!(["different-room"]);
    assert!(service
        .compose_epoch_memories(
            &session,
            &ns,
            2,
            &current,
            &[],
            &HashSet::new(),
            Some("雪狐印章；opal whistle"),
        )
        .is_empty());
    eprintln!(
        "BURST_MEMORY_TOTAL stored={}/14 prompt={}/14",
        hits[0], hits[1]
    );
    assert_eq!(hits, [14, 14]);
}

#[test]
fn memory_recall_expanded_history_combines_vector_indices_and_old_graph_hits() {
    let old =
        r#"{"rev":1,"timeline":"fort","seen":{"gate":{"door_id":9,"note":"carved keystone"}}}"#;
    let seeded =
        r#"{"rev":2,"timeline":"fort","seen":{"gate":{"door_id":9,"note":"ivory causeway"}}}"#;
    let mut records = vec![old.to_owned(), seeded.to_owned()];
    records.extend((0..180).map(|i| format!("forecast sample {i}")));
    let vector_index = records.len() / 2;
    let vector_hit = records[vector_index].clone();
    let recalled = select_with_rankers(
        records,
        "ivory causeway",
        "",
        |window| {
            assert_eq!(window.len(), 182);
            assert_eq!(window[vector_index], vector_hit);
            vec![vector_index]
        },
        |full, ranking| {
            assert_eq!(full.len(), 182);
            assert!(ranking.contains(&0), "old graph neighbor");
            assert!(ranking.contains(&1), "old lexical seed");
            assert!(ranking.contains(&vector_index));
        },
    );
    for wanted in [old, seeded, &vector_hit] {
        assert!(recalled.iter().any(|text| text == wanted), "{wanted}");
    }
}

#[test]
fn memory_recall_distinct_terms_keep_hard_bounds_and_document_frequencies() {
    let query = (0..300)
        .map(|n| format!("t{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    let terms = query_terms(&query);
    assert_eq!(terms.len(), 128);
    assert!(terms.contains("t127"));
    assert!(!terms.contains("t128"));
    assert!(!query_terms(&format!("{}hidden", " ".repeat(2048))).contains("hidden"));
    assert_eq!(tokens("key key key", 100, 100), ["key", "key", "key"]);
}

#[test]
fn memory_recall_unused_rank_budget_returns_to_recent_records() {
    let records = bulky_records("an old unrelated observation");
    let expected = records[records.len() - 4..].to_vec();
    for query in [None, Some("no_match"), Some("晴")] {
        assert_eq!(select(records.clone(), query), expected);
    }
    // A relevant record already in the recent set must not consume two slots.
    let mut recent_match = records.clone();
    *recent_match.last_mut().unwrap() = format!("key {}", "x".repeat(3066));
    assert_eq!(
        select(recent_match.clone(), Some("key")),
        recent_match[recent_match.len() - 4..]
    );
}

#[test]
fn memory_recall_large_latest_fact_and_oversize_candidates_are_not_truncated() {
    let clue = "amber key".to_owned();
    let newest = "n".repeat(9000);
    let records = vec![clue.clone(), "too big".repeat(MAX_BYTES), newest.clone()];
    assert_eq!(select(records, Some("amber")), vec![clue, newest]);
}
