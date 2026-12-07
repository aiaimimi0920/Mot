use super::*;
use std::sync::mpsc;

#[test]
fn stream_drop_shuts_down_idle_socket_and_joins_worker() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (connected_tx, connected_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
            .unwrap();
        connected_tx.send(()).unwrap();
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).unwrap(), 0);
    });
    let sdk = Arc::new(OriginSdk::new(
        "slot",
        "companion",
        "player_metered",
        "",
        "",
        Box::new(|_, _| {}),
    ));
    let client =
        OutboundExecuteStreamClient::start(sdk, &format!("http://127.0.0.1:{port}"), "slot", "")
            .unwrap();
    connected_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    drop(client);
    server.join().unwrap();
}

#[test]
fn execute_reply_rejects_http_error_status() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
        }
        let mut body = [0; 2];
        reader.read_exact(&mut body).unwrap();
        socket
            .write_all(
                b"HTTP/1.1 503 Unavailable\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            )
            .unwrap();
    });
    let error = post_keepalive_reply(&mut None, "127.0.0.1", port, "/reply", "", "{}").unwrap_err();
    assert!(error.contains("HTTP 503"));
    server.join().unwrap();
}

#[test]
fn loopback_transport_rejects_remote_and_header_injection() {
    assert!(HttpHubTransportClient::new("http://192.168.1.1:80", "").is_err());
    assert!(HttpHubTransportClient::new("http://127.0.0.1:80", "x\r\nInjected: true").is_err());
    assert!(HttpHubTransportClient::new("http://127.0.0.1:80/a\r\n", "").is_err());
    assert!(HttpHubTransportClient::new("http://[::1]:80", "").is_ok());
}

#[test]
fn listener_reports_preacceptance_rejection_on_wire() {
    let sdk = Arc::new(OriginSdk::new(
        "slot",
        "companion",
        "player_metered",
        "",
        "",
        Box::new(|_, _| {}),
    ));
    let listener = LoopbackExecuteListener::start(sdk, 0, "").unwrap();
    let mut socket = TcpStream::connect(("127.0.0.1", listener.bound_port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let body = r#"{"g2a_version":"0.0.1","request_id":"rejected","operation":"origin.execute","payload":{"slot_id":"other","epoch":1,"kind":"cancel","execution_id":"id","args":{}}}"#;
    write!(socket, "POST /g2a/v1/origin/execute HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let (status, response, _) = read_http_response(&mut socket).unwrap();
    assert_eq!(status, 404);
    let response = parse_strict_json(&response).unwrap();
    assert_eq!(
        response.as_object().unwrap()["acceptance"].as_str(),
        Some("not_accepted")
    );
    assert_eq!(response.as_object().unwrap()["result"], JsonValue::Null);
}
