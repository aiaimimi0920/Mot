//! A sent frame is only a proposal until transport acknowledges it.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Needed {
    Delta,
    Full,
    Register,
}

impl OriginSdk {
    pub fn flush_dirty_sync(&self, significant_event: bool) -> bool {
        self.try_flush_dirty_sync(significant_event)
            .unwrap_or(false)
    }

    /// Ok(false) means nothing was sent; Err preserves the transport error.
    pub fn try_flush_dirty_sync(&self, significant_event: bool) -> Result<bool, String> {
        let _sender = self.send_lock.lock().unwrap();
        self.sync_locked(false, significant_event)
    }

    pub fn flush_full_sync(&self) {
        let _ = self.try_flush_full_sync();
    }

    pub fn try_flush_full_sync(&self) -> Result<(), String> {
        let _sender = self.send_lock.lock().unwrap();
        self.sync_locked(true, true).map(|_| ())
    }

    // Callers serialize frame sends, not game state updates. At most one
    // immediate repair after a stale delta; a failed full waits for a new flush.
    pub(super) fn sync_locked(&self, force_full: bool, significant: bool) -> Result<bool, String> {
        let mut full = force_full;
        loop {
            let mut st = self.state.lock().unwrap();
            full |= st.sync_needed != Needed::Delta;
            if !force_full && !st.sync_enabled && st.pending_settled.is_empty() {
                return Ok(false);
            }
            if st.sync_needed == Needed::Register {
                let cap = st.last_cap_payload.clone();
                drop(st);
                if let Some(cap) = cap {
                    (self.transport)("origin.capabilities", &cap)?;
                }
                st = self.state.lock().unwrap();
                st.sync_needed = Needed::Full;
            }
            let (brief, grants) = collect_view(&st);
            let ext = build_ext_json(&st.extensions_data);
            let digest = digest_sha256("g2a.brief.v1", &build_digest_target(&st, &brief, &ext))?;
            let mut methods = BTreeMap::new();
            let mut upserted = JsonArray::new();
            let mut removed = JsonArray::new();
            for (key, grant) in grants {
                let val = grant.to_json();
                let canon = canonicalize_utf8(&val)?;
                if full || st.last_sent_methods.get(&key) != Some(&canon) {
                    upserted.push(val);
                }
                methods.insert(key, canon);
            }
            if !full {
                for (mid, actor) in st
                    .last_sent_methods
                    .keys()
                    .filter(|k| !methods.contains_key(*k))
                {
                    removed.push(JsonValue::Object(JsonObject::from([
                        ("method_id".into(), mid.as_str().into()),
                        ("actor".into(), actor.as_str().into()),
                    ])));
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
            let rev = st.current_rev + 1;
            let count = st.pending_settled.len();
            let mut frame = JsonObject::from([
                ("slot_id".into(), self.slot_id.as_str().into()),
                ("epoch".into(), st.current_epoch.into()),
                ("rev".into(), rev.into()),
                ("mode".into(), (if full { "full" } else { "delta" }).into()),
                ("significant_event".into(), (full || significant).into()),
                ("state_brief".into(), JsonValue::Object(brief)),
                ("upserted_methods".into(), JsonValue::Array(upserted)),
                ("removed_methods".into(), JsonValue::Array(removed)),
                (
                    "settled_executions".into(),
                    JsonValue::Array(
                        st.pending_settled
                            .iter()
                            .map(OriginExecuteReply::to_json)
                            .collect(),
                    ),
                ),
            ]);
            if !full {
                frame.insert("base_rev".into(), st.current_rev.into());
            }
            append_optional_sync_fields(&st, &mut frame, ext);
            drop(st);
            let result = (self.transport)("origin.sync", &JsonValue::Object(frame));
            let mut st = self.state.lock().unwrap();
            if let Err(e) = result {
                st.metrics.frames_rejected += 1;
                if !full
                    && ["stale_context", "HTTP 409", "not_found"]
                        .iter()
                        .any(|s| e.contains(s))
                {
                    st.sync_needed = Needed::Register;
                    continue;
                }
                if full {
                    st.sync_needed = Needed::Full;
                }
                return Err(e);
            }
            st.current_rev = rev;
            st.last_brief_digest = digest;
            st.last_sent_methods = methods;
            st.pending_settled.drain(..count);
            st.metrics.frames_synced += 1;
            st.sync_needed = Needed::Delta;
            return Ok(true);
        }
    }
}
