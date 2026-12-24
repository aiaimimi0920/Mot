use super::*;

#[test]
fn cached_statements_preserve_usage_and_recall_contracts() {
    let store = ProviderStore::open(":memory:").unwrap();
    let last = MEMORY_HISTORY_LIMIT + 3;
    for i in 0..=last {
        let (epoch, tag) = if i == last - 1 {
            (2, "shared")
        } else {
            (1, "")
        };
        store
            .append_memory_for_epoch_and_timeline(
                "ns",
                "tenant",
                "user",
                "slot",
                epoch,
                tag,
                "seen",
                &format!("entry-{i}"),
            )
            .unwrap();
    }
    let recent = store.recall_recent("ns", last + 1);
    assert_eq!(recent.len(), MEMORY_HISTORY_LIMIT);
    assert_eq!(recent.first().unwrap(), "entry-4");
    assert_eq!(
        store.recall_for_epoch("ns", 1, 2),
        [format!("entry-{}", last - 2), format!("entry-{last}")]
    );
    assert_eq!(
        store.recall_for_epoch_and_timelines("ns", 1, &["shared".into()], 2),
        [
            format!(r#"{{"text":"entry-{}","timeline":"shared"}}"#, last - 1),
            format!("entry-{last}")
        ],
    );
    assert!(store.recall_recent("other", 2).is_empty());

    let usage = UsageMetrics {
        billable_calls: 1,
        prompt_tokens: 60,
        completion_tokens: 40,
        total_tokens: 100,
        ..Default::default()
    };
    store.record_usage("tenant", &usage);
    store.record_usage("other", &usage);
    store.record_usage("tenant", &usage);
    store.record_usage("tenant", &UsageMetrics::default());
    assert_eq!(store.tenant_usage_totals("tenant"), (2, 120, 80, 200));
    let conn = store.conn.lock().unwrap();
    for (pragma, expected) in [
        ("temp_store", 2),
        ("busy_timeout", 5000),
        ("synchronous", 1),
    ] {
        let actual: i64 = conn.pragma_query_value(None, pragma, |r| r.get(0)).unwrap();
        assert_eq!(actual, expected, "{pragma}");
    }
}

#[test]
fn tagged_epoch_zero_memories_require_the_allowed_timeline() {
    let store = ProviderStore::open(":memory:").unwrap();
    store
        .append_memory("ns", "tenant", "user", "slot", "seen", "legacy")
        .unwrap();
    store
        .append_memory_for_epoch_and_timeline(
            "ns",
            "tenant",
            "user",
            "slot",
            0,
            "side-route",
            "passive",
            "hidden clue",
        )
        .unwrap();
    assert_eq!(store.recall_for_epoch("ns", 0, 8), ["legacy"]);
    assert_eq!(store.recall_for_epoch("ns", 7, 8), ["legacy"]);
    assert_eq!(
        store.recall_for_epoch_and_timelines("ns", 7, &["main-route".into()], 8),
        ["legacy"]
    );
    let allowed = store.recall_for_epoch_and_timelines("ns", 7, &["side-route".into()], 8);
    assert_eq!(allowed.len(), 2);
    assert!(allowed[1].contains("hidden clue"));
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_module_one_sqlite() {
    let store = ProviderStore::open(":memory:").unwrap();
    for i in 0..96 {
        store
            .append_memory_for_epoch_and_timeline(
                "ns",
                "tenant",
                "user",
                "slot",
                i % 4,
                "public",
                "seen",
                "observation sample",
            )
            .unwrap();
    }
    let usage = UsageMetrics {
        billable_calls: 1,
        prompt_tokens: 60,
        completion_tokens: 40,
        total_tokens: 100,
        ..Default::default()
    };
    let allowed = vec!["active".to_owned()];
    assert_eq!(
        store
            .recall_for_epoch_and_timelines("ns", 1, &allowed, 12)
            .len(),
        12
    );
    crate::provider::perf::measure("sqlite-usage-and-recall", 3000, || {
        store.record_usage("tenant", &usage);
        std::hint::black_box(store.recall_for_epoch_and_timelines("ns", 1, &allowed, 12));
    });
}
