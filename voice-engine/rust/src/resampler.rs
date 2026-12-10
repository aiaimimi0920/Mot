//! Streaming, unity-gain Hann-windowed sinc with precomputed fractional phases.

use std::f64::consts::PI;

const BASE_TAPS: usize = 16;
const MAX_TAPS: usize = 96;
const PHASE_INTERVALS: usize = 512;

#[derive(Debug)]
pub(crate) struct StreamingMonoResampler {
    step: f64,
    taps: usize,
    phase_intervals: usize,
    coefficients: Vec<f64>,
    samples: Vec<f32>,
    buffer_start_index: usize,
    total_input_frames: usize,
    next_source_position: f64,
}

impl StreamingMonoResampler {
    pub(crate) fn new(source_rate: u32, target_rate: u32) -> Self {
        let step = f64::from(source_rate) / f64::from(target_rate);
        let cutoff = (f64::from(target_rate) / f64::from(source_rate)).min(1.0);
        let taps = BASE_TAPS
            .saturating_mul((1.0 / cutoff).ceil() as usize)
            .clamp(BASE_TAPS, MAX_TAPS);
        let phase_intervals = if source_rate % target_rate == 0 {
            0
        } else {
            PHASE_INTERVALS
        };
        let mut coefficients = Vec::with_capacity(taps * (phase_intervals + 1));
        for phase in 0..=phase_intervals {
            let fractional = phase as f64 / phase_intervals.max(1) as f64;
            let row_start = coefficients.len();
            let radius = (taps / 2) as f64;
            for tap in 0..taps {
                coefficients.push(hann_sinc(
                    fractional + radius - 1.0 - tap as f64,
                    radius,
                    cutoff,
                ));
            }
            let row = &mut coefficients[row_start..];
            let total = row.iter().sum::<f64>();
            for weight in row {
                *weight /= total;
            }
        }
        Self {
            step,
            taps,
            phase_intervals,
            coefficients,
            samples: Vec::new(),
            buffer_start_index: 0,
            total_input_frames: 0,
            next_source_position: 0.0,
        }
    }

    pub(crate) fn push_mono(&mut self, mono: &[f32], output: &mut Vec<f32>) {
        self.samples.extend_from_slice(mono);
        self.total_input_frames = self.total_input_frames.saturating_add(mono.len());
        self.emit_ready_samples(false, output);
    }

    pub(crate) fn finish_into(&mut self, output: &mut Vec<f32>) {
        self.emit_ready_samples(true, output);
    }

    fn emit_ready_samples(&mut self, finishing: bool, output: &mut Vec<f32>) {
        if self.total_input_frames == 0 {
            return;
        }
        let last = self.total_input_frames - 1;
        let radius = self.taps / 2;
        while self.next_source_position <= last as f64 {
            let center = self.next_source_position as usize;
            if !finishing && center.saturating_add(radius) > last {
                break;
            }
            let start = center as isize - self.buffer_start_index as isize - (radius as isize - 1);
            let fractional = self.next_source_position - center as f64;
            output.push(self.interpolate_at(start, fractional));
            // Deliberately keep the original sample clock and look-ahead rules.
            self.next_source_position += self.step;
        }

        let keep_from = (self.next_source_position as usize).saturating_sub(radius + 1);
        let drop_count = keep_from
            .saturating_sub(self.buffer_start_index)
            .min(self.samples.len());
        if drop_count > 0 {
            // Only a short FIR history remains after a regular streaming chunk.
            self.samples.copy_within(drop_count.., 0);
            self.samples.truncate(self.samples.len() - drop_count);
            self.buffer_start_index += drop_count;
        }
    }

    fn interpolate_at(&self, start: isize, fractional: f64) -> f32 {
        let sum = if self.phase_intervals == 0 || fractional == 0.0 {
            // The final tap is outside the window at zero phase (not a sampled zero).
            self.dot(start, self.coefficients[..self.taps - 1].iter().copied())
        } else {
            let phase = fractional * self.phase_intervals as f64;
            let lower = phase as usize;
            let blend = phase - lower as f64;
            let pair = &self.coefficients[lower * self.taps..(lower + 2) * self.taps];
            let (lo, hi) = pair.split_at(self.taps);
            self.dot(start, lo.iter().zip(hi).map(|(&a, &b)| a + (b - a) * blend))
        };
        sum.clamp(-1.0, 1.0) as f32
    }

    fn dot(&self, start: isize, weights: impl ExactSizeIterator<Item = f64>) -> f64 {
        if start >= 0 {
            let start = start as usize;
            if let Some(window) = self.samples.get(start..start + weights.len()) {
                return window
                    .iter()
                    .zip(weights)
                    .map(|(&s, w)| f64::from(s) * w)
                    .sum();
            }
        }
        // Only the stream edges need repeated-endpoint padding.
        let last = self.samples.len() as isize - 1;
        weights
            .enumerate()
            .map(|(i, weight)| {
                let idx = (start + i as isize).clamp(0, last) as usize;
                f64::from(self.samples[idx]) * weight
            })
            .sum()
    }
}

fn hann_sinc(distance: f64, radius: f64, cutoff: f64) -> f64 {
    if distance.abs() >= radius {
        return 0.0;
    }
    let sinc_arg = distance * cutoff;
    let sinc = if sinc_arg.abs() <= 1e-9 {
        1.0
    } else {
        let pi_x = PI * sinc_arg;
        pi_x.sin() / pi_x
    };
    let window = 0.5 * (1.0 + (PI * distance / radius).cos());
    cutoff * sinc * window
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct_sinc(input: &[f32], source: u32, target: u32) -> Vec<f32> {
        let cutoff = (f64::from(target) / f64::from(source)).min(1.0);
        let radius = (16 * ((1.0 / cutoff).ceil() as usize)).clamp(16, 96) as isize / 2;
        let step = f64::from(source) / f64::from(target);
        let mut position = 0.0_f64;
        let last = input.len() as isize - 1;
        let mut output = Vec::new();
        while position <= last as f64 {
            let center = position.floor() as isize;
            let mut value = 0.0;
            let mut total = 0.0;
            for index in center - radius + 1..=center + radius {
                let weight = hann_sinc(position - index as f64, radius as f64, cutoff);
                value += f64::from(input[index.clamp(0, last) as usize]) * weight;
                total += weight;
            }
            output.push((value / total).clamp(-1.0, 1.0) as f32);
            position += step;
        }
        output
    }

    #[test]
    fn lut_matches_direct_sinc_across_rates_and_stream_edges() {
        let input: Vec<f32> = (0..4099)
            .map(|i| (i as f32 * 0.42).sin() * 0.6 + ((i * 193 % 751) as f32 / 375.0 - 1.0) * 0.4)
            .collect();
        for (source, target) in [
            (48_000, 16_000),
            (44_100, 16_000),
            (47_999, 16_000),
            (192_000, 16_000),
            (8_000, 16_000),
            (24_000, 44_100),
        ] {
            for input in [&input[..1], &input[..31], &input[..]] {
                let mut fir = StreamingMonoResampler::new(source, target);
                let mut actual = Vec::new();
                for block in input.chunks(37) {
                    fir.push_mono(block, &mut actual);
                }
                fir.finish_into(&mut actual);
                let expected = direct_sinc(input, source, target);
                assert_eq!(actual.len(), expected.len(), "{source}->{target}");
                let max_error = actual
                    .iter()
                    .zip(expected)
                    .map(|(&a, b)| (a - b).abs())
                    .fold(0.0, f32::max);
                let limit = if source % target == 0 { 1e-7 } else { 5e-6 };
                assert!(
                    max_error <= limit,
                    "{source}->{target}: maximum error {max_error} > {limit}"
                );
            }
        }
    }

    #[test]
    fn downsampling_preserves_unity_dc_and_rejects_out_of_band_tone() {
        let mut dc = StreamingMonoResampler::new(44_100, 16_000);
        let mut samples = Vec::new();
        dc.push_mono(&[0.625; 880], &mut samples);
        dc.finish_into(&mut samples);
        assert!(samples.iter().all(|&s| (s - 0.625).abs() <= 1e-7));

        let tone: Vec<f32> = (0..2_400).map(|i| [0.0, 1.0, 0.0, -1.0][i % 4]).collect();
        let mut down = StreamingMonoResampler::new(48_000, 16_000);
        samples.clear();
        down.push_mono(&tone, &mut samples);
        down.finish_into(&mut samples);
        assert!(samples[30..samples.len() - 30]
            .iter()
            .all(|s| s.abs() < 0.005));
    }
}
