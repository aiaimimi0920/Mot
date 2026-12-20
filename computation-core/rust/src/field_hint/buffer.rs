//! Current direction in a bounded transfer, not a forecast of batch size.
use super::constraints::digit;
use serde_json::Value;

pub(super) fn pick<'a>(
    text: &str,
    t: &Value,
    legal: &'a [String],
) -> Option<(&'a str, &'static str, Option<(&'static str, i64)>)> {
    let (total, rest) = digit(text.strip_prefix("上游有")?)?;
    let (unit, rest) = rest.split_once("，缓冲")?;
    let (vessel, rest) = rest.split_once("只容")?;
    let (source_key, dest_key) = match vessel {
        "池" => ("上池", "末池"),
        "仓" => ("上仓", "末仓"),
        "槽" => ("上槽", "末槽"),
        _ => return None,
    };
    let (cap, rest) = digit(rest)?;
    let (noun, tail) = rest
        .strip_prefix(unit)?
        .strip_prefix("。交替进排")?
        .split_once('把')?;
    let (goal, tail) = digit(tail)?;
    if !matches!(unit, "桶" | "袋" | "箱")
        || !matches!(noun, "泵" | "闸" | "阀")
        || tail
            .strip_prefix(unit)?
            .strip_prefix("送入")?
            .strip_prefix(dest_key)?
            != "。"
        || total != goal
        || total == 0
        || cap == 0
        || t["status"] != "playing"
        || t["remaining"].as_u64()? == 0
    {
        return None;
    }
    let state = t["state"].as_object()?;
    let meter = |k: &str| state.get(k)?.as_i64().filter(|n| (0..=total).contains(n));
    let buffered = meter("缓冲")?;
    let source = meter(source_key)?;
    let delivered = meter(dest_key)?;
    if state.len() != 3
        || buffered > cap
        || buffered + source + delivered != total
        || delivered == goal
    {
        return None;
    }
    // Prefer advancing existing stock. Never infer a quantity from a label;
    // with an empty buffer, intake is a direction, not a promise it fits.
    let (direction, reason) = if buffered == 0 {
        ("进", "public_buffer_empty")
    } else if buffered == cap {
        ("排", "public_buffer_full")
    } else {
        ("排", "public_buffer_stock")
    };
    let choice = legal
        .iter()
        .find(|s| s.strip_prefix(direction) == Some(noun))?;
    Some((choice, reason, Some(("缓冲", buffered))))
}
