use g2a_companion_core::{
    context::{Frame, Status},
    mood::{Ranker, Round, Voice},
};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
fn frame(turn: u64, status: Status) -> Frame {
    Frame {
        reason: None,
        epoch: 1,
        rev: turn + 1,
        turn,
        status,
        legal: vec!["观察".into()],
    }
}
#[test]
fn public_loss_is_acknowledged_once_only_with_chat_permission() {
    for voice in [Voice::Warm, Voice::Quiet, Voice::NotAuthorized] {
        let mut round = Round::default();
        let now = Instant::now();
        round
            .observe(frame(0, Status::Playing), now, voice, false, None)
            .unwrap();
        let loss = frame(1, Status::Lost);
        let msg = round
            .observe(loss.clone(), now, voice, false, None)
            .unwrap();
        match voice {
            Voice::NotAuthorized => assert!(msg.is_null()),
            _ => assert_eq!(msg["reason"], "public_loss"),
        }
        assert!(round
            .observe(loss, now + Duration::from_secs(20), voice, false, None)
            .unwrap()
            .is_null());
    }
}
#[test]
fn distinct_retry_cues_respect_cooldown_not_just_duplicate_frame_detection() {
    let mut r = Round::default();
    let start = Instant::now();
    for (turn, second, status, expected) in [
        (0, 0, Status::Playing, None),
        (1, 1, Status::Lost, Some("public_loss")),
        (2, 2, Status::Playing, None),
        (3, 3, Status::Lost, None),
        (4, 12, Status::Playing, None),
        (5, 13, Status::Lost, Some("public_loss")),
        (6, 90, Status::Lost, None),
    ] {
        let msg = r
            .observe(
                frame(turn, status),
                start + Duration::from_secs(second),
                Voice::Quiet,
                false,
                None,
            )
            .unwrap();
        assert_eq!(msg["reason"].as_str(), expected);
    }
}
#[test]
fn uncertain_board_is_not_a_loss_or_an_invitation_to_repeat() {
    let mut round = Round::default();
    let mut f = frame(0, Status::Playing);
    f.legal.clear();
    f.reason = Some("public_board_unavailable");
    let t = Instant::now();
    let first = round
        .observe(f.clone(), t, Voice::Warm, false, None)
        .unwrap();
    assert_eq!(first["reason"], "public_board_unavailable");
    assert!(first["text"].as_str().unwrap().contains("不能说这盘无解"));
    assert!(round.suggestion().is_none());
    f.turn += 1;
    f.rev += 1;
    assert!(round
        .observe(
            f.clone(),
            t + Duration::from_secs(60),
            Voice::Warm,
            false,
            None
        )
        .unwrap()
        .is_null());
    for voice in [Voice::NotAuthorized, Voice::Quiet] {
        assert!(Round::default()
            .observe(f.clone(), t, voice, false, None)
            .unwrap()
            .is_null());
    }
}
#[test]
fn simulated_good_bad_and_timed_out_ranker() {
    for (reply, delay, variant) in [
        (r#"{"variant":1}"#, 0, true),
        ("bad json", 0, false),
        (r#"{"variant":1,"action":"submit"}"#, 0, false),
        (r#"{"variant":1}"#, 450, false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let model = Ranker(listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&s).read_line(&mut line).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&line).unwrap(),
                serde_json::json!({"cue":"first_public_view","variants":2})
            );
            thread::sleep(Duration::from_millis(delay));
            let _ = writeln!(s, "{reply}");
        });
        let mut r = Round::default();
        let t = Instant::now();
        let out = r
            .observe(
                frame(0, Status::Playing),
                t,
                Voice::Warm,
                false,
                Some(&model),
            )
            .unwrap();
        assert_eq!(out["text"].as_str().unwrap().starts_with("先不急"), variant);
        assert_eq!(r.suggestion().unwrap().0, "观察");
        assert!(t.elapsed() < Duration::from_millis(400));
        worker.join().unwrap();
    }
}
#[test]
fn offline_cooldown_no_repeat_and_epoch_boundary() {
    let mut r = Round::default();
    let t = Instant::now();
    let observe = |r: &mut Round, f, sec| {
        r.observe(f, t + Duration::from_secs(sec), Voice::Warm, false, None)
            .unwrap()
    };
    assert_eq!(
        observe(&mut r, frame(0, Status::Playing), 0)["reason"],
        "first_public_view"
    );
    assert!(observe(&mut r, frame(1, Status::Playing), 1).is_null());
    let a = observe(&mut r, frame(2, Status::Playing), 12);
    let b = observe(&mut r, frame(3, Status::Playing), 24);
    assert_eq!(a["reason"], "public_turn_advanced");
    assert_ne!(a["text"], b["text"]);
    assert_eq!(
        observe(&mut r, frame(4, Status::Lost), 25)["reason"],
        "public_loss"
    );
    assert!(observe(&mut r, frame(4, Status::Lost), 39).is_null());
    let mut f = frame(0, Status::Playing);
    f.epoch = 2;
    observe(&mut r, f, 40);
    let mut win = frame(1, Status::Won);
    win.epoch = 2;
    assert_eq!(observe(&mut r, win, 41)["reason"], "public_win");
    assert!(r
        .observe(frame(5, Status::Lost), t, Voice::Warm, false, None)
        .is_err());
}
#[test]
fn quiet_acknowledges_only_a_new_outcome_once() {
    for (status, words) in [
        (Status::Won, "过关了！"),
        (Status::Lost, "这局先歇一下也好。"),
    ] {
        let t = Instant::now();
        let mut round = Round::default();
        let observe = |r: &mut Round, f| r.observe(f, t, Voice::Quiet, false, None).unwrap();
        assert!(observe(&mut round, frame(0, Status::Playing)).is_null());
        assert!(observe(&mut round, frame(1, Status::Playing)).is_null());
        assert_eq!(observe(&mut round, frame(2, status))["text"], words);
        assert!(observe(&mut round, frame(2, status)).is_null());
        assert!(observe(&mut Round::default(), frame(2, status)).is_null());
    }
}
#[test]
fn ten04_only_witnessed_outcomes_interrupt() {
    for (status, other, phrase) in [
        (Status::Won, Status::Lost, "过关了！"),
        (Status::Lost, Status::Won, "这局先歇一下也好。"),
    ] {
        let t = Instant::now();
        let mut r = Round::default();
        r.observe(frame(0, Status::Playing), t, Voice::Quiet, false, None)
            .unwrap();
        assert!(r
            .observe(frame(8, status), t, Voice::Quiet, false, None)
            .unwrap()
            .is_null());
        assert!(r
            .observe(frame(9, other), t, Voice::Quiet, false, None)
            .unwrap()
            .is_null());
        r.observe(frame(10, Status::Playing), t, Voice::Quiet, false, None)
            .unwrap();
        assert_eq!(
            r.observe(frame(11, status), t, Voice::Quiet, false, None)
                .unwrap()["text"],
            phrase
        );
    }
}
#[test]
fn ten07_revision_noise_preserves_adjacent_choice() {
    let mut r = Round::default();
    let t = Instant::now();
    r.observe(frame(0, Status::Playing), t, Voice::Quiet, false, None)
        .unwrap();
    let mut next = frame(1, Status::Playing);
    next.legal.push("新入口".into());
    for rev in 2..70 {
        next.rev = rev;
        assert!(r
            .observe(next.clone(), t, Voice::Quiet, false, None)
            .unwrap()
            .is_null());
        assert_eq!(r.suggestion(), Some(("新入口", "newly_available_choice")));
    }
    next.rev -= 1;
    assert!(matches!(
        r.observe(next, t, Voice::Quiet, false, None),
        Err("stale_context")
    ));
    assert_eq!(r.suggestion(), Some(("新入口", "newly_available_choice")));
}
#[test]
fn ten08_failed_model_backs_off_without_silencing_player() {
    use g2a_companion_core::mood::CompanionModel;
    struct Intermittent(std::cell::Cell<u8>);
    impl CompanionModel for Intermittent {
        fn pick(&self, _: &str) -> Option<usize> {
            let n = self.0.get();
            self.0.set(n + 1);
            if n == 0 {
                None
            } else {
                Some(1)
            }
        }
    }
    let model = Intermittent(0.into());
    let t = Instant::now();
    let mut r = Round::default();
    for (turn, sec, calls) in [(0, 0, 1), (1, 15, 1), (2, 30, 1), (3, 61, 2)] {
        let v = r
            .observe(
                frame(turn, Status::Playing),
                t + Duration::from_secs(sec),
                Voice::Warm,
                false,
                Some(&model),
            )
            .unwrap();
        assert!(v["text"].is_string());
        assert_eq!(model.0.get(), calls);
    }
}
