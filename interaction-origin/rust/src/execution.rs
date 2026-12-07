use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginExecuteError {
    pub code: &'static str,
    pub http_status: u16,
    pub message: String,
}

impl OriginExecuteError {
    fn new(code: &'static str, http_status: u16, message: impl Into<String>) -> Self {
        Self {
            code,
            http_status,
            message: message.into(),
        }
    }
}

impl OriginExecuteRequest {
    pub(crate) fn validate_shape(&self) -> Result<(), String> {
        if self.slot_id.trim().is_empty() || self.execution_id.trim().is_empty() || self.epoch <= 0
        {
            return Err("slot_id, execution_id and positive epoch are required".into());
        }
        match self.kind.as_str() {
            "invoke" => {
                if self
                    .method_id
                    .as_deref()
                    .map_or(true, |v| v.trim().is_empty())
                    || self.actor.as_deref().map_or(true, |v| v.trim().is_empty())
                {
                    return Err("invoke requires method_id and actor".into());
                }
            }
            "cancel" => {
                if self.method_id.is_some() || self.actor.is_some() || !self.args.is_empty() {
                    return Err("cancel requires empty args and no method_id or actor".into());
                }
            }
            "deliver_chat" => {
                if self.method_id.is_some()
                    || self.actor.is_some()
                    || self
                        .args
                        .get("audience")
                        .and_then(JsonValue::as_str)
                        .map_or(true, |v| v.trim().is_empty())
                    || self
                        .args
                        .get("text")
                        .and_then(JsonValue::as_str)
                        .map_or(true, |v| v.is_empty())
                    || self.args.get("ai_provenance").and_then(JsonValue::as_bool) != Some(true)
                {
                    return Err("deliver_chat requires audience/text, ai_provenance=true and no method_id or actor".into());
                }
            }
            _ => return Err("Unknown origin.execute kind".into()),
        }
        canonicalize_utf8(&JsonValue::Object(self.args.clone()))?;
        Ok(())
    }

    fn fingerprint(&self) -> Result<String, String> {
        let mut value = self.args.clone();
        // Nest arguments so user keys cannot overwrite identity fields.
        let args = std::mem::take(&mut value);
        value.insert("args".into(), JsonValue::Object(args));
        value.insert("kind".into(), JsonValue::from(self.kind.as_str()));
        value.insert("epoch".into(), JsonValue::from(self.epoch));
        value.insert(
            "method_id".into(),
            self.method_id
                .as_deref()
                .map(JsonValue::from)
                .unwrap_or(JsonValue::Null),
        );
        value.insert(
            "actor".into(),
            self.actor
                .as_deref()
                .map(JsonValue::from)
                .unwrap_or(JsonValue::Null),
        );
        canonicalize_utf8(&JsonValue::Object(value))
    }
}

impl OriginSdk {
    pub fn handle_origin_execute(
        &self,
        req: &OriginExecuteRequest,
    ) -> Result<OriginExecuteReply, OriginExecuteError> {
        req.validate_shape()
            .map_err(|e| OriginExecuteError::new("invalid_arguments", 400, e))?;
        if req.slot_id != self.slot_id {
            return Err(OriginExecuteError::new("not_found", 404, "Unknown slot_id"));
        }
        let fingerprint = req
            .fingerprint()
            .map_err(|e| OriginExecuteError::new("invalid_arguments", 400, e))?;
        let handler = {
            let mut st = self.state.lock().unwrap();
            if req.epoch != st.current_epoch {
                return Err(OriginExecuteError::new(
                    "stale_context",
                    409,
                    "Epoch mismatch",
                ));
            }
            if req.kind == "cancel" {
                drop(st);
                return self.cancel_in_flight_step_at_epoch(&req.execution_id, Some(req.epoch));
            }
            if let Some(previous) = st.ledger.get(&req.execution_id) {
                if previous.state == "cancelled"
                    && !st.execution_fingerprints.contains_key(&req.execution_id)
                {
                    return Ok(previous.clone());
                }
                if st.execution_fingerprints.get(&req.execution_id) != Some(&fingerprint) {
                    return Err(OriginExecuteError::new(
                        "conflict",
                        409,
                        "execution_id content mismatch",
                    ));
                }
                return Ok(previous.clone());
            }
            let handler = if req.kind == "invoke" {
                let actor = req.actor.as_deref().unwrap();
                let method = req.method_id.as_deref().unwrap();
                if !st.actors.contains_key(actor) {
                    return Err(OriginExecuteError::new("not_found", 404, "Unknown actor"));
                }
                let reg = st.capabilities.get(method).ok_or_else(|| {
                    OriginExecuteError::new("invalid_arguments", 400, "Unknown method_id")
                })?;
                if !reg
                    .def
                    .permitted_actors
                    .iter()
                    .any(|allowed| allowed == actor)
                {
                    return Err(OriginExecuteError::new(
                        "permission_denied",
                        403,
                        "Actor not permitted",
                    ));
                }
                validate_args_against_schema(&req.args, &reg.def.params_schema)
                    .map_err(|e| OriginExecuteError::new("invalid_arguments", 400, e))?;
                Some(Arc::clone(&reg.handler))
            } else {
                if self.chat_handler.is_none() {
                    return Err(OriginExecuteError::new(
                        "unsupported_capability",
                        400,
                        "No chat handler",
                    ));
                }
                None
            };
            if st.in_flight.len() >= MAX_EXECUTION_LEDGER {
                return Err(OriginExecuteError::new(
                    "resource_limit",
                    429,
                    "Too many in-flight executions",
                ));
            }
            // Reserve before invoking host code, including reentrant/concurrent duplicates.
            st.in_flight
                .insert(req.execution_id.clone(), Box::new(|| {}));
            st.execution_fingerprints
                .insert(req.execution_id.clone(), fingerprint);
            store_ledger_reply(
                &mut st,
                OriginExecuteReply {
                    execution_id: req.execution_id.clone(),
                    state: "executing".into(),
                    effect_summary: None,
                    failure_reason: None,
                },
            );
            st.metrics.steps_executed += 1;
            handler
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(handler) = handler {
                handler(req.actor.as_deref().unwrap(), &req.args, &req.execution_id)
            } else {
                self.chat_handler.as_ref().unwrap()(
                    req.args["audience"].as_str().unwrap(),
                    req.args["text"].as_str().unwrap(),
                );
                EffectOutcome::ImmediateSucceeded(JsonObject::new())
            }
        }))
        .unwrap_or_else(|_| EffectOutcome::ImmediateFailed("host_handler_panicked".into()));

        let mut cancel_after_unlock = None;
        let reply = {
            let mut st = self.state.lock().unwrap();
            // Completion/cancellation/epoch advance may have happened inside the callback.
            if !st.in_flight.contains_key(&req.execution_id) {
                if let EffectOutcome::StartedExecuting(cancel) = outcome {
                    if st.ledger.get(&req.execution_id).map(|r| r.state.as_str())
                        == Some("cancelled")
                    {
                        cancel_after_unlock = Some(cancel);
                    }
                }
                st.ledger
                    .get(&req.execution_id)
                    .cloned()
                    .unwrap_or(OriginExecuteReply {
                        execution_id: req.execution_id.clone(),
                        state: "cancelled".into(),
                        effect_summary: None,
                        failure_reason: Some("execution_no_longer_active".into()),
                    })
            } else {
                let mut reply = OriginExecuteReply {
                    execution_id: req.execution_id.clone(),
                    state: "executing".into(),
                    effect_summary: None,
                    failure_reason: None,
                };
                match outcome {
                    EffectOutcome::StartedExecuting(cancel) => {
                        st.in_flight.insert(req.execution_id.clone(), cancel);
                    }
                    EffectOutcome::ImmediateSucceeded(summary) => {
                        st.in_flight.remove(&req.execution_id);
                        reply.state = "succeeded".into();
                        reply.effect_summary = Some(summary);
                    }
                    EffectOutcome::ImmediateFailed(reason) => {
                        st.in_flight.remove(&req.execution_id);
                        reply.state = "failed".into();
                        reply.failure_reason = Some(reason);
                    }
                }
                store_ledger_reply(&mut st, reply.clone());
                reply
            }
        };
        if let Some(cancel) = cancel_after_unlock {
            cancel();
        }
        if reply.state != "executing" {
            let _ = self.flush_dirty_sync(false);
        }
        Ok(reply)
    }
}
