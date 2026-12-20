use super::{
    decode_wav_to_buffer, fill_output_while_current, render_output_samples, ActivePlaybackGuard,
    AudioBuffer, CancelableSpeakerPlayer,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_queue::ArrayQueue;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const OUTPUT_POLL: Duration = Duration::from_millis(6);
const FINAL_DRAIN: Duration = Duration::from_millis(30);

#[test]
fn idle_cancellation_invalidates_output_without_creating_or_extending_an_echo_tail() {
    use std::sync::atomic::Ordering;
    let speaker = CancelableSpeakerPlayer::new();
    let generation = speaker.current_generation();
    assert!(!speaker.stop_immediately());
    assert_ne!(speaker.current_generation(), generation);
    speaker.set_muted(true);
    speaker.set_muted(false);
    let pending = speaker.begin_tts_job();
    assert!(speaker.stop_immediately());
    drop(pending);
    assert!(!speaker.is_speaking());
    assert_eq!(speaker.ms_since_last_speech(), u64::MAX);
    let playback = ActivePlaybackGuard::new(&speaker.active_streams, &speaker.last_stop_ms);
    assert!(speaker.stop_immediately());
    assert_eq!(speaker.ms_since_last_speech(), 0);
    drop(playback);
    assert_ne!(speaker.last_stop_ms.load(Ordering::Acquire), 0);
    speaker.last_stop_ms.store(1, Ordering::Release);
    assert!(!speaker.stop_immediately());
    assert_eq!(speaker.last_stop_ms.load(Ordering::Acquire), 1);
}

impl CancelableSpeakerPlayer {
    pub(crate) fn reply_output(&self, generation: u64) -> ReplyOutput<'_> {
        ReplyOutput {
            speaker: self,
            generation,
            output: None,
            #[cfg(windows)]
            preparing: None,
            _active: None,
        }
    }
}

pub(crate) struct ReplyOutput<'a> {
    speaker: &'a CancelableSpeakerPlayer,
    generation: u64,
    output: Option<Output>,
    #[cfg(windows)]
    preparing: Option<std::sync::mpsc::Receiver<Result<Output, String>>>,
    _active: Option<ActivePlaybackGuard<'a>>,
}

enum Output {
    Virtual,
    Hardware(HardwareOutput),
}

pub(crate) enum ClausePadding {
    Preserve,
    WindowsSplitMiddle,
    WindowsKeepTail,
}

impl ClausePadding {
    pub(crate) fn for_tts(engine: &str, is_last: bool) -> Self {
        if !engine.starts_with("windows-tts/") {
            Self::Preserve
        } else if is_last {
            // A single-clause reply also has SAPI's leading silence.
            Self::WindowsKeepTail
        } else {
            Self::WindowsSplitMiddle
        }
    }
}

impl ReplyOutput<'_> {
    fn current(&self) -> bool {
        self.speaker.current_generation() == self.generation && !self.speaker.is_muted()
    }

    pub(crate) fn prepare_on_windows<'scope>(
        &mut self,
        _scope: &'scope std::thread::Scope<'scope, '_>,
    ) {
        #[cfg(windows)]
        {
            if hardware_output_disabled() || !self.current() {
                return;
            }
            let speaker = self.speaker.clone();
            let generation = self.generation;
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            // CPAL's WASAPI Stream is Send. Keep it paused until the playback
            // worker accepts the first decoded clause for this generation.
            if std::thread::Builder::new()
                .name("mot-voiced-speaker-prepare".to_string())
                .spawn_scoped(_scope, move || {
                    if speaker.current_generation() == generation && !speaker.is_muted() {
                        let _ = tx.send(Output::open(&speaker, generation));
                    }
                })
                .is_ok()
            {
                self.preparing = Some(rx);
            }
        }
    }

    fn open_first(&mut self) -> Result<Option<Output>, String> {
        #[cfg(windows)]
        if let Some(rx) = self.preparing.take() {
            use std::sync::mpsc::RecvTimeoutError;
            while self.current() {
                let result = rx.recv_timeout(OUTPUT_POLL);
                if !self.current() {
                    break;
                }
                match result {
                    Ok(output) => return output.map(Some),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err("speaker_prepare_disconnected".to_string());
                    }
                }
            }
            return Ok(None);
        }
        Output::open(self.speaker, self.generation).map(Some)
    }

    pub(crate) fn play_clause(
        &mut self,
        wav: &[u8],
        padding: ClausePadding,
    ) -> Result<bool, String> {
        let speaker = self.speaker;
        let generation = self.generation;
        let current = || speaker.current_generation() == generation && !speaker.is_muted();
        if !current() {
            return Ok(false);
        }
        let trace = (self.output.is_none() && std::env::var_os("MOT_VOICE_TRACE_OUTPUT").is_some())
            .then(Instant::now);
        let mut source = decode_wav_to_buffer(wav)?;
        trim_clause_padding(&mut source, padding, self.output.is_none());
        if source.samples.is_empty() {
            return Ok(true);
        }
        let seconds = source.samples.len() as f64
            / f64::from(source.channels)
            / f64::from(source.sample_rate_hz);
        let decoded = trace.map(|_| Instant::now());
        if self.output.is_none() {
            self._active = Some(ActivePlaybackGuard::new(
                &self.speaker.active_streams,
                &self.speaker.last_stop_ms,
            ));
            self.output = self.open_first()?;
            if !current() || self.output.is_none() {
                return Ok(false);
            }
        }
        let opened = trace.map(|_| Instant::now());
        let (output, mut submitted) = match self.output.as_mut().expect("initialized reply output")
        {
            Output::Hardware(output) => {
                let rendered = render_output_samples(
                    &source,
                    output.config.sample_rate,
                    output.config.channels,
                )?;
                if rendered.is_empty() {
                    return Ok(true);
                }
                if !current() {
                    return Ok(false);
                }
                let submitted = trace.map(|_| Instant::now());
                output.submit(rendered)?;
                (output, submitted)
            }
            Output::Virtual => {
                let duration =
                    Duration::from_millis((seconds * 1000.0).clamp(40.0, 15_000.0) as u64);
                return self.wait_virtual(duration);
            }
        };
        let max_wait = Duration::from_secs_f64(seconds * 2.0 + 1.5);
        let started = Instant::now();
        while current() {
            output.check_error()?;
            let retired = output.buffers.retired.pop().is_some();
            if let (Some(begin), Some(decoded), Some(opened), Some(submit), Some(first_buffer)) = (
                trace,
                decoded,
                opened,
                submitted,
                output.buffers.first_buffer.as_ref().and_then(OnceLock::get),
            ) {
                let ms =
                    |end: Instant, start: Instant| end.duration_since(start).as_secs_f64() * 1000.0;
                eprintln!(
                    "tts_output_phase decode_ms={:.3} open_wait_ms={:.3} render_ms={:.3} submit_to_first_buffer_ms={:.3}",
                    ms(decoded, begin), ms(opened, decoded), ms(submit, opened), ms(*first_buffer, submit)
                );
                submitted = None;
            }
            if retired {
                return Ok(true);
            }
            if started.elapsed() > max_wait {
                return Err("speaker_output_timeout".to_string());
            }
            std::thread::sleep(OUTPUT_POLL);
        }
        Ok(false)
    }

    fn wait_virtual(&self, duration: Duration) -> Result<bool, String> {
        let started = Instant::now();
        while self.current() {
            if started.elapsed() >= duration {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(false)
    }

    pub(crate) fn finish(self) -> Result<bool, String> {
        if let Some(Output::Hardware(output)) = &self.output {
            let started = Instant::now();
            while output.started && self.current() && started.elapsed() < FINAL_DRAIN {
                output.check_error()?;
                std::thread::sleep(OUTPUT_POLL);
            }
            output.check_error()?;
        }
        Ok(self.current())
    }
}

fn trim_clause_padding(source: &mut AudioBuffer, padding: ClausePadding, first_clause: bool) {
    if matches!(padding, ClausePadding::Preserve) {
        return;
    }
    let channels = usize::from(source.channels);
    let mut frames = source.samples.chunks_exact(channels);
    let audible = |frame: &[f32]| frame.iter().any(|&sample| sample != 0.0);
    let Some(first) = frames.position(audible) else {
        return;
    };
    // Only trim exactly zero frames from SAPI's per-request padding. Keep all
    // speech (including quiet consonants), a small lead-in, and the final tail.
    let rate = u64::from(source.sample_rate_hz);
    if matches!(padding, ClausePadding::WindowsSplitMiddle) {
        let last = frames
            .rposition(audible)
            .map_or(first, |idx| first + 1 + idx);
        let keep_tail = (rate * 180 / 1000) as usize;
        source.samples.truncate((last + 1 + keep_tail) * channels);
    }
    // At reply start there is no preceding clause to separate. Keep a short
    // zero lead-in there; leave inter-clause spacing and quiet attacks intact.
    let keep_lead = (rate * if first_clause { 5 } else { 20 } / 1000) as usize;
    source
        .samples
        .drain(..first.saturating_sub(keep_lead) * channels);
}

fn hardware_output_disabled() -> bool {
    std::env::var_os("MOT_VOICE_DISABLE_HW_AUDIO").is_some()
        || std::env::var_os("MOT_VOICE_SILENT_SPEAKER").is_some()
}

impl Output {
    fn open(speaker: &CancelableSpeakerPlayer, generation: u64) -> Result<Self, String> {
        if hardware_output_disabled() {
            return Ok(Self::Virtual);
        }
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no_default_audio_output_device")?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("default_output_config_failed: {e}"))?;
        let format = supported.sample_format();
        let config = supported.config();
        let buffers = Arc::new(OutputBuffers::new(
            std::env::var_os("MOT_VOICE_TRACE_OUTPUT").is_some(),
        ));
        let stream = build_stream_for_sample_format!(
            format,
            "output",
            build_stream,
            (
                &device,
                &config,
                Arc::clone(&buffers),
                speaker.clone(),
                generation
            )
        )?;
        Ok(Self::Hardware(HardwareOutput {
            stream,
            config,
            buffers,
            started: false,
        }))
    }
}

struct HardwareOutput {
    stream: cpal::Stream,
    config: cpal::StreamConfig,
    buffers: Arc<OutputBuffers>,
    started: bool,
}

impl HardwareOutput {
    fn submit(&mut self, samples: Arc<Vec<f32>>) -> Result<(), String> {
        self.buffers
            .pending
            .push(samples)
            .expect("previous clause was consumed before submitting another");
        if !self.started {
            self.stream
                .play()
                .map_err(|e| format!("output_stream_play_failed: {e}"))?;
            self.started = true;
        }
        Ok(())
    }

    fn check_error(&self) -> Result<(), String> {
        match self.buffers.errors.pop() {
            Some(error) => Err(format!("speaker_stream_error: {error}")),
            None => Ok(()),
        }
    }
}

struct OutputBuffers {
    pending: ArrayQueue<Arc<Vec<f32>>>,
    retired: ArrayQueue<Arc<Vec<f32>>>,
    errors: ArrayQueue<cpal::StreamError>,
    first_buffer: Option<OnceLock<Instant>>,
}

impl OutputBuffers {
    fn new(trace: bool) -> Self {
        Self {
            pending: ArrayQueue::new(1),
            retired: ArrayQueue::new(1),
            errors: ArrayQueue::new(1),
            first_buffer: trace.then(OnceLock::new),
        }
    }
}

#[derive(Default)]
struct ClauseCursor {
    samples: Option<Arc<Vec<f32>>>,
    offset: usize,
}

impl ClauseCursor {
    fn render<T: cpal::Sample + cpal::FromSample<f32>>(
        &mut self,
        output: &mut [T],
        buffers: &OutputBuffers,
        current: impl Fn() -> bool,
    ) {
        if self.samples.is_none() {
            self.samples = buffers.pending.pop();
            self.offset = 0;
            if self.samples.is_some() {
                if let Some(first) = &buffers.first_buffer {
                    first.get_or_init(Instant::now);
                }
            }
        }
        let Some(samples) = &self.samples else {
            output.fill(T::from_sample(0.0));
            return;
        };
        self.offset = fill_output_while_current(output, samples, self.offset, current);
        if self.offset >= samples.len() {
            // Reclaim the rendered buffer on the worker, not inside the audio callback.
            buffers
                .retired
                .push(self.samples.take().expect("active clause"))
                .expect("worker reclaimed the previous clause before submitting this one");
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    buffers: Arc<OutputBuffers>,
    speaker: CancelableSpeakerPlayer,
    generation: u64,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    let error_buffers = Arc::clone(&buffers);
    let mut cursor = ClauseCursor::default();
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                cursor.render(output, &buffers, || {
                    speaker.current_generation() == generation && !speaker.is_muted()
                });
            },
            move |error| {
                let _ = error_buffers.errors.push(error);
            },
            None,
        )
        .map_err(|e| format!("build_output_stream_failed: {e}"))
}

#[cfg(test)]
#[test]
fn reply_callback_consumes_two_clauses_and_zeroes_canceled_audio() {
    let buffers = OutputBuffers::new(true);
    let mut cursor = ClauseCursor::default();
    let mut output = [1.0; 4];
    buffers.pending.push(Arc::new(vec![0.25; 3])).unwrap();
    cursor.render(&mut output, &buffers, || true);
    assert_eq!(output, [0.25, 0.25, 0.25, 0.0]);
    let first_buffer = buffers.first_buffer.as_ref().unwrap();
    let first = *first_buffer.get().expect("first buffer timestamped");
    assert!(buffers.retired.pop().is_some());
    cursor.render(&mut output, &buffers, || true);
    assert_eq!(output, [0.0; 4]);
    buffers.pending.push(Arc::new(vec![0.5; 6])).unwrap();
    cursor.render(&mut output, &buffers, || true);
    assert_eq!(output, [0.5; 4]);
    assert_eq!(first_buffer.get(), Some(&first));
    assert!(buffers.retired.is_empty());
    cursor.render(&mut output, &buffers, || false);
    assert_eq!(output, [0.0; 4]);
    assert!(buffers.retired.is_empty());
}

#[cfg(all(test, windows))]
#[test]
fn prepared_output_preserves_errors_and_does_not_wait_after_cancellation() {
    let speaker = CancelableSpeakerPlayer::new();
    let generation = speaker.current_generation();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut reply = speaker.reply_output(generation);
    reply.preparing = Some(rx);
    tx.send(Err("fixture_open_error".to_string())).unwrap();
    assert!(matches!(reply.open_first(), Err(error) if error == "fixture_open_error"));

    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    reply.preparing = Some(rx);
    speaker.stop_immediately();
    assert!(matches!(reply.open_first(), Ok(None)));
    assert!(tx.send(Ok(Output::Virtual)).is_err());
}

#[cfg(test)]
#[test]
fn windows_padding_trims_only_zero_frames_without_cutting_the_final_tail() {
    let pcm = [[0.0; 2]; 50]
        .into_iter()
        .chain([[0.0, 0.000_01], [0.0; 2], [0.2, 0.0]])
        .chain([[0.0; 2]; 300])
        .flatten()
        .collect::<Vec<_>>();
    let source = AudioBuffer {
        samples: pcm.clone(),
        channels: 2,
        sample_rate_hz: 1000,
    };
    let mut middle = source.clone();
    trim_clause_padding(
        &mut middle,
        ClausePadding::for_tts("windows-tts/fixture", false),
        false,
    );
    assert_eq!(middle.samples, pcm[60..(53 + 180) * 2]);
    let mut final_clause = source.clone();
    trim_clause_padding(
        &mut final_clause,
        ClausePadding::for_tts("windows-tts/fixture", true),
        false,
    );
    assert_eq!(final_clause.samples, pcm[60..]);
    for (last, end) in [(true, pcm.len()), (false, (53 + 180) * 2)] {
        let mut first = source.clone();
        trim_clause_padding(
            &mut first,
            ClausePadding::for_tts("windows-tts/fixture", last),
            true,
        );
        assert_eq!(first.samples, pcm[(50 - 5) * 2..end]);
    }
    let mut short_lead = source.clone();
    short_lead.samples = pcm[96..].to_vec(); // only two zero frames before quiet speech
    trim_clause_padding(&mut short_lead, ClausePadding::WindowsKeepTail, true);
    assert_eq!(short_lead.samples, pcm[96..]);
    let mut other_engine = source.clone();
    trim_clause_padding(
        &mut other_engine,
        ClausePadding::for_tts("cloud-tts/fixture", true),
        true,
    );
    assert_eq!(other_engine.samples, pcm);
    let mut silent = source;
    silent.samples.fill(0.0);
    trim_clause_padding(
        &mut silent,
        ClausePadding::for_tts("windows-tts/fixture", true),
        true,
    );
    assert_eq!(silent.samples, vec![0.0; pcm.len()]);
}
