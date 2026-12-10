//! Stateful phase-safe stereo-to-mono downmixer and Hann-windowed streaming resampler
//! ported and adapted from `Neuro\Talk\crates\talk-audio\src\streaming_converter.rs`.

use crate::resampler::StreamingMonoResampler;

const DOWNMIX_SELECTION_MIN_FRAMES: usize = 64;
const MAX_AVERAGE_TO_STRONGEST_ENERGY_RATIO: f64 = 0.25;

#[derive(Debug)]
pub struct StreamingCaptureConverter {
    source_channels: usize,
    target_channels: usize,
    downmix_selection: DownmixSelection,
    pending_selection_samples: Vec<f32>,
    channel_energy_scratch: Vec<f64>,
    mono_scratch: Vec<f32>,
    resampled_scratch: Vec<f32>,
    resampler: Option<StreamingMonoResampler>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownmixSelection {
    Undecided,
    Average,
    Channel(usize),
}

impl StreamingCaptureConverter {
    pub fn new(
        source_sample_rate_hz: u32,
        source_channels: u16,
        target_sample_rate_hz: u32,
        target_channels: u16,
    ) -> Result<Self, String> {
        if source_sample_rate_hz == 0 || target_sample_rate_hz == 0 {
            return Err("streaming capture converter sample_rate_hz must be > 0".to_string());
        }
        if source_channels == 0 || target_channels == 0 {
            return Err("streaming capture converter channels must be > 0".to_string());
        }

        let source_channels = usize::from(source_channels);
        let target_channels = usize::from(target_channels);
        let downmix_selection = if source_channels == 1 {
            DownmixSelection::Channel(0)
        } else {
            DownmixSelection::Undecided
        };
        let resampler = (source_sample_rate_hz != target_sample_rate_hz)
            .then(|| StreamingMonoResampler::new(source_sample_rate_hz, target_sample_rate_hz));

        Ok(Self {
            source_channels,
            target_channels,
            downmix_selection,
            pending_selection_samples: Vec::new(),
            channel_energy_scratch: vec![0.0; source_channels],
            mono_scratch: Vec::new(),
            resampled_scratch: Vec::new(),
            resampler,
        })
    }

    pub fn push_interleaved(
        &mut self,
        interleaved_samples: &[f32],
        output: &mut Vec<f32>,
    ) -> Result<(), String> {
        output.clear();
        if interleaved_samples.is_empty() {
            return Ok(());
        }

        if self.pending_selection_samples.is_empty()
            && self.downmix_selection != DownmixSelection::Undecided
        {
            let aligned_len =
                interleaved_samples.len() - interleaved_samples.len() % self.source_channels;
            let (aligned, tail) = interleaved_samples.split_at(aligned_len);
            self.pending_selection_samples.extend_from_slice(tail);
            if !aligned.is_empty() {
                self.convert_selected_interleaved(aligned, output);
            }
            return Ok(());
        }

        self.pending_selection_samples
            .extend_from_slice(interleaved_samples);
        let aligned_len = self.pending_selection_samples.len()
            - (self.pending_selection_samples.len() % self.source_channels);
        if aligned_len == 0 {
            return Ok(());
        }

        if self.downmix_selection == DownmixSelection::Undecided {
            let pending_frames = aligned_len / self.source_channels;
            if pending_frames < DOWNMIX_SELECTION_MIN_FRAMES {
                return Ok(());
            }
            self.downmix_selection = select_phase_safe_channel(
                &self.pending_selection_samples[..aligned_len],
                self.source_channels,
                &mut self.channel_energy_scratch,
            );
        }

        let mut pending = std::mem::take(&mut self.pending_selection_samples);
        self.convert_selected_interleaved(&pending[..aligned_len], output);
        pending.copy_within(aligned_len.., 0);
        pending.truncate(pending.len() - aligned_len);
        self.pending_selection_samples = pending;
        Ok(())
    }

    pub fn finish(&mut self, output: &mut Vec<f32>) -> Result<(), String> {
        output.clear();
        let aligned_len = self.pending_selection_samples.len()
            - (self.pending_selection_samples.len() % self.source_channels);
        if aligned_len > 0 {
            if self.downmix_selection == DownmixSelection::Undecided {
                self.downmix_selection = select_phase_safe_channel(
                    &self.pending_selection_samples[..aligned_len],
                    self.source_channels,
                    &mut self.channel_energy_scratch,
                );
            }
            let pending = std::mem::take(&mut self.pending_selection_samples);
            self.convert_selected_interleaved(&pending[..aligned_len], output);
        } else {
            self.pending_selection_samples.clear();
        }

        if let Some(resampler) = &mut self.resampler {
            self.resampled_scratch.clear();
            resampler.finish_into(&mut self.resampled_scratch);
            expand_mono_channels(&self.resampled_scratch, self.target_channels, output);
        }

        Ok(())
    }

    fn convert_selected_interleaved(&mut self, interleaved_samples: &[f32], output: &mut Vec<f32>) {
        let mono = if self.source_channels == 1 {
            interleaved_samples
        } else {
            let channels = self.source_channels;
            self.mono_scratch.clear();
            match self.downmix_selection {
                DownmixSelection::Channel(channel) => self.mono_scratch.extend(
                    interleaved_samples[channel..]
                        .iter()
                        .step_by(channels)
                        .copied(),
                ),
                _ if channels == 2 => self.mono_scratch.extend(
                    interleaved_samples
                        .chunks_exact(2)
                        .map(|p| (p[0] + p[1]) * 0.5),
                ),
                _ => self.mono_scratch.extend(
                    interleaved_samples
                        .chunks_exact(channels)
                        .map(|p| p.iter().copied().sum::<f32>() / channels as f32),
                ),
            }
            &self.mono_scratch
        };

        match &mut self.resampler {
            Some(resampler) => {
                self.resampled_scratch.clear();
                resampler.push_mono(mono, &mut self.resampled_scratch);
                expand_mono_channels(&self.resampled_scratch, self.target_channels, output);
            }
            None => expand_mono_channels(mono, self.target_channels, output),
        }
    }
}

fn select_phase_safe_channel(
    interleaved_samples: &[f32],
    channels: usize,
    channel_energy_scratch: &mut Vec<f64>,
) -> DownmixSelection {
    if channels <= 1 || interleaved_samples.is_empty() {
        return DownmixSelection::Channel(0);
    }

    channel_energy_scratch.clear();
    channel_energy_scratch.resize(channels, 0.0);
    let mut average_energy = 0.0_f64;
    for frame in interleaved_samples.chunks_exact(channels) {
        let mut sum = 0.0_f64;
        for (channel_index, sample) in frame.iter().enumerate() {
            let sample = f64::from(*sample);
            channel_energy_scratch[channel_index] += sample * sample;
            sum += sample;
        }
        let average = sum / channels as f64;
        average_energy += average * average;
    }

    let Some((strongest_channel, strongest_energy)) = channel_energy_scratch
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
    else {
        return DownmixSelection::Average;
    };
    if *strongest_energy <= f64::EPSILON {
        return DownmixSelection::Undecided;
    }
    if average_energy > *strongest_energy * MAX_AVERAGE_TO_STRONGEST_ENERGY_RATIO {
        return DownmixSelection::Average;
    }

    DownmixSelection::Channel(strongest_channel)
}

fn expand_mono_channels(mono_samples: &[f32], target_channels: usize, output: &mut Vec<f32>) {
    match target_channels {
        1 => output.extend_from_slice(mono_samples),
        2 => output.extend(mono_samples.iter().flat_map(|&s| [s, s])),
        _ => {
            output.reserve(mono_samples.len().saturating_mul(target_channels));
            for &sample in mono_samples {
                output.extend(std::iter::repeat(sample).take(target_channels));
            }
        }
    }
}

pub fn float_to_pcm16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

pub fn pcm16_to_float(sample: i16) -> f32 {
    (f32::from(sample) / f32::from(i16::MAX)).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench_resample(rate: u32) {
        let input: Vec<f32> = (0..10 * rate)
            .flat_map(|i| {
                let t = i as f32 * std::f32::consts::TAU / rate as f32;
                let x = 0.4 * (t * 440.0).sin() + 0.1 * (t * 6_750.0).cos();
                [x, x * 0.8]
            })
            .collect();
        let label = format!("resample-{rate}");
        crate::perf::measure(&label, 2, || {
            let mut converter = StreamingCaptureConverter::new(rate, 2, 16_000, 1).unwrap();
            let mut out = Vec::new();
            let mut frames = 0;
            for chunk in input.chunks(rate as usize / 50 * 2) {
                converter.push_interleaved(chunk, &mut out).unwrap();
                frames += std::hint::black_box(&out).len();
            }
            converter.finish(&mut out).unwrap();
            assert!((159_998..=160_000).contains(&(frames + out.len())));
            std::hint::black_box(out);
        });
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_two_resample_48000() {
        bench_resample(48_000);
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_two_resample_44100() {
        bench_resample(44_100);
    }

    #[test]
    fn resamples_48khz_stereo_to_16khz_mono_preserving_signal() {
        let mut conv = StreamingCaptureConverter::new(48_000, 2, 16_000, 1).unwrap();
        let mut input = Vec::new();
        for i in 0..4_800 {
            let s = ((i as f32 * 2.0 * std::f32::consts::PI * 440.0) / 48_000.0).sin() * 0.5;
            input.push(s);
            input.push(s);
        }
        let mut out = Vec::new();
        let mut total = Vec::new();
        for chunk in input.chunks(960) {
            conv.push_interleaved(chunk, &mut out).unwrap();
            total.extend_from_slice(&out);
        }
        conv.finish(&mut out).unwrap();
        total.extend_from_slice(&out);

        assert!((total.len() as isize - 1_600).abs() <= 4);
        let peak = total.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert!(
            peak > 0.35,
            "expected preserved 440Hz sine peak, got {peak}"
        );
    }

    #[test]
    fn anti_phase_stereo_selects_single_channel_instead_of_canceling() {
        let mut conv = StreamingCaptureConverter::new(16_000, 2, 16_000, 1).unwrap();
        let mut input = Vec::new();
        for i in 0..400 {
            let s = ((i as f32 * 0.2).sin()) * 0.6;
            input.push(s);
            input.push(-s);
        }
        let mut out = Vec::new();
        conv.push_interleaved(&input, &mut out).unwrap();
        let peak = out.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert!(
            peak > 0.45,
            "anti-phase stereo must not cancel to zero, peak={peak}"
        );
    }

    #[test]
    fn selected_channels_keep_partial_stereo_frames_and_expand_without_reordering() {
        let input: Vec<_> = (0..300)
            .flat_map(|i| {
                let s = (i as f32 * 0.17).cos() * 0.6;
                [s, -s]
            })
            .collect();
        let mut converter = StreamingCaptureConverter::new(16_000, 2, 16_000, 2).unwrap();
        let mut output = Vec::new();
        let mut actual = Vec::new();
        for chunk in input.chunks(39) {
            converter.push_interleaved(chunk, &mut output).unwrap();
            actual.extend_from_slice(&output);
        }
        converter.finish(&mut output).unwrap();
        actual.extend_from_slice(&output);
        let expected: Vec<_> = input.chunks_exact(2).flat_map(|p| [p[1], p[1]]).collect();
        assert_eq!(actual, expected);

        let mut mono = StreamingCaptureConverter::new(16_000, 1, 16_000, 2).unwrap();
        mono.push_interleaved(&[0.5, -0.5], &mut output).unwrap();
        assert_eq!(output, [0.5, 0.5, -0.5, -0.5]);
    }
}
