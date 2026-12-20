use super::*;

#[cfg(test)]
mod route_tests;

impl VoiceEngine {
    pub fn update_config(&self, req: &Value) -> Result<Value, String> {
        self.configure_from(req, InputClient::Embedded)
    }

    pub(crate) fn configure_from(&self, req: &Value, client: InputClient) -> Result<Value, String> {
        let update = self
            .config_updates
            .lock()
            .map_err(|_| "voice_config_unavailable")?;
        let mut cfg = self.current_config();
        config::validate_patch(req, &cfg)?;
        let granting =
            req["vad"]["voice_input_enabled"] == true || req["vad"]["hands_free_enabled"] == true;
        if granting {
            update.admit(client)?;
        }

        if let Some(asr) = req.get("asr").and_then(Value::as_object) {
            if let Some(p) = asr.get("provider").and_then(Value::as_str) {
                cfg.asr.provider = p.trim().to_ascii_lowercase();
            }
            if let Some(u) = asr.get("cloud_base_url").and_then(Value::as_str) {
                cfg.asr.cloud_base_url = u.trim().to_string();
            }
            if let Some(k) = asr.get("cloud_api_key").and_then(Value::as_str) {
                if k != "__KEEP__" {
                    cfg.asr.cloud_api_key = k.trim().to_string();
                }
            }
            if let Some(m) = asr.get("cloud_model").and_then(Value::as_str) {
                if !m.trim().is_empty() {
                    cfg.asr.cloud_model = m.trim().to_string();
                }
            }
            if let Some(st) = asr.get("cloud_api_style").and_then(Value::as_str) {
                cfg.asr.cloud_api_style = st.to_string();
            }
            if let Some(lang) = asr.get("language").and_then(Value::as_str) {
                if !lang.trim().is_empty() {
                    cfg.asr.language = lang.trim().to_string();
                }
            }
        }

        let tts_update = req.get("tts").and_then(Value::as_object);
        if let Some(tts) = tts_update {
            if let Some(p) = tts.get("provider").and_then(Value::as_str) {
                cfg.tts.provider = p.trim().to_ascii_lowercase();
            }
            if let Some(en) = tts.get("enabled").and_then(Value::as_bool) {
                cfg.tts.enabled = en;
            }
            if let Some(u) = tts.get("cloud_base_url").and_then(Value::as_str) {
                cfg.tts.cloud_base_url = u.trim().to_string();
            }
            if let Some(k) = tts.get("cloud_api_key").and_then(Value::as_str) {
                if k != "__KEEP__" {
                    cfg.tts.cloud_api_key = k.trim().to_string();
                }
            }
            if let Some(m) = tts.get("cloud_model").and_then(Value::as_str) {
                if !m.trim().is_empty() {
                    cfg.tts.cloud_model = m.trim().to_string();
                }
            }
            if let Some(v) = tts.get("cloud_voice").and_then(Value::as_str) {
                if !v.trim().is_empty() {
                    cfg.tts.cloud_voice = v.trim().to_string();
                }
            }
            if let Some(sp) = tts.get("speed").and_then(Value::as_f64) {
                cfg.tts.speed = (sp as f32).clamp(0.5, 2.5);
            }
            if let Some(rt) = tts.get("local_rate").and_then(Value::as_i64) {
                cfg.tts.local_rate = (rt as i32).clamp(-6, 8);
            }
        }

        if let Some(vad) = req.get("vad").and_then(Value::as_object) {
            if let Some(hf) = vad.get("hands_free_enabled").and_then(Value::as_bool) {
                cfg.vad.hands_free_enabled = hf;
            }
            if let Some(vi) = vad.get("voice_input_enabled").and_then(Value::as_bool) {
                cfg.vad.voice_input_enabled = vi;
            }
            if let Some(bi) = vad.get("barge_in_enabled").and_then(Value::as_bool) {
                cfg.vad.barge_in_enabled = bi;
            }
            if let Some(th) = vad.get("speech_rms_threshold").and_then(Value::as_f64) {
                cfg.vad.speech_rms_threshold = (th as f32).clamp(0.004, 0.35);
            }
            if let Some(bth) = vad.get("barge_in_rms_threshold").and_then(Value::as_f64) {
                cfg.vad.barge_in_rms_threshold = (bth as f32).clamp(0.015, 0.55);
            }
            if let Some(sc) = vad.get("silence_commit_ms").and_then(Value::as_u64) {
                cfg.vad.silence_commit_ms = sc.clamp(220, 3_000);
            }
        }

        // A settings-only save is not permission to forward future microphone
        // input to another destination. An explicit grant above is socket-bound.
        let revoked = cfg.vad.voice_input_enabled
            && !granting
            && self
                .config
                .read()
                .map_err(|_| "voice_config_unavailable")?
                .asr
                .upload_changed(&cfg.asr);
        if revoked {
            cfg.vad.voice_input_enabled = false;
        }
        if !cfg.vad.voice_input_enabled {
            cfg.vad.hands_free_enabled = false;
        }
        self.apply_config(&cfg, tts_update.is_some_and(|tts| !tts.is_empty()), true)?;
        drop(update);
        let mut status = self.status_json(u64::MAX);
        if revoked {
            status["input_revoked"] = json!("asr_destination_changed");
        }
        Ok(status)
    }

    pub fn update_mode(&self, req: &Value) -> Result<Value, String> {
        self.mode_from(req, InputClient::Embedded)
    }

    pub(crate) fn mode_from(&self, req: &Value, client: InputClient) -> Result<Value, String> {
        let update = self
            .config_updates
            .lock()
            .map_err(|_| "voice_config_unavailable")?;
        let mut cfg = self.current_config();
        let persist = config::change_mode(req, &mut cfg)?;
        if cfg.vad.voice_input_enabled
            && (req.get("mode").is_some() || req["hands_free_enabled"] == true)
        {
            update.admit(client)?;
        }
        self.apply_config(&cfg, false, persist)?;

        let label = if !cfg.vad.voice_input_enabled {
            "off"
        } else if cfg.vad.hands_free_enabled {
            "dual_active"
        } else {
            "push_to_talk_only"
        };
        self.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "mode_changed".to_string(),
            capture_id: None,
            text: None,
            trigger_mode: Some(label.to_string()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: Some(format!(
                "hands_free={} tts={}",
                cfg.vad.hands_free_enabled, cfg.tts.enabled
            )),
        });
        drop(update);
        Ok(self.status_json(u64::MAX))
    }

    fn apply_config(
        &self,
        cfg: &VoiceServiceConfig,
        reset_tts_cooldown: bool,
        persist: bool,
    ) -> Result<(), String> {
        if persist {
            if let Err(err) = config::save(self.config_path.as_deref(), cfg) {
                // Disk errors must not block a request to stop listening or mute playback.
                let mut safe = self.current_config();
                safe.vad.voice_input_enabled &= cfg.vad.voice_input_enabled;
                safe.vad.hands_free_enabled &= cfg.vad.hands_free_enabled;
                safe.tts.enabled &= cfg.tts.enabled;
                self.publish_config(&safe, false)?;
                return Err(err);
            }
        }
        self.publish_config(cfg, reset_tts_cooldown)
    }

    pub(super) fn publish_config(
        &self,
        cfg: &VoiceServiceConfig,
        reset_tts_cooldown: bool,
    ) -> Result<(), String> {
        let mut ptt = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
        let route_changed;
        {
            let mut cache = self
                .status_probe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut w = self
                .config
                .write()
                .map_err(|_| "voice_config_unavailable")?;
            self.speaker.set_muted(!cfg.tts.enabled);
            if cfg.tts.enabled && w.tts.upload_changed(&cfg.tts) {
                self.speaker.stop_immediately();
            }
            if reset_tts_cooldown {
                self.local_tts.reset_cloud_cooldown();
            }
            route_changed = w.vad.voice_input_enabled && w.asr.upload_changed(&cfg.asr);
            self.apply_mic_permissions(&w.vad, &cfg.vad, route_changed);
            *w = cfg.clone();
            *cache = None;
        }
        if !cfg.vad.voice_input_enabled || route_changed {
            self.retire_capture(&mut ptt, route_changed)
        } else {
            self.sync_mic_activation()
        }
    }

    pub(super) fn retire_capture(
        &self,
        ptt: &mut Option<Arc<str>>,
        notify_expiry: bool,
    ) -> Result<(), String> {
        if let Some(id) = ptt.take() {
            if notify_expiry {
                self.notify_ptt_expired(&id);
            }
            self.pipeline_tx
                .send(PipelineMsg::PttCancel)
                .map_err(|_| "voice_pipeline_closed")?;
        }
        self.sync_mic_activation()
    }

    fn sync_mic_activation(&self) -> Result<(), String> {
        self.pipeline_tx
            .send(PipelineMsg::SyncMicActivation)
            .map_err(|_| "voice_pipeline_closed".to_string())
    }
}
