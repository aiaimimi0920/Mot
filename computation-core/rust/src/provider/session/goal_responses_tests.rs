//! Responses-only providers may send a full plan without a single text delta.
use super::*;
use crate::provider::session::reaction_tests::accept_sse;
use std::net::TcpStream;

fn start() -> (Replay, TcpStream) {
    let (model, service) = model();
    let mut cfg = service.current_ai_config().unwrap();
    cfg.api_style = "responses".into();
    service
        .lookup_session("fixture")
        .unwrap()
        .lock()
        .unwrap()
        .ai_override = Some(cfg);
    let down = service.relay.subscribe_downlink("hub");
    let goal = invoke(&service, 1);
    let (stream, request) = accept_sse(&model, "/v1/responses");
    assert_eq!(request["stream"], true);
    stream.set_nodelay(true).unwrap();
    (
        Replay {
            service,
            model,
            down,
            goal,
        },
        stream,
    )
}

fn completed(text: &str) -> String {
    let event = json!({"type":"response.completed", "response":{
        "status":"completed", "output":[{"type":"message", "content":[{"type":"output_text", "text":text}]}],
        "usage":{"input_tokens":47, "output_tokens":12, "total_tokens":59}
    }});
    format!("data: {event}\n\n")
}

fn tail(mut stream: TcpStream) {
    let usage = json!({"usage":{"output_tokens":15,"total_tokens":62}});
    write!(stream, "data: {usage}\n\ndata: [DONE]\n\n").unwrap();
}

const PLAN: &str = r##"{"steps":[["#01"],["#02"]],"goal_status":"completed"}"##;

fn sample_completion(with_delta: bool, trailer_delay: Option<Duration>) -> u128 {
    let (run, mut stream) = start();
    let mut wire = String::new();
    if with_delta {
        let delta = json!({"type":"response.output_text.delta","delta":PLAN});
        wire.push_str(&format!("data: {delta}\n\n"));
    }
    wire.push_str(&completed(PLAN));
    let sent = Instant::now();
    stream.write_all(wire.as_bytes()).unwrap();
    let writer = trailer_delay.map(|delay| {
        let copy = stream.try_clone().unwrap();
        thread::spawn(move || {
            thread::sleep(delay);
            tail(copy);
        })
    });
    let frame = run.recv("queue.submit");
    let us = sent.elapsed().as_micros();
    if let Some(worker) = writer {
        worker.join().unwrap();
    } else {
        // No wall-clock threshold: the trailer cannot cause this dispatch.
        assert!(!run.goal.is_finished());
        tail(stream);
    }
    run.ack(&frame, &["#01", "#02"], None, scene(8, 1));
    let result = run.finish("completed", 2);
    let usage = &result["usage"];
    assert_eq!(usage["billable_calls"], 1);
    assert_eq!(usage["prompt_tokens"], 47);
    assert_eq!(usage["completion_tokens"], 15);
    assert_eq!(usage["total_tokens"], 62);
    us
}

#[test]
fn responses_completion_dispatches_before_trailer_and_accounts_late_usage() {
    sample_completion(false, None);
    sample_completion(true, None);
}

#[test]
fn responses_part_is_not_a_plan_and_terminal_text_is_not_replayed() {
    let (run, mut stream) = start();
    let draft = r##"{"steps":[["#03"]],"goal_status":"completed"}"##;
    let part = json!({"type":"response.output_text.done", "text":draft});
    write!(stream, "data: {part}\n\n").unwrap();
    let wire = completed(PLAN);
    write!(stream, "{wire}").unwrap();
    let frame = run.recv("queue.submit");
    let duplicate = json!({"type":"response.output_text.delta","delta":draft});
    write!(stream, "{wire}data: {duplicate}\n\n").unwrap();
    tail(stream);
    run.ack(&frame, &["#01", "#02"], None, scene(8, 1));
    assert_eq!(run.finish("completed", 2)["usage"]["total_tokens"], 62);
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_responses_queue_dispatch() {
    for with_delta in [false, true] {
        let sample = || sample_completion(with_delta, Some(Duration::from_millis(40)));
        sample();
        let mut times: Vec<_> = (0..20).map(|_| sample()).collect();
        times.sort_unstable();
        println!("responses with_delta={with_delta} dispatch_us={times:?}");
    }
}
