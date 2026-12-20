//! Explicit/manual test helper. Reports only timestamped peaks, never audio samples.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        None => monitor_output(),
        Some("--mic-frames") => probe_mic_frames(),
        Some(_) => Err("usage: wasapi_output_probe [--mic-frames]".into()),
    }
}

#[cfg(windows)]
fn monitor_output() -> Result<(), Box<dyn std::error::Error>> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::SampleFormat;
    use std::io::{self, BufRead, Write};
    use std::sync::mpsc::sync_channel;
    use std::time::Instant;

    let device = cpal::host_from_id(cpal::HostId::Wasapi)?
        .default_output_device()
        .ok_or("no default WASAPI output")?;
    // CPAL opens a loopback capture stream when input is requested on a render endpoint.
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config = supported.config();
    let origin = Instant::now();
    let (tx, rx) = sync_channel(128);
    let (errors, error_rx) = sync_channel(1);
    let stream = device.build_input_stream_raw(
        &config,
        format,
        move |data, _| {
            let peak = match format {
                SampleFormat::F32 => data
                    .as_slice::<f32>()
                    .unwrap()
                    .iter()
                    .fold(0.0_f32, |p, x| p.max(x.abs())),
                SampleFormat::I16 => data
                    .as_slice::<i16>()
                    .unwrap()
                    .iter()
                    .map(|x| f32::from(*x).abs() / 32768.0)
                    .fold(0.0_f32, f32::max),
                _ => unreachable!("format checked before play"),
            };
            let _ = tx.try_send((origin.elapsed().as_micros(), peak));
        },
        move |error| {
            let _ = errors.try_send(error);
        },
        None,
    )?;
    if !matches!(format, SampleFormat::F32 | SampleFormat::I16) {
        return Err(format!("unsupported loopback format: {format:?}").into());
    }
    stream.play()?;
    let (done_tx, done) = sync_channel(1);
    std::thread::spawn(move || {
        let _ = io::stdin().lock().lines().next();
        let _ = done_tx.try_send(());
    });
    let mut out = io::stdout().lock();
    writeln!(out, "ready")?;
    out.flush()?;
    while done.try_recv().is_err() {
        if let Ok(error) = error_rx.try_recv() {
            return Err(error.into());
        }
        if let Ok((elapsed, peak)) = rx.recv_timeout(std::time::Duration::from_millis(40)) {
            writeln!(out, "{elapsed} {peak:.6}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn probe_mic_frames() -> Result<(), Box<dyn std::error::Error>> {
    use mot_voice_engine::audio_io::{ContinuousMicHandle, MicFrame20ms, MIC_FRAME_SAMPLES_16K};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let (tx, rx) = channel::<MicFrame20ms>();
    let started = Instant::now();
    let mic = ContinuousMicHandle::start(tx)?;
    let result = (|| {
        let deadline = started + Duration::from_secs(5);
        let mut first = None;
        let mut nonzero = 0;
        for _ in 0..50 {
            let frame = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            first.get_or_insert_with(|| started.elapsed());
            if frame.samples_i16.len() != MIC_FRAME_SAMPLES_16K {
                return Err("unexpected microphone frame size".into());
            }
            nonzero += usize::from(frame.samples_i16.iter().any(|&s| s != 0));
        }
        println!(
            "{}: 50 x 20 ms @ 16 kHz mono; first frame {} ms; total {} ms; nonzero frames {nonzero}",
            mic.device_name,
            first.expect("at least one frame was received").as_millis(),
            started.elapsed().as_millis()
        );
        Ok(())
    })();
    mic.stop();
    result
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WASAPI loopback is only available on Windows");
    std::process::exit(1);
}
