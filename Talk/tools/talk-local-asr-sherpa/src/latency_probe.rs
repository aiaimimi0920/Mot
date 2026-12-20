//! Windows-only, opt-in measurement of the first nonempty online result.
//! No logging or extra messages on the audio path; metadata rides the first partial.

use serde_json::{json, Value};

#[cfg(not(windows))]
compile_error!("latency-probe requires Windows QueryPerformanceCounter");

#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

fn counter() -> i64 {
    let mut value = 0;
    assert_ne!(unsafe { QueryPerformanceCounter(&mut value) }, 0);
    value
}

fn frequency() -> i64 {
    let mut value = 0;
    assert_ne!(unsafe { QueryPerformanceFrequency(&mut value) }, 0);
    value
}

#[derive(Default)]
pub(super) struct FirstPartialProbe {
    model_type: Option<String>,
    samples: usize,
    input_ticks: i64,
    decode_started_ticks: i64,
    decode_finished_ticks: i64,
    decode_calls: usize,
    decode_ticks: i64,
    done: bool,
    report: Option<Value>,
}

impl FirstPartialProbe {
    pub(super) fn new(model_type: Option<String>) -> Self {
        Self {
            model_type,
            ..Self::default()
        }
    }

    pub(super) fn input(&mut self, samples: usize) {
        if !self.done {
            self.input_ticks = counter();
            self.samples += samples;
        }
    }

    pub(super) fn decode_start(&mut self) {
        if !self.done {
            self.decode_started_ticks = counter();
        }
    }

    pub(super) fn decode_end(&mut self) {
        if !self.done {
            self.decode_finished_ticks = counter();
            self.decode_calls += 1;
            self.decode_ticks += self.decode_finished_ticks - self.decode_started_ticks;
        }
    }

    pub(super) fn result(&mut self, text: &str) {
        if !self.done {
            let result_ticks = counter();
            self.done = true;
            self.report = Some(json!({
                "clock": "QueryPerformanceCounter",
                "frequency": frequency(),
                "model_type": self.model_type,
                "samples": self.samples,
                "input_ticks": self.input_ticks,
                "decode_started_ticks": self.decode_started_ticks,
                "decode_finished_ticks": self.decode_finished_ticks,
                "result_ticks": result_ticks,
                "decode_calls": self.decode_calls,
                "decode_ticks": self.decode_ticks,
                "text": text,
            }));
        }
    }

    pub(super) fn take_report(&mut self) -> Option<Value> {
        self.report.take()
    }
}

#[test]
fn first_result_is_recorded_once_without_resetting_accumulation() {
    let mut probe = FirstPartialProbe::default();
    for _ in 0..2 {
        probe.input(1280);
        probe.decode_start();
        probe.decode_end();
    }
    probe.result("向右");
    let report = probe.take_report().unwrap();
    assert_eq!(report["samples"], 2560);
    assert_eq!(report["decode_calls"], 2);
    assert!(report["input_ticks"].as_i64() <= report["decode_started_ticks"].as_i64());
    assert!(report["decode_started_ticks"].as_i64() <= report["result_ticks"].as_i64());
    assert!(report["frequency"].as_i64().unwrap() > 0);
    probe.input(1280);
    probe.decode_start();
    probe.decode_end();
    probe.result("向右走");
    assert!(probe.take_report().is_none());
}
