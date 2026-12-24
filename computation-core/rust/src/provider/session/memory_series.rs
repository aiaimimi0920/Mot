//! Prompt-only comparisons. Never store a computed result as an observation.
use super::{
    lookup_rows, members,
    request::{Comparison, Statistic},
    Member, SeenVal,
};
use serde_json::{json, Value};

pub(in crate::provider) fn observed_series(
    records: &[String],
    n: usize,
    statistic: Option<Statistic>,
) -> Option<Value> {
    let paired = matches!(statistic, Some(Statistic::Compare(_)));
    let len = if paired { n * 2 } else { n };
    let (series, rest) = records.split_at_checked(len)?;
    if lookup_rows::parse(rest).any(|r| r.revision().is_some()) {
        return None;
    }
    let parsed: Vec<_> = lookup_rows::parse(series).collect();
    let (collection, rows) = members(&parsed)?;
    let first = rows.first()?;
    let mut field = None;
    let mut values = Vec::with_capacity(len);
    for row in &rows {
        let mut numbers = row.entity.iter().filter_map(|(k, v)| match v {
            SeenVal::Num(number) if k != collection.key => Some((k.as_ref(), number)),
            _ => None,
        });
        let (key, number) = numbers.next()?;
        if (!paired && row.id != first.id)
            || numbers.next().is_some()
            || *field.get_or_insert(key) != key
        {
            return None;
        }
        // The whole i64..u64 range and every difference fit in i128. Never
        // round to a float or guess between competing numeric fields.
        values.push(
            number
                .as_u64()
                .map(i128::from)
                .or_else(|| number.as_i64().map(i128::from))?,
        );
    }
    let field = field?;
    Some(match statistic {
        Some(Statistic::Compare(metric)) => {
            return compare(metric, collection.key, field, &rows, &parsed, &values);
        }
        None => json!({
            "field":field,
            "adjacent":values.windows(2).map(|v| direction(v[0],v[1])).collect::<Vec<_>>(),
            "last_vs_first":direction(*values.first()?, *values.last()?),
        }),
        Some(Statistic::Extrema) => {
            let positions = |target: &i128| {
                values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| (v == target).then_some(i + 1))
                    .collect::<Vec<_>>()
            };
            json!({"field":field,"highest_at":positions(values.iter().max()?),"lowest_at":positions(values.iter().min()?)})
        }
        Some(Statistic::LargestChange) => {
            let changes = values.windows(2).map(|pair| pair[0].abs_diff(pair[1]));
            let max = changes.clone().max()?;
            let intervals: Vec<_> = changes
                .enumerate()
                .filter_map(|(i, magnitude)| {
                    (max != 0 && magnitude == max).then_some([i + 1, i + 2])
                })
                .collect();
            // A positive magnitude can exceed u64::MAX. Use decimal text
            // consistently instead of changing JSON types at that boundary.
            json!({"field":field,"max_abs_change":max.to_string(),"intervals":intervals})
        }
        Some(Statistic::FirstAbove(threshold)) => {
            let at = values
                .iter()
                .position(|&v| v > i128::from(threshold))
                .map(|i| i + 1);
            json!({"field":field,"threshold":threshold,"first_above":at})
        }
    })
}

fn compare(
    metric: Comparison,
    id_field: &str,
    field: &str,
    rows: &[Member<'_>],
    parsed: &[lookup_rows::Parsed<'_>],
    values: &[i128],
) -> Option<Value> {
    // Name both scores by public ID. Neither question order nor interleaving
    // determines which observation belongs to which target.
    let first = rows.first()?.id;
    let second = rows.iter().find(|r| r.id != first)?.id;
    let mut ids = [first, second];
    ids.sort_unstable();
    let mut samples = [[(0i128, 0u64); 3]; 2];
    let mut counts = [0; 2];
    for ((row, obs), &value) in rows.iter().zip(parsed).zip(values) {
        let i = ids.iter().position(|&id| id == row.id)?;
        *samples[i].get_mut(counts[i])? = (value, obs.revision()?);
        counts[i] += 1;
    }
    if counts != [3, 3] {
        return None;
    }
    let (name, prefer_min) = match metric {
        Comparison::LargestChange => ("max_abs_change", false),
        Comparison::LargestDrop => ("max_drop", false),
        Comparison::SmallerRange => ("range", true),
        Comparison::FirstAbove(_) => ("first_above_rev", true),
    };
    let scores = samples.map(|sample| {
        let [a, b, c] = sample.map(|(v, _)| v);
        match metric {
            Comparison::LargestChange => Some((a - b).abs().max((b - c).abs())),
            Comparison::LargestDrop => Some((a - b).max(b - c).max(0)),
            Comparison::SmallerRange => Some(a.max(b).max(c) - a.min(b).min(c)),
            // A later local ordinal may still precede the other window's start.
            Comparison::FirstAbove(t) => sample
                .iter()
                .find(|(v, _)| *v > i128::from(t))
                .map(|(_, rev)| i128::from(*rev)),
        }
    });
    let best = scores
        .into_iter()
        .flatten()
        .reduce(|a, b| if prefer_min { a.min(b) } else { a.max(b) });
    let mut leaders = Vec::new();
    let by_id = [0, 1].map(|i| {
        if scores[i] == best
            && best.is_some()
            && !(metric == Comparison::LargestDrop && best == Some(0))
        {
            leaders.push(ids[i]);
        }
        json!({"id":ids[i],"value":scores[i].map(|v| v.to_string())})
    });
    let mut summary =
        json!({"field":field,"id_field":id_field,"metric":name,"by_id":by_id,"leaders":leaders});
    if let Comparison::FirstAbove(t) = metric {
        summary["threshold"] = json!(t);
    }
    Some(summary)
}

fn direction(a: i128, b: i128) -> &'static str {
    match b.cmp(&a) {
        std::cmp::Ordering::Greater => "up",
        std::cmp::Ordering::Less => "down",
        std::cmp::Ordering::Equal => "same",
    }
}
