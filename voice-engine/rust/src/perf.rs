use std::time::Instant;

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
