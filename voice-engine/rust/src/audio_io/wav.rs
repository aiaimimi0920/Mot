use super::{AudioBuffer, TARGET_ASR_SAMPLE_RATE_HZ};
use crate::streaming_converter::{float_to_pcm16, pcm16_to_float, StreamingCaptureConverter};
use std::io::Cursor;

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

fn open_wav(wav_bytes: &[u8]) -> Result<hound::WavReader<Cursor<&[u8]>>, String> {
    let reader = hound::WavReader::new(Cursor::new(wav_bytes))
        .map_err(|e| format!("invalid_wav_header: {e}"))?;
    let spec = reader.spec();
    if spec.sample_rate == 0 || spec.channels == 0 {
        return Err("wav_zero_rate_or_channels".to_string());
    }
    Ok(reader)
}

/// Returns the duration and sample rate without expanding ordinary 16-bit PCM.
/// Also validates that the entire declared data chunk is present.
pub(crate) fn wav_duration_and_rate(wav_bytes: &[u8]) -> Result<(u64, u32), String> {
    let mut reader = open_wav(wav_bytes)?;
    let spec = reader.spec();
    let duration_ms = (f64::from(reader.duration()) / f64::from(spec.sample_rate) * 1000.0) as u64;
    if spec.sample_format == hound::SampleFormat::Int && spec.bits_per_sample == 16 {
        let count = reader.len();
        if count != 0 {
            // Let Hound check the actual storage format (including extensible
            // headers). A successful 16-bit read consumes exactly two bytes.
            reader
                .samples::<i16>()
                .next()
                .expect("nonempty WAV")
                .map_err(|e| format!("wav_i16_read_error: {e}"))?;
            let end = reader.into_inner().position() + u64::from(count - 1) * 2;
            if end > wav_bytes.len() as u64 {
                return Err("wav_i16_read_error: truncated PCM payload".to_string());
            }
        }
    } else {
        // Keep sample-format and payload validation identical on uncommon WAVs.
        decode_wav_reader(reader, wav_bytes.len())?;
    }
    Ok((duration_ms, spec.sample_rate))
}

pub fn decode_wav_to_buffer(wav_bytes: &[u8]) -> Result<AudioBuffer, String> {
    decode_wav_reader(open_wav(wav_bytes)?, wav_bytes.len())
}

fn decode_wav_reader(
    mut reader: hound::WavReader<Cursor<&[u8]>>,
    wav_len: usize,
) -> Result<AudioBuffer, String> {
    let spec = reader.spec();
    // The sample count comes from the WAV header; do not reserve storage
    // for bytes that cannot possibly be present in a truncated input.
    let sample_bytes = usize::from(spec.bits_per_sample.div_ceil(8).max(1));
    let mut samples = Vec::with_capacity((reader.len() as usize).min(wav_len / sample_bytes));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_io::compute_pcm16_peak_and_rms;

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
    fn wav_metadata_matches_decode_and_rejects_truncation() {
        let stereo = encode_pcm16_wav(&[41; 4_410], 44_100, 2);
        assert_eq!(wav_duration_and_rate(&stereo), Ok((50, 44_100)));
        for truncated in [&stereo[..44], &stereo[..45], &stereo[..stereo.len() - 1]] {
            assert!(wav_duration_and_rate(truncated)
                .unwrap_err()
                .starts_with("wav_i16_read_error:"));
        }
        let mut trailing_chunk = stereo.clone();
        trailing_chunk.extend_from_slice(b"LIST\0\0\0\0");
        assert_eq!(wav_duration_and_rate(&trailing_chunk), Ok((50, 44_100)));
        assert_eq!(
            wav_duration_and_rate(&encode_pcm16_wav(&[], 24_000, 1)),
            Ok((0, 24_000))
        );

        let mut float = Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 24_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::new(&mut float, spec).unwrap();
        for _ in 0..240 {
            writer.write_sample(0.5_f32).unwrap();
        }
        writer.finalize().unwrap();
        let float = float.into_inner();
        assert_eq!(wav_duration_and_rate(&float), Ok((10, 24_000)));
        assert!(wav_duration_and_rate(&float[..float.len() - 1])
            .unwrap_err()
            .starts_with("wav_float_read_error:"));
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_wav_duration_metadata() {
        use std::hint::black_box;
        let wav = encode_pcm16_wav(&[37; 120_000], 24_000, 1);
        crate::perf::measure("duration-via-wav-decode", 50, || {
            let decoded = decode_wav_to_buffer(black_box(&wav)).unwrap();
            let duration = (decoded.samples.len() as f64
                / f64::from(decoded.channels)
                / f64::from(decoded.sample_rate_hz)
                * 1000.0) as u64;
            assert_eq!(black_box(duration), 5_000);
        });
        crate::perf::measure("duration-via-wav-metadata", 2_000, || {
            assert_eq!(
                black_box(wav_duration_and_rate(black_box(&wav)).unwrap()),
                (5_000, 24_000)
            );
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
