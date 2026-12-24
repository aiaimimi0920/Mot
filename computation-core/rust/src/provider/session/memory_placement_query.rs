//! Separate literal placement requests from weak cues. Weak cues may only
//! compact repeated sightings; they are never used to select an identity.
use super::super::subjects;
use super::{seen_get, Sighting, NAMES};
use crate::provider::memory_mentions::{observed_identity_question, position_pair};

pub(super) enum Target<'a> {
    Named(&'a str),
    Hidden(&'a str),
    Other(Option<&'a str>),
    Description(&'a str),
    Opening(usize),
    ObservedIdentities,
}

// Ask about the opening flips, not the first time a particular tile was
// covered, the order of distinct identities, or an instruction to flip one.
fn opening_prefix(q: &str) -> Option<usize> {
    let q = q.strip_suffix(['?', '？'])?;
    match q {
        "what was the first card flipped" | "which card was flipped first" => return Some(1),
        "what was the second card flipped" | "which card was flipped second" => return Some(2),
        _ => {}
    }
    let q = q.strip_prefix("开局").unwrap_or(q);
    let subject = ["是什么", "是啥", "是哪张", "是哪张牌", "是几号"]
        .iter()
        .find_map(|s| q.strip_suffix(s))?;
    match subject {
        "最先翻开的" | "最早翻开的" | "第一张翻开的" | "第一张翻完又盖住的" | "最先翻开的牌" => {
            Some(1)
        }
        "第二张翻开的" | "前两张翻开的" | "最先翻开的两张牌" => Some(2),
        _ => None,
    }
}

fn refers_to_open(q: &str) -> bool {
    if matches!(q, "另一张在哪" | "另一张在哪里" | "where is the other one") {
        return true;
    }
    let rest = ["哪张背面牌", "哪张牌", "哪一张", "哪张", "找出", ""]
        .iter()
        .find_map(|p| q.strip_prefix(p));
    let Some(rest) = rest.and_then(|s| s.strip_prefix(['和', '跟'])) else {
        return false;
    };
    let Some((qualifier, suffix)) = rest.split_once("这张") else {
        return false;
    };
    matches!(
        qualifier,
        "" | "已经亮着的" | "现在翻开的" | "当前亮着的" | "亮着的" | "翻开的"
    ) && matches!(
        suffix,
        "一样" | "相同" | "一样的牌" | "相同的牌" | "一样的在哪" | "相同的在哪里"
    )
}

pub(super) fn targets(q: &str) -> Option<(Target<'_>, Option<&str>)> {
    use Target::*;
    if observed_identity_question(q) {
        return Some((ObservedIdentities, None));
    }
    if let Some(n) = opening_prefix(q) {
        return Some((Opening(n), None));
    }
    let question = q.strip_suffix(['?', '？']).unwrap_or(q);
    if refers_to_open(question) {
        return Some((Other(None), None));
    }
    if let Some(name) = question
        .strip_prefix("以前")
        .unwrap_or(question)
        .strip_prefix("哪张盖回去的牌是")
    {
        return Some((Hidden(name), None));
    }
    if let Some(word) = question
        .strip_prefix("另一张一")
        .and_then(|s| s.strip_prefix(['团', '簇', '片', '朵', '颗', '棵']))
        .and_then(|noun| {
            ["的藏哪儿", "的藏在哪", "的在哪", "在哪里", "在哪"]
                .iter()
                .find_map(|s| noun.strip_suffix(s))
        })
        .filter(|s| s.chars().count() == 1 && chinese(s))
    {
        return Some((Description(word), None));
    }
    let q = ["还有没有印象，", "还记得，", "记不记得，"]
        .iter()
        .find_map(|p| q.strip_prefix(p))
        .unwrap_or(q);
    if let Some((left, right)) = position_pair(q) {
        return Some((Named(left), Some(right)));
    }
    let (left, right) = subjects(q)?;
    let target = if q.starts_with("where is the other ") || q.starts_with("where is other ") {
        Other(Some(left))
    } else if let Some(name) = left.strip_prefix("另一张") {
        Other(Some(name))
    } else if q.starts_with("找出旧") {
        Hidden(left)
    } else if q.contains("other ") {
        return None;
    } else {
        Named(left)
    };
    Some((target, right))
}

fn chinese(text: &str) -> bool {
    text.chars().all(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
}

pub(super) fn weak_match(row: &Sighting<'_>, subject: &str) -> bool {
    if !chinese(subject) {
        return false;
    }
    let stem = subject.strip_suffix("图案");
    let mut chars = subject.chars();
    let Some(head) = chars.next() else {
        return false;
    };
    let repeated = chars.next() == Some(head) && chars.next().is_none();
    if !repeated && stem.is_none() {
        return false;
    }
    NAMES
        .iter()
        .filter_map(|key| seen_get(row.fields, key)?.as_str())
        .any(|label| {
            if label.chars().count() != 2 || !chinese(label) {
                return false;
            }
            if let Some(stem) = stem {
                return stem == label
                    || (stem.chars().count() == 4
                        && stem.starts_with(label)
                        && !stem.contains(['第', '次', '翻', '开', '先', '后', '再', '找', '选']));
            }
            label.starts_with(head)
        })
}
