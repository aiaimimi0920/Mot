//! Ordered readings of explicitly named targets in the current epoch.
use super::{field, pair, question_body, target, without, Lookup, Target};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::provider) enum Span {
    FirstLast,
    Recent(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::provider) enum Statistic {
    Extrema,
    LargestChange,
    FirstAbove(i64),
    Compare(Comparison),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::provider) enum Comparison {
    LargestChange,
    LargestDrop,
    SmallerRange,
    FirstAbove(i64),
}

pub(in crate::provider) struct EpochReadings<'a> {
    pub(in crate::provider) target: Target<'a>,
    pub(in crate::provider) other: Option<Target<'a>>,
    pub(in crate::provider) span: Span,
    pub(in crate::provider) statistic: Option<Statistic>,
}

fn trend(q: &str) -> Option<(&str, Span)> {
    let stem = without(
        q,
        &[
            "的变化趋势是什么",
            "变化趋势是什么",
            "趋势如何",
            "是怎么变化的",
            "有什么变化",
            "怎么变化的",
            "一直在上涨吗",
            "一直在上升吗",
            "一直在下降吗",
            "一直在下跌吗",
            "一直没变吗",
            "一直不变吗",
            "是先升后降吗",
            "是先降后升吗",
            "是先涨后跌吗",
            "是先跌后涨吗",
            "回到原值了吗",
            "恢复原值了吗",
        ],
    )?;
    recent_window(stem)
}

// Keep the entire sequence within the existing recent lane, even at the
// maximum observation size. A vague "recently" does not define a sample.
fn recent_window(stem: &str) -> Option<(&str, Span)> {
    // Both "二号最近三次的读数" and "二号的读数最近三次".
    let (stem, has_field) = match field(stem) {
        Some(prefix) => (prefix.strip_suffix('的').unwrap_or(prefix), true),
        None => (stem, false),
    };
    let (subject, span) = counted_window(stem)?;
    Some((if has_field { subject } else { field(subject)? }, span))
}

fn counted_window(stem: &str) -> Option<(&str, Span)> {
    let (subject, count) = stem.strip_suffix('次')?.rsplit_once("最近")?;
    let n = match count {
        "三" | "3" | "３" => 3,
        "四" | "4" | "４" => 4,
        "五" | "5" | "５" => 5,
        _ => return None,
    };
    Some((subject, Span::Recent(n)))
}

fn threshold(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.bytes().all(|b| b.is_ascii_digit()) || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

fn window_before(prefix: &str) -> Option<(&str, Span)> {
    recent_window(
        without(prefix, &["中，", "中,", "中", "里，", "里", "，", ","]).unwrap_or(prefix),
    )
}

fn compare(q: &str) -> Option<(&str, Span, Statistic)> {
    let (prefix, metric) = q.rsplit_once('谁')?;
    let comparison = match metric {
        "的最大单次变化更大" | "的单次变化幅度最大" => Comparison::LargestChange,
        "的最大单次降幅更大" | "的单次降幅最大" => Comparison::LargestDrop,
        "的波动范围更小" | "的极差更小" => Comparison::SmallerRange,
        _ => Comparison::FirstAbove(threshold(metric.strip_prefix("先超过")?)?),
    };
    // Six direct records at the maximum size already fill the 12 KiB lane.
    let (subject, span @ Span::Recent(3)) = window_before(prefix)? else {
        return None;
    };
    let subject = without(subject, &["各自的", "各自", "各"]).unwrap_or(subject);
    Some((subject, span, Statistic::Compare(comparison)))
}

fn statistic(q: &str) -> Option<(&str, Span, Statistic)> {
    let (prefix, stat) = if let Some(prefix) = without(
        q,
        &[
            "哪一次最高",
            "哪一次最低",
            "哪次最高",
            "哪次最低",
            "最高的是第几次",
            "最低的是第几次",
            "最高和最低分别是多少",
            "最高是多少",
            "最低是多少",
            "最高值是多少",
            "最低值是多少",
        ],
    ) {
        (prefix, Statistic::Extrema)
    } else if let Some(prefix) = without(q, &["最高", "最低"]).and_then(field) {
        let stem = without(prefix, &["中哪一次", "中，哪一次", "中哪次", "中，哪次"])?;
        let (subject, span) = counted_window(stem)?;
        return Some((subject, span, Statistic::Extrema));
    } else if let Some(prefix) = without(
        q,
        &[
            "哪一次变化最大",
            "哪次变化最大",
            "哪两次相邻观测之间变化最大",
            "哪两次相邻读数变化最大",
            "最大变化幅度是多少",
        ],
    ) {
        (prefix, Statistic::LargestChange)
    } else {
        let body = without(q, &["的是第几次", "的是哪一次", "是哪一次", "是第几次"])?;
        let (prefix, value) = body
            .rsplit_once("第一次超过")
            .or_else(|| body.rsplit_once("首次超过"))?;
        (prefix, Statistic::FirstAbove(threshold(value)?))
    };
    let (subject, span) = window_before(prefix)?;
    Some((subject, span, stat))
}

fn recent_subject(stem: &str) -> Option<&str> {
    without(
        stem,
        &[
            "最近两次看到的",
            "最后两次看到的",
            "倒数第二次和最后一次的",
            "最近两次的",
            "最后两次的",
            "最近两次",
            "最后两次",
        ],
    )
}

fn subject_span(q: &str) -> Option<(&str, Span)> {
    if let Some(stem) = without(q, &["分别是多少", "各是多少", "分别多少", "各多少"])
    {
        let stem = field(stem)?;
        if let Some(subject) = recent_subject(stem) {
            return Some((subject, Span::Recent(2)));
        }
        let subject = without(
            stem,
            &[
                "第一次和最后一次看到的",
                "第一次和最后一次的",
                "最早和最后看到的",
                "最早和最后的",
                "最初和最后的",
            ],
        )?;
        return Some((subject, Span::FirstLast));
    }
    let stem = without(q, &["高还是低", "变化了多少", "相差多少"])?;
    if let Some(before) = without(
        stem,
        &["最后比最初", "最后一次比第一次", "最后比第一次看到时"],
    ) {
        return Some((field(before)?, Span::FirstLast));
    }
    if let Some(before) = without(
        stem,
        &[
            "最后一次比上一次",
            "最近一次比上一次",
            "最后一次比倒数第二次",
        ],
    ) {
        return Some((field(before)?, Span::Recent(2)));
    }
    // Without a comparison direction only a difference can be requested.
    let before = without(q, &["变化了多少", "相差多少"])?;
    Some((recent_subject(field(before)?)?, Span::Recent(2)))
}

pub(in crate::provider) fn endpoint_question(query: &str) -> Option<EpochReadings<'_>> {
    if query.len() > 144 {
        return None;
    }
    let text = query.trim();
    let q = question_body(
        text.strip_prefix("本局")
            .or_else(|| text.strip_prefix("这一局"))?,
    )?;
    let (subject, span, statistic) = match subject_span(q).or_else(|| trend(q)) {
        Some((subject, span)) => (subject, span, None),
        None => {
            let (subject, span, stat) = statistic(q).or_else(|| compare(q))?;
            (subject, span, Some(stat))
        }
    };
    let subject = subject.strip_suffix('的').unwrap_or(subject);
    if subject.split(['和', '与']).any(|part| {
        part.strip_prefix('第').unwrap_or(part).contains([
            '次', '最', '再', '先', '后', '前', '开', '关', '拿', '选', '第',
        ])
    }) {
        return None;
    }
    let (target, other) = if matches!(statistic, Some(Statistic::Compare(_))) {
        let Lookup::Pair(a, b) = pair(subject)? else {
            return None;
        };
        (a, Some(b))
    } else {
        (target(subject)?, None)
    };
    Some(EpochReadings {
        target,
        other,
        span,
        statistic,
    })
}
