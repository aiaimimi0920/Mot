use super::*;

impl OriginSdk {
    // The caller owns sync_gate. Never hold state while invoking host code or IO.
    pub(crate) fn flush_sync_locked(&self, full: bool, significant: bool) -> Result<bool, String> {
        let modules = {
            let st = self.state.lock().unwrap();
            if !full && !st.sync_enabled && st.pending_settled.is_empty() {
                return Ok(false);
            }
            st.modules.clone()
        };
        let (brief, grants) = collect_view(&modules);
        let (frame, rev, digest, methods, settled_count, capability) = {
            let mut st = self.state.lock().unwrap();
            let ext = build_ext_json(&st.extensions_data);
            let digest = digest_sha256("g2a.brief.v1", &build_digest_target(&st, &brief, &ext))?;
            let mut methods = BTreeMap::new();
            let mut upserted = JsonArray::new();
            let mut removed = JsonArray::new();
            for (key, grant) in &grants {
                let value = grant.to_json();
                let canonical = canonicalize_utf8(&value)?;
                if full || st.last_sent_methods.get(key) != Some(&canonical) {
                    upserted.push(value);
                }
                methods.insert(key.clone(), canonical);
            }
            if !full {
                for key in st.last_sent_methods.keys() {
                    if !methods.contains_key(key) {
                        let mut entry = JsonObject::new();
                        entry.insert("method_id".into(), JsonValue::from(key.0.as_str()));
                        entry.insert("actor".into(), JsonValue::from(key.1.as_str()));
                        removed.push(JsonValue::Object(entry));
                    }
                }
                if digest == st.last_brief_digest
                    && upserted.is_empty()
                    && removed.is_empty()
                    && st.pending_settled.is_empty()
                {
                    st.metrics.zero_change_skips += 1;
                    return Ok(false);
                }
            }
            let rev = st.current_rev.checked_add(1).ok_or("revision_overflow")?;
            let settled_count = st.pending_settled.len();
            let mut frame = JsonObject::new();
            frame.insert("slot_id".into(), JsonValue::from(self.slot_id.as_str()));
            frame.insert("epoch".into(), JsonValue::from(st.current_epoch));
            frame.insert("rev".into(), JsonValue::from(rev));
            if !full {
                frame.insert("base_rev".into(), JsonValue::from(st.current_rev));
            }
            frame.insert(
                "mode".into(),
                JsonValue::from(if full { "full" } else { "delta" }),
            );
            frame.insert("significant_event".into(), JsonValue::from(significant));
            frame.insert("state_brief".into(), JsonValue::Object(brief));
            frame.insert("upserted_methods".into(), JsonValue::Array(upserted));
            frame.insert("removed_methods".into(), JsonValue::Array(removed));
            frame.insert(
                "settled_executions".into(),
                JsonValue::Array(
                    st.pending_settled
                        .iter()
                        .map(OriginExecuteReply::to_json)
                        .collect(),
                ),
            );
            append_optional_sync_fields(&st, &mut frame, ext);
            (
                JsonValue::Object(frame),
                rev,
                digest,
                methods,
                settled_count,
                st.last_cap_payload.clone(),
            )
        };
        // Fail before handing an invalid body to even an infallible custom transport.
        canonicalize_utf8(&frame)?;
        if let Err(error) = (self.transport)("origin.sync", &frame) {
            if !full && (error.contains("stale_context") || error.contains("not_found")) {
                if let Some(capability) = capability {
                    (self.transport)("origin.capabilities", &capability)?;
                }
                return self.flush_sync_locked(true, true);
            }
            return Err(error);
        }
        let mut st = self.state.lock().unwrap();
        st.current_rev = rev;
        st.last_brief_digest = digest;
        st.last_sent_methods = methods;
        st.pending_settled.drain(..settled_count);
        st.metrics.frames_synced += 1;
        Ok(true)
    }
}
