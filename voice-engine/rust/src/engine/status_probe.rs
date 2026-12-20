use super::{AsrConfig, VoiceEngine, VoiceServiceConfig};
use crate::asr::{discover_local_sherpa_bundle, DiscoveredSherpaBundle};
use crate::audio_io::{probe_audio_devices, AudioDeviceReadiness};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) const STATUS_PROBE_TTL: Duration = Duration::from_secs(10);

pub(super) struct StatusProbe {
    pub(super) at: Instant,
    refreshing: bool,
    devices: AudioDeviceReadiness,
    bundle: Option<DiscoveredSherpaBundle>,
}

impl VoiceEngine {
    pub(super) fn status_probe_snapshot(
        &self,
    ) -> (
        VoiceServiceConfig,
        AudioDeviceReadiness,
        Option<DiscoveredSherpaBundle>,
    ) {
        self.status_probe_snapshot_with(probe_status)
    }

    fn status_probe_snapshot_with(
        &self,
        probe: impl FnOnce(&AsrConfig) -> StatusProbe + Send + 'static,
    ) -> (
        VoiceServiceConfig,
        AudioDeviceReadiness,
        Option<DiscoveredSherpaBundle>,
    ) {
        // Config writers acquire the cache before updating config and invalidate it.
        let mut cache = self
            .status_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cfg = self.current_config();
        if cache.is_none() {
            *cache = Some(probe(&cfg.asr));
        } else if let Some(cached) = cache.as_mut() {
            if !cached.refreshing && cached.at.elapsed() >= STATUS_PROBE_TTL {
                // A subtitle or barge-in event should not wait for audio device
                // enumeration. Use the previous metadata until a refresh completes.
                let state = Arc::clone(&self.status_probe);
                let cfg = cfg.asr.clone();
                let at = cached.at;
                match std::thread::Builder::new()
                    .name("mot-voiced-status-probe".into())
                    .spawn(move || publish_refresh(&state, at, probe(&cfg)))
                {
                    Ok(_) => cached.refreshing = true,
                    Err(e) => eprintln!("[mot-voiced] status probe refresh spawn failed ({e})"),
                }
            }
        }
        let snapshot = cache.as_ref().expect("status probe initialized");
        (cfg, snapshot.devices.clone(), snapshot.bundle.clone())
    }
}

fn probe_status(cfg: &AsrConfig) -> StatusProbe {
    #[cfg(test)]
    let started = Instant::now();
    let devices = probe_audio_devices();
    let bundle = discover_local_sherpa_bundle(
        cfg.sherpa_worker_path.as_deref(),
        cfg.sherpa_model_dir.as_deref(),
    );
    #[cfg(test)]
    crate::perf::trace_ptt_phase("device_probe", started);
    StatusProbe {
        at: Instant::now(),
        refreshing: false,
        devices,
        bundle,
    }
}

fn publish_refresh(cache: &Mutex<Option<StatusProbe>>, at: Instant, fresh: StatusProbe) {
    let mut state = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A config change clears the snapshot. Never overwrite a newer generation.
    if state.as_ref().is_some_and(|current| current.at == at) {
        *state = Some(fresh);
    }
}

#[cfg(test)]
impl StatusProbe {
    pub(super) fn fixture(input_name: &str) -> Self {
        Self {
            at: Instant::now(),
            refreshing: false,
            devices: AudioDeviceReadiness {
                input_ready: false,
                input_device_name: Some(input_name.into()),
                input_reason: None,
                available_inputs: Vec::new(),
                output_ready: false,
                output_device_name: None,
                output_reason: None,
                available_outputs: Vec::new(),
            },
            bundle: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::VoiceEvent;
    use std::sync::mpsc;

    #[test]
    fn subtitle_is_delivered_while_one_expired_probe_refresh_is_blocked() {
        let (tx, _rx) = mpsc::channel();
        let engine = VoiceEngine::unstarted(None, VoiceServiceConfig::default(), tx);
        let mut expired = StatusProbe::fixture("old");
        expired.at -= STATUS_PROBE_TTL;
        *engine.status_probe.lock().unwrap() = Some(expired);

        let (entered, entered_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let (_, previous, _) = engine.status_probe_snapshot_with(move |_| {
            entered.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(3));
            StatusProbe::fixture("new")
        });
        let timeout = Duration::from_secs(1);
        entered_rx.recv_timeout(timeout).unwrap();
        assert_eq!(previous.input_device_name.as_deref(), Some("old"));
        engine.emit_event(VoiceEvent {
            seq: 0,
            timestamp_ms: 0,
            kind: "asr_final".into(),
            capture_id: None,
            text: Some("已识别".into()),
            trigger_mode: Some("push_to_talk".into()),
            engine: None,
            barge_in: false,
            latency_ms: None,
            detail: None,
        });
        assert!(
            engine
                .status_probe
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .refreshing
        );
        let reply = engine.status_json_with_wait(0, 420);
        assert_eq!(reply["events"][0]["text"], "已识别");
        assert_eq!(reply["devices"]["input_device_name"], "old");
        release.send(()).unwrap();
        let deadline = Instant::now() + timeout;
        while engine.status_json(1)["devices"]["input_device_name"] != "new" {
            assert!(
                Instant::now() < deadline,
                "background probe never published"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn retired_refresh_cannot_repopulate_an_invalidated_or_newer_snapshot() {
        let at = Instant::now() - STATUS_PROBE_TTL;
        let cache = Mutex::new(None);
        publish_refresh(&cache, at, StatusProbe::fixture("retired"));
        assert!(cache.lock().unwrap().is_none());
        *cache.lock().unwrap() = Some(StatusProbe::fixture("configured"));
        publish_refresh(&cache, at, StatusProbe::fixture("retired"));
        let guard = cache.lock().unwrap();
        assert_eq!(
            guard.as_ref().unwrap().devices.input_device_name.as_deref(),
            Some("configured")
        );
    }
}
