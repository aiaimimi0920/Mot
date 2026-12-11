use super::{VadConfig, VoiceEngine};
use crate::asr::{transcribe_cloud_openai, AsrConfig, LocalSherpaSupervisor, SherpaStreamSession};
use crate::audio_io::{now_epoch_ms, MIC_FRAME_SAMPLES_16K};
use std::time::Instant;

const SHERPA_PUSH_BATCH_FRAMES: usize = 4; // 80 ms = 1,280 samples @ 16 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureKind {
    PushToTalk,
    HandsFreeVad,
}

impl CaptureKind {
    pub(super) fn allowed(self, vad: &VadConfig) -> bool {
        vad.voice_input_enabled && (self == Self::PushToTalk || vad.hands_free_enabled)
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::PushToTalk => "push_to_talk",
            Self::HandsFreeVad => "hands_free_vad",
        }
    }
}

pub(super) fn take_capture_of_kind(
    active: &mut Option<ActiveUtteranceCapture>,
    expected: CaptureKind,
) -> Option<ActiveUtteranceCapture> {
    if active.as_ref().is_some_and(|cap| cap.kind == expected) {
        active.take()
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn ptt_release_does_not_consume_vad_and_mode_off_disallows_both() {
    let mut active = Some(ActiveUtteranceCapture {
        kind: CaptureKind::HandsFreeVad,
        barge_in_triggered: false,
        started_at: Instant::now(),
        sherpa_stream: None,
        sherpa_batch_buf: Vec::new(),
        all_pcm_16k: Vec::new(),
        trailing_silence_ms: 0,
        voiced_ms: 0,
        elapsed_ms: 0,
    });
    assert!(take_capture_of_kind(&mut active, CaptureKind::PushToTalk).is_none());
    assert!(active.is_some());
    let mut vad = VadConfig::default();
    vad.voice_input_enabled = true;
    vad.hands_free_enabled = false;
    assert!(CaptureKind::PushToTalk.allowed(&vad));
    assert!(!CaptureKind::HandsFreeVad.allowed(&vad));
    vad.voice_input_enabled = false;
    assert!(!CaptureKind::PushToTalk.allowed(&vad));
}

pub(super) struct ActiveUtteranceCapture {
    pub(super) kind: CaptureKind,
    pub(super) barge_in_triggered: bool,
    pub(super) started_at: Instant,
    sherpa_stream: Option<SherpaStreamSession>,
    sherpa_batch_buf: Vec<i16>,
    pub(super) all_pcm_16k: Vec<i16>,
    pub(super) trailing_silence_ms: u64,
    pub(super) voiced_ms: u64,
    pub(super) elapsed_ms: u64,
}

#[cfg(test)]
#[test]
fn live_capture_reads_sherpa_partial_between_audio_uploads() {
    use serde_json::Value;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::Duration;
    use tungstenite::Message;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (may_send, wait_to_send) = mpsc::channel();
    let (sent, wait_until_sent) = mpsc::channel();
    let timeout = Duration::from_secs(3);
    let worker = std::thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(timeout)).unwrap();
        sock.set_write_timeout(Some(timeout)).unwrap();
        sock.set_nodelay(true).unwrap();
        let mut ws = tungstenite::accept(sock).unwrap();
        assert!(ws
            .read()
            .unwrap()
            .into_text()
            .unwrap()
            .contains("\"start\""));
        ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
            .unwrap();
        let frame: Value = serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
        assert_eq!(frame["type"], "audio");
        assert_eq!(frame["sequence"], 0);
        wait_to_send.recv_timeout(timeout).unwrap();
        ws.send(Message::Text(
            r#"{"type":"partial","text":"往右走。"}"#.into(),
        ))
        .unwrap();
        sent.send(()).unwrap();
        assert!(ws
            .read()
            .unwrap()
            .into_text()
            .unwrap()
            .contains("\"cancel\""));
    });

    let stream = SherpaStreamSession::connect(addr.port(), "test", "fixture").unwrap();
    let mut capture = ActiveUtteranceCapture {
        kind: CaptureKind::HandsFreeVad,
        barge_in_triggered: false,
        started_at: Instant::now(),
        sherpa_stream: Some(stream),
        sherpa_batch_buf: Vec::new(),
        all_pcm_16k: Vec::new(),
        trailing_silence_ms: 0,
        voiced_ms: 0,
        elapsed_ms: 0,
    };
    let pcm = [1; MIC_FRAME_SAMPLES_16K];
    for _ in 0..SHERPA_PUSH_BATCH_FRAMES {
        assert_eq!(capture.push_frame_20ms(&pcm), None);
    }
    may_send.send(()).unwrap();
    wait_until_sent.recv_timeout(timeout).unwrap();
    assert_eq!(capture.push_frame_20ms(&pcm).as_deref(), Some("往右走。"));
    assert_eq!(capture.latest_partial_text(), "往右走。");
    assert_eq!(capture.sherpa_batch_buf, pcm);
    capture.cancel();
    worker.join().unwrap();
}

impl ActiveUtteranceCapture {
    pub(super) fn start(
        sherpa: &LocalSherpaSupervisor,
        asr_cfg: &AsrConfig,
        kind: CaptureKind,
        barge_in_triggered: bool,
    ) -> Self {
        let sess_id = format!("{}-{}", kind.as_str(), now_epoch_ms());
        // Open real-time Sherpa-ONNX streaming WebSocket whenever local Sherpa is available
        // so live partial subtitles appear even if Cloud STT is also configured for finalization!
        let sherpa_stream = sherpa.open_stream(asr_cfg, &sess_id).ok();
        Self {
            kind,
            barge_in_triggered,
            started_at: Instant::now(),
            sherpa_stream,
            sherpa_batch_buf: Vec::with_capacity(MIC_FRAME_SAMPLES_16K * SHERPA_PUSH_BATCH_FRAMES),
            all_pcm_16k: Vec::with_capacity(16_000 * 4),
            trailing_silence_ms: 0,
            voiced_ms: 60,
            elapsed_ms: 0,
        }
    }

    pub(super) fn push_frame_20ms(&mut self, samples: &[i16]) -> Option<String> {
        self.all_pcm_16k.extend_from_slice(samples);
        if let Some(ref mut stream) = self.sherpa_stream {
            self.sherpa_batch_buf.extend_from_slice(samples);
            let result = if self.sherpa_batch_buf.len()
                >= MIC_FRAME_SAMPLES_16K * SHERPA_PUSH_BATCH_FRAMES
            {
                let result = stream.push_pcm16(&self.sherpa_batch_buf);
                self.sherpa_batch_buf.clear();
                result
            } else {
                stream.poll_partial()
            };
            match result {
                Ok(partial) => return partial,
                Err(e) => {
                    // A broken stream must not commit a partial transcript as final.
                    // Keep the full recording for normal cloud/batch fallback.
                    eprintln!("[mot-voiced] live Sherpa stream failed ({e})");
                    self.sherpa_stream = None;
                    self.sherpa_batch_buf.clear();
                }
            }
        }
        None
    }

    pub(super) fn latest_partial_text(&self) -> &str {
        self.sherpa_stream
            .as_ref()
            .map(SherpaStreamSession::latest_partial)
            .unwrap_or_default()
    }

    pub(super) fn finalize(
        mut self,
        engine: &VoiceEngine,
        asr_cfg: &AsrConfig,
    ) -> Result<(String, String, bool), String> {
        let route = asr_cfg.provider.trim().to_ascii_lowercase();
        let barged = self.barge_in_triggered;

        // If Cloud STT is explicitly selected (or configured in `auto` mode), try Cloud STT first
        if route == "cloud" || (route != "local" && asr_cfg.cloud_is_configured()) {
            match transcribe_cloud_openai(asr_cfg, &self.all_pcm_16k) {
                Ok((txt, eng)) => {
                    if let Some(s) = self.sherpa_stream.take() {
                        s.cancel();
                    }
                    return Ok((txt, eng, barged));
                }
                Err(e) if route == "cloud" => {
                    if let Some(s) = self.sherpa_stream.take() {
                        s.cancel();
                    }
                    return Err(e);
                }
                Err(e) => {
                    eprintln!(
                        "[mot-voiced] cloud STT failed on finalize ({e}), falling back to streaming Sherpa-ONNX"
                    );
                }
            }
        }

        if let Some(mut stream) = self.sherpa_stream.take() {
            let model_id = stream.model_id.clone();
            if let Ok(txt) = stream
                .send_pcm16(&self.sherpa_batch_buf)
                .and_then(|()| stream.finish())
            {
                return Ok((txt, format!("sherpa-onnx/{model_id}"), barged));
            }
        }

        // The cloud route was tried above. Do not retry it on the local fallback.
        let (txt, eng) =
            engine.transcribe_local_pcm(asr_cfg, &self.all_pcm_16k, self.kind.as_str(), false)?;
        Ok((txt, eng, barged))
    }

    pub(super) fn cancel(mut self) {
        if let Some(s) = self.sherpa_stream.take() {
            s.cancel();
        }
    }
}
