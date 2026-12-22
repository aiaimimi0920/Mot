use super::*;

// Deliberately simple scalar reference, independent of the streaming scanner.
fn reference(input: &str, chars: usize, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut han = Vec::new();
    for c in input.chars().take(chars).chain([' ']) {
        if !is_cjk(c) {
            if han.len() == 1 {
                out.push(han.iter().collect());
            }
            out.extend(han.windows(2).map(|pair| pair.iter().collect::<String>()));
            han.clear();
        }
        if !is_cjk(c) && (c.is_alphanumeric() || c == '_') {
            word.extend(c.to_lowercase());
        } else {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            if is_cjk(c) {
                han.push(c);
            }
        }
    }
    out.truncate(limit);
    out
}

#[test]
fn memory_tokens_match_scalar_reference_at_every_mixed_script_boundary() {
    for text in [
        "a𠀀阀门2号İstanbul_Σß甲/乙/丙丁戊。",
        "XYZ_23éB中文𠀁𠀂:9_🚪ΣΟΣ AßZ  門",
        "北京…北_门1ＡaⅣथ台阶-0ABC_9",
        "  \n\t{\"door_id\":12,\"note\":\"风压阀𠀀\"}",
    ] {
        for chars in 0..=text.len() + 1 {
            for limit in 0..=14 {
                assert_eq!(
                    tokens(text, chars, limit),
                    reference(text, chars, limit),
                    "{text:?}, chars={chars}, limit={limit}"
                );
            }
        }
    }
    let long = "阀𠀁 xǍB约束值标记 ".repeat(560);
    for (chars, limit) in [(4096, 512), (4096, 4096), (2048, 2048)] {
        assert_eq!(tokens(&long, chars, limit), reference(&long, chars, limit));
    }
}

#[test]
fn memory_lexical_edge_collisions_never_count_as_matches() {
    let rows = ["abc 中文".into(), "axc 中新".into(), "amc 中门".into()];
    let routes = query_routes("？ABC 中文？", "");
    assert_eq!(routes.terms.len(), 1);
    assert_eq!(lexical(&rows, &routes.terms, 0).0, [vec![0]]);
    let compound = query_routes("？ABC 中文；AXC 中新？", "");
    assert_eq!(compound.clause_count, 2);
    assert_eq!(lexical(&rows, &compound.terms, 2).1, [0, 1]);
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_memory_lexical_384() {
    use std::hint::black_box;
    let rows: Vec<_> = (0..384)
        .map(|i| match i % 3 {
            0 => format!("第{i}轮，北侧走廊的压力阀已关闭，检查铜锁与门闩。数值 {}。", i % 11),
            1 => format!(r#"{{"rev":{i},"seen":{{"gate_id":"EAST_{i}","label":"仓库外门","status":"copper latch attached"}}}}"#),
            _ => format!("room_{i} quiet. δέλτα café_{}／𠀁𠀂甲 青铜铃 密封检查 记录完毕", i % 13),
        })
        .collect();
    let query = "检查北侧走廊压力阀；仓库外门的 copper latch，用它打开门闩";
    let run = || {
        let routes = query_routes(black_box(query), "EAST_7 copper latch");
        lexical(black_box(&rows), &routes.terms, routes.clause_count)
    };
    let (lanes, anchors) = run();
    assert_eq!(lanes.len(), 4);
    assert_eq!(lanes[0].len(), 384);
    assert_eq!(anchors, [381, 382]);
    assert_eq!(
        lanes.iter().map(|lane| &lane[..3]).collect::<Vec<_>>(),
        [
            [381, 378, 375],
            [381, 378, 375],
            [382, 379, 376],
            [7, 382, 379]
        ]
    );
    crate::provider::perf::measure("memory-lexical-384", 160, || {
        black_box(run());
    });
}
