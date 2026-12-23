//! Per-lookup reuse of strictly validated observations differing only in rev.
use crate::fx::FxHashMap;
use crate::provider::memory_observation::{
    observation_with_revision, BorrowedObservation, MAX_ROW_BYTES,
};

pub(super) enum Parsed<'a> {
    Original(Option<BorrowedObservation<'a>>),
    Repeat { rev: u64, source: usize },
}

// Only reuse the exact tail of a previously parsed envelope. Check the
// replacement integer against JSON syntax, u64 range and the whole-row limit.
// Other layouts (including escaped keys) go through the normal decoder.
fn revision_body(text: &str) -> Option<(u64, &str)> {
    if text.len() > MAX_ROW_BYTES {
        return None;
    }
    let (digits, body) = text.strip_prefix(r#"{"rev":"#)?.split_once(',')?;
    if !matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
        return None;
    }
    Some((digits.parse().ok()?, body))
}

pub(super) fn parse(records: &[String]) -> Vec<Parsed<'_>> {
    let mut known = FxHashMap::default();
    records
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let key = revision_body(text);
            if let Some((rev, body)) = key {
                if let Some(&source) = known.get(body) {
                    return Parsed::Repeat { rev, source };
                }
            }
            let row = observation_with_revision(text);
            if let (Some((_, body)), Some(_)) = (key, &row) {
                known.insert(body, i);
            }
            Parsed::Original(row)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_lookup_reuse_agrees_with_decoder_at_revision_and_size_boundaries() {
        let row =
            |digits: &str| format!(r#"{{"rev":{digits},"seen":{{"a":"x"}},"timeline":"lab"}}"#);
        let mut records: Vec<_> = [
            "1",
            "2",
            "18446744073709551615",
            "18446744073709551616",
            "0",
            "-1",
            "+2",
            "02",
            "2.0",
            "1e1",
            " 2",
            "2 ",
            "",
        ]
        .into_iter()
        .map(row)
        .collect();
        records.extend([
            row("3").replace("lab", "alt"),
            row("4").replace("\"x\"", "\"y\""),
            row("5").replace("\"seen\"", "\"rev\":6,\"seen\""),
            row("6").replace("\"seen\"", "\"rev\":6,\"seen\""),
        ]);
        let full = row("7").replace(
            "\"x\"",
            &format!("\"x{}\"", "a".repeat(MAX_ROW_BYTES - row("7").len())),
        );
        records.push(full.clone());
        records.push(full.replace(":7,", ":88,"));
        let parsed = parse(&records);
        assert!(matches!(parsed[1], Parsed::Repeat { rev: 2, source: 0 }));
        for (text, cached) in records.iter().zip(&parsed) {
            let expected = observation_with_revision(text);
            let actual = match cached {
                Parsed::Original(row) => row.as_ref().map(|v| (v.rev, &v.timeline, &v.seen)),
                Parsed::Repeat { rev, source } => {
                    let Parsed::Original(Some(v)) = &parsed[*source] else {
                        panic!("invalid reuse source")
                    };
                    Some((*rev, &v.timeline, &v.seen))
                }
            };
            assert_eq!(
                actual,
                expected.as_ref().map(|v| (v.rev, &v.timeline, &v.seen))
            );
        }
    }
}
