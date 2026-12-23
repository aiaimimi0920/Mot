use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::fmt;

pub(super) const MAX_ROW_BYTES: usize = 2048;

pub(super) fn entity_identity(key: &str, value: &Value) -> bool {
    (key == "id" || key.ends_with("_id") || key.ends_with("_number"))
        && !matches!(key, "round_number" | "turn_number" | "stage_id")
        && (value
            .as_str()
            .is_some_and(|text| !text.is_empty() && text.len() <= 96)
            || value.as_u64().is_some())
}

pub(super) fn entity_key(fields: &serde_json::Map<String, Value>) -> Option<(&String, &Value)> {
    fields
        .get_key_value("id")
        .filter(|(k, v)| entity_identity(k, v))
        .or_else(|| {
            let mut ids = fields
                .iter()
                .filter(|(key, value)| entity_identity(key, value));
            let first = ids.next()?;
            ids.next().is_none().then_some(first)
        })
}

/// Zero-copy JSON value for `seen` objects during hybrid recall evidence parsing.
/// Unescaped strings and object keys borrow `&'a str` directly from the SQLite row,
/// and object entries are sorted & deduplicated (last-wins) by UTF-8 key order so
/// serialization matches `serde_json::Value` byte-for-byte.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SeenVal<'a> {
    Null,
    Bool(bool),
    Num(serde_json::Number),
    Str(Cow<'a, str>),
    Arr(Vec<SeenVal<'a>>),
    Obj(Vec<(Cow<'a, str>, SeenVal<'a>)>),
}

impl<'a> SeenVal<'a> {
    #[inline]
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_ref()),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn is_string(&self) -> bool {
        matches!(self, Self::Str(_))
    }

    #[inline]
    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Num(n) => n.as_u64(),
            _ => None,
        }
    }
}

#[inline]
pub(crate) fn seen_get<'b, 'a>(
    fields: &'b [(Cow<'a, str>, SeenVal<'a>)],
    key: &str,
) -> Option<&'b SeenVal<'a>> {
    fields
        .binary_search_by(|(k, _)| k.as_ref().cmp(key))
        .ok()
        .map(|i| &fields[i].1)
}

#[inline]
pub(crate) fn seen_get_mut<'b, 'a>(
    fields: &'b mut [(Cow<'a, str>, SeenVal<'a>)],
    key: &str,
) -> Option<&'b mut SeenVal<'a>> {
    fields
        .binary_search_by(|(k, _)| k.as_ref().cmp(key))
        .ok()
        .map(|i| &mut fields[i].1)
}

#[inline]
pub(crate) fn seen_entity_identity(key: &str, value: &SeenVal<'_>) -> bool {
    (key == "id" || key.ends_with("_id") || key.ends_with("_number"))
        && !matches!(key, "round_number" | "turn_number" | "stage_id")
        && (value
            .as_str()
            .is_some_and(|text| !text.is_empty() && text.len() <= 96)
            || value.as_u64().is_some())
}

pub(crate) fn seen_entity_key<'b, 'a>(
    fields: &'b [(Cow<'a, str>, SeenVal<'a>)],
) -> Option<(&'b str, &'b SeenVal<'a>)> {
    fields
        .binary_search_by(|(k, _)| k.as_ref().cmp("id"))
        .ok()
        .map(|i| (fields[i].0.as_ref(), &fields[i].1))
        .filter(|(k, v)| seen_entity_identity(k, v))
        .or_else(|| {
            let mut ids = fields
                .iter()
                .filter(|(key, value)| seen_entity_identity(key.as_ref(), value));
            let (k, v) = ids.next()?;
            ids.next().is_none().then_some((k.as_ref(), v))
        })
}

impl serde::Serialize for SeenVal<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::Num(n) => n.serialize(serializer),
            Self::Str(s) => serializer.serialize_str(s),
            Self::Arr(items) => items.serialize(serializer),
            Self::Obj(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (k, v) in entries {
                    map.serialize_entry(k.as_ref(), v)?;
                }
                map.end()
            }
        }
    }
}

struct BorrowedStr<'a>(Cow<'a, str>);

impl<'de: 'a, 'a> serde::Deserialize<'de> for BorrowedStr<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct StrVisitor;
        impl<'de> Visitor<'de> for StrVisitor {
            type Value = Cow<'de, str>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON string")
            }
            #[inline]
            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(Cow::Borrowed(v))
            }
            #[inline]
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Cow::Owned(v.to_owned()))
            }
            #[inline]
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(Cow::Owned(v))
            }
        }
        d.deserialize_str(StrVisitor).map(BorrowedStr)
    }
}

fn canonicalize_entries<'a>(entries: &mut Vec<(Cow<'a, str>, SeenVal<'a>)>) {
    if entries.len() <= 1 || entries.windows(2).all(|w| w[0].0 < w[1].0) {
        return;
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if entries.windows(2).any(|w| w[0].0 == w[1].0) {
        let mut write = 0usize;
        for read in 0..entries.len() {
            let dup_of_next = read + 1 < entries.len() && entries[read].0 == entries[read + 1].0;
            if !dup_of_next {
                if write != read {
                    entries.swap(write, read);
                }
                write += 1;
            }
        }
        entries.truncate(write);
    }
}

impl<'de: 'a, 'a> serde::Deserialize<'de> for SeenVal<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ValVisitor;
        impl<'de> Visitor<'de> for ValVisitor {
            type Value = SeenVal<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value")
            }
            #[inline]
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(SeenVal::Bool(v))
            }
            #[inline]
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(SeenVal::Num(v.into()))
            }
            #[inline]
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(SeenVal::Num(v.into()))
            }
            #[inline]
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(match serde_json::Number::from_f64(v) {
                    Some(n) => SeenVal::Num(n),
                    None => SeenVal::Null,
                })
            }
            #[inline]
            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(SeenVal::Str(Cow::Borrowed(v)))
            }
            #[inline]
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(SeenVal::Str(Cow::Owned(v.to_owned())))
            }
            #[inline]
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(SeenVal::Str(Cow::Owned(v)))
            }
            #[inline]
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(SeenVal::Null)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut vec = Vec::with_capacity(seq.size_hint().unwrap_or(4).min(32));
                while let Some(elem) = seq.next_element()? {
                    vec.push(elem);
                }
                Ok(SeenVal::Arr(vec))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(8).min(32));
                while let Some((BorrowedStr(k), v)) = map.next_entry()? {
                    entries.push((k, v));
                }
                canonicalize_entries(&mut entries);
                Ok(SeenVal::Obj(entries))
            }
        }
        d.deserialize_any(ValVisitor)
    }
}

struct SeenObj<'a>(Vec<(Cow<'a, str>, SeenVal<'a>)>);

impl<'de: 'a, 'a> serde::Deserialize<'de> for SeenObj<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ObjVisitor;
        impl<'de> Visitor<'de> for ObjVisitor {
            type Value = Vec<(Cow<'de, str>, SeenVal<'de>)>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(8).min(32));
                while let Some((BorrowedStr(k), v)) = map.next_entry()? {
                    entries.push((k, v));
                }
                canonicalize_entries(&mut entries);
                Ok(entries)
            }
        }
        d.deserialize_map(ObjVisitor).map(SeenObj)
    }
}

#[derive(Default)]
enum BorrowedTimeline<'a> {
    #[default]
    Missing,
    Tag(Cow<'a, str>),
    Invalid,
}

impl<'de: 'a, 'a> serde::Deserialize<'de> for BorrowedTimeline<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct TlVisitor;
        impl<'de> Visitor<'de> for TlVisitor {
            type Value = BorrowedTimeline<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value")
            }
            #[inline]
            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(if v.is_empty() {
                    BorrowedTimeline::Invalid
                } else {
                    BorrowedTimeline::Tag(Cow::Borrowed(v))
                })
            }
            #[inline]
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(if v.is_empty() {
                    BorrowedTimeline::Invalid
                } else {
                    BorrowedTimeline::Tag(Cow::Owned(v.to_owned()))
                })
            }
            #[inline]
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(if v.is_empty() {
                    BorrowedTimeline::Invalid
                } else {
                    BorrowedTimeline::Tag(Cow::Owned(v))
                })
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(BorrowedTimeline::Invalid)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(BorrowedTimeline::Invalid)
            }
        }
        d.deserialize_any(TlVisitor)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedObsEnvelope<'a> {
    rev: u64,
    #[serde(default, borrow)]
    timeline: BorrowedTimeline<'a>,
    #[serde(borrow)]
    seen: SeenObj<'a>,
}

pub(crate) fn observation_borrowed(text: &str) -> Option<(Option<Cow<'_, str>>, SeenVal<'_>)> {
    let row = observation_with_revision(text)?;
    Some((row.timeline, row.seen))
}

pub(super) struct BorrowedObservation<'a> {
    pub rev: u64,
    pub timeline: Option<Cow<'a, str>>,
    pub seen: SeenVal<'a>,
}

pub(super) fn observation_with_revision(text: &str) -> Option<BorrowedObservation<'_>> {
    let trimmed = text.trim_start();
    if text.len() > MAX_ROW_BYTES
        || !trimmed.starts_with('{')
        || !trimmed.contains("\"seen\"")
        || !trimmed.contains("\"rev\"")
    {
        return None;
    }
    let env: BorrowedObsEnvelope<'_> = serde_json::from_str(trimmed).ok()?;
    if env.rev == 0 {
        return None;
    }
    let timeline = match env.timeline {
        BorrowedTimeline::Missing => None,
        BorrowedTimeline::Tag(tag) => Some(tag),
        BorrowedTimeline::Invalid => return None,
    };
    Some(BorrowedObservation {
        rev: env.rev,
        timeline,
        seen: SeenVal::Obj(env.seen.0),
    })
}

#[derive(Default)]
enum TimelineField {
    #[default]
    Missing,
    Tag(String),
    Invalid,
}

impl<'de> serde::Deserialize<'de> for TimelineField {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if !s.is_empty() => Ok(Self::Tag(s)),
            _ => Ok(Self::Invalid),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ObsEnvelope {
    rev: u64,
    #[serde(default)]
    timeline: TimelineField,
    seen: serde_json::Map<String, Value>,
}

/// Parse the observation envelope written by capture and authorized by recall.
/// Assistant reports and outcome envelopes are not observations.
pub(super) fn observation(text: &str) -> Option<(Option<String>, Value)> {
    let trimmed = text.trim_start();
    if text.len() > MAX_ROW_BYTES
        || !trimmed.starts_with('{')
        || !trimmed.contains("\"seen\"")
        || !trimmed.contains("\"rev\"")
    {
        return None;
    }
    let env: ObsEnvelope = serde_json::from_str(trimmed).ok()?;
    if env.rev == 0 {
        return None;
    }
    let timeline = match env.timeline {
        TimelineField::Missing => None,
        TimelineField::Tag(tag) => Some(tag),
        TimelineField::Invalid => return None,
    };
    Some((timeline, Value::Object(env.seen)))
}

pub(super) fn entity_refresh(text: &str) -> Option<Value> {
    if text.len() > MAX_ROW_BYTES || !text.contains("\"entity_refresh\"") {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let fields = value.as_object()?;
    let timeline = fields.get("timeline");
    (fields.len() == 3 + usize::from(timeline.is_some())
        && timeline.is_none_or(|tag| tag.as_str().is_some_and(|tag| !tag.is_empty()))
        && value["entity_refresh"] == true
        && value["rev"].as_u64().is_some_and(|rev| rev > 0)
        && value["seen"].is_object())
    .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_observation_matches_owned_value_across_escapes_unsorted_and_duplicate_keys() {
        let cases = [
            r#"{"rev":1,"seen":{"z":"last","a":"first","nested":{"k2":2,"k1":true,"arr":[null,1,-3,2.5,"plain","esc\"quote\nline"]}}}"#,
            r#"{"rev":7,"timeline":"main","seen":{"dup":1,"keep":"ok","dup":2,"id":"gate_9","label":"琥珀 · 舱门！"}}"#,
            r#"{"rev":3,"timeline":"esc\"tl","seen":{"item_id":"m_2","count":42}}"#,
            r#"{"rev":0,"seen":{"a":1}}"#,
            r#"{"rev":2,"timeline":"","seen":{"a":1}}"#,
            r#"{"rev":2,"timeline":123,"seen":{"a":1}}"#,
            r#"{"rev":2,"seen":[1,2,3]}"#,
            r#"{"rev":2,"extra":true,"seen":{"a":1}}"#,
        ];
        for raw in cases {
            let owned = observation(raw);
            let borrowed = observation_borrowed(raw);
            assert_eq!(owned.is_some(), borrowed.is_some(), "raw={raw}");
            if let (Some((tl_a, val_a)), Some((tl_b, val_b))) = (owned, borrowed) {
                assert_eq!(tl_a.as_deref(), tl_b.as_deref(), "raw={raw}");
                assert_eq!(
                    serde_json::to_string(&val_a).unwrap(),
                    serde_json::to_string(&val_b).unwrap(),
                    "raw={raw}"
                );
            }
        }
        // Verify unescaped keys & strings actually borrow (`Cow::Borrowed`) without heap copy!
        let raw = r#"{"rev":5,"timeline":"main","seen":{"gate":"琥珀舱门","status":"locked"}}"#;
        let (tl, seen) = observation_borrowed(raw).unwrap();
        assert!(matches!(tl, Some(Cow::Borrowed("main"))));
        let SeenVal::Obj(entries) = seen else {
            panic!("expected Obj");
        };
        assert!(matches!(entries[0].0, Cow::Borrowed("gate")));
        assert!(matches!(
            entries[0].1,
            SeenVal::Str(Cow::Borrowed("琥珀舱门"))
        ));
    }
}
