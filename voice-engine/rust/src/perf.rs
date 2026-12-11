use std::time::Instant;

pub(crate) mod first_partial;

pub(crate) fn measure(name: &str, iters: usize, mut run: impl FnMut()) {
    run();
    let mut samples = [0; 5];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..iters {
            run();
        }
        *sample = start.elapsed().as_nanos() / iters as u128;
    }
    samples.sort_unstable();
    println!("{name}: {samples:?} ns/op; median={}", samples[2]);
}

pub(crate) fn trace_ptt_phase(name: &str, started: Instant) {
    if std::env::var_os("MOT_PTT_PROBE_WAV_DIR").is_some() {
        println!(
            "ptt_phase {name}_ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

// Only live PTT sessions in the manual WAV probe, never warm-up or batch fallback.
pub(crate) fn ptt_probe_tail(session: &str) -> Option<Vec<i16>> {
    if !session.starts_with("push_to_talk-") || std::env::var_os("MOT_PTT_PROBE_WAV_DIR").is_none()
    {
        return None;
    }
    let ms = std::env::var_os("MOT_PTT_PROBE_TAIL_MS")?;
    let ms = ms
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n <= 1200)
        .expect("MOT_PTT_PROBE_TAIL_MS must be in 0..=1200");
    Some(vec![0; ms * 16])
}
