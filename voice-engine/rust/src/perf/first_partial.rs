//! Test-only first-result timestamps. All QPC anchors share one Windows clock.
use serde_json::{json, Value};
use std::sync::Mutex;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

pub(crate) fn counter() -> i64 {
    #[cfg(windows)]
    {
        let mut value = 0;
        assert_ne!(unsafe { QueryPerformanceCounter(&mut value) }, 0);
        value
    }
    #[cfg(not(windows))]
    panic!("the first-partial probe requires Windows QPC");
}

fn frequency() -> i64 {
    #[cfg(windows)]
    {
        let mut value = 0;
        assert_ne!(unsafe { QueryPerformanceFrequency(&mut value) }, 0);
        value
    }
    #[cfg(not(windows))]
    panic!("the first-partial probe requires Windows QPC");
}

struct Trial {
    feed_ticks: i64,
    release_ticks: Option<i64>,
    tail_ticks: Option<i64>,
    stop_ticks: Option<i64>,
    received_ticks: Option<i64>,
    event_ticks: Option<i64>,
    worker: Option<Value>,
}

static TRIAL: Mutex<Option<Trial>> = Mutex::new(None);

pub(crate) fn begin() {
    if std::env::var_os("MOT_PTT_PROBE_FIRST_STAGES").is_some() {
        *TRIAL.lock().unwrap() = Some(Trial {
            feed_ticks: counter(),
            release_ticks: None,
            tail_ticks: None,
            stop_ticks: None,
            received_ticks: None,
            event_ticks: None,
            worker: None,
        });
    }
}

// Keep the first wire result even when the ordinary live poll missed it.
// Tail and stop reads are diagnostic only and never create a subtitle.
pub(crate) fn release() {
    if let Some(t) = TRIAL.lock().unwrap().as_mut() {
        t.release_ticks = Some(counter());
    }
}

pub(crate) fn tail() {
    if let Some(t) = TRIAL.lock().unwrap().as_mut() {
        t.tail_ticks.get_or_insert_with(counter);
    }
}

pub(crate) fn stop() {
    if let Some(t) = TRIAL.lock().unwrap().as_mut() {
        t.stop_ticks.get_or_insert_with(counter);
    }
}

pub(crate) fn received(frame: &str) {
    let mut guard = TRIAL.lock().unwrap();
    let Some(trial) = guard.as_mut().filter(|t| t.received_ticks.is_none()) else {
        return;
    };
    let received = counter();
    let frame: Value = serde_json::from_str(frame).expect("worker frame");
    if frame["type"] != "partial" || frame["text"].as_str().is_none_or(|t| t.trim().is_empty()) {
        return;
    }
    trial.received_ticks = Some(received);
    trial.worker = frame.get("latency_probe").cloned();
}

pub(crate) fn emitted(kind: &str, mode: Option<&str>) {
    if kind != "asr_partial" || mode != Some("push_to_talk") {
        return;
    }
    if let Some(trial) = TRIAL.lock().unwrap().as_mut() {
        trial.event_ticks.get_or_insert_with(counter);
    }
}

pub(crate) fn finish() {
    let Some(trial) = TRIAL.lock().unwrap().take() else {
        return;
    };
    println!(
        "ptt_first_stages={}",
        json!({
            "clock": "QueryPerformanceCounter",
            "frequency": frequency(),
            "feed_ticks": trial.feed_ticks,
            "release_ticks": trial.release_ticks,
            "tail_ticks": trial.tail_ticks,
            "stop_ticks": trial.stop_ticks,
            "received_ticks": trial.received_ticks,
            "event_ticks": trial.event_ticks,
            "worker": trial.worker,
        })
    );
}
