use super::connect_sherpa_tcp;
use crate::audio_io::TARGET_ASR_SAMPLE_RATE_HZ;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use std::fmt::Write as _;
use std::net::TcpStream;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tungstenite::{Message, WebSocket};

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SherpaServerMsg {
    Ready {},
    Partial {
        #[serde(default)]
        text: String,
    },
    Final {
        #[serde(default)]
        text: String,
    },
    #[serde(alias = "cancelled")]
    Canceled {},
    Error {
        #[serde(default)]
        message: String,
    },
}

pub(super) const SHERPA_FRAME_SAMPLES: usize = 1_280;
// In-memory batches poll for a partial once per 400ms of submitted audio.
pub(super) const SHERPA_BATCH_CHUNK_SAMPLES: usize = SHERPA_FRAME_SAMPLES * 5;
pub(super) static SHERPA_TAIL_SILENCE: [i16; 5_760] = [0; 5_760];
// The real worker reports an empty decode as this terminal error rather than
// returning an empty `final`. It must never promote a partial to a command.
const SHERPA_NO_TRANSCRIPT: &str = "sherpa-online produced no final transcript";

struct SherpaAudioFrame {
    pcm_bytes: Vec<u8>,
    text: String,
    session_suffix: String,
}

impl SherpaAudioFrame {
    fn new(session_id: &str) -> Self {
        let session_json = serde_json::to_string(session_id).expect("serializing a JSON string");
        let session_suffix = format!(",\"session_id\":{session_json},\"type\":\"audio\"}}");
        Self {
            pcm_bytes: Vec::with_capacity(SHERPA_FRAME_SAMPLES * 2),
            text: String::with_capacity(
                64 + session_suffix.len() + (SHERPA_FRAME_SAMPLES * 2).div_ceil(3) * 4,
            ),
            session_suffix,
        }
    }

    fn encode(&mut self, sequence: u64, pcm: &[i16]) -> &str {
        self.pcm_bytes.resize(pcm.len() * 2, 0);
        for (out, &sample) in self.pcm_bytes.chunks_exact_mut(2).zip(pcm) {
            out.copy_from_slice(&sample.to_le_bytes());
        }
        self.text.clear();
        self.text.push_str("{\"pcm_base64\":\"");
        // Standard Base64 is already JSON-string-safe. Append it straight into the frame.
        BASE64_STANDARD.encode_string(&self.pcm_bytes, &mut self.text);
        write!(self.text, "\",\"sequence\":{sequence}").expect("writing to a String");
        self.text.push_str(&self.session_suffix);
        &self.text
    }
}

#[cfg(test)]
fn encode_audio_frame_reference(session_id: &str, sequence: u64, pcm: &[i16]) -> String {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for &s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let b64 = BASE64_STANDARD.encode(&bytes);
    json!({
        "type": "audio",
        "session_id": session_id,
        "sequence": sequence,
        "pcm_base64": b64,
    })
    .to_string()
}

#[cfg(test)]
#[test]
#[ignore = "manual paired release benchmark"]
fn perf_module_two_sherpa_audio_frames() {
    let pcm: Vec<i16> = (0..1_280).map(|i| (i * 193 - 29_000) as i16).collect();
    let mut encoder = SherpaAudioFrame::new("fixture\"中\\雪");
    crate::perf::measure("sherpa-frames-1000", 8, || {
        for sequence in 0..1_000 {
            let frame = encoder.encode(sequence, std::hint::black_box(&pcm));
            std::hint::black_box(frame);
        }
    });
}

#[cfg(test)]
#[test]
fn sherpa_audio_encoder_matches_original_json_and_reuses_scratch() {
    let session = "quote\"/\\\r\n\t中文😀\0";
    let mut encoder = SherpaAudioFrame::new(session);
    for (sequence, pcm) in [
        (0, &[i16::MIN, -257, 0, 257, i16::MAX][..]),
        (u64::MAX, &[256, -1]),
        (2, &SHERPA_TAIL_SILENCE[..]),
        (3, &[0]),
    ] {
        assert_eq!(
            encoder.encode(sequence, pcm),
            encode_audio_frame_reference(session, sequence, pcm)
        );
    }
    let pcm_capacity = encoder.pcm_bytes.capacity();
    let text_capacity = encoder.text.capacity();
    encoder.encode(4, &SHERPA_TAIL_SILENCE);
    assert_eq!(encoder.pcm_bytes.capacity(), pcm_capacity);
    assert_eq!(encoder.text.capacity(), text_capacity);
}

/// Active real-time WebSocket streaming session connected to `talk-local-asr-sherpa.exe`.
pub struct SherpaStreamSession {
    pub(super) ready: Option<Arc<AtomicBool>>,
    canceled: bool,
    ws: WebSocket<TcpStream>,
    session_id: String,
    pub model_id: String,
    sequence: u64,
    audio_frame: SherpaAudioFrame,
    latest_partial: String,
}

impl SherpaStreamSession {
    pub fn connect(port: u16, session_id: &str, model_id: &str) -> Result<Self, String> {
        let tcp = connect_sherpa_tcp(port, Duration::from_secs(2))
            .map_err(|e| format!("sherpa_tcp_connect_failed: {e}"))?;
        Self::start_websocket(tcp, port, session_id, model_id)
    }

    pub(super) fn start_websocket(
        tcp: TcpStream,
        port: u16,
        session_id: &str,
        model_id: &str,
    ) -> Result<Self, String> {
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(4)));

        let url = format!("ws://127.0.0.1:{port}/");
        let (mut ws, _) = tungstenite::client(&url, tcp)
            .map_err(|e| format!("sherpa_ws_handshake_failed: {e}"))?;

        let start_frame = json!({
            "type": "start",
            "session_id": session_id,
            "sample_rate_hz": TARGET_ASR_SAMPLE_RATE_HZ,
            "channels": 1,
        });
        ws.send(Message::Text(start_frame.to_string().into()))
            .map_err(|e| format!("sherpa_send_start_failed: {e}"))?;

        // Wait for `ready`
        loop {
            let msg = ws
                .read()
                .map_err(|e| format!("sherpa_wait_ready_failed: {e}"))?;
            if let Message::Text(txt) = msg {
                let parsed: SherpaServerMsg = serde_json::from_str(txt.as_str())
                    .map_err(|e| format!("sherpa_invalid_ready_json: {e}"))?;
                match parsed {
                    SherpaServerMsg::Ready { .. } => break,
                    SherpaServerMsg::Error { message } => {
                        return Err(format!("sherpa_start_error: {message}"));
                    }
                    _ => {}
                }
            }
        }

        // Switch underlying TcpStream to non-blocking during live audio streaming so pushing
        // 20ms-80ms mic chunks never blocks the capture/VAD loop!
        let _ = ws.get_ref().set_nonblocking(true);

        Ok(Self {
            ready: None,
            canceled: false,
            ws,
            session_id: session_id.to_string(),
            model_id: model_id.to_string(),
            sequence: 0,
            audio_frame: SherpaAudioFrame::new(session_id),
            latest_partial: String::new(),
        })
    }

    pub fn push_pcm16(&mut self, pcm: &[i16]) -> Result<Option<String>, String> {
        self.send_pcm16(pcm)?;
        self.poll_partial()
    }

    pub(crate) fn send_pcm16(&mut self, pcm: &[i16]) -> Result<(), String> {
        if self.canceled || pcm.is_empty() {
            return Ok(());
        }
        let frame = self.audio_frame.encode(self.sequence, pcm);
        self.sequence += 1;

        let _ = self.ws.get_ref().set_nonblocking(false);
        // Tungstenite owns its message; the encoding scratch stays with the session.
        let sent = self.ws.send(Message::Text(frame.into()));
        let _ = self.ws.get_ref().set_nonblocking(true);
        sent.map_err(|e| format!("sherpa_send_audio_failed: {e}"))
    }

    // Results arrive independently of audio writes: live capture also calls this
    // between its 80 ms uploads instead of leaving ready subtitles in the socket.
    pub(crate) fn poll_partial(&mut self) -> Result<Option<String>, String> {
        if self.canceled {
            return Ok(None);
        }
        let mut updated: Option<String> = None;
        loop {
            match self.ws.read() {
                Ok(Message::Text(txt)) => {
                    #[cfg(test)]
                    crate::perf::first_partial::received(txt.as_str());
                    if let Ok(parsed) = serde_json::from_str::<SherpaServerMsg>(txt.as_str()) {
                        match parsed {
                            SherpaServerMsg::Partial { text } => {
                                let trimmed = text.trim().to_string();
                                if !trimmed.is_empty() && trimmed != self.latest_partial {
                                    self.latest_partial = trimmed.clone();
                                    updated = Some(trimmed);
                                }
                            }
                            SherpaServerMsg::Canceled {} => {
                                self.canceled = true;
                                self.latest_partial.clear();
                                return Ok(None);
                            }
                            SherpaServerMsg::Final { .. } => {
                                return Err("sherpa_final_before_stop".into())
                            }
                            SherpaServerMsg::Error { message } => {
                                return Err(format!("sherpa_stream_error: {message}"));
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Message::Ping(p)) => {
                    let _ = self.ws.get_ref().set_nonblocking(false);
                    let _ = self.ws.send(Message::Pong(p));
                    let _ = self.ws.get_ref().set_nonblocking(true);
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(ref io_err))
                    if io_err.kind() == std::io::ErrorKind::WouldBlock
                        || io_err.kind() == std::io::ErrorKind::TimedOut =>
                {
                    break;
                }
                Err(e) => return Err(format!("sherpa_poll_partial_failed: {e}")),
            }
        }
        Ok(updated)
    }

    pub fn latest_partial(&self) -> &str {
        &self.latest_partial
    }

    pub fn finish(self) -> Result<String, String> {
        self.finish_inner(false)
    }

    pub(super) fn finish_inner(mut self, warmup: bool) -> Result<String, String> {
        let result = self.stop_and_read_final(warmup);
        if let Some(ready) = &self.ready {
            if !self.canceled {
                ready.store(result.is_ok(), Ordering::Release);
            }
        }
        result
    }

    fn stop_and_read_final(&mut self, warmup: bool) -> Result<String, String> {
        // Push 360ms of right-context silence (5760 samples @ 16kHz) so streaming Zipformer
        // flushes final syllables and sentence-ending punctuation cleanly!
        #[cfg(test)]
        let tail_started = std::time::Instant::now();
        let tail_pcm = &SHERPA_TAIL_SILENCE[..];
        #[cfg(test)]
        let probe_tail = crate::perf::ptt_probe_tail(&self.session_id);
        #[cfg(test)]
        let tail_pcm = probe_tail.as_deref().unwrap_or(tail_pcm);
        #[cfg(test)]
        let capture_packets = self.sequence;
        #[cfg(test)]
        crate::perf::first_partial::tail();
        let tail = self.push_pcm16(tail_pcm);
        #[cfg(test)]
        if !warmup {
            crate::perf::trace_ptt_phase("tail_send_and_poll", tail_started);
        }
        tail?;
        if self.canceled {
            return if warmup {
                Err("sherpa_warmup_missing_final".into())
            } else {
                Ok(String::new())
            };
        }

        let _ = self.ws.get_ref().set_nonblocking(false);
        let _ = self
            .ws
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(5)));

        let stop_frame = json!({
            "type": "stop",
            "session_id": self.session_id,
        });
        #[cfg(test)]
        let stop_started = std::time::Instant::now();
        #[cfg(test)]
        crate::perf::first_partial::stop();
        self.ws
            .send(Message::Text(stop_frame.to_string().into()))
            .map_err(|e| format!("sherpa_send_stop_failed: {e}"))?;

        loop {
            match self.ws.read() {
                Ok(Message::Text(txt)) => {
                    #[cfg(test)]
                    crate::perf::first_partial::received(txt.as_str());
                    let parsed: SherpaServerMsg = serde_json::from_str(txt.as_str())
                        .map_err(|e| format!("sherpa_final_json_error: {e}"))?;
                    match parsed {
                        SherpaServerMsg::Partial { .. } => {}
                        SherpaServerMsg::Final { text } => {
                            let t = text.trim().to_string();
                            #[cfg(test)]
                            if probe_tail.is_some() {
                                println!("ptt_capture_packets={capture_packets}");
                                println!("ptt_wire_final={}", json!(&t));
                            }
                            #[cfg(test)]
                            if !warmup {
                                crate::perf::trace_ptt_phase("stop_to_final", stop_started);
                            }
                            let _ = self.ws.close(None);
                            return Ok(t);
                        }
                        SherpaServerMsg::Error { message } if message == SHERPA_NO_TRANSCRIPT => {
                            let _ = self.ws.close(None);
                            return Ok(String::new());
                        }
                        SherpaServerMsg::Error { message } => {
                            return Err(format!("sherpa_final_error: {message}"));
                        }
                        SherpaServerMsg::Canceled {} if warmup => {
                            return Err("sherpa_warmup_missing_final".into())
                        }
                        SherpaServerMsg::Canceled {} => {
                            self.canceled = true;
                            return Ok(String::new());
                        }
                        SherpaServerMsg::Ready { .. } => {}
                    }
                }
                Ok(Message::Close(_)) => return Err("sherpa_missing_final".into()),
                Ok(_) => {}
                Err(e) => {
                    return Err(format!("sherpa_wait_final_failed: {e}"));
                }
            }
        }
    }

    pub fn cancel(mut self) {
        let _ = self.ws.get_ref().set_nonblocking(false);
        let cancel_frame = json!({
            "type": "cancel",
            "session_id": self.session_id,
        });
        let _ = self.ws.send(Message::Text(cancel_frame.to_string().into()));
        let _ = self.ws.close(None);
    }
}
