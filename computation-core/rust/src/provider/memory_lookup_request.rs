//! Whole-question grammar for short, explicitly addressed value lookups.
//! Do not interpret arbitrary numbers, open-ended pronouns or partial clauses.
pub(super) enum Target<'a> {
    Number(u64, &'a str),
    Position(&'static str, Option<Noun<'a>>),
}

pub(super) enum Noun<'a> {
    IdentityField(String),
    DisplayLabel(&'a str),
}

pub(super) enum Lookup<'a> {
    One { target: Target<'a>, compact: bool },
    Pair(Target<'a>, Target<'a>),
    All(&'a str),
}

fn chinese_digit(text: &str) -> Option<u64> {
    let mut chars = text.chars();
    let digit = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    "一二三四五六七八九"
        .chars()
        .position(|c| c == digit)
        .map(|i| i as u64 + 1)
}

pub(super) fn numbered(text: &str) -> Option<(u64, &str)> {
    let (digits, noun) = text.strip_prefix('第').unwrap_or(text).split_once('号')?;
    if noun.contains('号') {
        return None;
    }
    Some((positive_number(digits)?, noun))
}

fn positive_number(digits: &str) -> Option<u64> {
    let digits = digits.trim();
    if digits.is_empty() || digits.starts_with(['0', '０']) {
        return None;
    }
    let id = if let Some((tens, units)) = digits.split_once('十') {
        let tens = if tens.is_empty() {
            1
        } else {
            chinese_digit(tens).filter(|&n| n >= 2)?
        };
        let units = if units.is_empty() {
            0
        } else {
            chinese_digit(units)?
        };
        tens * 10 + units
    } else if let Some(n) = chinese_digit(digits) {
        n
    } else {
        digits.chars().try_fold(0u64, |n, c| {
            let digit = match c {
                '0'..='9' => c as u64 - '0' as u64,
                '０'..='９' => c as u64 - '０' as u64,
                _ => return None,
            };
            n.checked_mul(10)?.checked_add(digit)
        })?
    };
    Some(id)
}

fn single_noun(noun: &str) -> bool {
    noun.chars().all(char::is_alphabetic) && !noun.contains(['和', '与', '比', '或', '不', '的'])
}

fn target(subject: &str) -> Option<Target<'_>> {
    for (prefix, pos) in [
        ("左边", "left"),
        ("左侧", "left"),
        ("中间", "center"),
        ("中央", "center"),
        ("右边", "right"),
        ("右侧", "right"),
    ] {
        let Some(rest) = subject.strip_prefix(prefix) else {
            continue;
        };
        let noun = match rest {
            "" | "那个" => None,
            _ => {
                let name = rest.strip_prefix('的').unwrap_or(rest);
                if name.is_empty() || !single_noun(name) {
                    return None;
                }
                Some(Noun::DisplayLabel(name))
            }
        };
        return Some(Target::Position(pos, noun));
    }
    let (id, noun) = numbered(subject.strip_suffix("那个").unwrap_or(subject))?;
    single_noun(noun).then_some(Target::Number(id, noun))
}

fn without<'a>(text: &'a str, suffixes: &[&str]) -> Option<&'a str> {
    suffixes.iter().find_map(|suffix| text.strip_suffix(suffix))
}

fn field(text: &str) -> Option<&str> {
    without(
        text,
        &[
            "读数", "数值", "价格", "价值", "金额", "奖金", "奖励", "得分", "温度", "压力",
        ],
    )
}

fn pair(subject: &str) -> Option<Lookup<'_>> {
    if subject == "两边" || subject == "两侧" {
        return Some(Lookup::Pair(
            Target::Position("left", None),
            Target::Position("right", None),
        ));
    }
    let (a, b) = subject.split_once(['和', '与'])?;
    Some(Lookup::Pair(target(a)?, target(b)?))
}

#[path = "memory_epoch_pair.rs"]
mod epoch_pair;
pub(super) use epoch_pair::{endpoint_question, Comparison, EpochReadings, Span, Statistic};

// Only the latest sighting of each target. Event order, changes and the
// earliest sighting cannot be established from a bounded history window.
pub(super) fn latest_pair(query: &str) -> Option<(Target<'_>, Target<'_>)> {
    if query.len() > 120 || !query.contains('最') {
        return None;
    }
    let q = question_body(query.trim())?;
    let stem = field(without(
        q,
        &["分别是多少", "各是多少", "分别多少", "各多少"],
    )?)?;
    let subject = without(
        stem,
        &[
            "最后一次看到的",
            "最近一次看到的",
            "最后看到的",
            "最后一次的",
            "最近一次的",
            "最后一次",
            "最近一次",
            "最新的",
            "最新",
        ],
    )?;
    let Lookup::Pair(a, b) = pair(subject.strip_suffix('的').unwrap_or(subject))? else {
        return None;
    };
    Some((a, b))
}

// A complete request for two historical values need not end in a question
// mark. Never drop arbitrary clauses, or use this as permission to act.
fn reported_pair(text: &str) -> Option<Lookup<'_>> {
    if !text.starts_with(['告', '请', '只', '不', '别']) {
        return None;
    }
    let text = text.strip_suffix(['。', '.']).unwrap_or(text);
    let text = match text.split_once(['，', ',']) {
        Some(("不要操作" | "别操作" | "不要打开" | "别打开", rest)) => {
            rest.trim_start()
        }
        Some(_) => return None,
        None => text,
    };
    let text = text.strip_prefix('请').unwrap_or(text);
    let subject = field(
        text.strip_prefix('只')
            .unwrap_or(text)
            .strip_prefix("告诉我")?,
    )?;
    pair(without(subject, &["的历史", "的旧", "之前的", "以前的"])?)
}

// Require a single explicit type, checked against the collection's identity
// field at resolution. Never use a display-label translation or list order.
fn english_position(question: &str) -> Option<Lookup<'_>> {
    let lower = question.to_ascii_lowercase();
    let text = lower.strip_suffix(" here").unwrap_or(&lower);
    let subject = if let Some(q) = text.strip_prefix("what did the ") {
        without(q, &[" read", " display", " pay", " cost", " show"])?
    } else {
        let q = ["what's the ", "what is the ", "what was the "]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))?;
        let (metric, rest) = q.split_once(' ')?;
        if !matches!(
            metric,
            "reading"
                | "value"
                | "price"
                | "cost"
                | "payout"
                | "reward"
                | "score"
                | "temperature"
                | "pressure"
        ) {
            return None;
        }
        ["of the ", "on the ", "in the ", "for the "]
            .iter()
            .find_map(|prefix| rest.strip_prefix(prefix))?
    };
    let (position, noun) = subject.split_once(' ')?;
    let position = match position {
        "left" | "leftmost" => "left",
        "center" | "centre" | "middle" => "center",
        "right" | "rightmost" => "right",
        _ => return None,
    };
    if noun.is_empty() || !noun.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(Lookup::One {
        target: Target::Position(position, Some(Noun::IdentityField(noun.to_owned()))),
        compact: true,
    })
}

// Only a complete trailing answer constraint is transparent to retrieval.
// This does not change the command passed to planning or authorize a timeline.
fn question_body(text: &str) -> Option<&str> {
    let (question, tail) = text.split_once(['？', '?'])?;
    let tail = tail.trim();
    if !tail.is_empty() {
        let tail = tail.strip_suffix(['。', '.']).unwrap_or(tail);
        let tail = tail.strip_prefix("不要操作，").unwrap_or(tail);
        if !matches!(
            tail,
            "只答数字" | "只答数字或未知" | "不要操作" | "不要用别的房间的" | "只用本房间的记录"
        ) {
            return None;
        }
    }
    Some(question)
}

// A display ordinal is not an event ordinal. Only the public collection can
// establish that its display order and its labels both agree with this number.
pub(super) fn number_question(query: &str) -> Option<(u64, &str)> {
    if query.len() > 120 || !query.contains(['第', '号']) {
        return None;
    }
    let text = query.trim();
    let q = question_body(text).or_else(|| {
        let (body, tail) = text.split_once(['？', '?'])?;
        let tail = tail.strip_suffix('。').unwrap_or(tail);
        let format = tail
            .strip_prefix("不执行动作，")
            .or_else(|| tail.strip_prefix("不要操作，"))?;
        matches!(format, "只答金额数字或未知" | "只答读数或未知").then_some(body)
    })?;
    let recall = q.strip_prefix("还记得").or_else(|| q.strip_prefix("记得"));
    let q = recall.unwrap_or(q);
    let q = ["这里", "这个房间", "这间房", "本房间"]
        .iter()
        .find_map(|p| q.strip_prefix(p))
        .unwrap_or(q);
    let subject = if let Some(s) = q.strip_suffix("里有什么") {
        s
    } else {
        let stem = without(q, &["是多少", "是什么", "多少"])
            .or_else(|| recall.and_then(|_| q.strip_suffix('吗')))?;
        let stem = field(stem)?;
        without(stem, &["过去的", "以前的", "过去", "以前", "的"])?
    };
    let (number, noun) = display_number(subject)?;
    (!noun.is_empty()).then_some((number, noun))
}

fn display_number(subject: &str) -> Option<(u64, &str)> {
    let (number, noun) = if subject.contains('号') {
        numbered(subject)?
    } else {
        let (digits, noun) = subject
            .strip_prefix('第')?
            .split_once(['只', '个', '台', '件'])?;
        (positive_number(digits)?, noun)
    };
    (single_noun(noun) && !noun.contains(['第', '次', '再', '先', '后', '开', '选']))
        .then_some((number, noun))
}

pub(super) enum Followup<'a> {
    Number(u64, &'a str),
    Side(&'static str),
    Other,
}

pub(super) fn followup(query: &str) -> Option<Followup<'_>> {
    if query.len() > 120 || !query.contains('呢') {
        return None;
    }
    let subject = question_body(query.trim())?.strip_suffix('呢')?;
    let subject = subject.strip_prefix('那').unwrap_or(subject);
    if matches!(subject, "另一个" | "另一台" | "另一只" | "另一件") {
        return Some(Followup::Other);
    }
    let side = subject.strip_suffix('的').unwrap_or(subject);
    if let Some(Target::Position(pos, None)) = target(side) {
        return Some(Followup::Side(pos));
    }
    let (id, noun) = display_number(subject)?;
    Some(Followup::Number(id, noun))
}

// Only explicitly addressed location questions, never a relative location
// such as "二号右边" or a yes/no question containing a suggested answer.
pub(super) fn position_question(query: &str) -> Option<(&'static str, Option<Noun<'_>>)> {
    if query.len() > 120 || !(query.is_ascii() || query.contains(['左', '中', '右'])) {
        return None;
    }
    let q = question_body(query.trim())?;
    let location = if let Some(subject) = q.strip_suffix("里确认过多少") {
        target(subject)?
    } else {
        let Lookup::One {
            target,
            compact: true,
        } = parse(query)?
        else {
            return None;
        };
        target
    };
    match location {
        Target::Position(pos, noun) => Some((pos, noun)),
        _ => None,
    }
}

// A comparison can compact repeats for *all* members, never bind a synonym
// to an identity. Counts, ordered events and follow-up actions are not values.
pub(super) fn value_comparison(query: &str) -> bool {
    if query.len() > 120 {
        return false;
    }
    let Some((q, tail)) = query.trim().split_once(['？', '?']) else {
        return false;
    };
    if !matches!(tail, "" | "只对比以前探过的" | "只对比看过的" | "不要操作") {
        return false;
    }
    if q.is_ascii() {
        let lower = q.to_ascii_lowercase();
        let Some((noun, rest)) = lower.strip_prefix("which ").and_then(|s| s.split_once(' '))
        else {
            return false;
        };
        let Some((order, metric)) = rest
            .strip_prefix("had the ")
            .and_then(|s| s.split_once(' '))
        else {
            return false;
        };
        return !noun.is_empty()
            && noun.bytes().all(|c| c.is_ascii_alphabetic())
            && matches!(
                order,
                "highest" | "lowest" | "greatest" | "smallest" | "largest"
            )
            && matches!(
                metric,
                "payout" | "price" | "reward" | "value" | "reading" | "score"
            );
    }
    let words = ["最值钱", "最便宜", "最贵", "最亏", "最划算"];
    if let Some(adj) = q.strip_suffix("的是哪个") {
        return words.contains(&adj);
    }
    without(q, &words)
        .and_then(|s| s.strip_prefix('哪')?.strip_prefix(['个', '台', '只', '件']))
        .is_some_and(|noun| {
            (1..=4).contains(&noun.chars().count())
                && single_noun(noun)
                && !noun.contains(['次', '第', '再', '开', '选', '先', '后'])
        })
}

pub(super) fn parse(query: &str) -> Option<Lookup<'_>> {
    if query.len() > 120 {
        return None;
    }
    let text = query.trim();
    let question = question_body(text);
    if let Some(q) = question.filter(|q| q.is_ascii()) {
        return english_position(q);
    }
    if let Some(pair) = reported_pair(question.unwrap_or(text)) {
        return Some(pair);
    }
    let q = question?;
    let q = q.strip_prefix("记得").unwrap_or(q);
    if let Some(q) = without(q, &["最高", "最低"]) {
        let subject = field(q)?;
        let noun = subject
            .strip_prefix('哪')?
            .strip_prefix(['个', '台', '只', '件'])?;
        return Some(Lookup::All(noun.strip_suffix('的').unwrap_or(noun)));
    }
    if let Some(q) = without(
        q,
        &[
            "哪个更高",
            "哪个更低",
            "哪个更大",
            "哪个更小",
            "相差多少",
            "差多少",
        ],
    ) {
        let subject = field(q)?;
        return pair(subject.strip_suffix('的').unwrap_or(subject));
    }
    if let Some(q) = without(q, &["你之前看过吗", "之前看过吗", "以前见过吗"]) {
        let subject = field(q)?;
        return Some(Lookup::One {
            target: target(subject.strip_suffix('的')?)?,
            compact: true,
        });
    }
    let q = q.strip_suffix('吗').unwrap_or(q);
    let unit = q.strip_suffix(['元', '钱']);
    let q = unit.unwrap_or(q).strip_suffix("多少")?;
    let q = without(q, &["是", "给了", "开过", "开出来", "读到", "显示"]).unwrap_or(q);
    let both = without(q, &["分别", "各", "都"]);
    let q = both.unwrap_or(q);
    let q = q.strip_suffix("以前").unwrap_or(q);
    let metric = field(q);
    let subject = metric.unwrap_or(q);
    let subject = without(subject, &["历史", "旧"]).unwrap_or(subject);
    let subject = subject.strip_suffix('的').unwrap_or(subject);
    let explicit = unit.is_some() || metric.is_some();
    if both.is_some() {
        return if explicit { pair(subject) } else { None };
    }
    Some(Lookup::One {
        target: target(subject)?,
        compact: explicit,
    })
}
