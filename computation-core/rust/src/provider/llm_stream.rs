use super::{expand_step_element, StreamPlanEvent, Value};
#[path = "llm_stream_fields.rs"]
mod fields;
use fields::StreamFields;

/// One-shot counterpart of the live scanner for callers holding a snapshot.
pub fn try_extract_completed_json_string_field(buf: &str, field_name: &str) -> Option<String> {
    let mut fields = StreamFields::default();
    fields.scan(buf, false, Some(field_name));
    fields.text
}

/// Extract newly completed steps from a snapshot. The caller's counter tracks
/// raw elements (not expanded repeats); the live path retains both cursors.
pub fn extract_newly_completed_steps_from_stream(
    buf: &str,
    already_emitted_elements: &mut usize,
) -> Vec<Value> {
    let mut scanner = StepStreamScanner::default();
    let steps = scanner.extract(buf, *already_emitted_elements);
    *already_emitted_elements = (*already_emitted_elements).max(scanner.elements);
    steps
}

/// Cursor over the append-only upstream accumulation. Once the array is found,
/// a byte is scanned once, even when a string escape is split between callbacks.
#[derive(Default)]
pub(super) struct StepStreamScanner {
    fields: StreamFields,
    cursor: Option<usize>,
    element_start: usize,
    pub(super) elements: usize,
    depth: usize,
    in_string: bool,
    escaped: bool,
    needs_separator: bool,
    pub(super) done: bool,
    closed: bool,
}

impl StepStreamScanner {
    pub(super) fn is_closed(&self) -> bool {
        self.closed
    }

    pub(super) fn extract(&mut self, buf: &str, skip_elements: usize) -> Vec<Value> {
        self.fields.scan(buf, true, None);
        self.extract_with(buf, skip_elements, usize::MAX, |elem| {
            Ok(expand_step_element(elem))
        })
    }

    fn extract_with(
        &mut self,
        buf: &str,
        skip_elements: usize,
        remaining: usize,
        mut expand: impl FnMut(&Value) -> Result<Vec<Value>, &'static str>,
    ) -> Vec<Value> {
        if self.done {
            return Vec::new();
        }
        let Some(start) = self.cursor.or(self.fields.steps_start) else {
            return Vec::new();
        };
        self.cursor = Some(start);
        let mut out = Vec::new();
        for (offset, &b) in buf.as_bytes()[start..].iter().enumerate() {
            let idx = start + offset;
            self.cursor = Some(idx + 1);
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.in_string = false;
                }
                continue;
            }
            if self.depth == 0 {
                if b.is_ascii_whitespace() {
                    continue;
                }
                if self.needs_separator && b == b',' {
                    self.needs_separator = false;
                } else if !self.needs_separator && matches!(b, b'{' | b'[') {
                    self.element_start = idx;
                    self.depth = 1;
                } else {
                    self.done = true;
                    self.closed = b == b']' && (self.needs_separator || self.elements == 0);
                    break;
                }
            } else {
                match b {
                    b'"' => self.in_string = true,
                    b'{' | b'[' => self.depth += 1,
                    b'}' | b']' => {
                        self.depth -= 1;
                        if self.depth == 0 {
                            let Ok(v) =
                                serde_json::from_str::<Value>(&buf[self.element_start..=idx])
                            else {
                                self.done = true;
                                break;
                            };
                            if self.elements >= skip_elements {
                                match expand(&v) {
                                    Ok(steps) => out.extend(steps),
                                    Err(_) => {
                                        self.done = true;
                                        break;
                                    }
                                }
                            }
                            self.elements += 1;
                            self.needs_separator = true;
                            if out.len() >= remaining {
                                out.truncate(remaining);
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

#[derive(Default)]
pub(super) struct LiveStepStream {
    pub(super) scanner: StepStreamScanner,
    emitted: usize,
    notified_closed: bool,
    hold_reply: bool,
    pub(super) early_fired: bool,
}

impl LiveStepStream {
    pub(super) fn new(hold_reply: bool) -> Self {
        Self {
            hold_reply,
            ..Self::default()
        }
    }

    pub(super) fn advance(
        &mut self,
        buf: &str,
        max_steps: usize,
        expand: impl FnMut(&Value) -> Result<Vec<Value>, &'static str>,
    ) -> Option<StreamPlanEvent> {
        // A reply may follow the last action, even after we hit the step cap.
        self.scanner.fields.scan(
            buf,
            max_steps > 0,
            (!self.hold_reply).then_some("reply_text"),
        );
        if self.notified_closed {
            return None;
        }
        if max_steps == 0 {
            self.notified_closed = true;
            return Some(StreamPlanEvent::StepsClosed(Vec::new()));
        }
        let steps = self
            .scanner
            .extract_with(buf, 0, max_steps - self.emitted, expand);
        self.emitted += steps.len();
        if self.scanner.is_closed() || self.emitted >= max_steps {
            self.notified_closed = true;
            Some(StreamPlanEvent::StepsClosed(steps))
        } else if steps.is_empty() {
            None
        } else {
            Some(StreamPlanEvent::Steps(steps))
        }
    }

    pub(super) fn emit_progress(
        &mut self,
        buf: &str,
        max_steps: usize,
        expand: impl FnMut(&Value) -> Result<Vec<Value>, &'static str>,
        mut on_stream_steps: impl FnMut(StreamPlanEvent),
        mut on_early_reply: impl FnMut(&str),
    ) {
        if let Some(event) = self.advance(buf, max_steps, expand) {
            on_stream_steps(event);
        }
        if let Some(reply) = self.scanner.fields.text.take() {
            self.early_fired = true;
            on_early_reply(super::reply_prefix(&reply));
        }
    }
}
