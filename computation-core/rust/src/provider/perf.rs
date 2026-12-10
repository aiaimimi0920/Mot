use std::time::Instant;

pub(super) fn measure(name: &str, iterations: usize, mut run: impl FnMut()) {
    for _ in 0..(iterations / 10) {
        run();
    }
    let mut samples = [0; 5];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..iterations {
            run();
        }
        *sample = start.elapsed().as_nanos() / iterations as u128;
    }
    samples.sort_unstable();
    println!("{name}: {samples:?} ns/op; median={}", samples[2]);
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_module_one_jcs() {
    use g2a_origin::jcs::{canonicalize_utf8, digest_sha256};
    use serde_json::json;
    let raw = json!((0..256)
        .map(|i| json!({
            "序号": i, "weight": i as f64 / 7.0,
            "label": "摘要 / alpha <beta> \n",
            "detail": {"scale": 1e-7, "elements": [0, true, null], "😀": 1, "\u{e000}": 2}
        }))
        .collect::<Vec<_>>())
    .to_string();
    let value = g2a_origin::jcs::parse_strict_json(&raw).unwrap();
    measure("jcs-canonicalize-and-digest", 500, || {
        std::hint::black_box(canonicalize_utf8(&value).unwrap());
        std::hint::black_box(digest_sha256("mot.perf.v1", &value).unwrap());
    });
}
