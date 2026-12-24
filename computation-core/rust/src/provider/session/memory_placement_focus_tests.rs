use super::*;
use crate::provider::session::{
    memory_recall::goal_ranks, MemoryRanking, MemoryRemote, MemorySearchConfig,
};

#[test]
fn memory_placements_weak_cues_preserve_every_identity_and_its_endpoints() {
    let (current, rows) = board(192);
    let focus = |q| focused_placements(&rows, q, &current, 1);
    let all = [&rows[..2], &rows[189..]].concat();
    for q in [
        "松树在哪？",
        "还有没有印象，那张松松是几号？",
        "松松在什么位置；河流呢？",
        "河流在哪；松松呢？",
        "另一张一棵松的藏哪儿？",
        "河流江水图案是几号？",
    ] {
        assert_eq!(focus(q).unwrap(), all, "{q}");
    }
    for q in [
        "另一张一团火的藏哪儿？",
        "松在哪？",
        "松松在哪；云朵呢？",
        "松树和河流与云朵在哪？",
        "松树在哪；河流呢？打开它",
        "第二次松树在哪？",
        "河流几次图案在哪？",
        "松树出现过几次？",
    ] {
        assert_eq!(focus(q), None, "{q}");
    }
    let mut changed = rows;
    changed[42] = changed[42].replace("pine", "oak");
    assert!(focused_placements(&changed, "松松在哪？", &current, 1).is_none());
}

#[test]
fn memory_placements_literal_pair_keeps_chronology_without_the_unrequested_anchor() {
    let (current, mut rows) = board(192);
    for row in &mut rows[..191] {
        *row = row.replace("pine", "oak").replace("松树", "橡树");
    }
    for q in ["橡树在哪；河流呢？", "河流与橡树分别在哪？"] {
        assert_eq!(
            focused_placements(&rows, q, &current, 1).unwrap(),
            [&rows[..2], &rows[189..191]].concat(),
            "{q}"
        );
    }
}

#[test]
fn memory_placements_never_truncate_ambiguous_evidence_to_fit_the_fast_path() {
    let (mut current, _) = board(40);
    for id in [4, 5] {
        current["state_brief"]["map"]["tiles"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tile_number":id,"row":1,"col":id,"state":"hidden"}));
    }
    let focus = |ids: &[usize], padding: usize| {
        let extra = format!(
            r#""row":1,"state":"revealed","padding":"{}""#,
            "x".repeat(padding)
        );
        let rows: Vec<_> = (1..=40)
            .map(|rev| {
                let id = if rev == 40 { 3 } else { ids[rev % ids.len()] };
                tile(rev, id).replace("\"row\":1", &extra)
            })
            .collect();
        focused_placements(&rows, "松树在哪？", &current, 1)
    };
    let ids = &[1, 2, 4];
    assert_eq!(focus(ids, 1).unwrap().len(), 7);
    assert!(focus(&[1, 2, 4, 5], 1).is_none());
    assert!(focus(ids, 1650).is_none());
}

#[test]
fn memory_placements_use_exact_names_or_one_public_anchor_and_keep_original_endpoints() {
    let (current, rows) = board(12);
    let focus = |q| focused_placements(&rows, q, &current, 1);
    for q in [
        "另一张在哪？",
        "另一张松树是几号？",
        "哪张跟亮着的这张相同？",
        "和这张一样的在哪？",
        "Where is the other one?",
        "Where is the other pine tile?",
    ] {
        assert_eq!(
            focus(q).unwrap(),
            [rows[0].clone(), rows[10].clone()],
            "{q}"
        );
    }
    assert_eq!(
        focus("河流在哪？").unwrap(),
        [rows[1].clone(), rows[9].clone()]
    );
    assert_eq!(
        focus("找出旧松树和河流的两个位置").unwrap(),
        [&rows[..2], &rows[9..11]].concat()
    );
    for q in [
        "松树在哪？",
        "另一张河流在哪？",
        "Where is the other river tile?",
        "找出松树与河流的两个位置",
        "找出河流和river的两个位置",
        "那张云朵是几号？",
        "松树出现了几次？",
        "第二次河流在哪？",
        "和这张一样的在哪？再打开它",
        "Where was the other pine tile?",
    ] {
        assert_eq!(focus(q), None, "{q}");
    }
}

#[test]
fn memory_placements_refuse_stale_ambiguous_or_non_public_references() {
    let (current, rows) = board(12);
    let q = "另一张在哪？";
    assert!(focused_placements(&rows, q, &current, 2).is_none());
    assert!(focused_placements(&rows[..11], q, &current, 1).is_none());
    for (path, v) in [
        ("/rev", json!(11)),
        ("/state_brief/map/currently_open_tile", json!(null)),
        (
            "/state_brief/map/currently_open_tile/symbol",
            json!("river"),
        ),
        ("/state_brief/map/currently_open_tile/tile_number", json!(1)),
        ("/state_brief/map/tiles/2/state", json!("hidden")),
        ("/state_brief/map/tiles/0/state", json!("revealed")),
        ("/state_brief/map/tiles/0/col", json!(2)),
        ("/state_brief/map/tiles/0/col", json!(4)),
        ("/state_brief/map/tiles/1/tile_number", json!(1)),
    ] {
        let mut changed = current.clone();
        *changed.pointer_mut(path).unwrap() = v;
        assert!(
            focused_placements(&rows, q, &changed, 1).is_none(),
            "{path}"
        );
    }
    let mut changed = current.clone();
    changed["state_brief"]["map"]["tiles"][0]["symbol"] = json!("pine");
    assert!(focused_placements(&rows, q, &changed, 1).is_none());
    let mut private = current.clone();
    private["state"] = private["state_brief"].take();
    assert!(focused_placements(&rows, q, &private, 1).is_none());
    let ambiguous: Vec<_> = rows
        .iter()
        .map(|row| row.replace("river", "pine"))
        .collect();
    assert!(focused_placements(&ambiguous, q, &current, 1).is_none());
    let tagged: Vec<_> = rows
        .iter()
        .map(|row| row.replace("\"seen\":", "\"timeline\":\"lab\",\"seen\":"))
        .collect();
    assert!(focused_placements(&tagged, q, &current, 1).is_none());
    let (current, mut long) = board(192);
    long[48] = long[48].replace("pine", "oak");
    assert!(focused_placements(&long, q, &current, 1).is_none());
}

#[test]
fn memory_placements_recheck_hot_state_on_continuation_and_keep_dialogue_and_receipts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (service, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    let (current, rows) = board(12);
    for row in &rows {
        service
            .store
            .append_memory_with_id(&ns, "tenant", "player", "slot", 1, "", "passive", row)
            .unwrap()
            .unwrap();
    }
    let dialogue = {
        let mut s = session.lock().unwrap();
        s.memory_epoch = 1;
        s.last_known_epoch = 1;
        s.last_known_rev = 12;
        s.epoch_observations = rows
            .iter()
            .map(|v| serde_json::from_str(v).unwrap())
            .collect();
        let (generation, reset) = (s.goal_generation, s.dialogue_reset);
        s.commit_dialogue(generation, 1, reset, "之前", "completed", "河流", None);
        s.recall_dialogue(1).unwrap()
    };
    let compose = || {
        service.compose_epoch_memories_ranked(
            &session,
            &ns,
            1,
            &current,
            &[json!({"method_id":"inspect"})],
            &Default::default(),
            Some("另一张在哪？"),
            MemoryRanking::Continue(&Default::default()),
        )
    };
    let result = compose();
    assert_eq!(result.len(), 4);
    assert_eq!(result[..3], [rows[0].clone(), rows[10].clone(), dialogue]);
    assert!(result[3].contains("inspect"));
    let remote = MemoryRemote::new(
        MemorySearchConfig::default()
            .with_local_embedding(&listener.local_addr().unwrap().to_string(), "fixture")
            .unwrap(),
    );
    let attempt = remote.start(&ns, &|| true).unwrap();
    let mut ranks = goal_ranks::GoalRanks {
        vector: goal_ranks::capture(&rows, &[1]),
        reranked: goal_ranks::capture(&rows, &[2]),
        ..Default::default()
    };
    let first = service.compose_epoch_memories_ranked(
        &session,
        &ns,
        1,
        &current,
        &[json!({"method_id":"inspect"})],
        &Default::default(),
        Some("另一张在哪？"),
        MemoryRanking::Remote(&attempt, Some(&mut ranks)),
    );
    assert_eq!(first, result);
    assert!(ranks.vector.is_empty() && ranks.reranked.is_empty());
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    session.lock().unwrap().last_known_rev = 13;
    assert!(compose().contains(&rows[1]));
    let pending = rows[4].replace("pine", "oak");
    {
        let mut s = session.lock().unwrap();
        s.last_known_rev = 12;
        s.epoch_observations
            .push_back(serde_json::from_str(&pending).unwrap());
    }
    let result = compose();
    assert!(result.contains(&pending) && result.contains(&rows[1]));
}
