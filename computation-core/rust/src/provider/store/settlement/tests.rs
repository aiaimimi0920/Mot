use super::*;
use crate::provider::PricingConfig;

#[path = "progress_tests.rs"]
mod progress_tests;

fn enable(store: &mut ProviderStore, user: &str) {
    let config = ProviderConfig {
        provider_id: "mot-local".into(),
        provider_name: "test".into(),
        listen_addr: "127.0.0.1:0".into(),
        api_key: "a".repeat(64),
        relay_token: String::new(),
        planner_mode: "llm".into(),
        ai: None,
        db_path: ":memory:".into(),
        pricing: PricingConfig::default(),
        heartbeat_interval_sec: 5,
        idle_evict_ms: 0,
    };
    store.enable_billing(&config, user.into()).unwrap();
}

fn enqueue(store: &ProviderStore, seq: u64) -> Result<(), String> {
    let usage = UsageMetrics {
        prompt_tokens: 210,
        completion_tokens: 40,
        total_tokens: 250,
        billable_calls: 1,
        model: "not in a receipt".into(),
        ..Default::default()
    };
    store.stage_charge("user", "psess-a", "slot", seq, seq, "completed", &usage)
}

#[test]
fn only_the_owner_can_ack_the_exact_batch_and_a_bad_ack_rolls_back() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    assert_eq!(store.billing_response("GET", &[]).0, 404);
    enable(&mut store, "user");
    enqueue(&store, 1).unwrap();
    enqueue(&store, 2).unwrap();
    assert!(enqueue(&store, 1).is_err());
    let (_, page) = store.billing_response("GET", &[]);
    assert!(!page.to_string().contains("not in a receipt"));
    let items = &page["charges"];
    let raw = serde_json::to_vec(items).unwrap();
    let mut bad = items.clone();
    bad[1]["billable_calls"] = json!(2);
    assert_eq!(
        store
            .billing_response("POST", &serde_json::to_vec(&bad).unwrap())
            .0,
        409
    );
    assert_eq!(store.billing_response("GET", &[]).1, page);
    enable(&mut store, "other");
    assert_eq!(store.billing_response("GET", &[]).1["charges"], json!([]));
    assert_eq!(store.billing_response("POST", &raw).0, 409);
    assert!(enqueue(&store, 3).is_err());
    enable(&mut store, "user");
    assert_eq!(store.billing_response("POST", &raw).1["acknowledged"], 2);
    assert_eq!(store.billing_response("GET", &[]).1["charges"], json!([]));
}

#[test]
fn bounded_pages_survive_activity_rollover_and_skip_unused_cancellation() {
    let mut store = ProviderStore::open(":memory:").unwrap();
    enable(&mut store, "user");
    store
        .stage_charge(
            "user",
            "psess-a",
            "slot",
            1,
            1,
            "superseded",
            &UsageMetrics::default(),
        )
        .unwrap();
    for seq in 2..=130 {
        enqueue(&store, seq).unwrap();
    }
    let scope = store.billing.as_ref().unwrap();
    let mut expected = 2;
    for len in [64, 64, 1] {
        let items = store.pending(scope).unwrap();
        assert_eq!(items.len(), len);
        for row in &items {
            assert_eq!(row.activity_seq, expected);
            assert_eq!((row.base, row.per_thousand), (2, 5));
            expected += 1;
        }
        store.acknowledge(scope, &items).unwrap();
    }
    assert!(store.pending(scope).unwrap().is_empty());
}
