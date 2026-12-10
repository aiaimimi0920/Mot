//! Native Windows WASAPI microphone capture (`cpal`) with 16kHz mono streaming conversion,
//! real-time RMS/Peak metering, and `<15ms` atomic-cancelable speaker playback for Barge-In.
//! Ported and extended from `Neuro\Talk\crates\talk-audio\src\lib.rs`.

use crate::streaming_converter::{float_to_pcm16, pcm16_to_float, StreamingCaptureConverter};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::Sample;
use crossbeam_queue::ArrayQueue;
use serde::Serialize;
use std::borrow::Cow;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TARGET_ASR_SAMPLE_RATE_HZ: u32 = 16_000;
pub const MIC_FRAME_SAMPLES_16K: usize = 320; // 20ms @ 16kHz mono

#[derive(Debug, Clone, Serialize)]
pub struct AudioDeviceReadiness {
    pub input_ready: bool,
    pub input_device_name: Option<String>,
    pub input_reason: Option<String>,
    pub available_inputs: Vec<String>,
    pub output_ready: bool,
    pub output_device_name: Option<String>,
    pub output_reason: Option<String>,
    pub available_outputs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MicFrame20ms {
    pub samples_i16: Vec<i16>,
    pub peak: f32,
    pub rms: f32,
}

#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

pub fn probe_audio_devices() -> AudioDeviceReadiness {
    if std::env::var_os("MOT_VOICE_DISABLE_HW_AUDIO").is_some() {
        return AudioDeviceReadiness {
            input_ready: false,
            input_device_name: None,
            input_reason: Some("disabled_by_env".to_string()),
            available_inputs: Vec::new(),
            output_ready: false,
            output_device_name: None,
            output_reason: Some("disabled_by_env".to_string()),
            available_outputs: Vec::new(),
        };
    }

    let host = cpal::default_host();
    let available_inputs = host
        .input_devices()
        .map(|it| {
            it.enumerate()
                .map(|(i, d)| describe_device(&d).unwrap_or_else(|| format!("input-{}", i + 1)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let (input_ready, input_device_name, input_reason) = match host.default_input_device() {
        Some(dev) => {
            let name = describe_device(&dev);
            match dev.default_input_config() {
                Ok(_) => (true, name, None),
                Err(e) => (false, name, Some(format!("input_config_error: {e}"))),
            }
        }
        None => (false, None, Some("no_default_input_device".to_string())),
    };

    let available_outputs = host
        .output_devices()
        .map(|it| {
            it.enumerate()
                .map(|(i, d)| describe_device(&d).unwrap_or_else(|| format!("output-{}", i + 1)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let (output_ready, output_device_name, output_reason) = match host.default_output_device() {
        Some(dev) => {
            let name = describe_device(&dev);
            match dev.default_output_config() {
                Ok(_) => (true, name, None),
                Err(e) => (false, name, Some(format!("output_config_error: {e}"))),
            }
        }
        None => (false, None, Some("no_default_output_device".to_string())),
    };

    AudioDeviceReadiness {
        input_ready,
        input_device_name,
        input_reason,
        available_inputs,
        output_ready,
        output_device_name,
        output_reason,
        available_outputs,
    }
}

fn describe_device(device: &cpal::Device) -> Option<String> {
    device
        .description()
        .ok()
        .map(|desc| desc.name().to_string())
}

macro_rules! build_stream_for_sample_format {
    ($sample_format:expr, $direction:literal, $builder:ident, ($($arg:expr),* $(,)?)) => {
        match $sample_format {
            cpal::SampleFormat::I8 => $builder::<i8>($($arg),*),
            cpal::SampleFormat::I16 => $builder::<i16>($($arg),*),
            cpal::SampleFormat::I24 => $builder::<cpal::I24>($($arg),*),
            cpal::SampleFormat::I32 => $builder::<i32>($($arg),*),
            cpal::SampleFormat::I64 => $builder::<i64>($($arg),*),
            cpal::SampleFormat::U8 => $builder::<u8>($($arg),*),
            cpal::SampleFormat::U16 => $builder::<u16>($($arg),*),
            cpal::SampleFormat::U24 => $builder::<cpal::U24>($($arg),*),
            cpal::SampleFormat::U32 => $builder::<u32>($($arg),*),
            cpal::SampleFormat::U64 => $builder::<u64>($($arg),*),
            cpal::SampleFormat::F32 => $builder::<f32>($($arg),*),
            cpal::SampleFormat::F64 => $builder::<f64>($($arg),*),
            other => Err(format!(concat!("unsupported ", $direction, " sample format {}"), other)),
        }
    };
}

/// Manages a background hardware microphone capture loop emitting `20ms` `16kHz` mono frames.
/// Note: `cpal::Stream` is `!Send` on Windows WASAPI, so the stream lives on its dedicated audio
/// host thread and stops cleanly when `stop_flag` is set.
pub struct ContinuousMicHandle {
    stop_flag: Arc<AtomicBool>,
    pub device_name: String,
}

impl ContinuousMicHandle {
    pub fn start(frame_tx: Sender<MicFrame20ms>) -> Result<Self, String> {
        if std::env::var_os("MOT_VOICE_DISABLE_HW_AUDIO").is_some()
            || std::env::var_os("MOT_VOICE_DISABLE_HW_MIC").is_some()
        {
            return Err("hardware_mic_disabled_by_env".to_string());
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop_flag);
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<String, String>>();

        std::thread::Builder::new()
            .name("mot-voiced-mic-host".to_string())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_input_device() else {
                    let _ = init_tx.send(Err("no_default_input_device".to_string()));
                    return;
                };
                let dev_name =
                    describe_device(&device).unwrap_or_else(|| "default_microphone".to_string());
                let supported = match device.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("default_input_config_failed: {e}")));
                        return;
                    }
                };
                let sample_format = supported.sample_format();
                let config: cpal::StreamConfig = supported.into();
                let queue_cap = (config.sample_rate as usize)
                    .saturating_mul(config.channels as usize)
                    .saturating_mul(2)
                    .max(8_192);
                let queue = Arc::new(ArrayQueue::<f32>::new(queue_cap));
                let stream_res =
                    build_input_stream(&device, &config, sample_format, Arc::clone(&queue));
                let stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = init_tx.send(Err(format!("mic_stream_play_failed: {e}")));
                    return;
                }
                let mut converter = match StreamingCaptureConverter::new(
                    config.sample_rate,
                    config.channels,
                    TARGET_ASR_SAMPLE_RATE_HZ,
                    1,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                let _ = init_tx.send(Ok(dev_name));

                let mut raw_buf = Vec::with_capacity(4_096);
                let mut converted = Vec::with_capacity(1_024);
                let mut pending_16k = Vec::<f32>::with_capacity(1_024);

                while !stop_for_thread.load(Ordering::Acquire) {
                    raw_buf.clear();
                    while raw_buf.len() < 4_096 {
                        let Some(s) = queue.pop() else {
                            break;
                        };
                        raw_buf.push(s);
                    }
                    if raw_buf.is_empty() {
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    }
                    if converter.push_interleaved(&raw_buf, &mut converted).is_ok()
                        && !converted.is_empty()
                    {
                        pending_16k.extend_from_slice(&converted);
                        while pending_16k.len() >= MIC_FRAME_SAMPLES_16K {
                            let slice = &pending_16k[..MIC_FRAME_SAMPLES_16K];
                            let (peak, rms) = compute_peak_and_rms(slice);
                            let samples_i16: Vec<i16> =
                                slice.iter().copied().map(float_to_pcm16).collect();
                            pending_16k.drain(..MIC_FRAME_SAMPLES_16K);
                            if frame_tx
                                .send(MicFrame20ms {
                                    samples_i16,
                                    peak,
                                    rms,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
                drop(stream);
            })
            .map_err(|e| format!("spawn_mic_thread_failed: {e}"))?;

        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(device_name)) => Ok(Self {
                stop_flag,
                device_name,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                stop_flag.store(true, Ordering::Release);
                Err("mic_init_timeout".to_string())
            }
        }
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
    }
}

impl Drop for ContinuousMicHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_input_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    queue: Arc<ArrayQueue<f32>>,
) -> Result<cpal::Stream, String> {
    build_stream_for_sample_format!(
        sample_format,
        "input",
        build_input_stream_typed,
        (device, config, queue)
    )
}

fn build_input_stream_typed<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: Arc<ArrayQueue<f32>>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                for s in data {
                    let _ = queue.push(f32::from_sample(*s));
                }
            },
            move |_err| {},
            None,
        )
        .map_err(|e| format!("build_input_stream_failed: {e}"))
}

/// Speaker output player with lock-free generation checks in the audio callback.
#[derive(Clone)]
pub struct CancelableSpeakerPlayer {
    generation: Arc<AtomicU64>,
    active_streams: Arc<AtomicUsize>,
    active_tts_jobs: Arc<AtomicUsize>,
    last_stop_ms: Arc<AtomicU64>,
    muted: Arc<AtomicBool>,
}

impl Default for CancelableSpeakerPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelableSpeakerPlayer {
    pub fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(1)),
            active_streams: Arc::new(AtomicUsize::new(0)),
            active_tts_jobs: Arc::new(AtomicUsize::new(0)),
            last_stop_ms: Arc::new(AtomicU64::new(0)),
            muted: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn begin_tts_job(&self) -> ActiveTtsJobGuard {
        self.active_tts_jobs.fetch_add(1, Ordering::AcqRel);
        ActiveTtsJobGuard {
            counter: Arc::clone(&self.active_tts_jobs),
            last_stop_ms: Arc::clone(&self.last_stop_ms),
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
        if muted {
            self.stop_immediately();
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    pub fn is_speaking(&self) -> bool {
        self.active_streams.load(Ordering::Acquire) > 0
            || self.active_tts_jobs.load(Ordering::Acquire) > 0
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn next_generation(&self) -> u64 {
        let g = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.last_stop_ms.store(now_epoch_ms(), Ordering::Release);
        g
    }

    /// Invalidates pending samples. Audio already handed to the device cannot be recalled here.
    pub fn stop_immediately(&self) -> bool {
        let was_speaking = self.is_speaking();
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.last_stop_ms.store(now_epoch_ms(), Ordering::Release);
        was_speaking
    }

    pub fn ms_since_last_speech(&self) -> u64 {
        if self.is_speaking() {
            return 0;
        }
        let last = self.last_stop_ms.load(Ordering::Acquire);
        if last == 0 {
            u64::MAX
        } else {
            now_epoch_ms().saturating_sub(last)
        }
    }

    /// Plays `wav_bytes` synchronously on the caller's worker thread while checking `expected_gen`.
    /// Returns `Ok(false)` if interrupted early by Barge-In or superseded by a newer TTS request.
    pub fn play_wav_bytes_blocking(
        &self,
        wav_bytes: &[u8],
        expected_gen: u64,
    ) -> Result<bool, String> {
        if self.is_muted() || self.generation.load(Ordering::Acquire) != expected_gen {
            return Ok(false);
        }
        let source = decode_wav_to_buffer(wav_bytes)?;
        if source.samples.is_empty() {
            return Ok(true);
        }

        if std::env::var_os("MOT_VOICE_DISABLE_HW_AUDIO").is_some()
            || std::env::var_os("MOT_VOICE_SILENT_SPEAKER").is_some()
        {
            // Simulated real-time pacing when running headless / silent speaker mode so
            // mid-speech Barge-In timing tests behave identically to physical speakers!
            let duration_ms = ((source.samples.len() as f64 / f64::from(source.channels.max(1)))
                / f64::from(source.sample_rate_hz.max(1))
                * 1000.0)
                .clamp(40.0, 15_000.0) as u64;
            let _guard = ActivePlaybackGuard::new(&self.active_streams, &self.last_stop_ms);
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(duration_ms) {
                if self.generation.load(Ordering::Acquire) != expected_gen || self.is_muted() {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            return Ok(true);
        }

        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            // Fall back to timed virtual playback if machine has no speaker plugged in
            let duration_ms = ((source.samples.len() as f64 / f64::from(source.channels.max(1)))
                / f64::from(source.sample_rate_hz.max(1))
                * 1000.0)
                .clamp(40.0, 15_000.0) as u64;
            let _guard = ActivePlaybackGuard::new(&self.active_streams, &self.last_stop_ms);
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(duration_ms) {
                if self.generation.load(Ordering::Acquire) != expected_gen || self.is_muted() {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            return Ok(true);
        };

        let supported = device
            .default_output_config()
            .map_err(|e| format!("default_output_config_failed: {e}"))?;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rendered = render_output_samples(&source, config.sample_rate, config.channels)?;
        let target_len = rendered.len();
        if target_len == 0 {
            return Ok(true);
        }

        let cursor = Arc::new(AtomicUsize::new(0));
        let gen_ref = Arc::clone(&self.generation);
        let muted_ref = Arc::clone(&self.muted);
        let stream_errors = Arc::new(Mutex::new(Vec::<String>::new()));

        let _guard = ActivePlaybackGuard::new(&self.active_streams, &self.last_stop_ms);
        let stream = build_output_stream(
            &device,
            &config,
            sample_format,
            rendered,
            Arc::clone(&cursor),
            gen_ref,
            expected_gen,
            muted_ref,
            Arc::clone(&stream_errors),
        )?;
        stream
            .play()
            .map_err(|e| format!("output_stream_play_failed: {e}"))?;

        let duration_secs = (source.samples.len() as f64 / f64::from(source.channels.max(1)))
            / f64::from(source.sample_rate_hz.max(1));
        let max_wait = Duration::from_secs_f64(duration_secs * 2.0 + 1.5);
        let started = Instant::now();

        loop {
            if self.generation.load(Ordering::Acquire) != expected_gen || self.is_muted() {
                drop(stream);
                return Ok(false);
            }
            if cursor.load(Ordering::Relaxed) >= target_len {
                break;
            }
            if let Ok(errs) = stream_errors.lock() {
                if !errs.is_empty() {
                    drop(stream);
                    return Err(format!("speaker_stream_error: {}", errs.join("; ")));
                }
            }
            if started.elapsed() > max_wait {
                return Err("speaker_output_timeout".to_string());
            }
            std::thread::sleep(Duration::from_millis(6));
        }
        // Let the final ~30ms hardware DMA buffer drain unless interrupted
        for _ in 0..5 {
            if self.generation.load(Ordering::Acquire) != expected_gen || self.is_muted() {
                drop(stream);
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(6));
        }
        drop(stream);
        Ok(true)
    }
}

pub struct ActiveTtsJobGuard {
    counter: Arc<AtomicUsize>,
    last_stop_ms: Arc<AtomicU64>,
}

impl Drop for ActiveTtsJobGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
        self.last_stop_ms.store(now_epoch_ms(), Ordering::Release);
    }
}

struct ActivePlaybackGuard<'a> {
    counter: &'a AtomicUsize,
    last_stop_ms: &'a AtomicU64,
}

impl<'a> ActivePlaybackGuard<'a> {
    fn new(counter: &'a AtomicUsize, last_stop_ms: &'a AtomicU64) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self {
            counter,
            last_stop_ms,
        }
    }
}

impl Drop for ActivePlaybackGuard<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
        self.last_stop_ms.store(now_epoch_ms(), Ordering::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_output_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    samples: Arc<Vec<f32>>,
    cursor: Arc<AtomicUsize>,
    gen_ref: Arc<AtomicU64>,
    expected_gen: u64,
    muted_ref: Arc<AtomicBool>,
    stream_errors: Arc<Mutex<Vec<String>>>,
) -> Result<cpal::Stream, String> {
    build_stream_for_sample_format!(
        sample_format,
        "output",
        build_output_stream_typed,
        (
            device,
            config,
            samples,
            cursor,
            gen_ref,
            expected_gen,
            muted_ref,
            stream_errors
        )
    )
}

#[allow(clippy::too_many_arguments)]
fn build_output_stream_typed<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Vec<f32>>,
    cursor: Arc<AtomicUsize>,
    gen_ref: Arc<AtomicU64>,
    expected_gen: u64,
    muted_ref: Arc<AtomicBool>,
    stream_errors: Arc<Mutex<Vec<String>>>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                let idx = fill_output_while_current(
                    output,
                    &samples,
                    cursor.load(Ordering::Relaxed),
                    || {
                        gen_ref.load(Ordering::Acquire) == expected_gen
                            && !muted_ref.load(Ordering::Acquire)
                    },
                );
                cursor.store(idx, Ordering::Relaxed);
            },
            move |err| {
                if let Ok(mut errs) = stream_errors.lock() {
                    errs.push(err.to_string());
                }
            },
            None,
        )
        .map_err(|e| format!("build_output_stream_failed: {e}"))
}

fn fill_output_while_current<T: cpal::Sample + cpal::FromSample<f32>>(
    output: &mut [T],
    samples: &[f32],
    mut idx: usize,
    is_current: impl Fn() -> bool,
) -> usize {
    let mut canceled = false;
    for chunk in output.chunks_mut(128) {
        canceled |= !is_current();
        if canceled {
            chunk.fill(T::from_sample(0.0));
            continue;
        }
        let remaining = samples.get(idx..).unwrap_or_default();
        let available = remaining.len().min(chunk.len());
        let (live, tail) = chunk.split_at_mut(available);
        for (out, &sample) in live.iter_mut().zip(&remaining[..available]) {
            *out = T::from_sample(sample);
        }
        tail.fill(T::from_sample(0.0));
        idx = idx.saturating_add(chunk.len());
    }
    idx
}

#[cfg(test)]
#[test]
fn callback_zeroes_rest_of_buffer_when_generation_changes_mid_callback() {
    let mut output = [0.0; 320];
    let calls = std::cell::Cell::new(0);
    let idx = fill_output_while_current(&mut output, &[0.25; 320], 0, || {
        let n = calls.get();
        calls.set(n + 1);
        n == 0
    });
    assert_eq!(idx, 128);
    assert!(output[..128].iter().all(|&s| s == 0.25));
    assert!(output[128..].iter().all(|&s| s == 0.0));
}

fn render_output_samples(
    source: &AudioBuffer,
    target_rate: u32,
    target_channels: u16,
) -> Result<Arc<Vec<f32>>, String> {
    let src_ch = usize::from(source.channels.max(1));
    let src_frames = source.samples.len() / src_ch;
    let target_frames = ((src_frames as u128 * u128::from(target_rate))
        / u128::from(source.sample_rate_hz.max(1))) as usize;
    if target_frames == 0 {
        return Ok(Arc::new(Vec::new()));
    }
    let channels = usize::from(target_channels.max(1));
    let mut out = Vec::with_capacity(target_frames * channels);
    let mono = match src_ch {
        1 => Cow::Borrowed(source.samples.as_slice()),
        2 => Cow::Owned(
            source
                .samples
                .chunks_exact(2)
                .map(|p| (p[0] + p[1]) * 0.5)
                .collect(),
        ),
        _ => Cow::Owned(
            source
                .samples
                .chunks_exact(src_ch)
                .map(|p| p.iter().copied().sum::<f32>() / src_ch as f32)
                .collect(),
        ),
    };
    let last = mono[src_frames - 1];
    let last_pair = [last, last];
    let neighbors = || mono.windows(2).chain(std::iter::once(last_pair.as_slice()));

    if source.sample_rate_hz == target_rate {
        // Normalized audio needs no interpolation. Keep the legacy arithmetic
        // for non-finite/out-of-range input supplied directly as an AudioBuffer.
        if mono.iter().all(|s| s.abs() <= 1.0) {
            append_rendered(mono.iter().copied(), channels, &mut out);
        } else {
            append_rendered(
                neighbors().map(|p| playback_lerp(p[0], p[1], 0.0)),
                channels,
                &mut out,
            );
        }
    } else if u64::from(source.sample_rate_hz) * 2 == u64::from(target_rate) {
        // Integer upsampling only needs whole and half phases. Mix before
        // interpolation, exactly as with the general virtual mono source.
        let pairs = neighbors().map(|p| {
            [
                playback_lerp(p[0], p[1], 0.0),
                playback_lerp(p[0], p[1], 0.5),
            ]
        });
        match channels {
            1 => out.extend(pairs.flatten()),
            2 => out.extend(pairs.flat_map(|[a, b]| [a, a, b, b])),
            _ => append_rendered(pairs.flatten(), channels, &mut out),
        }
    } else {
        let step = f64::from(source.sample_rate_hz) / f64::from(target_rate);
        let rendered = (0..target_frames).map(|tf| {
            let pos = tf as f64 * step;
            let l = (pos as usize).min(src_frames - 1);
            let r = (l + 1).min(src_frames - 1);
            playback_lerp(mono[l], mono[r], (pos - l as f64) as f32)
        });
        append_rendered(rendered, channels, &mut out);
    }
    Ok(Arc::new(out))
}

fn playback_lerp(left: f32, right: f32, phase: f32) -> f32 {
    (left + (right - left) * phase).clamp(-1.0, 1.0)
}

fn append_rendered(mono: impl Iterator<Item = f32>, channels: usize, out: &mut Vec<f32>) {
    match channels {
        1 => out.extend(mono),
        2 => out.extend(mono.flat_map(|s| [s, s])),
        _ => out.extend(mono.flat_map(|s| std::iter::repeat(s).take(channels))),
    }
}

pub fn compute_peak_and_rms(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut peak = 0.0_f32;
    let mut sq = 0.0_f32;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        sq += s * s;
    }
    (peak, (sq / samples.len() as f32).sqrt())
}

pub fn compute_pcm16_peak_and_rms(samples: &[i16]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut peak = 0.0_f32;
    let mut sq = 0.0_f32;
    for &s in samples {
        let f = pcm16_to_float(s);
        let a = f.abs();
        if a > peak {
            peak = a;
        }
        sq += f * f;
    }
    (peak, (sq / samples.len() as f32).sqrt())
}

/// Encodes mono 16kHz signed 16-bit PCM samples into a standard 44-byte RIFF WAVE file.
pub fn encode_mono_16khz_wav(pcm_i16: &[i16]) -> Vec<u8> {
    encode_pcm16_wav(pcm_i16, TARGET_ASR_SAMPLE_RATE_HZ, 1)
}

pub fn encode_pcm16_wav(pcm_i16: &[i16], sample_rate_hz: u32, channels: u16) -> Vec<u8> {
    let data_size = (pcm_i16.len() * 2) as u32;
    let block_align = channels.saturating_mul(2);
    let byte_rate = sample_rate_hz.saturating_mul(u32::from(block_align));
    let riff_size = 36_u32.saturating_add(data_size);

    let mut bytes = Vec::with_capacity(44 + data_size as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate_hz.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_size.to_le_bytes());
    for &s in pcm_i16 {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes
}

pub fn decode_wav_to_buffer(wav_bytes: &[u8]) -> Result<AudioBuffer, String> {
    let mut reader = hound::WavReader::new(Cursor::new(wav_bytes))
        .map_err(|e| format!("invalid_wav_header: {e}"))?;
    let spec = reader.spec();
    if spec.sample_rate == 0 || spec.channels == 0 {
        return Err("wav_zero_rate_or_channels".to_string());
    }
    // The sample count comes from the WAV header; do not reserve storage
    // for bytes that cannot possibly be present in a truncated input.
    let sample_bytes = usize::from(spec.bits_per_sample.div_ceil(8).max(1));
    let mut samples =
        Vec::with_capacity((reader.len() as usize).min(wav_bytes.len() / sample_bytes));
    match spec.sample_format {
        hound::SampleFormat::Float => collect_wav_samples(
            reader.samples::<f32>(),
            &mut samples,
            |v| v.clamp(-1.0, 1.0),
            "float",
        )?,
        hound::SampleFormat::Int => {
            let bits = spec.bits_per_sample;
            if bits <= 8 {
                // 8-bit WAV is unsigned [0..255] in RIFF PCM, hound reads as i8 centered around 0
                collect_wav_samples(
                    reader.samples::<i8>(),
                    &mut samples,
                    |v| (f32::from(v) / 128.0).clamp(-1.0, 1.0),
                    "i8",
                )?;
            } else if bits <= 16 {
                collect_wav_samples(reader.samples::<i16>(), &mut samples, pcm16_to_float, "i16")?;
            } else {
                let scale = ((1_u64 << (bits.min(31) - 1)) as f64).max(1.0);
                collect_wav_samples(
                    reader.samples::<i32>(),
                    &mut samples,
                    |v| ((f64::from(v) / scale) as f32).clamp(-1.0, 1.0),
                    "i32",
                )?;
            }
        }
    }
    Ok(AudioBuffer {
        sample_rate_hz: spec.sample_rate,
        channels: spec.channels,
        samples,
    })
}

fn collect_wav_samples<T>(
    input: impl Iterator<Item = Result<T, hound::Error>>,
    out: &mut Vec<f32>,
    convert: impl Fn(T) -> f32,
    format: &str,
) -> Result<(), String> {
    for sample in input {
        out.push(convert(
            sample.map_err(|e| format!("wav_{format}_read_error: {e}"))?,
        ));
    }
    Ok(())
}

/// Converts any WAV byte buffer (e.g., 22.05kHz Windows SAPI WAV, 24kHz OpenAI WAV, 48kHz mic WAV)
/// into normalized `16kHz` mono `i16` PCM ready for Sherpa-ONNX or VAD streaming!
pub fn decode_wav_to_mono_16khz_pcm16(wav_bytes: &[u8]) -> Result<Vec<i16>, String> {
    let buf = decode_wav_to_buffer(wav_bytes)?;
    if buf.samples.is_empty() {
        return Ok(Vec::new());
    }
    let mut conv = StreamingCaptureConverter::new(
        buf.sample_rate_hz,
        buf.channels,
        TARGET_ASR_SAMPLE_RATE_HZ,
        1,
    )?;
    let mut out_f32 = Vec::new();
    let mut chunk_out = Vec::new();
    let step = (usize::from(buf.channels) * 1024).max(usize::from(buf.channels));
    for chunk in buf.samples.chunks(step) {
        conv.push_interleaved(chunk, &mut chunk_out)?;
        out_f32.extend_from_slice(&chunk_out);
    }
    conv.finish(&mut chunk_out)?;
    out_f32.extend_from_slice(&chunk_out);

    // Apply gentle bounded gain lift (same philosophy as Talk's `normalized_capture_gain`)
    let peak = out_f32
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    let gain = if (0.04..0.85).contains(&peak) {
        (0.85 / peak).min(3.5)
    } else {
        1.0
    };
    Ok(out_f32
        .into_iter()
        .map(|s| float_to_pcm16((s * gain).clamp(-1.0, 1.0)))
        .collect())
}

pub fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_batches_live_samples_then_zero_fills_and_keeps_cursor_semantics() {
        let mut output = [0.5_f32; 270];
        let cursor = fill_output_while_current(&mut output, &[0.25; 141], 2, || true);
        assert_eq!(cursor, 272);
        assert!(output[..139].iter().all(|&s| s == 0.25));
        assert!(output[139..].iter().all(|&s| s == 0.0));
        assert_eq!(
            fill_output_while_current(&mut output, &[], usize::MAX, || true),
            usize::MAX
        );
        assert!(output.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn render_layouts_and_rates_match_previous_mono_interpolator() {
        for src_ch in [1_usize, 2, 3] {
            let source = AudioBuffer {
                sample_rate_hz: 24_000,
                channels: src_ch as u16,
                samples: (0..113 * src_ch + src_ch - 1)
                    .map(|i| (i as f32 * 0.2).sin())
                    .collect(),
            };
            let frames = source.samples.len() / src_ch;
            let mono = |f| -> f32 {
                let start = f * src_ch;
                source.samples[start..start + src_ch]
                    .iter()
                    .copied()
                    .sum::<f32>()
                    / src_ch as f32
            };
            for rate in [16_000, 24_000, 44_100, 48_000] {
                for out_ch in [1, 2, 3] {
                    let out = render_output_samples(&source, rate, out_ch).unwrap();
                    assert_eq!(
                        out.len(),
                        frames * rate as usize / 24_000 * usize::from(out_ch)
                    );
                    for (i, frame) in out.chunks_exact(usize::from(out_ch)).enumerate() {
                        let pos = i as f64 * 24_000.0 / f64::from(rate);
                        let l = (pos.floor() as usize).min(frames - 1);
                        let r = (l + 1).min(frames - 1);
                        let expected = playback_lerp(mono(l), mono(r), (pos - l as f64) as f32);
                        assert!(frame.iter().all(|&s| (s - expected).abs() <= 1e-7));
                    }
                }
            }
        }
    }

    #[test]
    fn decoder_keeps_pcm_clamping_and_rejects_truncated_payload() {
        let mut wav = encode_pcm16_wav(&[i16::MIN, 0, i16::MAX, 8192], 24_000, 2);
        let buffer = decode_wav_to_buffer(&wav).unwrap();
        assert_eq!(buffer.channels, 2);
        assert_eq!(buffer.samples, [-1.0, 0.0, 1.0, pcm16_to_float(8192)]);
        // The header can claim a much larger buffer; the actual payload is small.
        wav[40..44].copy_from_slice(&0x7000_0000_u32.to_le_bytes());
        assert!(decode_wav_to_buffer(&wav)
            .unwrap_err()
            .starts_with("wav_i16_read_error:"));
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_two_decode_and_render_wav() {
        let pcm: Vec<i16> = (0..120_000).map(|i| (i * 193 - 29_000) as i16).collect();
        let wav = encode_pcm16_wav(&pcm, 24_000, 1);
        crate::perf::measure("wav-decode-and-render", 30, || {
            let buf = decode_wav_to_buffer(std::hint::black_box(&wav)).unwrap();
            let out = render_output_samples(&buf, 48_000, 2).unwrap();
            assert_eq!(out.len(), 480_000);
            std::hint::black_box(out);
        });
    }

    #[test]
    fn encodes_and_decodes_wav_round_trip_to_16khz_mono() {
        let mut src_24k = Vec::with_capacity(24_000);
        for i in 0..24_000 {
            let s = ((i as f32 * 2.0 * std::f32::consts::PI * 300.0) / 24_000.0).sin() * 0.6;
            src_24k.push(float_to_pcm16(s));
        }
        let wav = encode_pcm16_wav(&src_24k, 24_000, 1);
        let pcm_16k = decode_wav_to_mono_16khz_pcm16(&wav).unwrap();
        assert!((pcm_16k.len() as isize - 16_000).abs() <= 8);
        let (peak, rms) = compute_pcm16_peak_and_rms(&pcm_16k);
        assert!(peak > 0.5 && rms > 0.3, "peak={peak} rms={rms}");
    }
}
