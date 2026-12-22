//! Time the real Provider → Relay path, not an isolated channel or a game animation.
use super::*;
use std::io::Write;

#[path = "goal_responses_tests.rs"]
mod responses;

fn delta(content: &str) -> String {
    let chunk = json!({"choices":[{"delta":{"content":content}}]});
    format!("data: {chunk}\n\n")
}

#[test]
fn opening_keeps_a_whole_delta_and_rechecks_the_tail_after_settlement() {
    let run = Replay::start(1);
    let (mut stream, _, _) = accept_request(&run.model);
    stream
        .write_all(delta(r##"{"steps":[["#01"],["#02"],"##).as_bytes())
        .unwrap();
    let first = run.recv("queue.submit");
    assert_eq!(first["body"]["payload"]["supersedes"], true);
    finish_plan(stream, r##"["#03"]],"goal_status":"completed"}"##);
    run.ack(&first, &["#01", "#02"], None, scene(8, 1));
    let tail = run.recv("queue.submit");
    assert_eq!(tail["body"]["payload"]["based_on_rev"], 8);
    assert_eq!(tail["body"]["payload"]["supersedes"], false);
    run.ack(&tail, &["#03"], None, scene(9, 2));
    assert_eq!(run.finish("completed", 3)["usage"]["billable_calls"], 1);
}

#[test]
fn implicit_step_uses_a_round_slot_even_when_the_tail_arrives_later() {
    // Two rounds select the 16-slot opening tempo; a single-round
    // FastIntuition request would have 32 slots.
    for (split, extra) in [(false, true), (true, true), (true, false)] {
        let (model, service) = model();
        let down = service.relay.subscribe_downlink("hub");
        let svc = Arc::clone(&service);
        let goal = thread::spawn(move || {
            let mut ctx = scene(7, 0);
            ctx["active_methods"][0]["targets"] = json!([{"target_id":"gate","readiness":"ready"}]);
            ctx["active_methods"][1]["targets"] =
                json!([{"target_id":"gate","readiness":"staged","prerequisite_hint":"#01"}]);
            svc.invoke_session(
                "fixture",
                json!({"context":ctx,"command":"先到门口再开门","auto_submit":true,"max_rounds":2}),
            )
            .unwrap()
        });
        let run = Replay {
            service,
            model,
            down,
            goal,
        };
        let (mut stream, _, data) = accept_request(&run.model);
        assert_eq!(data["active_goal"]["max_steps_this_round"], 16);
        let first = r##"{"steps":[["#02",{"target_id":"gate"}],"##;
        let tail = if extra {
            r##"["#03",15]],"reply_text":"已完成","goal_status":"completed"}"##
        } else {
            r##"["#03",14]],"reply_text":"已完成","goal_status":"completed"}"##
        };
        if split {
            stream.write_all(delta(first).as_bytes()).unwrap();
            let frame = run.recv("queue.submit");
            finish_plan(stream, tail);
            run.ack(&frame, &["#01", "#02"], None, scene(8, 1));
            if !extra {
                run.settle(&["#03"; 14], None, scene(9, 2));
            }
        } else {
            finish_plan(stream, &format!("{first}{tail}"));
        }
        let result = if extra {
            run.finish("blocked", if split { 2 } else { 0 })
        } else {
            run.finish("completed", 16)
        };
        assert_eq!(result["usage"]["billable_calls"], 1);
        assert_eq!(result["reply_text"] == "已完成", !extra);
    }
}

#[derive(Clone, Copy, Debug)]
enum Input {
    Open,
    Closed,
    Burst,
    Gap,
}

fn sample(input: Input) -> (u128, u128, bool) {
    let (model, service) = model();
    let down = service.relay.subscribe_downlink("hub");
    let start = Instant::now();
    let goal = invoke(&service, 1);
    let run = Replay {
        service,
        model,
        down,
        goal,
    };
    let (mut stream, _, _) = accept_request(&run.model);
    stream.set_nodelay(true).unwrap();
    let first = delta(r##"{"steps":[["#01"]"##);
    let second = delta(r##",["#02"]]"##);
    let wire = match input {
        Input::Closed => delta(r##"{"steps":[["#01"]]"##),
        Input::Burst => first + &second,
        _ => first,
    };
    let send = Instant::now();
    stream.write_all(wire.as_bytes()).unwrap();
    let delayed = matches!(input, Input::Gap).then(|| {
        let mut writer = stream.try_clone().unwrap();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(8));
            writer.write_all(second.as_bytes()).unwrap();
        })
    });
    let frame = run.recv("queue.submit");
    let submit = Instant::now();
    if let Some(worker) = delayed {
        worker.join().unwrap();
    }
    // Both controls withhold goal_status and [DONE] until after the first dispatch.
    let end = if matches!(input, Input::Open) {
        r#"],"goal_status":"completed"}"#
    } else {
        r#", "goal_status":"completed"}"#
    };
    finish_plan(stream, end);
    let ids = ["#01", "#02"];
    let count = if matches!(input, Input::Burst | Input::Gap) {
        2
    } else {
        1
    };
    let n = frame["body"]["payload"]["steps"].as_array().unwrap().len();
    assert!((1..=count).contains(&n));
    run.ack(&frame, &ids[..n], None, scene(8, 1));
    if n < count {
        run.settle(&ids[n..], None, scene(9, 2));
    }
    assert_eq!(run.finish("completed", count)["usage"]["billable_calls"], 1);
    (
        (submit - start).as_micros(),
        (submit - send).as_micros(),
        n < count,
    )
}

#[test]
#[ignore = "manual paired release benchmark"]
fn perf_first_queue_dispatch() {
    for input in [Input::Open, Input::Closed, Input::Burst, Input::Gap] {
        sample(input);
        let mut total = Vec::new();
        let mut dispatch = Vec::new();
        let mut split = 0;
        for _ in 0..20 {
            let (invoke_us, delta_us, two_queues) = sample(input);
            total.push(invoke_us);
            dispatch.push(delta_us);
            split += usize::from(two_queues);
        }
        total.sort_unstable();
        dispatch.sort_unstable();
        println!("{input:?} invoke_us={total:?} delta_us={dispatch:?} split={split}/20");
    }
}
