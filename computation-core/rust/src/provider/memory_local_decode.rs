use super::{
    super::{normalize_vector, MAX_VECTOR_DIMENSION},
    Vector,
};

/// Read only the numeric rows we consume. Ollama's ancillary fields are
/// ignored, and no per-number JSON Value is allocated on the loopback path.
#[derive(serde::Deserialize)]
struct EmbedResponse {
    embeddings: Vec<Vec<f64>>,
}

pub(super) fn typed_rows(data: &[u8], expected: usize) -> Option<Vec<Vector>> {
    // The derive also supports positional arrays; the wire contract does not.
    if data.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let response: EmbedResponse = serde_json::from_slice(data).ok()?;
    if response.embeddings.len() != expected {
        return None;
    }
    response
        .embeddings
        .into_iter()
        .map(|row| {
            if row.len() > MAX_VECTOR_DIMENSION {
                return None;
            }
            normalize_vector(row).map(Vector::from)
        })
        .collect()
}

#[cfg(test)]
pub(super) fn legacy_rows(bytes: &[u8], expected: usize) -> Option<Vec<Vector>> {
    let data: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let rows = data["embeddings"].as_array()?;
    if rows.len() != expected {
        return None;
    }
    rows.iter()
        .map(|row| super::super::unit_vector(row).map(Vector::from))
        .collect()
}

#[cfg(test)]
#[test]
fn memory_local_typed_decoder_keeps_normalization_and_rejects_bad_rows() {
    let decode = |body: &str, expected| typed_rows(body.as_bytes(), expected);
    let body = r#"{"model":"test","embeddings":[[3,-4],[0.2,0.3]],"total_duration":8000}"#;
    let typed = decode(body, 2).unwrap();
    assert_eq!(typed, legacy_rows(body.as_bytes(), 2).unwrap());
    assert!(decode(body, 1).is_none());
    for malformed in [
        r#"{"model":"test"}"#,
        r#"[[[1,2]]]"#,
        r#"{"embeddings":[[]]}"#,
        r#"{"embeddings":[[0,-0.0]]}"#,
        r#"{"embeddings":[[1,"2"]]}"#,
        r#"{"embeddings":[[1,null]]}"#,
        r#"{"embeddings":[[1e200]]}"#,
        r#"{"embeddings":[[2]],"embeddings":[[3]]}"#,
        r#"{"embeddings":[[2]]} null"#,
    ] {
        assert!(decode(malformed, 1).is_none(), "{malformed}");
    }
    let too_wide = serde_json::json!({"embeddings": [vec![1; 2049]]}).to_string();
    assert!(decode(&too_wide, 1).is_none());
}

#[cfg(test)]
#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_local_typed_decoder_profiles_the_same_real_response() {
    use super::{super::post_json_bytes, Config};
    use std::{
        hint::black_box,
        time::{Duration, Instant},
    };

    let address =
        std::env::var("MOT_EVAL_OLLAMA_ADDRESS").expect("MOT_EVAL_OLLAMA_ADDRESS not set");
    let cfg = Config::new(&address, "qwen3-embedding:0.6b")
        .unwrap()
        .unwrap();
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let texts = [
        "旧桥入口上方藏着一根染蓝的绳子，只有退潮时才能取下来。",
        "The amber lantern lights the salt corridor, not the harbor.",
        "玩家请求仅在切换到危险武器时提醒，不要播报升级。",
        "Take the service lift with the bronze mirror after the fourth bell.",
        "收工后请把那封盖蜡章的短函交回南边的库房。",
        "The cooperative credit sign says to use green tokens instead of coins.",
        "只有修好的旧指针会显示深水沟的位置，雕饰的那根指针不动。",
        "A clay cartridge with charcoal makes swamp water safe to drink.",
        "工具箱下面的名字是顾林，不是值班簿最上面那个人。",
        "When I stop to read a sign, wait for me to say continue.",
        "Run the diagnostics before rebooting the lift after a blackout.",
        "The river workbench has a rail-side tray for returning borrowed tools.",
    ];
    for count in [1, 4, 12] {
        let body = post_json_bytes(
            &agent,
            &cfg.endpoint,
            "",
            cfg.body(&texts[..count]),
            Duration::from_secs(30),
        )
        .unwrap();
        let old = || legacy_rows(black_box(&body), count).unwrap();
        let typed = || typed_rows(black_box(&body), count).unwrap();
        assert!(
            old() == typed(),
            "numeric decode differed on {count} real rows"
        );
        let mut samples = [Vec::new(), Vec::new()];
        for i in 0..31 {
            for arm in [i % 2, (i + 1) % 2] {
                let start = Instant::now();
                black_box(if arm == 0 { old() } else { typed() });
                samples[arm].push(start.elapsed().as_micros());
            }
        }
        samples.iter_mut().for_each(|arm| arm.sort_unstable());
        eprintln!(
            "LOCAL_DECODE_PROFILE rows={count} bytes={} value_p50_us={} typed_p50_us={}",
            body.len(),
            samples[0][15],
            samples[1][15],
        );
    }
}
