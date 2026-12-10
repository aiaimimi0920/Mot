//! Free one prompt slot when numbered annotations crowd out semantic evidence.
use crate::provider::memory_remote::{numeric_pattern, query_pair};

const MIN_COMPETING_VARIANTS: usize = 4;
const HEAD_LIMIT: usize = 16;

pub(super) struct Pressure {
    key: String,
    alternatives: Vec<usize>,
}

impl Pressure {
    pub(super) fn new<'a>(
        query: &str,
        vector: impl IntoIterator<Item = (usize, &'a str)>,
    ) -> Option<Self> {
        // A numbered request may intentionally select a particular variant.
        if query.chars().any(char::is_numeric) {
            return None;
        }
        let mut head = vector.into_iter().take(HEAD_LIMIT);
        let (_, first) = head.next()?;
        let (key, annotation) = keyed_annotation(first)?;
        for _ in 1..MIN_COMPETING_VARIANTS {
            let (_, text) = head.next()?;
            if annotation_key(text).as_deref() != Some(&key) {
                return None;
            }
        }
        // Even a query without digits may explicitly ask about the metadata.
        let lower_query = query.to_lowercase();
        if query_pair(query).is_some()
            || annotation
                .split([',', '，'])
                .filter_map(counter_label)
                .any(|label| lower_query.contains(label))
        {
            return None;
        }
        let alternatives = head
            .filter_map(|(i, text)| annotation_key(text).is_none().then_some(i))
            .collect();
        Some(Self { key, alternatives })
    }

    pub(super) fn alternatives(&self) -> impl Iterator<Item = usize> + '_ {
        self.alternatives.iter().copied()
    }

    pub(super) fn variant(&self, text: &str) -> bool {
        annotation_key(text).as_deref() == Some(&self.key)
    }
}

fn annotation_key(text: &str) -> Option<String> {
    keyed_annotation(text).map(|(key, _)| key)
}

fn keyed_annotation(text: &str) -> Option<(String, &str)> {
    // Structured memories have their own identity and visibility contracts.
    if matches!(text.trim_start().chars().next(), Some('{' | '[')) {
        return None;
    }
    let open = match text.chars().last()? {
        '）' => '（',
        ')' => '(',
        _ => return None,
    };
    let (body, annotation) = text.rsplit_once(open)?;
    let annotation = annotation.strip_suffix(['）', ')'])?;
    if !body.trim_end().ends_with(['。', '.', '!', '！', '?', '？'])
        || !annotation
            .split([',', '，'])
            .all(|field| counter_label(field).is_some())
    {
        return None;
    }
    // The full sentence stays verbatim, including quantities and negation.
    Some((
        format!("{body}{}", numeric_pattern(&text[body.len()..])),
        annotation,
    ))
}

fn counter_label(field: &str) -> Option<&str> {
    let (label, value) = field.trim().split_once(' ')?;
    // Only named log counters. An arbitrary numbered suffix could instead
    // carry the actual code, measurement, locker number, or revision.
    if !matches!(
        label,
        "round"
            | "check"
            | "巡查"
            | "巡查记录"
            | "观测小记"
            | "值班"
            | "小修记"
            | "实习台账"
            | "组"
    ) {
        return None;
    }
    let value = value.strip_suffix(" 号").unwrap_or(value);
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())).then_some(label)
}

#[cfg(test)]
#[test]
fn distinguishes_sentence_values_from_annotation_numbers() {
    let rows = [
        "浅桥承重 26 斤。（巡查 1）",
        "浅桥承重 26 斤。（巡查 2）",
        "浅桥承重 26 斤。（巡查 3）",
        "浅桥承重 26 斤。（巡查 4）",
        "白绳垂在楼梯底下。",
    ];
    let pressure = Pressure::new("哪路能走？", rows.into_iter().enumerate()).unwrap();
    assert!(pressure.variant("浅桥承重 26 斤。（巡查 5）"));
    assert!(!pressure.variant("浅桥承重 62 斤。（巡查 3）"));
    assert!(!pressure.variant("浅桥承重 26 斤，不可靠。（巡查 3）"));
    assert!(annotation_key("压力表 (4 ticks)").is_none());
    assert!(annotation_key("{\"text\":\"浅桥。（巡查 8）\"}").is_none());
    assert!(annotation_key("去控制台。（开门密码 4351）").is_none());
    assert!(annotation_key("浅桥承重 26 斤。（巡查 8, 限速 16）").is_none());
    assert!(annotation_key("浅桥承重 26 斤。（巡查 8 米）").is_none());
    assert!(Pressure::new("巡查 3 呢？", rows.into_iter().enumerate()).is_none());
    assert!(Pressure::new("哪次巡查？", rows.into_iter().enumerate()).is_none());
    assert!(Pressure::new("哪条路能走？谁负责开门？", rows.into_iter().enumerate()).is_none());
    assert!(Pressure::new("哪路能走？", rows[..3].iter().copied().enumerate()).is_none());
    assert_eq!(pressure.alternatives().collect::<Vec<_>>(), [4]);
}

#[cfg(test)]
#[test]
fn ordinary_ranked_slots_preserve_alternative_evidence_without_deleting_variants() {
    let clue = "The braided cord opens the bypass.";
    let records: Vec<_> = std::iter::once(clue.to_owned())
        .chain((1..=20).map(|i| format!("The practice wheel is wooden. (round {i})")))
        .chain(["备用通道警示，今天工人检查了窗户。".to_owned()])
        .chain((1..=8).map(|i| format!("Unrelated observation {i}")))
        .collect();
    let choose = |query, reranked| {
        super::select_with_rankers_policy(
            records.clone(),
            query,
            "",
            |_| (1..=15).chain([0]).chain(16..=20).collect::<Vec<_>>(),
            |_, _| reranked,
            true,
        )
    };
    let selected = choose("备用通道怎么打开？", false);
    assert!(selected.iter().any(|text| text == clue));
    assert_eq!(selected.len(), super::MAX_RECORDS);
    assert_eq!(
        selected
            .iter()
            .filter(|s| s.contains("practice wheel"))
            .count(),
        14
    );
    assert!(selected.iter().all(|text| records.contains(text)));
    assert!(!choose("备用通道怎么打开？", true)
        .iter()
        .any(|text| text == clue));
    assert!(!choose("备用通道第 3 轮呢？", false)
        .iter()
        .any(|text| text == clue));
}
