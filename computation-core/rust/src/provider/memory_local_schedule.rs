use super::{numeric_pattern, BATCH};
use std::{collections::HashSet, time::Duration};

const COLD_WINDOW: usize = 5 * BATCH;
const MAX_ADVANCED_PER_BATCH: usize = 2;
pub(super) const FRONTIER_PREFIX: usize = 6 * BATCH;

pub(super) fn frontier_has_time(left: Duration, full_time: Duration) -> bool {
    // Keep the contiguous batch unless it is very unlikely to finish. Do
    // not send even the small request when the shared deadline is imminent.
    left >= Duration::from_millis(55) && left * 4 < full_time * 3
}

pub(in crate::provider) fn frontier_probe<'a>(queue: &[&'a str]) -> Vec<&'a str> {
    let mut seen: HashSet<_> = queue[..FRONTIER_PREFIX]
        .iter()
        .map(|text| numeric_pattern(text))
        .collect();
    queue[FRONTIER_PREFIX + BATCH..]
        .iter()
        .copied()
        .filter(|text| seen.insert(numeric_pattern(text)))
        .take(4)
        .collect()
}

/// Avoid betting all of the remaining time on a full response when the
/// completed batches suggest that only a prefix can finish.
pub(super) fn timed_batch_size(pending: usize, left: Duration, full_time: Duration) -> usize {
    let size = pending.min(BATCH);
    // Keep the full request when it could plausibly fit despite modest
    // timing variance. Only split when the time shortfall is meaningful.
    if size <= 4 || left >= full_time * (size as u32 * 85) / (BATCH as u32 * 100) {
        return size;
    }
    // Keep requests meaningful, even when the response time is noisy. A
    // timed-out request is not retried; completed prefixes still count.
    for candidate in [8, 6] {
        if candidate < size && left >= full_time * candidate as u32 / BATCH as u32 {
            return candidate;
        }
    }
    4
}

pub(in crate::provider) fn prioritize_cold_batches(order: &mut [&str]) {
    // Promote new templates across batches, but keep the exact enrolled set at
    // the end of the window. Numeric variants are deferred, not discarded.
    let order_len = order.len().min(COLD_WINDOW);
    let mut seen = HashSet::new();
    let fresh: Vec<_> = order[..order_len]
        .iter()
        .map(|text| seen.insert(numeric_pattern(text)))
        .collect();
    let mut donor = 0;
    for (i, batch) in fresh.chunks(BATCH).enumerate() {
        let start = i * BATCH;
        donor = donor.max(start + batch.len());
        for repeat in batch
            .iter()
            .enumerate()
            .filter_map(|(j, &new)| (!new).then_some(start + j))
            .take(MAX_ADVANCED_PER_BATCH)
        {
            let Some(j) = (donor..order_len).find(|&j| fresh[j]) else {
                return;
            };
            order.swap(repeat, j);
            donor = j + 1;
        }
    }
}

#[cfg(test)]
#[test]
fn memory_local_cold_schedule_advances_at_most_two_templates_and_retains_all_values() {
    let input: Vec<_> = (0..84)
        .map(|i| match i {
            12 => "north chamber: 18 kPa".to_string(),
            13 => "return the borrowed badge".to_string(),
            14 => "disable spoken hints".to_string(),
            30 => "north chamber: 48 kPa".to_string(),
            60 => "sealed archive".to_string(),
            _ => format!("daily weather reading {i}"),
        })
        .collect();
    let base: Vec<_> = input.iter().map(String::as_str).collect();
    let mut scheduled = base.clone();
    prioritize_cold_batches(&mut scheduled);
    assert_eq!(&scheduled[..4], &[base[0], base[12], base[13], base[3]]);
    assert_eq!(&scheduled[12..15], &[base[1], base[2], base[14]]);
    assert_eq!(&base[COLD_WINDOW..], &scheduled[COLD_WINDOW..]);
    let mut sorted = scheduled;
    sorted.sort_unstable();
    let mut base = base;
    base.sort_unstable();
    assert_eq!(base, sorted);
}

#[cfg(test)]
#[test]
fn memory_local_timed_batch_size_preserves_orderable_prefix_and_bounds() {
    let ms = Duration::from_millis;
    let full = ms(300);
    assert_eq!(timed_batch_size(96, ms(300), full), 12);
    assert_eq!(timed_batch_size(12, ms(260), full), 12);
    assert_eq!(timed_batch_size(12, ms(250), full), 8);
    assert_eq!(timed_batch_size(12, ms(175), full), 6);
    assert_eq!(timed_batch_size(12, ms(100), full), 4);
    assert_eq!(timed_batch_size(8, ms(205), full), 8);
    assert_eq!(timed_batch_size(3, ms(10), full), 3);
    assert_eq!(timed_batch_size(0, ms(10), full), 0);
}

#[cfg(test)]
#[test]
fn memory_local_frontier_keeps_contiguous_work_and_skips_known_templates() {
    let ms = Duration::from_millis;
    assert!(!frontier_has_time(ms(54), ms(300)));
    assert!(frontier_has_time(ms(210), ms(300)));
    assert!(!frontier_has_time(ms(225), ms(300)));
    assert!(!frontier_has_time(ms(100), Duration::ZERO));
    let mut queue: Vec<_> = (0..96).map(|i| format!("temperature sample {i}")).collect();
    queue[84] = "unread door letter 7".into();
    queue[85] = "unread door letter 9".into();
    queue[89] = "hidden gate badge".into();
    queue[95] = "night ferry landing".into();
    let docs: Vec<_> = queue.iter().map(String::as_str).collect();
    assert_eq!(
        frontier_probe(&docs),
        [
            "unread door letter 7",
            "hidden gate badge",
            "night ferry landing"
        ],
    );
}
