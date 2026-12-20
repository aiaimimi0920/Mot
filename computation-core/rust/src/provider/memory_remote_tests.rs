use super::*;

#[test]
fn memory_remote_rejects_ambiguous_origin_and_nonlocal_plaintext() {
    for url in [
        "",
        "http://example.com",
        "http://localhost.evil.test",
        "https://a@b",
        "https://a/b",
        "https://a?key=x",
        "https://169.254.169.254",
        "https://100.100.100.200",
        "https://10.0.0.1",
        "https://172.16.0.1",
        "https://192.168.1.1",
        "https://127.0.0.2",
        "https://2130706433",
        "https://0177.0.0.1",
        "https://metadata.google.internal",
        "https://service.local",
        "https://evil.local.",
        "https://intranet",
    ] {
        assert!(MemorySearchConfig::cohere(url, "secret".into(), "embed", "").is_err());
    }
    assert!(MemorySearchConfig::cohere("https://example.com", "".into(), "embed", "").is_err());
    assert!(MemorySearchConfig::cohere("http://127.0.0.1:8214", "".into(), "", "rank").is_ok());
    assert!(
        MemorySearchConfig::cohere("https://example.com/", "secret".into(), "embed", "rank")
            .is_ok()
    );
}

#[test]
fn memory_remote_validates_vectors_and_entire_rerank_permutation() {
    assert!(unit_vector(&json!([0, 0])).is_none());
    assert!(unit_vector(&json!([1, "2"])).is_none());
    assert_eq!(unit_vector(&json!([3, 4])).unwrap(), [0.6, 0.8]);
    let rank = [4, 8];
    for second in [
        json!({"index": 1, "relevance_score": 0.8}),
        json!({"index": 5, "relevance_score": 0.8}),
        json!({"index": 0, "relevance_score": 3}),
    ] {
        let response = json!({"results":[{"index":1,"relevance_score":0.9}, second]});
        assert!(rerank_indices(&response, &rank).is_none());
    }
    let response =
        json!({"results":[{"index":1,"relevance_score":0.9},{"index":0,"relevance_score":0.8}]});
    assert_eq!(rerank_indices(&response, &rank).unwrap(), [8, 4]);
}

#[test]
fn memory_local_requires_a_literal_loopback_and_single_embedding_backend() {
    let local = |address, model| MemorySearchConfig::default().with_local_embedding(address, model);
    for (address, model) in [
        ("localhost:11434", "model"),
        ("http://127.0.0.1:11434", "model"),
        ("192.168.1.1:11434", "model"),
        ("127.0.0.1:0", "model"),
        ("127.0.0.1:11434", ""),
        ("", "model"),
        ("127.0.0.1:11434", "model with spaces"),
    ] {
        assert!(local(address, model).is_err());
    }
    assert!(local("", "").is_ok());
    assert!(local("127.0.0.1:11434", "qwen3-embedding:0.6b").is_ok());
    let cohere =
        MemorySearchConfig::cohere("http://127.0.0.1:8000", "".into(), "embed", "").unwrap();
    assert!(cohere
        .with_local_embedding("127.0.0.1:11434", "model")
        .is_err());
}

#[test]
fn memory_local_normalizes_revisions_without_merging_different_evidence() {
    let doc = |rev, value| {
        local_document(&json!({"rev":rev,"timeline":"room","seen":{"reward":value}}).to_string())
    };
    let documents = vec![doc(1, 100), doc(2, 10), doc(3, 10)];
    assert_eq!(documents[1], documents[2]);
    assert_ne!(documents[0], documents[2]);
    assert_eq!(
        rank_unique(&[1., 0.], &documents, |_| Some(&[1., 0.])),
        Some(vec![2, 0])
    );
    assert_eq!(rank_unique(&[1., 0.], &documents, |_| Some(&[1.])), None);
}
