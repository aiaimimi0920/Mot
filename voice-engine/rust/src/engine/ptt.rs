//! PTT command admission and final publication share a lock. Never hold it while
//! waiting on a worker, the HTTP peer, or a pipeline reply.
use super::*;

impl VoiceEngine {
    // The in-process recorder has a reserved empty id; HTTP always supplies a nonempty id.
    pub fn ptt_start(&self) -> Result<Value, String> {
        self.start_capture("")
    }

    pub fn ptt_stop(&self) -> Result<Value, String> {
        self.stop_capture("")
    }

    pub fn ptt_cancel(&self) -> Result<Value, String> {
        self.cancel_capture("")
    }

    pub(crate) fn start_capture(&self, id: &str) -> Result<Value, String> {
        let mut owner = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
        if !self.current_config().vad.voice_input_enabled {
            return Err("voice_input_disabled".into());
        }
        if owner.is_some() {
            return Err("ptt_busy".into());
        }
        let capture_id = Arc::<str>::from(id);
        let barged = self.speaker.stop_immediately();
        if barged {
            self.record_scoped_barge_in("push_to_talk", Some(id));
        }
        self.pipeline_tx
            .send(PipelineMsg::PttStart {
                barged,
                capture_id: Arc::clone(&capture_id),
            })
            .map_err(|_| "voice_pipeline_closed")?;
        *owner = Some(capture_id);
        Ok(json!({
            "ok": true, "capturing": true, "capture_mode": "push_to_talk",
            "barge_in_triggered": barged, "capture_id": id,
        }))
    }

    pub(crate) fn stop_capture(&self, id: &str) -> Result<Value, String> {
        let (tx, rx) = mpsc::channel();
        let capture_id = {
            let owner = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
            let Some(current) = owner.as_ref() else {
                return Ok(json!({"ok":true, "empty":true, "text":"", "capture_id":id}));
            };
            if &**current != id {
                return Err("ptt_owner_mismatch".into());
            }
            self.pipeline_tx
                .send(PipelineMsg::PttStop {
                    reply_tx: tx,
                    #[cfg(test)]
                    enqueued: Instant::now(),
                })
                .map_err(|_| "voice_pipeline_closed")?;
            Arc::clone(current)
        };
        match rx.recv_timeout(Duration::from_secs(12)) {
            Ok(result) => result,
            Err(_) => {
                self.expire_ptt(&capture_id);
                Err("ptt_finalize_timeout".into())
            }
        }
    }

    pub(crate) fn cancel_capture(&self, id: &str) -> Result<Value, String> {
        let mut owner = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
        if owner.as_deref() == Some(id) {
            *owner = None;
            self.pipeline_tx
                .send(PipelineMsg::PttCancel)
                .map_err(|_| "voice_pipeline_closed")?;
        }
        Ok(json!({"ok": true, "canceled": true, "capture_id": id}))
    }

    pub(super) fn ptt_is_current(&self, id: &Arc<str>) -> bool {
        self.ptt
            .lock()
            .expect("PTT lock poisoned")
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, id))
    }

    pub(super) fn expire_ptt(&self, id: &Arc<str>) {
        let mut owner = self.ptt.lock().expect("PTT lock poisoned");
        if owner
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, id))
        {
            *owner = None;
            self.notify_ptt_expired(id);
        }
    }

    // Called with the owner lock held, before another PTT start can be admitted.
    pub(super) fn notify_ptt_expired(&self, id: &str) {
        self.clear_capture_telemetry();
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            capture_id: Some(id.to_string()),
            kind: "ptt_expired".into(),
            text: None,
            trigger_mode: Some("push_to_talk".into()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: None,
        });
    }

    pub(super) fn settle_ptt(
        &self,
        id: &Arc<str>,
        started: Instant,
        result: Result<(String, String, bool), String>,
    ) -> Result<Value, String> {
        let mut owner = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
        if !owner
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, id))
        {
            self.clear_capture_telemetry();
            return Ok(
                json!({"ok":true, "empty":true, "text":"", "canceled":true, "capture_id":&**id}),
            );
        }
        *owner = None;
        let (text, engine, barged) = result.inspect_err(|_| self.clear_capture_telemetry())?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let ev = self.commit_final_utterance(
            &text,
            "push_to_talk",
            &engine,
            barged,
            elapsed_ms,
            Some(id),
        );
        Ok(json!({
            "ok":true, "text":text, "asr_engine":engine, "capture_id":&**id,
            "barge_in_triggered":barged, "latency_ms":elapsed_ms, "event_seq":ev.map(|e| e.seq),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_disable_retire_inflight_finals_even_after_reenable() {
        let mut cfg = VoiceServiceConfig::default();
        cfg.vad.voice_input_enabled = true;
        let (tx, _rx) = mpsc::channel();
        let engine = VoiceEngine::unstarted(None, cfg, tx);
        let result = || Ok(("向右走".into(), "fixture".into(), false));
        for disable in [false, true] {
            engine.start_capture("first").unwrap();
            let id = engine.ptt.lock().unwrap().clone().unwrap();
            assert_eq!(engine.start_capture("second").unwrap_err(), "ptt_busy");
            assert_eq!(
                engine.stop_capture("second").unwrap_err(),
                "ptt_owner_mismatch"
            );
            if disable {
                engine.update_mode(&json!({"mode":"off"})).unwrap();
                engine.update_mode(&json!({"mode":"ptt"})).unwrap();
            } else {
                engine.cancel_capture("first").unwrap();
            }
            engine.start_capture("first").unwrap();
            let next = engine.ptt.lock().unwrap().clone().unwrap();
            let late = engine.settle_ptt(&id, Instant::now(), result()).unwrap();
            assert_eq!(late["canceled"], true);
            assert_eq!(late["text"], "");
            assert!(engine.ptt_is_current(&next));
            engine.expire_ptt(&next);
        }
        assert_eq!(engine.telemetry.lock().unwrap().total_utterances, 0);
        engine.start_capture("second").unwrap();
        engine.cancel_capture("first").unwrap();
        let id = engine.ptt.lock().unwrap().clone().unwrap();
        let reply = engine.settle_ptt(&id, Instant::now(), result()).unwrap();
        assert_eq!(reply["text"], "向右走");
        let events = engine.events.lock().unwrap();
        let finals = events
            .1
            .iter()
            .filter(|e| e.kind == "asr_final")
            .collect::<Vec<_>>();
        assert_eq!(finals.len(), 1);
        assert_eq!(finals[0].capture_id.as_deref(), Some("second"));
        assert_eq!(reply["event_seq"], finals[0].seq);
    }
}
