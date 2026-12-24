//! Attach authoritative SQLite timeline tags to recalled records.
use serde_json::{json, Value};

fn scan_plain_str(b: &[u8], start: usize) -> Option<(&[u8], usize)> {
    if b.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'"' => return Some((&b[start + 1..i], i + 1)),
            0..=0x1f | b'\\' => return None,
            _ => (),
        }
        i += 1;
    }
    None
}

fn scan_canonical_json<'a>(
    b: &'a [u8],
    start: usize,
    depth: usize,
    timeline: &mut Option<&'a [u8]>,
) -> Option<usize> {
    if depth > 16 || start >= b.len() {
        return None;
    }
    match b[start] {
        b'{' => {
            if b.get(start + 1) == Some(&b'}') {
                return (depth > 0).then_some(start + 2);
            }
            let mut pos = start + 1;
            let mut prev_key: Option<&[u8]> = None;
            loop {
                let (key, after_key) = scan_plain_str(b, pos)?;
                if prev_key.is_some_and(|prev| prev >= key) {
                    return None;
                }
                prev_key = Some(key);
                if b.get(after_key) != Some(&b':') {
                    return None;
                }
                if depth == 0 && key >= b"timeline".as_slice() {
                    // A canonical envelope can already contain the stored tag.
                    // Accept only a final, plain top-level string, never a suffix
                    // match inside an unrelated object or a duplicate key.
                    let (tag, end) = scan_plain_str(b, after_key + 1)?;
                    if key != b"timeline" || b.get(end) != Some(&b'}') {
                        return None;
                    }
                    *timeline = Some(tag);
                    return Some(end + 1);
                }
                pos = scan_canonical_json(b, after_key + 1, depth + 1, timeline)?;
                match b.get(pos)? {
                    b',' => {
                        pos += 1;
                        if b.get(pos) != Some(&b'"') {
                            return None;
                        }
                    }
                    b'}' => return Some(pos + 1),
                    _ => return None,
                }
            }
        }
        b'[' => {
            if b.get(start + 1) == Some(&b']') {
                return Some(start + 2);
            }
            let mut pos = start + 1;
            loop {
                pos = scan_canonical_json(b, pos, depth + 1, timeline)?;
                match b.get(pos)? {
                    b',' => {
                        pos += 1;
                        if b.get(pos) == Some(&b']') {
                            return None;
                        }
                    }
                    b']' => return Some(pos + 1),
                    _ => return None,
                }
            }
        }
        b'"' => scan_plain_str(b, start).map(|(_, next)| next),
        b't' => b[start..].starts_with(b"true").then_some(start + 4),
        b'f' => b[start..].starts_with(b"false").then_some(start + 5),
        b'n' => b[start..].starts_with(b"null").then_some(start + 4),
        b'-' | b'0'..=b'9' => {
            let mut pos = start;
            let neg = b[pos] == b'-';
            if neg {
                pos += 1;
            }
            let first = *b.get(pos)?;
            if first == b'0' {
                if neg {
                    return None;
                }
                pos += 1;
            } else if first.is_ascii_digit() {
                let digit_start = pos;
                while pos < b.len() && b[pos].is_ascii_digit() {
                    pos += 1;
                }
                if pos - digit_start > 18 {
                    return None;
                }
            } else {
                return None;
            }
            if b.get(pos)
                .is_some_and(|c| c.is_ascii_digit() || matches!(*c, b'.' | b'e' | b'E'))
            {
                return None;
            }
            Some(pos)
        }
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
enum TagAction {
    Append,
    Keep,
    Decode,
}

fn tag_action(b: &[u8], stored: &str) -> TagAction {
    let mut timeline = None;
    if b.first() != Some(&b'{') || scan_canonical_json(b, 0, 0, &mut timeline) != Some(b.len()) {
        return TagAction::Decode;
    }
    match timeline {
        None => TagAction::Append,
        Some(tag) if tag == stored.as_bytes() => TagAction::Keep,
        Some(_) => TagAction::Decode,
    }
}

// Local to one SQLite read, after the independent visibility and outcome
// checks. Only a canonical Keep can seed a slot. Never cache a rewritten row.
#[derive(Default)]
pub(super) struct ValidatedTags {
    tails: Vec<(String, String)>,
    // Keep tiny repeating boards allocation-light. Interleaved changing
    // values can have a longer period; cap the per-read overflow as well.
    overflow: crate::fx::FxHashMap<String, String>,
}

fn plain_revision_tail(content: &str) -> Option<&str> {
    if content.len() > 2048 {
        return None;
    }
    let (rev, tail) = content.strip_prefix(r#"{"rev":"#)?.split_once(',')?;
    // Match the positive integer subset of scan_canonical_json exactly.
    (rev.len() <= 18
        && matches!(rev.as_bytes().first(), Some(b'1'..=b'9'))
        && rev.bytes().all(|b| b.is_ascii_digit()))
    .then_some(tail)
}

impl ValidatedTags {
    pub(super) fn attach(&mut self, content: &str, tag: &str) -> String {
        if !tag.is_empty() {
            if let Some(tail) = plain_revision_tail(content) {
                if self
                    .tails
                    .iter()
                    .any(|(known, stored)| known == tail && stored == tag)
                    || self.overflow.get(tail).is_some_and(|stored| stored == tag)
                {
                    return content.to_owned();
                }
                let action = tag_action(content.as_bytes(), tag);
                if action == TagAction::Keep {
                    if self.tails.len() < 4 {
                        self.tails.push((tail.to_owned(), tag.to_owned()));
                    } else if self.overflow.len() < 28 {
                        self.overflow.insert(tail.to_owned(), tag.to_owned());
                    }
                }
                return apply_tag(content, tag, action);
            }
        }
        with_timeline(content, tag)
    }
}

fn with_timeline(content: &str, tag: &str) -> String {
    if tag.is_empty() {
        return content.to_owned();
    }
    if !content.trim_start().starts_with('{') {
        #[derive(serde::Serialize)]
        struct TextNote<'a> {
            text: &'a str,
            timeline: &'a str,
        }
        return serde_json::to_string(&TextNote {
            text: content,
            timeline: tag,
        })
        .expect("serializable text note");
    }
    apply_tag(content, tag, tag_action(content.as_bytes(), tag))
}

fn apply_tag(content: &str, tag: &str, action: TagAction) -> String {
    let bytes = content.as_bytes();
    match action {
        TagAction::Keep => return content.to_owned(),
        TagAction::Decode => (),
        TagAction::Append => {
            let mut out = Vec::with_capacity(bytes.len() + tag.len() + 16);
            out.extend_from_slice(&bytes[..bytes.len() - 1]);
            out.extend_from_slice(br#","timeline":"#);
            serde_json::to_writer(&mut out, tag).expect("serializable timeline tag");
            out.push(b'}');
            return String::from_utf8(out).expect("valid UTF-8 timeline JSON");
        }
    }
    let mut observation = match serde_json::from_str::<Value>(content) {
        Ok(value @ Value::Object(_)) => value,
        _ => json!({"text": content}),
    };
    observation["timeline"] = json!(tag);
    observation.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_tag_requires_a_canonical_revision_identical_tail_and_authoritative_column() {
        let mut memo = ValidatedTags::default();
        let row = r#"{"rev":1,"seen":{"a":"雨"},"timeline":"room"}"#;
        assert_eq!(memo.attach(row, "room"), row);
        assert_eq!(memo.tails.len(), 1);
        for rev in [
            "2",
            "999999999999999999",
            "0",
            "-0",
            "01",
            "1e2",
            "+2",
            "2.0",
            " 2",
            "2 ",
            "2x",
            "18446744073709551616",
            "",
        ] {
            let changed = row.replace(":1,", &format!(":{rev},"));
            for tag in ["room", "other", ""] {
                assert_eq!(
                    memo.attach(&changed, tag),
                    with_timeline(&changed, tag),
                    "{rev} {tag}"
                );
            }
        }
        for changed in [
            row.replace("room", "other"),
            row.replace("room\"}", "room\",\"timeline\":\"other\"}"),
            row.replace("雨", "x\\n"),
            row.replace("雨", &"a".repeat(2048)),
            row.replace(",\"timeline\":\"room\"", ""),
        ] {
            assert_eq!(
                memo.attach(&changed, "room"),
                with_timeline(&changed, "room")
            );
        }
        assert_eq!(memo.tails.len(), 1);
        for i in 0..40 {
            let changed = row.replace("雨", &i.to_string());
            assert_eq!(memo.attach(&changed, "room"), changed);
            for rev in ["8", "08", "2e3"] {
                let next = changed.replace(":1,", &format!(":{rev},"));
                for tag in ["room", "other"] {
                    assert_eq!(memo.attach(&next, tag), with_timeline(&next, tag));
                }
            }
        }
        assert_eq!(memo.tails.len(), 4);
        assert_eq!(memo.overflow.len(), 28);
    }

    #[test]
    fn with_timeline_fast_path_matches_serde_value_across_edge_cases() {
        let ref_with_timeline = |content: &str, tag: &str| -> String {
            if tag.is_empty() {
                return content.to_owned();
            }
            let mut observation = match serde_json::from_str::<Value>(content) {
                Ok(value @ Value::Object(_)) => value,
                _ => json!({"text": content}),
            };
            observation["timeline"] = json!(tag);
            observation.to_string()
        };
        let cases = [
            r#"{"rev":12,"seen":{"gate":"琥珀舱门","status":"locked"}}"#,
            r#"{"entity_refresh":true,"rev":7,"seen":{"items":[1,2,true,false,null,-5,0]}}"#,
            r#"{"rev":1,"seen":{"note":"a\"b\\c\nd"}}"#,
            r#"{"rev":1,"timeline":"old"}"#,
            r#"{"rev":1,"z_last":9}"#,
            r#"{"rev":1,"seen":{"timeline":"other"},"timeline":"main"}"#,
            r#"{"rev":1,"seen":{"timeline":"main"}}"#,
            r#"{"rev":1,"timeline":"main","timeline":"other"}"#,
            r#"{"rev":1,"timeline":"main"} extra"#,
            r#"{"rev":1,"timeline":"ma\u0069n"}"#,
            r#"{"rev":1,"timeline":"main","z":0}"#,
            r#"{"rev":1,"timeline":false}"#,
            r#"{"rev":1,"seen":{"a":01},"timeline":"main"}"#,
            "{\"rev\":1,\"seen\":\"a\tb\",\"timeline\":\"main\"}",
            r#"{"b":1,"a":2}"#,
            r#"{"a":1,"a":2}"#,
            r#"{"a":-0,"b":1.50}"#,
            r#"{ "rev": 1 }"#,
            r#"{}"#,
            r#"[1,2,3]"#,
            "plain text clue",
        ];
        for (i, sample) in cases.iter().enumerate() {
            let expected = match i {
                0 | 1 | 6 => TagAction::Append,
                5 => TagAction::Keep,
                _ => TagAction::Decode,
            };
            assert_eq!(tag_action(sample.as_bytes(), "main"), expected, "{sample}");
        }
        for tag in ["", "main", "支线\"A\\B"] {
            for sample in cases {
                assert_eq!(
                    with_timeline(sample, tag),
                    ref_with_timeline(sample, tag),
                    "sample={sample} tag={tag}"
                );
            }
        }
    }
}
