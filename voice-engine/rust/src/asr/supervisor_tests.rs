use super::*;

#[test]
fn sherpa_worker_fixture_child() {
    if std::env::var_os("MOT_TEST_SHERPA_LIVENESS_CHILD").is_some() {
        let _ = io::stdin().read(&mut [0]);
    }
}

fn fixture_worker(port: u16, startup_deadline: Option<Instant>) -> RunningSherpaChild {
    let exe = std::env::current_exe().unwrap();
    let child = Command::new(&exe)
        .args([
            "--exact",
            "asr::supervisor_tests::sherpa_worker_fixture_child",
        ])
        .env("MOT_TEST_SHERPA_LIVENESS_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    RunningSherpaChild {
        child,
        port,
        startup_deadline,
        requested_worker: None,
        requested_model_dir: None,
        verified: None,
        ready: Default::default(),
        bundle: DiscoveredSherpaBundle {
            worker_exe: exe,
            model_dir: PathBuf::from("fixture-model"),
            model_id: "fixture".into(),
            model_family: "transducer".into(),
            tokens: PathBuf::new(),
            encoder: PathBuf::new(),
            decoder: PathBuf::new(),
            joiner: None,
        },
    }
}

fn accept_ws(listener: &TcpListener) -> WebSocket<TcpStream> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((tcp, _)) => {
                tcp.set_nonblocking(false).unwrap();
                tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
                return tungstenite::accept(tcp).expect("no raw TCP probe before handshake");
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("expected Sherpa session: {e}"),
        }
    }
}

fn read_json(ws: &mut WebSocket<TcpStream>) -> Value {
    serde_json::from_str(ws.read().unwrap().into_text().unwrap().as_str()).unwrap()
}

#[test]
fn optional_preview_never_waits_for_cold_start_or_replaces_a_worker() {
    let supervisor = LocalSherpaSupervisor::new();
    let mut cfg = AsrConfig {
        provider: "cloud".into(),
        ..Default::default()
    };
    assert!(supervisor.warm_preview(&cfg, "missing").unwrap().is_none());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = fixture_worker(port, Some(Instant::now() + SHERPA_LISTEN_TIMEOUT));
    let pid = worker.child.id();
    let mut guard = supervisor.inner.lock().unwrap();
    *guard = Some(worker);
    assert!(supervisor.warm_preview(&cfg, "busy").unwrap().is_none());
    drop(guard);
    assert!(supervisor.warm_preview(&cfg, "cold").unwrap().is_none());
    supervisor
        .inner
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .startup_deadline = None;
    assert!(supervisor
        .warm_preview(&cfg, "not-warmed")
        .unwrap()
        .is_none());
    supervisor
        .inner
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .ready
        .store(true, Ordering::Release);
    cfg.sherpa_model_dir = Some("different".into());
    assert!(supervisor.warm_preview(&cfg, "other").unwrap().is_none());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    cfg.sherpa_model_dir = None;
    let server = std::thread::spawn(move || {
        let mut ws = accept_ws(&listener);
        assert_eq!(read_json(&mut ws)["session_id"], "preview");
        ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
            .unwrap();
        assert_eq!(read_json(&mut ws)["type"], "cancel");
    });
    supervisor
        .warm_preview(&cfg, "preview")
        .unwrap()
        .unwrap()
        .cancel();
    server.join().unwrap();
    assert_eq!(
        supervisor
            .inner
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .child
            .id(),
        pid
    );
}

#[test]
fn batch_asr_sends_coalesced_audio_then_unchanged_silence_tail() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let supervisor = LocalSherpaSupervisor::new();
    *supervisor.inner.lock().unwrap() = Some(fixture_worker(port, None));
    let server = std::thread::spawn(move || {
        let mut ws = accept_ws(&listener);
        assert_eq!(read_json(&mut ws)["session_id"], "batch");
        ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
            .unwrap();
        for (sequence, (count, sample)) in [(6_400, 123i16), (6_400, -125), (37, 512), (5_760, 0)]
            .into_iter()
            .enumerate()
        {
            let frame = read_json(&mut ws);
            assert_eq!(frame["type"], "audio");
            assert_eq!(frame["sequence"], sequence);
            let bytes = BASE64_STANDARD
                .decode(frame["pcm_base64"].as_str().unwrap())
                .unwrap();
            assert_eq!(bytes.len(), count * 2);
            assert!(bytes.chunks_exact(2).all(|pcm| pcm == sample.to_le_bytes()));
        }
        assert_eq!(read_json(&mut ws)["type"], "stop");
        ws.send(Message::Text(
            r#"{"type":"final","text":"recognized"}"#.into(),
        ))
        .unwrap();
    });
    let mut pcm = vec![123; 6_400];
    pcm.resize(12_800, -125);
    pcm.resize(12_837, 512);
    let (text, engine) = supervisor
        .transcribe_pcm16_batch(&AsrConfig::default(), "batch", &pcm, |_| {})
        .unwrap();
    server.join().unwrap();
    assert_eq!(text, "recognized");
    assert_eq!(engine, "sherpa-onnx/fixture");
    assert_eq!(
        supervisor.live_status(),
        Some(("fixture".into(), true, false))
    );
    let mut guard = supervisor.inner.lock().unwrap();
    let child = &mut guard.as_mut().unwrap().child;
    child.kill().unwrap();
    child.wait().unwrap();
    drop(guard);
    assert!(supervisor.live_status().is_none());
}

#[test]
fn partial_text_is_never_an_authoritative_final() {
    for (termination, expected) in [
        ("close", None),
        ("drop", None),
        (r#"{"type":"canceled"}"#, Some("")),
        (r#"{"type":"final","text":"  "}"#, Some("")),
        (
            r#"{"type":"error","message":"sherpa-online produced no final transcript"}"#,
            Some(""),
        ),
        (r#"{"type":"error","message":"failed"}"#, None),
        (r#"{"type":"final","text":"不要走"}"#, Some("不要走")),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut ws = accept_ws(&listener);
            assert_eq!(read_json(&mut ws)["type"], "start");
            ws.send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            assert_eq!(read_json(&mut ws)["type"], "audio");
            assert_eq!(read_json(&mut ws)["type"], "stop");
            ws.send(Message::Text(r#"{"type":"partial","text":"走"}"#.into()))
                .unwrap();
            match termination {
                "close" => ws.close(None).unwrap(),
                "drop" => (),
                text => ws.send(Message::Text(text.into())).unwrap(),
            }
        });
        let stream = SherpaStreamSession::connect(port, "test", "fixture").unwrap();
        let result = stream.finish();
        server.join().unwrap();
        assert_eq!(
            result.as_deref().ok(),
            expected,
            "{termination}: {result:?}"
        );
    }
}

#[test]
fn closed_cached_port_respawns_once_and_boot_warmup_uses_real_inference_session() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let closed_port = allocate_ephemeral_port().unwrap();
    let supervisor = LocalSherpaSupervisor::new();
    let old_worker = fixture_worker(closed_port, None);
    let old_pid = old_worker.child.id();
    *supervisor.inner.lock().unwrap() = Some(old_worker);
    let server = std::thread::spawn(move || {
        let mut first = accept_ws(&listener);
        assert_eq!(read_json(&mut first)["session_id"], "recover");
        first
            .send(Message::Text(r#"{"type":"ready"}"#.into()))
            .unwrap();
        assert_eq!(read_json(&mut first)["type"], "cancel");

        let mut warm = accept_ws(&listener);
        let start = read_json(&mut warm);
        assert_eq!(start["type"], "start");
        assert_eq!(start["session_id"], "warmup-boot");
        warm.send(Message::Text(r#"{"type":"ready"}"#.into()))
            .unwrap();
        for (sequence, samples) in [(0, SHERPA_FRAME_SAMPLES), (1, SHERPA_TAIL_SILENCE.len())] {
            let audio = read_json(&mut warm);
            assert_eq!(audio["type"], "audio");
            assert_eq!(audio["sequence"], sequence);
            assert_eq!(
                BASE64_STANDARD
                    .decode(audio["pcm_base64"].as_str().unwrap())
                    .unwrap(),
                vec![0; samples * 2]
            );
        }
        assert_eq!(read_json(&mut warm)["type"], "stop");
        warm.send(Message::Text(
            r#"{"type":"error","message":"sherpa-online produced no final transcript"}"#.into(),
        ))
        .unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    });
    let mut respawns = 0;
    let (stream, endpoint) = supervisor
        .open_stream_recovering(None, None, "recover", &|| true, |_, _| {
            respawns += 1;
            Ok(fixture_worker(
                port,
                Some(Instant::now() + Duration::from_secs(3)),
            ))
        })
        .unwrap();
    assert_eq!(respawns, 1);
    assert_ne!(endpoint.pid, old_pid);
    assert_eq!(endpoint.port, port);
    stream.cancel();
    let (warm_port, bundle) = supervisor
        .warm_up_with(None, None, |_, _| panic!("warm worker should not respawn"))
        .unwrap();
    assert_eq!(warm_port, port);
    assert_eq!(bundle.model_id, "fixture");
    server.join().unwrap();
}

#[test]
fn canceling_a_cold_listener_wait_does_not_retire_the_boot_worker() {
    let supervisor = LocalSherpaSupervisor::new();
    let cold = fixture_worker(
        allocate_ephemeral_port().unwrap(),
        Some(Instant::now() + SHERPA_LISTEN_TIMEOUT),
    );
    let pid = cold.child.id();
    *supervisor.inner.lock().unwrap() = Some(cold);
    let checks = std::cell::Cell::new(0);
    let result = supervisor.open_stream_recovering(
        None,
        None,
        "canceled",
        &|| {
            checks.set(checks.get() + 1);
            checks.get() <= 2
        },
        |_, _| panic!("a canceled capture cannot start a new worker"),
    );
    assert_eq!(result.err().unwrap(), "sherpa_capture_canceled");
    let mut guard = supervisor.inner.lock().unwrap();
    let running = guard.as_mut().unwrap();
    assert_eq!(running.child.id(), pid);
    assert!(running.child.try_wait().unwrap().is_none());
    assert!(running.startup_deadline.is_some());
}

fn failed_warmup_starts(previous: Option<Instant>) -> usize {
    let supervisor = LocalSherpaSupervisor::new();
    let exited = |deadline| {
        let mut child = fixture_worker(allocate_ephemeral_port().unwrap(), deadline);
        child.child.kill().unwrap();
        child.child.wait().unwrap();
        child
    };
    *supervisor.inner.lock().unwrap() = Some(exited(previous));
    let mut starts = 0;
    let error = supervisor
        .warm_up_with(None, None, |_, _| {
            starts += 1;
            Ok(exited(Some(Instant::now() + SHERPA_LISTEN_TIMEOUT)))
        })
        .unwrap_err();
    assert!(
        error.starts_with("sherpa_worker_exited_during_startup:"),
        "{error}"
    );
    assert!(supervisor.inner.lock().unwrap().is_none());
    starts
}

#[test]
fn worker_exiting_before_warmup_handoff_consumes_the_first_attempt() {
    // try_new starts a verified child synchronously. The warm-up thread may
    // not run until that child has already exited.
    let deadline = Instant::now() + SHERPA_LISTEN_TIMEOUT;
    assert_eq!(failed_warmup_starts(Some(deadline)), 1);
}

#[test]
fn dead_idle_worker_does_not_consume_a_new_cold_retry() {
    assert_eq!(failed_warmup_starts(None), 2);
}

#[test]
fn exhausted_cold_listen_window_does_not_load_the_model_twice() {
    let supervisor = LocalSherpaSupervisor::new();
    let closed_port = allocate_ephemeral_port().unwrap();
    let mut starts = 0;
    let result = supervisor.open_stream_recovering(None, None, "cold", &|| true, |_, _| {
        starts += 1;
        Ok(fixture_worker(
            closed_port,
            Some(Instant::now() - Duration::from_millis(1)),
        ))
    });
    assert_eq!(result.err().unwrap(), "sherpa_worker_listen_timeout");
    assert_eq!(starts, 1);
    assert!(supervisor.inner.lock().unwrap().is_none());
}

#[test]
fn stale_cold_endpoint_error_cannot_kill_a_worker_that_became_ready() {
    let supervisor = LocalSherpaSupervisor::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let recover = std::thread::scope(|scope| {
        let (send_pid, receive_pid) = std::sync::mpsc::channel();
        let (cold_started, wait_for_cold) = std::sync::mpsc::channel();
        let server = scope.spawn(move || {
            let mut cold = accept_ws(&listener);
            assert_eq!(read_json(&mut cold)["session_id"], "cold");
            cold_started.send(()).unwrap();
            let mut foreground = accept_ws(&listener);
            assert_eq!(read_json(&mut foreground)["session_id"], "foreground");
            foreground
                .send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            let foreground_pid = receive_pid.recv_timeout(Duration::from_secs(3)).unwrap();
            cold.send(Message::Text(
                r#"{"type":"error","message":"fixture rejected first session"}"#.into(),
            ))
            .unwrap();
            let mut retried = accept_ws(&listener);
            assert_eq!(read_json(&mut retried)["session_id"], "cold");
            retried
                .send(Message::Text(r#"{"type":"ready"}"#.into()))
                .unwrap();
            foreground_pid
        });
        let cold = scope.spawn(|| {
            supervisor.open_stream_recovering(None, None, "cold", &|| true, |_, _| {
                Ok(fixture_worker(
                    port,
                    Some(Instant::now() + Duration::from_secs(5)),
                ))
            })
        });
        wait_for_cold.recv_timeout(Duration::from_secs(3)).unwrap();
        let foreground = supervisor
            .open_stream_recovering(None, None, "foreground", &|| true, |_, _| {
                panic!("foreground must reuse the starting worker")
            })
            .unwrap();
        send_pid.send(foreground.1.pid).unwrap();
        let cold = cold.join().unwrap().unwrap();
        assert_eq!(cold.1.pid, server.join().unwrap());
        cold
    });
    assert_eq!(recover.1.port, port);
}
