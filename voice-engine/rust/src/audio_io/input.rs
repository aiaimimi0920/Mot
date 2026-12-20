use super::{
    compute_peak_and_rms, describe_device, MicFrame20ms, MIC_FRAME_SAMPLES_16K,
    TARGET_ASR_SAMPLE_RATE_HZ,
};
use crate::streaming_converter::{float_to_pcm16, StreamingCaptureConverter};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::Sample;
use crossbeam_queue::ArrayQueue;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc::Sender, Arc};
use std::time::Duration;

/// Manages a background hardware microphone capture loop emitting `20ms` `16kHz` mono frames.
/// The capture stream lives on its dedicated audio host thread and stops cleanly when
/// `stop_flag` is set.
pub struct ContinuousMicHandle {
    stop_flag: Arc<AtomicBool>,
    pub device_name: String,
}

impl ContinuousMicHandle {
    pub fn start(frame_tx: Sender<MicFrame20ms>) -> Result<Self, String> {
        Self::start_scoped(
            Arc::new(AtomicU64::new(0)),
            move |_, frame| frame_tx.send(frame).is_ok(),
            || eprintln!("[mot-voiced] microphone stream interrupted"),
        )
    }

    pub(crate) fn start_scoped(
        grant: Arc<AtomicU64>,
        mut deliver: impl FnMut(u64, MicFrame20ms) -> bool + Send + 'static,
        on_failure: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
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
                let queue = Arc::new(ArrayQueue::new(queue_cap.div_ceil(BLOCK_SAMPLES)));
                let input = CallbackInput::new(Arc::clone(&queue), grant);
                let failed = Arc::clone(&input.failed);
                let stream_res = build_input_stream(&device, &config, sample_format, input);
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
                let mut framing = match Framing::new(config.sample_rate, config.channels) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                let _ = init_tx.send(Ok(dev_name));

                while !stop_for_thread.load(Ordering::Acquire) && !failed.load(Ordering::Acquire) {
                    let Some(block) = queue.pop() else {
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    };
                    if !framing.push(block, &mut deliver) {
                        return;
                    }
                }
                drop(stream);
                if failed.load(Ordering::Acquire) && !stop_for_thread.load(Ordering::Acquire) {
                    on_failure();
                }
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

// Tag raw blocks in the CPAL callback, not when a stalled consumer wakes up.
// The callback neither allocates nor takes the engine's config lock.
const BLOCK_SAMPLES: usize = 256;

struct Block {
    epoch: u64,
    len: usize,
    data: [f32; BLOCK_SAMPLES],
}

struct CallbackInput {
    queue: Arc<ArrayQueue<Block>>,
    grant: Arc<AtomicU64>,
    observed: u64,
    failed: Arc<AtomicBool>,
}

impl CallbackInput {
    fn new(queue: Arc<ArrayQueue<Block>>, grant: Arc<AtomicU64>) -> Self {
        let observed = grant.load(Ordering::Acquire);
        Self {
            queue,
            grant,
            observed,
            failed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn push<T: cpal::Sample>(&mut self, data: &[T])
    where
        f32: cpal::FromSample<T>,
    {
        if self.failed.load(Ordering::Acquire) {
            return;
        }
        let epoch = self.grant.load(Ordering::Acquire);
        if self.observed != epoch {
            // The first device buffer after a switch may straddle that switch.
            self.observed = epoch;
            return;
        }
        // There is one producer. Reject the entire buffer, not an arbitrary
        // prefix of a word, and stop the stream rather than splicing over loss.
        if data.len().div_ceil(BLOCK_SAMPLES) > self.queue.capacity() - self.queue.len() {
            self.failed.store(true, Ordering::Release);
            return;
        }
        for chunk in data.chunks(BLOCK_SAMPLES) {
            let mut block = Block {
                epoch,
                len: chunk.len(),
                data: [0.0; BLOCK_SAMPLES],
            };
            for (dest, sample) in block.data.iter_mut().zip(chunk) {
                *dest = f32::from_sample(*sample);
            }
            if self.queue.push(block).is_err() {
                self.failed.store(true, Ordering::Release);
                break;
            }
        }
    }
}

struct Framing {
    rate: u32,
    channels: u16,
    epoch: Option<u64>,
    converter: StreamingCaptureConverter,
    converted: Vec<f32>,
    pending: Vec<f32>,
}

impl Framing {
    fn new(rate: u32, channels: u16) -> Result<Self, String> {
        Ok(Self {
            rate,
            channels,
            epoch: None,
            converter: StreamingCaptureConverter::new(
                rate,
                channels,
                TARGET_ASR_SAMPLE_RATE_HZ,
                1,
            )?,
            converted: Vec::with_capacity(1_024),
            pending: Vec::with_capacity(1_024),
        })
    }

    fn push(&mut self, block: Block, deliver: &mut impl FnMut(u64, MicFrame20ms) -> bool) -> bool {
        if self
            .epoch
            .replace(block.epoch)
            .is_some_and(|old| old != block.epoch)
        {
            // Discard both the unfinished 20ms frame and the resampler's filter history.
            self.pending.clear();
            self.converter = StreamingCaptureConverter::new(
                self.rate,
                self.channels,
                TARGET_ASR_SAMPLE_RATE_HZ,
                1,
            )
            .expect("previously validated microphone format");
        }
        self.converter
            .push_interleaved(&block.data[..block.len], &mut self.converted)
            .expect("validated microphone conversion");
        self.pending.extend_from_slice(&self.converted);
        while self.pending.len() >= MIC_FRAME_SAMPLES_16K {
            let slice = &self.pending[..MIC_FRAME_SAMPLES_16K];
            let (peak, rms) = compute_peak_and_rms(slice);
            let samples_i16 = slice.iter().copied().map(float_to_pcm16).collect();
            self.pending.drain(..MIC_FRAME_SAMPLES_16K);
            if !deliver(
                block.epoch,
                MicFrame20ms {
                    samples_i16,
                    peak,
                    rms,
                },
            ) {
                return false;
            }
        }
        true
    }
}

fn build_input_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    input: CallbackInput,
) -> Result<cpal::Stream, String> {
    build_stream_for_sample_format!(
        sample_format,
        "input",
        build_input_stream_typed,
        (device, config, input)
    )
}

fn build_input_stream_typed<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut input: CallbackInput,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    let failed = Arc::clone(&input.failed);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| input.push(data),
            move |_err| failed.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| format!("build_input_stream_failed: {e}"))
}

#[test]
fn callback_overrun_does_not_splice_speech_across_a_gap() {
    let queue = Arc::new(ArrayQueue::new(2));
    let mut input = CallbackInput::new(queue.clone(), Arc::new(AtomicU64::new(0)));
    input.push(&[0.1f32; BLOCK_SAMPLES]);
    input.push(&[0.2f32; BLOCK_SAMPLES + 1]);
    assert!(input.failed.load(Ordering::Acquire));
    assert_eq!(queue.len(), 1);
    queue.pop().unwrap();
    input.push(&[0.3f32; BLOCK_SAMPLES]);
    assert!(queue.is_empty());
}

#[test]
fn callback_grants_isolate_backlog_incomplete_frames_and_resampler_history() {
    for (rate, channels) in [(16_000, 1), (48_000, 2), (44_100, 2)] {
        let queue = Arc::new(ArrayQueue::new(128));
        let grant = Arc::new(AtomicU64::new(4));
        let mut input = CallbackInput::new(queue.clone(), grant.clone());
        let mut framing = Framing::new(rate, channels).unwrap();
        let samples = (rate / 1000 * u32::from(channels)) as usize;
        input.push(&vec![0.8f32; samples * 35]);
        grant.store(5, Ordering::Release);
        input.push(&vec![0.9f32; samples * 10]); // buffer spanning the switch
        input.push(&vec![0.0f32; samples * 55]);
        // The entire backlog is drained only after both epochs have arrived.
        let mut epochs = Vec::new();
        while let Some(block) = queue.pop() {
            assert!(framing.push(block, &mut |epoch, frame| {
                assert_eq!(frame.samples_i16.len(), MIC_FRAME_SAMPLES_16K);
                assert_eq!(frame.samples_i16.iter().any(|&v| v != 0), epoch == 4);
                epochs.push(epoch);
                true
            }));
        }
        assert_eq!(epochs, [4, 5, 5]);
    }
}
