use serde_json::Value;

const MAX_ROW_BYTES: usize = 2048;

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

/// Parse the observation envelope written by capture and authorized by recall.
/// Assistant reports and outcome envelopes are not observations.
pub(super) fn observation(text: &str) -> Option<(Option<String>, Value)> {
    if text.len() > MAX_ROW_BYTES {
        return None;
    }
    let Value::Object(mut record) = serde_json::from_str(text).ok()? else {
        return None;
    };
    if record.remove("rev")?.as_u64()? == 0 {
        return None;
    }
    let timeline = match record.remove("timeline") {
        Some(Value::String(tag)) if !tag.is_empty() => Some(tag),
        None => None,
        _ => return None,
    };
    let seen = record.remove("seen")?;
    (record.is_empty() && seen.is_object()).then_some((timeline, seen))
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
