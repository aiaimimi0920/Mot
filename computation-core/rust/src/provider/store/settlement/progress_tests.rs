use super::*;

fn usage(n: u64) -> UsageMetrics {
    UsageMetrics {
        billable_calls: n,
        prompt_tokens: n * 210,
        completion_tokens: n * 40,
        total_tokens: n * 250,
        model: "not in a receipt".into(),
        ..Default::default()
    }
}

fn checkpoint(store: &ProviderStore, generation: u64, n: u64) -> Result<(), String> {
    store.checkpoint_actions("user", "psess-a", "slot", generation, &usage(n))
}

fn pending(store: &ProviderStore) -> Vec<Charge> {
    store.pending(store.billing.as_ref().unwrap()).unwrap()
}

fn script(store: &ProviderStore, sql: &str) {
    store.conn.lock().unwrap().execute_batch(sql).unwrap();
}

#[test]
fn only_boot_of_the_original_owner_promotes_one_cumulative_snapshot_at_original_rates() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    enable(&mut store, "user");
    store.billing.as_mut().unwrap().base = 9;
    checkpoint(&store, 4, 1).unwrap();
    checkpoint(&store, 4, 2).unwrap();
    assert!(checkpoint(&store, 4, 1).is_err());
    assert!(pending(&store).is_empty());
    enable(&mut store, "other");
    assert!(pending(&store).is_empty());
    enable(&mut store, "user");
    let receipts = pending(&store);
    assert_eq!(receipts.len(), 1);
    let rec = &receipts[0];
    assert_eq!(rec.activity_seq, RECOVERY + 4);
    assert_eq!(
        (rec.billable_calls, rec.total_tokens, rec.base),
        (2, 500, 9)
    );
    assert!(!serde_json::to_string(rec)
        .unwrap()
        .contains("not in a receipt"));
    enable(&mut store, "user");
    assert_eq!(pending(&store), receipts);
    store
        .acknowledge(store.billing.as_ref().unwrap(), &receipts)
        .unwrap();
    enable(&mut store, "user");
    assert!(pending(&store).is_empty());
}

#[test]
fn finalizing_an_overtaken_goal_does_not_consume_the_new_generation() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    enable(&mut store, "user");
    checkpoint(&store, 1, 1).unwrap();
    checkpoint(&store, 3, 2).unwrap();
    store
        .stage_charge("user", "psess-a", "slot", 1, 1, "superseded", &usage(2))
        .unwrap();
    assert_eq!(pending(&store).len(), 1);
    enable(&mut store, "user");
    let receipts = pending(&store);
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].activity_seq, 1);
    assert_eq!(receipts[1].activity_seq, RECOVERY + 3);
}

#[test]
fn a_failed_replace_or_publication_leaves_the_exact_previous_progress() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    enable(&mut store, "user");
    checkpoint(&store, 1, 1).unwrap();
    script(
        &store,
        "CREATE TRIGGER no_replace BEFORE INSERT ON desktop_actions_v1
                    BEGIN SELECT RAISE(ABORT,'full'); END;
                    CREATE TRIGGER no_publish BEFORE INSERT ON desktop_usage_v1
                    BEGIN SELECT RAISE(ABORT,'full'); END;",
    );
    assert!(checkpoint(&store, 1, 2).is_err());
    assert!(enqueue(&store, 1).is_err());
    assert!(pending(&store).is_empty());
    script(
        &store,
        "DROP TRIGGER no_publish; DROP TRIGGER no_replace;
                    CREATE TRIGGER no_delete BEFORE DELETE ON desktop_actions_v1
                    BEGIN SELECT RAISE(IGNORE); END;",
    );
    assert!(enqueue(&store, 1).is_err());
    assert!(progress::recover(
        store.conn.get_mut().unwrap(),
        store.billing.as_ref().unwrap()
    )
    .is_err());
    assert!(pending(&store).is_empty());
    script(&store, "DROP TRIGGER no_delete;");
    enable(&mut store, "user");
    let receipts = pending(&store);
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].activity_seq, RECOVERY + 1);
    assert_eq!(receipts[0].total_tokens, 250);
}

#[test]
fn checkpoints_cannot_hide_behind_an_unused_cancellation_or_collide_with_live_ids() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    enable(&mut store, "user");
    for (gen, n) in [(0, 1), (1, 0), (RECOVERY, 1)] {
        assert!(checkpoint(&store, gen, n).is_err());
    }
    assert!(enqueue(&store, RECOVERY).is_err());
    checkpoint(&store, 1, 1).unwrap();
    assert!(store
        .stage_charge("user", "psess-a", "slot", 1, 1, "superseded", &usage(0))
        .is_err());
    assert!(store
        .stage_charge("user", "psess-a", "slot", 1, 1, "failed", &usage(0))
        .is_err());
    assert!(pending(&store).is_empty());
    for generation in (2..=66).rev() {
        checkpoint(&store, generation, 1).unwrap();
    }
    enable(&mut store, "user");
    for start in [1, 65] {
        let page = pending(&store);
        assert_eq!(page.len(), if start == 1 { 64 } else { 2 });
        for (i, item) in page.iter().enumerate() {
            assert_eq!(item.activity_seq, RECOVERY + start + i as u64);
        }
        store
            .acknowledge(store.billing.as_ref().unwrap(), &page)
            .unwrap();
    }
}
