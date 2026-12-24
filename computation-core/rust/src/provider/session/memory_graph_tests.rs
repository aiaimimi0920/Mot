use super::super::memory_entity_rank::{anchors, collect};
use super::*;
use serde_json::json;

#[test]
fn memory_graph_path_keeps_last_identity_slot_and_resets_for_siblings() {
    let row = json!({"rev":1, "seen":{
        "a":[{"b":{"c":[{"d":{"id":7, "nested":{"id":8}}}]}}],
        "z":{"id":9}
    }});
    let graph = Evidence::parse(&row.to_string()).unwrap();
    assert_eq!(
        graph.nodes,
        [
            r#"[["a","[]","b","c","[]","d","id"],7]"#,
            r#"[["z","id"],9]"#
        ]
    );
}

#[test]
fn memory_graph_filtered_names_match_full_collection_before_ambiguity_and_coverage() {
    let objects = [
        (
            "room",
            json!({"id":"gate_1", "name":"琥珀", "label":"Amber Key"}),
        ),
        (
            "room",
            json!({"id":"gate_2", "name":"旧琥珀门票", "label":"Broken AMBER Key"}),
        ),
        (
            "room",
            json!({"id":"gate_3", "name":"旧琥珀门票", "label":"  İSTANBUL  "}),
        ),
        (
            "hall",
            json!({"id":"gate_2", "name":"旧琥珀门票", "label":"ΟΔΟΣ"}),
        ),
        (
            "room",
            json!({"id":"gate_1", "name":"琥珀", "label":"Amber Key"}),
        ),
    ];
    let unfiltered = objects.each_ref().map(|(timeline, item)| {
        let mut names = Vec::new();
        collect(item.as_object().unwrap(), &["belt", "[]"], &mut names);
        (*timeline, names)
    });
    let ranked = [4, 3, 2, 0];
    for text in [
        "旧琥珀门票",
        "琥珀和旧琥珀门票",
        "Broken Amber Key",
        "AMBER KEY and gate_3",
        "gate_3_backup unrelated",
        "İstanbul, οδος",
        "ΟΔΟΣ",
        "",
        &format!("{}琥珀", "甲".repeat(2047)),
    ] {
        let query = NameQuery::new(text);
        let filtered = objects.each_ref().map(|(timeline, item)| {
            let row = json!({"rev":1, "timeline":timeline, "seen":{"belt":[item]}});
            Evidence::parse_for(&row.to_string(), &query).unwrap()
        });
        let expected = anchors(
            unfiltered.iter().map(|(t, n)| Some((*t, n.as_slice()))),
            &ranked,
            &query,
        );
        let actual = anchors(
            filtered.iter().map(|row| Some(row.names())),
            &ranked,
            &query,
        );
        assert_eq!(actual, expected, "{text}");
    }
}

#[test]
fn memory_graph_unmatched_names_still_consume_the_original_sixteen_slots() {
    let items: Vec<_> = (0..9)
        .map(|i| json!({"id":i,"name":format!("设备{i}"),"label":format!("标签{i}")}))
        .collect();
    let raw = json!({"rev":1,"seen":{"tools":items}}).to_string();
    let query = NameQuery::new("标签7 和 设备8");
    let row = Evidence::parse_for(&raw, &query).unwrap();
    assert_eq!(row.names().1.len(), 1);
    assert_eq!(anchors([Some(row.names())], &[], &query), [0]);
    let miss = Evidence::parse_for(&raw, &NameQuery::new("设备8")).unwrap();
    assert!(miss.names().1.is_empty());
    assert!(miss.same_sighting(&row));
}

#[test]
fn memory_graph_label_normalization_is_not_limited_to_the_node_budget() {
    let sample = |label: &str, last: &str| {
        let mut items: Vec<_> = (0..12).map(|i| json!({"id":i})).collect();
        items.push(json!({"id":12,"label":label}));
        items.push(json!({"id":13,"label":last}));
        Evidence::parse(&json!({"rev":1,"seen":{"parts":items}}).to_string()).unwrap()
    };
    let row = sample("  　北\t\n 廊　阀！。  ", "！！");
    let variant = sample("北 廊 阀", "");
    assert!(row.display.get().is_none());
    assert!(row.near_repeat(&variant));
    assert_eq!(row.display.get().unwrap().labels, ["北 廊 阀", ""]);
    assert!(!row.same_sighting(&variant));
    assert!(!row.near_repeat(&sample("北 廊 阀", "已关闭")));
}

#[test]
fn memory_graph_only_normalizes_possible_display_variants() {
    let text = r#"{"rev":1,"seen":{"item":{"id":3,"la\u0062el":"north gate!","reading":0.12345678901234567}}}"#;
    let row = Evidence::parse(text).unwrap();
    for (other, expected) in [
        (text.replace(":1,", ":2,"), true),
        (text.replace(":3,", ":4,"), false),
        (
            text.replace("\"seen\"", "\"timeline\":\"other\",\"seen\""),
            false,
        ),
        (text.replace("la\\u0062el", "name"), false),
    ] {
        assert_eq!(row.near_repeat(&Evidence::parse(&other).unwrap()), expected);
        assert!(row.display.get().is_none());
    }
    let variant = text.replace("north gate!", "northgate");
    assert!(row.near_repeat(&Evidence::parse(&variant).unwrap()));
    let changed = variant.replace("0.123", "0.124");
    assert!(!row.near_repeat(&Evidence::parse(&changed).unwrap()));
}

#[test]
fn memory_graph_leaders_skip_ranked_and_shared_neighbors_before_per_node_limit() {
    let rows: Vec<_> = (0..15)
        .map(|i| {
            let ids = match i {
                0..=5 => vec![2],
                6..=10 | 14 => vec![1, 2],
                12 => vec![3],
                _ => vec![1],
            };
            let items: Vec<_> = ids.into_iter().map(|id| json!({"id":id})).collect();
            let timeline = if i == 11 { "other" } else { "room" };
            Evidence::parse(
                &json!({"rev":i+1,"timeline":timeline,"seen":{"items":items}}).to_string(),
            )
        })
        .collect();
    let evidence: Vec<_> = rows.iter().map(Option::as_ref).collect();
    assert_eq!(related(&evidence, &[14, 13]), [10, 9, 8, 7, 6, 5, 4, 3]);
}
