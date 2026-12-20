//! Native Windows WASAPI microphone capture (`cpal`) with 16kHz mono streaming conversion,
//! real-time RMS/Peak metering, and `<15ms` atomic-cancelable speaker playback for Barge-In.
//! Ported and extended from `Neuro\Talk\crates\talk-audio\src\lib.rs`.

use crate::streaming_converter::pcm16_to_float;
use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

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

mod input;
pub use input::ContinuousMicHandle;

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
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Invalidates pending samples. Audio already handed to the device cannot be recalled here.
    pub fn stop_immediately(&self) -> bool {
        let was_speaking = self.is_speaking();
        // Always invalidate pending output. Only an active guard's completion
        // can start the echo tail: an idle stop must not raise VAD thresholds.
        self.next_generation();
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

    /// Plays a single WAV and lets its final device buffer drain.
    pub fn play_wav_bytes_blocking(
        &self,
        wav_bytes: &[u8],
        expected_gen: u64,
    ) -> Result<bool, String> {
        let mut output = self.reply_output(expected_gen);
        Ok(output.play_clause(wav_bytes, ClausePadding::Preserve)? && output.finish()?)
    }
}

pub struct ActiveTtsJobGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for ActiveTtsJobGuard {
    fn drop(&mut self) {
        // Pending synthesis can be canceled before any sound. Only the
        // playback guard owns the acoustic echo tail.
        self.counter.fetch_sub(1, Ordering::AcqRel);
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
        self.last_stop_ms.store(now_epoch_ms(), Ordering::Release);
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

mod speaker;
pub(crate) use speaker::ClausePadding;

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

mod wav;
pub(crate) use wav::wav_duration_and_rate;
pub use wav::{
    decode_wav_to_buffer, decode_wav_to_mono_16khz_pcm16, encode_mono_16khz_wav, encode_pcm16_wav,
};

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
}
