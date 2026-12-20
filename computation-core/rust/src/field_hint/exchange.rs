//! Compare the direction of a declared co-product flow, not its yield or price.
use super::constraints::digit;
use serde_json::Value;

struct Need<'a> {
    consumer: &'a str,
    resource: &'a str,
    target: i64,
}

fn need(clause: &str) -> Option<Need<'_>> {
    let (consumer, quantity) = clause.split_once('需')?;
    let (target, unit) = digit(quantity)?;
    let resource = unit.strip_prefix('格')?.strip_suffix('量')?;
    (target > 0 && !consumer.is_empty() && matches!(resource, "冷" | "热")).then_some(Need {
        consumer,
        resource,
        target,
    })
}

pub(super) fn pick<'a>(mask: &'a [String], t: &Value, rule: &str) -> Option<Option<&'a str>> {
    let (needs, effects) = rule.split_once('。')?;
    // Recognized paired thermal demands with an exchange/disposal clause:
    // if its destination or effect cannot be verified, don't fall back to menu order.
    let (left, right) = needs.split_once('，')?;
    let (left, right) = (need(left)?, need(right)?);
    if !effects.contains("转入") && !effects.contains("排热") && !effects.contains("排冷") {
        return None;
    }
    Some((|| {
        if t["status"] != "playing"
            || t["remaining"].as_u64()? == 0
            || t["state"]["供电"].as_u64()? == 0
            || left.consumer == right.consumer
            || left.resource == right.resource
        {
            return None;
        }
        for n in [&left, &right] {
            if !(0..n.target).contains(&t["state"][n.resource].as_i64()?) {
                return None;
            }
        }
        for (primary, secondary) in [(&left, &right), (&right, &left)] {
            let (prefix, suffix, vent, exchange) = if primary.resource == "冷" {
                (
                    "制冷会把热转入",
                    "舱，单独排热则丢失。",
                    "排热制冷",
                    "热交换",
                )
            } else {
                (
                    "制热会把冷转入",
                    "舱，单独排冷则丢失。",
                    "排冷制热",
                    "冷交换",
                )
            };
            if !["共享热泵", "共享换热器"].iter().any(|source| {
                effects
                    .strip_prefix(source)
                    .and_then(|rest| rest.strip_prefix(prefix))
                    .and_then(|rest| rest.strip_prefix(secondary.consumer))
                    == Some(suffix)
            }) {
                continue;
            }
            if mask.iter().any(|c| c == vent) {
                return mask.iter().find(|c| *c == exchange).map(String::as_str);
            }
        }
        None
    })())
}
