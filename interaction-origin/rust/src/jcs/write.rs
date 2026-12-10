use super::{JsonObject, JsonValue, MAX_JSON_DEPTH};
use crate::jcs_number::write_float;

pub(super) fn canonicalize(value: &JsonValue) -> Result<String, String> {
    let capacity = match value {
        JsonValue::Array(items) => items.len().saturating_mul(64),
        JsonValue::Object(fields) => fields.len().saturating_mul(64),
        JsonValue::Str(text) => text.len().saturating_add(2),
        _ => 32,
    }
    .min(64 * 1024);
    let mut writer = Writer {
        out: String::with_capacity(capacity),
        entries: Vec::new(),
    };
    writer.value(value, 0)?;
    Ok(writer.out)
}

struct Writer<'a> {
    out: String,
    entries: Vec<(&'a str, &'a JsonValue)>,
}

impl<'a> Writer<'a> {
    fn value(&mut self, value: &'a JsonValue, depth: usize) -> Result<(), String> {
        if depth > MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeds 64".to_owned());
        }
        match value {
            JsonValue::Null => self.out.push_str("null"),
            JsonValue::Bool(true) => self.out.push_str("true"),
            JsonValue::Bool(false) => self.out.push_str("false"),
            // JCS numbers use IEEE-754 binary64 even when the host stores an i64.
            JsonValue::Int(i) => write_float(&mut self.out, *i as f64)?,
            JsonValue::Float(f) => write_float(&mut self.out, *f)?,
            JsonValue::Str(s) => write_string(&mut self.out, s),
            JsonValue::Array(items) => {
                self.out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        self.out.push(',');
                    }
                    self.value(item, depth + 1)?;
                }
                self.out.push(']');
            }
            JsonValue::Object(map) => self.object(map, depth)?,
        }
        Ok(())
    }

    fn object(&mut self, map: &'a JsonObject, depth: usize) -> Result<(), String> {
        self.out.push('{');
        // The map's UTF-8 order is already correct for all-ASCII keys.
        if map.len() < 2 || map.keys().all(|key| key.is_ascii()) {
            for (index, (key, value)) in map.iter().enumerate() {
                self.entry(index == 0, key, value, depth)?;
            }
        } else {
            // Hold one slice per active object in one reusable stack. Recursing
            // appends after this slice and truncates it again on return.
            let start = self.entries.len();
            self.entries
                .extend(map.iter().map(|(k, v)| (k.as_str(), v)));
            let end = self.entries.len();
            // Object keys are unique, so stable sorting is unnecessary.
            self.entries[start..end]
                .sort_unstable_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            for index in start..end {
                let (key, value) = self.entries[index];
                self.entry(index == start, key, value, depth)?;
            }
            self.entries.truncate(start);
        }
        self.out.push('}');
        Ok(())
    }

    fn entry(
        &mut self,
        first: bool,
        key: &str,
        value: &'a JsonValue,
        depth: usize,
    ) -> Result<(), String> {
        if !first {
            self.out.push(',');
        }
        write_string(&mut self.out, key);
        self.out.push(':');
        self.value(value, depth + 1)
    }
}

fn write_string(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let mut start = 0;
    for (index, &byte) in text.as_bytes().iter().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            8 => "\\b",
            9 => "\\t",
            10 => "\\n",
            12 => "\\f",
            13 => "\\r",
            0..=31 => "\\u00",
            _ => continue,
        };
        // ASCII escapes can only occur at UTF-8 character boundaries.
        out.push_str(&text[start..index]);
        out.push_str(escape);
        if escape == "\\u00" {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 15) as usize] as char);
        }
        start = index + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jcs::{digest_sha256, parse_strict_json};
    use crate::sha256::domain_sha256_hex;

    #[test]
    fn nested_utf16_order_and_escapes_are_byte_exact() {
        let parsed = parse_strict_json(concat!(
            r#"{"p\uE000":1,"p😀":{"\uFFFF":0,"😀":["中😀/",{"z":1,"a":2}]}, "#,
            r#""\u0000":"\t\b\n\f\r\u001f\"\\","a":9007199254740991}"#
        ))
        .unwrap();
        let expected = concat!(
            r#"{"\u0000":"\t\b\n\f\r\u001f\"\\","a":9007199254740991,"#,
            "\"p😀\":{\"😀\":[\"中😀/\",{\"a\":2,\"z\":1}],\"\u{ffff}\":0},\"p\u{e000}\":1}"
        );
        assert_eq!(canonicalize(&parsed).unwrap(), expected);
        assert_eq!(
            digest_sha256("fixture.v1", &parsed).unwrap(),
            domain_sha256_hex("fixture.v1", expected.as_bytes()),
        );
    }
}
