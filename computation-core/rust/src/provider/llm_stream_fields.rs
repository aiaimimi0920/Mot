//! Locate planner fields in the append-only upstream buffer. Only string
//! boundaries are decoded here; the finished plan still goes through serde.
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Steps,
    Text,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Prefix,
    Thinking,
    Scan,
    Colon(Field),
    Value(Field),
    Text,
    Done,
}

#[derive(Default)]
pub(super) struct StreamFields {
    pub(super) steps_start: Option<usize>,
    pub(super) text: Option<String>,
    text_seen: bool,
    phase: Phase,
    cursor: usize,
    braces: usize,
    brackets: usize,
    previous: u8,
    quote: Option<usize>,
    escaped: bool,
    needs_decode: bool,
}

impl StreamFields {
    fn start_object(&mut self, buf: &str) -> bool {
        const END: &str = "</think>";
        loop {
            if self.phase == Phase::Thinking {
                let Some(end) = buf[self.cursor..].find(END) else {
                    // Only the tail could be part of a split closing tag.
                    self.cursor = self.cursor.max(buf.len().saturating_sub(END.len() - 1));
                    while !buf.is_char_boundary(self.cursor) {
                        self.cursor += 1;
                    }
                    return false;
                };
                self.cursor += end + END.len();
                self.phase = Phase::Prefix;
            }
            let rest = buf[self.cursor..].trim_start();
            if rest.is_empty() {
                // Responses may replace a whitespace-only buffer with its final text.
                return false;
            }
            self.cursor = buf.len() - rest.len();
            if rest.starts_with("<think>") {
                self.cursor += "<think>".len();
                self.phase = Phase::Thinking;
                continue;
            }
            let body = if let Some(fenced) = rest.strip_prefix("```") {
                fenced
                    .strip_prefix("json")
                    .or_else(|| fenced.strip_prefix("JSON"))
                    .unwrap_or(fenced)
                    .trim_start()
            } else {
                rest
            };
            if !body.starts_with('{') {
                return false;
            }
            self.cursor = buf.len() - body.len() + 1;
            self.braces = 1;
            self.previous = b'{';
            self.phase = Phase::Scan;
            return true;
        }
    }

    // Unescaped strings borrow the input; escaped strings are validated once,
    // even for unrelated fields. A malformed earlier string stops live output.
    fn finish_string(&mut self, buf: &str, start: usize, key: Option<&str>, steps: bool) {
        let value = if self.needs_decode {
            let Ok(decoded) = serde_json::from_str::<String>(&buf[start..self.cursor]) else {
                self.phase = Phase::Done;
                return;
            };
            Cow::Owned(decoded)
        } else {
            Cow::Borrowed(&buf[start + 1..self.cursor - 1])
        };
        if self.phase == Phase::Text {
            let trimmed = value.trim();
            self.text = (!trimmed.is_empty()).then(|| trimmed.to_owned());
            self.text_seen = true;
            self.phase = Phase::Scan;
        } else if self.braces == 1 && self.brackets == 0 && matches!(self.previous, b'{' | b',') {
            if !self.text_seen && key == Some(value.as_ref()) {
                self.phase = Phase::Colon(Field::Text);
            } else if steps && self.steps_start.is_none() && value == "steps" {
                self.phase = Phase::Colon(Field::Steps);
            }
        }
        self.previous = b'"';
    }

    pub(super) fn scan(&mut self, buf: &str, steps: bool, key: Option<&str>) {
        let needed =
            |s: &Self| (steps && s.steps_start.is_none()) || (key.is_some() && !s.text_seen);
        if self.phase == Phase::Done || !needed(self) {
            return;
        }
        if matches!(self.phase, Phase::Prefix | Phase::Thinking) && !self.start_object(buf) {
            return;
        }
        for &b in &buf.as_bytes()[self.cursor..] {
            self.cursor += 1;
            if let Some(start) = self.quote {
                if b < 0x20 {
                    self.phase = Phase::Done;
                    return;
                } else if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                    self.needs_decode = true;
                } else if b == b'"' {
                    self.quote = None;
                    self.finish_string(buf, start, key, steps);
                    if self.phase == Phase::Done || !needed(self) {
                        return;
                    }
                }
                continue;
            }
            if b.is_ascii_whitespace() {
                continue;
            }
            match self.phase {
                Phase::Colon(field) if b == b':' => self.phase = Phase::Value(field),
                Phase::Colon(_) => {
                    self.phase = Phase::Done;
                    return;
                }
                Phase::Value(Field::Steps) => {
                    self.phase = Phase::Scan;
                    if b == b'[' {
                        self.steps_start = Some(self.cursor);
                    }
                }
                Phase::Value(Field::Text) if b == b'"' => self.phase = Phase::Text,
                Phase::Value(Field::Text) => {
                    self.text_seen = true; // null or wrong type: ignore duplicate keys
                    self.phase = Phase::Scan;
                }
                _ => {}
            }
            if !needed(self) {
                return;
            }
            match b {
                b'"' => {
                    self.quote = Some(self.cursor - 1);
                    self.needs_decode = false;
                    continue;
                }
                b'{' => self.braces += 1,
                b'[' => self.brackets += 1,
                b'}' if self.braces > 1 => self.braces -= 1,
                b']' if self.brackets > 0 => self.brackets -= 1,
                b'}' | b']' => {
                    self.phase = Phase::Done;
                    return;
                }
                _ => {}
            }
            self.previous = b;
        }
    }
}
