//! Responses text and transport have different lifetimes. The planner can
//! consume a completed output while the caller continues reading usage.
use super::{extract_clean_json_payload, extract_responses_text_from_obj, Value};

// Full snapshots are available before any step is published. The incremental
// scanner would take the first `steps`, whereas serde_json keeps the last.
fn check_snapshot(text: &str) -> Result<(), &'static str> {
    let cleaned = extract_clean_json_payload(text).map_err(|_| "ai_plan_not_json")?;
    match g2a_origin::jcs::parse_strict_json(cleaned) {
        Ok(g2a_origin::jcs::JsonValue::Object(_)) => Ok(()),
        _ => Err("ai_plan_not_json"),
    }
}

#[derive(Default)]
pub(super) struct Text {
    buffer: String,
    fallback: Option<String>,
    sealed: bool,
}

impl Text {
    pub(super) fn push(&mut self, event: &Value) -> Result<Option<&str>, &'static str> {
        if self.sealed {
            return Ok(None);
        }
        let kind = event["type"].as_str().unwrap_or("");
        let response = &event["response"];
        if matches!(
            kind,
            "error" | "response.failed" | "response.incomplete" | "response.cancelled"
        ) || !event["error"].is_null()
            || !response["error"].is_null()
            || matches!(
                response["status"].as_str(),
                Some("failed" | "incomplete" | "cancelled")
            )
        {
            return Err("ai_responses_stream_unsuccessful");
        }

        let delta = match kind {
            "response.completed" => {
                // A usage-only completion can follow ordinary deltas. It has
                // no snapshot of its own and must not invalidate that stream.
                if event.get("response").is_none() && !self.buffer.trim().is_empty() {
                    self.sealed = true;
                    return Ok(None);
                }
                if !response.is_object()
                    || response.get("status").is_some_and(|s| s != "completed")
                    || !response["incomplete_details"].is_null()
                {
                    return Err("ai_invalid_responses_completion");
                }
                self.sealed = true;
                // Never replace a published delta stream with a second copy.
                if !self.buffer.trim().is_empty() {
                    return Ok(None);
                }
                let Some(full) = extract_responses_text_from_obj(response) else {
                    // An explicit empty output overrides any earlier draft.
                    if response.get("output").is_some() || response.get("output_text").is_some() {
                        self.fallback = None;
                    }
                    return Ok(None);
                };
                check_snapshot(&full)?;
                self.buffer = full;
                self.fallback = None;
                return Ok(Some(&self.buffer));
            }
            "response.output_text.done" => {
                // This closes just one part. A later aggregate can supersede it.
                if self.buffer.trim().is_empty() {
                    self.fallback = event["text"].as_str().map(str::to_owned);
                }
                return Ok(None);
            }
            "response.output_text.delta" | "response.content_part.delta" => event["delta"]
                .as_str()
                .or_else(|| event["delta"]["text"].as_str()),
            _ => {
                // Untyped compatibility envelopes are not completion signals.
                if event.get("type").is_none()
                    && response.is_object()
                    && response.get("status").is_none_or(|s| s == "completed")
                    && response["incomplete_details"].is_null()
                    && self.buffer.trim().is_empty()
                {
                    if let Some(full) = extract_responses_text_from_obj(response) {
                        self.fallback = Some(full);
                    }
                }
                event["choices"][0]["delta"]["content"].as_str()
            }
        };
        let Some(delta) = delta.filter(|d| !d.is_empty()) else {
            return Ok(None);
        };
        self.buffer.push_str(delta);
        Ok(Some(&self.buffer))
    }

    pub(super) fn finish(mut self, progress: &mut dyn FnMut(&str)) -> Result<String, &'static str> {
        if self.buffer.trim().is_empty() {
            // A lone text part or untyped envelope keeps its end-of-stream
            // fallback. It must never trigger the early completion path.
            self.buffer = self
                .fallback
                .filter(|s| !s.trim().is_empty())
                .ok_or("ai_empty_responses_stream")?;
            check_snapshot(&self.buffer)?;
            progress(&self.buffer);
        }
        Ok(self.buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLAN: &str = r##"{"steps":[["#01"]]}"##;

    #[test]
    fn responses_snapshots_and_unsuccessful_outputs_never_release_a_plan() {
        for kind in ["response.created", "response.in_progress"] {
            let mut text = Text::default();
            assert_eq!(
                text.push(&json!({"type":kind,"response":{"output_text":PLAN}})),
                Ok(None)
            );
            assert!(text.finish(&mut |_| unreachable!()).is_err());
        }
        for event in [
            json!({"type":"response.failed","response":{"output_text":PLAN}}),
            json!({"type":"response.incomplete","response":{"output_text":PLAN}}),
            json!({"type":"error"}),
            json!({"type":"response.completed","response":{"status":"in_progress","output_text":PLAN}}),
            json!({"type":"response.completed","response":{"error":{"message":"failure"},"output_text":PLAN}}),
            json!({"type":"response.completed","response":{"output_text":&PLAN[..PLAN.len()-1]}}),
            json!({"type":"response.completed","response":{"output_text":r##"{"steps":[["#01"]],"steps":[]}"##}}),
        ] {
            let mut text = Text::default();
            assert_eq!(
                text.push(&json!({"type":"response.output_text.done","text":PLAN})),
                Ok(None)
            );
            assert!(text.push(&event).is_err(), "{event}");
        }
    }

    #[test]
    fn responses_untyped_snapshot_waits_for_eof_and_real_deltas_win() {
        let envelope = json!({"response":{"output_text":PLAN}});
        let mut text = Text::default();
        assert_eq!(text.push(&envelope), Ok(None));
        let mut seen = Vec::new();
        assert_eq!(text.finish(&mut |s| seen.push(s.to_owned())).unwrap(), PLAN);
        assert_eq!(seen, [PLAN]);

        let mut text = Text::default();
        assert_eq!(text.push(&envelope), Ok(None));
        let other = r#"{"steps":[]}"#;
        assert_eq!(
            text.push(&json!({"choices":[{"delta":{"content":other}}]})),
            Ok(Some(other))
        );
        assert_eq!(
            text.push(&json!({"type":"response.completed","usage":{"total_tokens":9}})),
            Ok(None)
        );
        assert_eq!(text.finish(&mut |_| unreachable!()).unwrap(), other);
    }

    #[test]
    fn responses_aggregate_cannot_execute_reasoning_or_echoed_input() {
        let mut text = Text::default();
        let event = json!({"type":"response.completed","response":{"output":[
            {"type":"reasoning", "content":[{"text":"draft"}]},
            {"type":"message", "role":"user", "content":[{"text":"echo"}]},
            {"status":"incomplete", "content":[{"text":"partial"}]},
            {"type":"message","role":"assistant","content":[
                {"type":"reasoning_text","text":"scratch"}, {"type":"output_text","text":PLAN}
            ]}
        ]}});
        assert_eq!(text.push(&event), Ok(Some(PLAN)));
        assert_eq!(text.finish(&mut |_| unreachable!()).unwrap(), PLAN);
    }

    #[test]
    fn responses_whitespace_and_legacy_parts_do_not_duplicate_output() {
        let mut text = Text::default();
        assert_eq!(
            text.push(&json!({"type":"response.content_part.delta","delta":{"text":"  "}})),
            Ok(Some("  "))
        );
        let done = json!({"type":"response.completed","response":{"output_text":PLAN}});
        assert_eq!(text.push(&done), Ok(Some(PLAN)));
        assert_eq!(text.push(&done), Ok(None));
        assert_eq!(text.finish(&mut |_| unreachable!()).unwrap(), PLAN);
        for empty in [false, true] {
            let mut text = Text::default();
            assert_eq!(
                text.push(&json!({"type":"response.output_text.done","text":PLAN})),
                Ok(None)
            );
            if empty {
                assert_eq!(
                    text.push(&json!({"type":"response.completed","response":{"output":[]}})),
                    Ok(None)
                );
                assert!(text.finish(&mut |_| unreachable!()).is_err());
            } else {
                let mut calls = vec![];
                assert_eq!(
                    text.finish(&mut |s| calls.push(s.to_owned())).unwrap(),
                    PLAN
                );
                assert_eq!(calls, [PLAN]);
            }
        }
    }
}
