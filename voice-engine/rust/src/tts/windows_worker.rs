use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const WORKER_READY_TIMEOUT: Duration = Duration::from_secs(8);
const WORKER_SYNTH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEADER_BYTES: u64 = 16 * 1024;
const MAX_WAV_BYTES: usize = 18 * 1024 * 1024;

pub(super) struct WarmPowershellSynth {
    child: Child,
    commands: mpsc::SyncSender<String>,
    replies: mpsc::Receiver<Result<Reply, String>>,
    pub(super) selected_voice: String,
    next_id: u64,
}

#[derive(Deserialize)]
struct Header {
    ok: bool,
    id: Option<u64>,
    #[serde(default)]
    ready: bool,
    voice: Option<String>,
    error: Option<String>,
    wav_len: Option<usize>,
}

struct Reply {
    header: Header,
    wav: Vec<u8>,
}

impl Drop for WarmPowershellSynth {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl WarmPowershellSynth {
    pub(super) fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) fn spawn() -> Result<Self, String> {
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            include_str!("windows_worker.ps1"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn_warm_tts_powershell_failed: {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("warm_tts_missing_pipes".into());
        };
        let (commands, command_rx) = mpsc::sync_channel(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);
        let mut worker = Self {
            child,
            commands,
            replies,
            selected_voice: String::new(),
            next_id: 0,
        };
        std::thread::Builder::new()
            .name("mot-tts-pipes".into())
            .spawn(move || run_pipes(stdin, stdout, command_rx, reply_tx))
            .map_err(|e| format!("warm_tts_pipe_thread_failed: {e}"))?;
        let ready = receive_reply(&worker.replies, WORKER_READY_TIMEOUT)?.header;
        if !ready.ok || !ready.ready || ready.id.is_some() {
            return Err("warm_tts_invalid_ready".into());
        }
        worker.selected_voice = ready.voice.unwrap_or_else(|| "System.Speech".into());
        Ok(worker)
    }

    // Outer errors invalidate the worker's transport. An inner synthesis error
    // was framed correctly and leaves the synthesizer available for the next job.
    pub(super) fn synthesize(
        &mut self,
        text: &str,
        rate: i32,
        voice_hint: &str,
    ) -> Result<Result<Vec<u8>, String>, String> {
        self.next_id += 1;
        self.commands
            .try_send(
                json!({"id": self.next_id, "text": text, "rate": rate, "voice_hint": voice_hint})
                    .to_string(),
            )
            .map_err(|_| "local_tts_worker_unavailable".to_string())?;
        let reply = validate_synth_reply(
            receive_reply(&self.replies, WORKER_SYNTH_TIMEOUT)?,
            self.next_id,
        )?;
        if !reply.header.ok {
            let error = reply.header.error.as_deref().unwrap_or("unknown_tts_error");
            return Ok(Err(format!("local_tts_synth_error: {error}")));
        }
        if let Some(voice) = reply.header.voice {
            self.selected_voice = voice;
        }
        Ok(Ok(reply.wav))
    }
}

fn validate_synth_reply(reply: Reply, id: u64) -> Result<Reply, String> {
    if reply.header.id != Some(id) || reply.header.ready {
        return Err("local_tts_reply_mismatch".into());
    }
    Ok(reply)
}

fn receive_reply(
    replies: &mpsc::Receiver<Result<Reply, String>>,
    timeout: Duration,
) -> Result<Reply, String> {
    replies.recv_timeout(timeout).map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => "local_tts_worker_timeout".to_string(),
        mpsc::RecvTimeoutError::Disconnected => "local_tts_worker_disconnected".to_string(),
    })?
}

fn read_reply(reader: &mut impl BufRead) -> Result<Reply, String> {
    // One bounded UTF-8 JSON line, optionally followed by exactly wav_len raw
    // bytes. Buffer both through the same reader so read-ahead isn't lost.
    let mut line = String::new();
    reader
        .take(MAX_HEADER_BYTES)
        .read_line(&mut line)
        .map_err(|e| format!("local_tts_stdout_failed: {e}"))?;
    if !line.ends_with('\n') {
        return Err("local_tts_worker_incomplete_line".into());
    }
    let header: Header = serde_json::from_str(line.trim_start_matches('\u{feff}').trim())
        .map_err(|e| format!("local_tts_invalid_json: {e}"))?;
    let wav_len = match (header.ok && !header.ready, header.wav_len) {
        (true, Some(len @ 44..=MAX_WAV_BYTES)) => len,
        (false, None) => 0,
        _ => return Err("local_tts_invalid_wav_length".into()),
    };
    let mut wav = vec![0; wav_len];
    reader
        .read_exact(&mut wav)
        .map_err(|e| format!("local_tts_wav_read_failed: {e}"))?;
    if wav_len > 0 && (!wav.starts_with(b"RIFF") || &wav[8..12] != b"WAVE") {
        return Err("local_tts_response_not_wav".into());
    }
    Ok(Reply { header, wav })
}

fn run_pipes(
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    commands: mpsc::Receiver<String>,
    replies: mpsc::SyncSender<Result<Reply, String>>,
) {
    let mut stdout = BufReader::new(stdout);
    let ready = read_reply(&mut stdout);
    let failed = ready.is_err();
    if replies.send(ready).is_err() || failed {
        return;
    }
    while let Ok(command) = commands.recv() {
        let response = writeln!(stdin, "{command}")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("local_tts_stdin_failed: {e}"))
            .and_then(|_| read_reply(&mut stdout));
        let failed = response.is_err();
        if replies.send(response).is_err() || failed {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_framing_preserves_raw_wav_bytes_and_reads_the_next_header() {
        let wav = crate::audio_io::encode_mono_16khz_wav(&[0, 10, -1, 256]);
        let mut wire = format!("{{\"ok\":true,\"id\":1,\"wav_len\":{}}}\n", wav.len()).into_bytes();
        wire.extend_from_slice(&wav);
        wire.extend_from_slice(b"{\"ok\":false,\"id\":2,\"error\":\"fixture\"}\n");
        let mut stream = BufReader::new(wire.as_slice());
        let first = validate_synth_reply(read_reply(&mut stream).unwrap(), 1).unwrap();
        assert_eq!(first.wav, wav);
        let next = validate_synth_reply(read_reply(&mut stream).unwrap(), 2).unwrap();
        assert_eq!(next.header.error.as_deref(), Some("fixture"));
    }

    #[test]
    fn rejects_missing_oversized_or_truncated_frames_and_unmatched_ids() {
        for (input, error) in [
            ("{\"ok\":true}", "local_tts_worker_incomplete_line"),
            ("{\"ok\":true,\"id\":1}\n", "local_tts_invalid_wav_length"),
            (
                "{\"ok\":true,\"wav_len\":20000000}\n",
                "local_tts_invalid_wav_length",
            ),
            (
                "{\"ok\":true,\"wav_len\":44}\nRIFF",
                "local_tts_wav_read_failed:",
            ),
        ] {
            assert!(matches!(read_reply(&mut input.as_bytes()), Err(e) if e.starts_with(error)));
        }
        let reply = read_reply(&mut &b"{\"ok\":false,\"id\":1}\n"[..]).unwrap();
        assert!(
            matches!(validate_synth_reply(reply, 2), Err(e) if e == "local_tts_reply_mismatch")
        );
        let (_tx, rx) = mpsc::sync_channel(1);
        assert!(
            matches!(receive_reply(&rx, Duration::ZERO), Err(e) if e == "local_tts_worker_timeout")
        );
    }
}
