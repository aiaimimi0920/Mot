//! One game status socket owns input. Its lifetime and microphone mode changes
//! are serialized by config_updates, never by the ASR queue or a parked poll.
use super::*;

const LEASE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct State {
    epoch: u64,
    deadline: Option<Instant>,
    watching: bool,
}

pub(crate) enum InputClient {
    Embedded,
    Remote(Option<u64>),
}

impl State {
    pub(super) fn admit(&self, client: InputClient) -> Result<(), String> {
        match client {
            InputClient::Embedded => Ok(()),
            _ if self.deadline.is_none_or(|d| d <= Instant::now()) => {
                Err("voice_controller_required".into())
            }
            InputClient::Remote(epoch) if epoch != Some(self.epoch) => {
                Err("voice_controller_changed".into())
            }
            _ => Ok(()),
        }
    }

    fn revoke(&mut self, engine: &VoiceEngine, reason: &'static str) {
        self.deadline = None;
        engine.controller_wake.notify_one();
        let mut cfg = engine.current_config();
        if !cfg.vad.voice_input_enabled {
            return;
        }
        cfg.vad.voice_input_enabled = false;
        cfg.vad.hands_free_enabled = false;
        if let Err(error) = engine.publish_config(&cfg, false) {
            eprintln!("[mot-voiced] controller revocation failed: {error}");
        }
        engine.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            capture_id: None,
            kind: "mode_changed".into(),
            text: None,
            trigger_mode: Some("off".into()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: Some(reason.into()),
        });
    }
}

/// Retained across requests on exactly one authenticated HTTP connection.
/// A retired connection can neither renew nor close a successor's grant.
pub(crate) struct ControllerPoll<'a> {
    engine: &'a Arc<VoiceEngine>,
    epoch: Option<u64>,
}

impl<'a> ControllerPoll<'a> {
    pub(crate) fn new(engine: &'a Arc<VoiceEngine>) -> Self {
        Self {
            engine,
            epoch: None,
        }
    }

    pub(crate) fn renew(&mut self) -> Result<u64, &'static str> {
        let mut state = self
            .engine
            .config_updates
            .lock()
            .expect("voice updates lock poisoned");
        let now = Instant::now();
        if state.deadline.is_some_and(|d| d <= now) {
            state.revoke(self.engine, "controller_timeout");
        }
        match (self.epoch, state.deadline) {
            (None, Some(_)) => return Err("voice_controller_busy"),
            (Some(id), Some(_)) if id == state.epoch => (),
            (Some(_), _) => return Err("voice_controller_expired"),
            (None, None) => {
                if !state.watching {
                    let engine = Arc::clone(self.engine);
                    std::thread::Builder::new()
                        .name("mot-voiced-controller".into())
                        .spawn(move || engine.watch_controller())
                        .map_err(|_| "voice_controller_watch_failed")?;
                    state.watching = true;
                }
                // This is a freshness marker, never a credential or a timeout clock.
                // Avoid issuing "1" again to a platform page surviving a daemon restart.
                state.epoch = (state.epoch + 1).max(now_epoch_ms());
                self.epoch = Some(state.epoch);
            }
        }
        state.deadline = Some(now + LEASE);
        Ok(state.epoch)
    }
}

impl Drop for ControllerPoll<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.epoch {
            let mut state = self
                .engine
                .config_updates
                .lock()
                .expect("voice updates lock poisoned");
            if state.epoch == id && state.deadline.is_some() {
                state.revoke(self.engine, "controller_disconnected");
            }
        }
    }
}

impl VoiceEngine {
    /// A scene transition invalidates audio, not the user's current input choice.
    /// A command socket cannot renew the lease or affect a successor controller.
    pub(crate) fn reset_scene_input(&self, epoch: u64) -> Result<Value, String> {
        let state = self
            .config_updates
            .lock()
            .map_err(|_| "voice_config_unavailable")?;
        state.admit(InputClient::Remote(Some(epoch)))?;
        let mut ptt = self.ptt.lock().map_err(|_| "ptt_unavailable")?;
        {
            // Exclude VAD result publication until both the audio epoch and
            // the event boundary have advanced. Do not reopen the device.
            let cfg = self
                .config
                .write()
                .map_err(|_| "voice_config_unavailable")?;
            self.apply_mic_permissions(&cfg.vad, &cfg.vad, true);
        }
        self.retire_capture(&mut ptt, true)?;
        Ok(json!({
            "ok": true, "controller_epoch": epoch,
            "vad_valid_after_seq": self.vad_valid_after_seq()
        }))
    }

    pub(crate) fn controller_epoch(&self) -> Option<u64> {
        let state = self
            .config_updates
            .lock()
            .expect("voice updates lock poisoned");
        state
            .deadline
            .filter(|d| *d > Instant::now())
            .map(|_| state.epoch)
    }

    fn watch_controller(&self) {
        let mut state = self
            .config_updates
            .lock()
            .expect("voice updates lock poisoned");
        while let Some(deadline) = state.deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                state.revoke(self, "controller_timeout");
                break;
            }
            // Renewal only moves the deadline later. Recheck after each wake;
            // closing a socket wakes this thread early, even if ASR is blocked.
            state = self
                .controller_wake
                .wait_timeout(state, remaining)
                .expect("voice updates lock poisoned")
                .0;
        }
        state.watching = false;
    }

    pub(crate) fn start_http_capture(
        &self,
        id: &str,
        client: InputClient,
    ) -> Result<Value, String> {
        let state = self
            .config_updates
            .lock()
            .map_err(|_| "voice_config_unavailable")?;
        if !self.current_config().vad.voice_input_enabled {
            return Err("voice_input_disabled".into());
        }
        state.admit(client)?;
        self.start_capture(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_socket_cannot_reopen_or_revoke_replacement_input() {
        let (tx, _rx) = mpsc::channel();
        let engine = Arc::new(VoiceEngine::unstarted(
            None,
            VoiceServiceConfig::default(),
            tx,
        ));
        *engine.status_probe.lock().unwrap() = Some(StatusProbe::fixture("virtual"));
        let dual = json!({"mode":"dual"});
        let enable = |epoch| engine.mode_from(&dual, InputClient::Remote(Some(epoch)));
        let mut first = ControllerPoll::new(&engine);
        let mut next = ControllerPoll::new(&engine);
        assert_eq!(
            engine
                .mode_from(&dual, InputClient::Remote(None))
                .unwrap_err(),
            "voice_controller_required"
        );
        let id = first.renew().unwrap();
        assert_eq!(first.renew(), Ok(id));
        assert_eq!(next.renew(), Err("voice_controller_busy"));
        assert!(enable(id).is_ok());
        engine
            .start_http_capture("before", InputClient::Remote(Some(id)))
            .unwrap();
        let owner = engine.ptt.lock().unwrap().clone().unwrap();
        let previous_vad = engine.vad_epoch();
        // Expire under the same lock as renewal. A late heartbeat cannot revive it,
        // whether it or the watchdog acquires the lock first.
        engine.config_updates.lock().unwrap().deadline = Some(Instant::now());
        assert_eq!(first.renew(), Err("voice_controller_expired"));
        assert!(!engine.current_config().vad.voice_input_enabled);
        assert!(!engine.ptt_is_current(&owner));
        assert_ne!(engine.vad_epoch(), previous_vad);
        let new_id = next.renew().unwrap();
        assert_ne!(id, new_id);
        assert_eq!(enable(id).unwrap_err(), "voice_controller_changed");
        assert!(enable(new_id).is_ok());
        drop(first);
        assert!(engine.current_config().vad.hands_free_enabled);
        assert_eq!(
            engine
                .start_http_capture("stale", InputClient::Remote(Some(id)))
                .unwrap_err(),
            "voice_controller_changed"
        );
        engine
            .start_http_capture("fresh", InputClient::Remote(Some(new_id)))
            .unwrap();
        drop(next);
        assert!(!engine.current_config().vad.voice_input_enabled);
        assert!(engine.ptt.lock().unwrap().is_none());
    }

    #[test]
    fn monitoring_settings_and_off_do_not_require_or_create_a_controller() {
        let (tx, _rx) = mpsc::channel();
        let engine = VoiceEngine::unstarted(None, VoiceServiceConfig::default(), tx);
        *engine.status_probe.lock().unwrap() = Some(StatusProbe::fixture("virtual"));
        let configure = |patch| engine.configure_from(&patch, InputClient::Remote(None));
        configure(json!({"tts":{"enabled":false}})).unwrap();
        engine
            .mode_from(&json!({"mode":"off"}), InputClient::Remote(None))
            .unwrap();
        for vad in [
            json!({"voice_input_enabled":true}),
            json!({"hands_free_enabled":true}),
        ] {
            assert_eq!(
                configure(json!({"vad":vad})).unwrap_err(),
                "voice_controller_required"
            );
        }
        assert_eq!(
            engine
                .mode_from(
                    &json!({"hands_free_enabled":true}),
                    InputClient::Remote(None)
                )
                .unwrap_err(),
            "voice_controller_required"
        );
        assert!(!engine.current_config().vad.voice_input_enabled);
    }
}
