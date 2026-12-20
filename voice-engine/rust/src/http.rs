//! Lightweight loopback HTTP control server for `mot-voiced` (`127.0.0.1:19450`).

use crate::engine::{ControllerPoll, InputClient, VoiceEngine};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
mod access;
use access::{Access, Role};

const MAX_HTTP_BODY_BYTES: usize = 24 * 1024 * 1024; // 24MB to allow WAV base64 injection
const MAX_HTTP_HEAD_BYTES: u64 = 16 * 1024;
type RequestError = (u16, &'static str);

#[derive(Debug)]
struct Request {
    role: Role,
    method: String,
    target: String,
    body: Vec<u8>,
    keep_alive: bool,
}

pub struct VoiceListener {
    listener: TcpListener,
    access: Arc<Access>,
}

impl VoiceListener {
    pub fn bind(listen_addr: &str) -> Result<Self, String> {
        let address = access::listen_address(listen_addr)?;
        let access = Arc::new(Access::from_env()?);
        let listener = TcpListener::bind(address)
            .map_err(|e| format!("failed to bind mot-voiced on {address}: {e}"))?;
        Ok(Self { listener, access })
    }

    pub fn serve(self, engine: Arc<VoiceEngine>) -> Result<(), String> {
        let address = self.listener.local_addr().map_err(|e| e.to_string())?;
        eprintln!("[mot-voiced] listening on http://{address}");
        for incoming in self.listener.incoming() {
            let stream = incoming.map_err(|e| format!("voice_accept_failed: {e}"))?;
            // Only connection threads own a clone. Bound slow readers and keep-alive sockets.
            if Arc::strong_count(&self.access) > 32 {
                continue;
            }
            let access = Arc::clone(&self.access);
            let eng = Arc::clone(&engine);
            std::thread::Builder::new()
                .spawn(move || {
                    let mut controller = ControllerPoll::new(&eng);
                    let _ = serve_connection(
                        stream,
                        |m, p, a| access.authorize(m, p, a),
                        |request| route_request(&eng, request, &mut controller),
                        |_| {},
                    );
                })
                .map_err(|e| format!("voice_connection_thread: {e}"))?;
        }
        Ok(())
    }
}

pub fn serve_http(listen_addr: &str, engine: Arc<VoiceEngine>) -> Result<(), String> {
    VoiceListener::bind(listen_addr)?.serve(engine)
}

#[cfg(test)]
pub(crate) const UI_PROBE_TOKEN: &str =
    "ab8912af450d3452ab8912af450d3452ab8912af450d3452ab8912af450d3452";

#[cfg(test)]
pub(crate) fn serve_ptt_ui_probe_connection(
    stream: TcpStream,
    engine: &Arc<VoiceEngine>,
    on_stop: impl Fn(u64, u64, Duration, f64),
) {
    use std::cell::Cell;
    use std::time::{SystemTime, UNIX_EPOCH};

    let peer = stream.peer_addr().unwrap();
    let mut last_ptt = None;
    let pending_ptt = Cell::new(None);
    let access = Access::new(UI_PROBE_TOKEN.into(), None, false).unwrap();
    let mut controller = ControllerPoll::new(engine);
    let outcome = serve_connection(
        stream,
        |m, p, a| {
            if m == "POST" && p == "/g2a/v1/origin" {
                Ok(Role::Game)
            } else {
                access.authorize(m, p, a)
            }
        },
        |request| {
            // Accept Origin envelopes in isolation; all voice routes use the real HTTP handler.
            if request.method == "POST" && request.target == "/g2a/v1/origin" {
                if let Ok(body) = parse_json_object(&request.body) {
                    if let Some(id) = body["request_id"].as_str() {
                        return (
                            200,
                            json!({
                                "g2a_version": "0.0.1", "request_id": id,
                                "acceptance": "accepted", "error": null,
                            }),
                        );
                    }
                }
                return (400, json!({"ok": false}));
            }
            if request.method == "POST" && request.target.starts_with("/voice/v1/ptt/") {
                let started = Instant::now();
                let arrived_ms = crate::audio_io::now_epoch_ms();
                let response = route_request(engine, request, &mut controller);
                let stop = if request.target == "/voice/v1/ptt/stop" {
                    response.1["event_seq"]
                        .as_u64()
                        .map(|seq| (seq, started.elapsed()))
                } else {
                    None
                };
                pending_ptt.set(Some((arrived_ms, stop)));
                return response;
            }
            route_request(engine, request, &mut controller)
        },
        |request| {
            if let Some((arrived_ms, stop)) = pending_ptt.take() {
                if let Some((seq, duration)) = stop {
                    let written_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_secs_f64()
                        * 1000.0;
                    on_stop(seq, arrived_ms, duration, written_ms);
                }
                last_ptt = Some(Instant::now());
                println!(
                    "MOT_PTT_UI_HTTP path={} peer={peer} epoch_ms={arrived_ms} keep_alive={}",
                    request.target, request.keep_alive
                );
            }
        },
    );
    if let Some(last_ptt) = last_ptt {
        println!(
            "MOT_PTT_UI_HTTP_CLOSE peer={peer} idle_ms={} outcome={outcome:?}",
            last_ptt.elapsed().as_millis()
        );
    }
}

fn serve_connection(
    stream: TcpStream,
    authorize: impl Fn(&str, &str, Option<&str>) -> Result<Role, RequestError>,
    mut route: impl FnMut(&Request) -> (u16, Value),
    mut after_write: impl FnMut(&Request),
) -> Result<(), String> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_nodelay(true);

    let mut reader = BufReader::new(DeadlineRead(&stream, Instant::now()));
    loop {
        reader.get_mut().1 = Instant::now() + Duration::from_secs(20);
        let request = match read_request(&mut reader, &authorize) {
            Ok(Some(req)) => req,
            Ok(None) => return Ok(()),
            Err((status, error)) => {
                write_json_response(
                    &mut &stream,
                    status,
                    false,
                    &json!({"ok": false, "error": error}),
                )?;
                // Auth is checked before body allocation. A POST body may still be
                // arriving in another TCP segment. Closing with unread bytes can
                // reset Winsock before the peer reads the rejection. Send FIN
                // first; discard only a bounded tail, never route or parse it.
                if stream.shutdown(std::net::Shutdown::Write).is_ok() {
                    reader.get_mut().1 = Instant::now() + Duration::from_millis(250);
                    let _ = io::copy(&mut reader.take(64 * 1024), &mut io::sink());
                }
                return Ok(());
            }
        };
        let (status, mut body) = route(&request);
        if request.role == Role::Game {
            if let Some(fields) = body.as_object_mut() {
                fields.remove("config");
            }
        }
        let keep_alive = request.keep_alive && !(400..500).contains(&status);
        write_json_response(&mut &stream, status, keep_alive, &body)?;
        after_write(&request);
        if !keep_alive {
            return Ok(());
        }
    }
}

fn route_request(
    engine: &Arc<VoiceEngine>,
    request: &Request,
    controller: &mut ControllerPoll<'_>,
) -> (u16, Value) {
    let (path, query) = match request.target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (request.target.as_str(), ""),
    };

    let parse_body = || parse_json_object(&request.body);
    let client = |body: &mut Value| {
        InputClient::Remote(
            body.as_object_mut()
                .and_then(|b| b.remove("controller_epoch"))
                .and_then(|epoch| epoch.as_u64()),
        )
    };
    let result_json = |result: Result<Value, String>, error_status| match result {
        Ok(body) => (200, body),
        Err(ref e)
            if matches!(
                e.as_str(),
                "voice_controller_required" | "voice_controller_changed"
            ) =>
        {
            (409, json!({"ok": false, "error": e}))
        }
        Err(e) => (error_status, json!({"ok": false, "error": e})),
    };
    match (request.method.as_str(), path) {
        ("GET", "/health") | ("GET", "/voice/v1/health") => {
            (200, json!({"ok": true, "service": "mot-voiced"}))
        }
        ("GET", "/voice/v1/status" | "/voice/v1/controller") => {
            let epoch = if path == "/voice/v1/controller" {
                if !request.keep_alive {
                    return (
                        400,
                        json!({"ok":false, "error":"controller_requires_keep_alive"}),
                    );
                }
                match controller.renew() {
                    Ok(epoch) => Some(epoch),
                    Err(error) => return (409, json!({"ok":false, "error":error})),
                }
            } else {
                None
            };
            let mut status = engine.status_json_with_wait(
                parse_query_u64(query, "since_seq").unwrap_or(0),
                parse_query_u64(query, "wait_ms").unwrap_or(0),
            );
            if let Some(epoch) = epoch {
                status["controller_epoch"] = json!(epoch);
            } else if request.role == Role::Admin {
                status["controller_epoch"] = json!(engine.controller_epoch());
            }
            (200, status)
        }
        ("POST", "/voice/v1/controller/reset") => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Reset {
                controller_epoch: std::num::NonZeroU64,
            }
            let Ok(reset) = serde_json::from_slice::<Reset>(&request.body) else {
                return (400, json!({"ok":false, "error":"invalid_controller_reset"}));
            };
            result_json(engine.reset_scene_input(reset.controller_epoch.get()), 500)
        }
        ("GET", "/voice/v1/config") => (
            200,
            json!({"ok": true, "config": engine.redacted_config_json(&engine.current_config())}),
        ),
        ("POST", "/voice/v1/config") => result_json(
            parse_body().and_then(|mut b| {
                let source = client(&mut b);
                engine.configure_from(&b, source)
            }),
            400,
        ),
        ("POST", "/voice/v1/mode") => result_json(
            parse_body().and_then(|mut b| {
                let source = client(&mut b);
                engine.mode_from(&b, source)
            }),
            400,
        ),
        ("POST", "/voice/v1/ptt/start" | "/voice/v1/ptt/stop" | "/voice/v1/ptt/cancel") => {
            let Ok(mut body) = parse_body() else {
                return (400, json!({"ok":false, "error":"invalid_ptt_body"}));
            };
            let source = client(&mut body);
            let Some(id) = body["capture_id"]
                .as_str()
                .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return (400, json!({"ok":false, "error":"invalid_capture_id"}));
            };
            let result = match path {
                "/voice/v1/ptt/start" => engine.start_http_capture(id, source),
                "/voice/v1/ptt/stop" => engine.stop_capture(id),
                _ => engine.cancel_capture(id),
            };
            let status = match result.as_ref().map_err(String::as_str) {
                Err("voice_input_disabled" | "ptt_owner_mismatch" | "ptt_busy") => 409,
                _ => 500,
            };
            result_json(result, status)
        }
        ("POST", "/voice/v1/barge_in") => match parse_body() {
            Ok(body) => {
                let reason = body["reason"].as_str().unwrap_or("explicit_barge_in");
                (200, engine.trigger_barge_in(reason))
            }
            Err(e) => result_json(Err(e), 400),
        },
        ("POST", "/voice/v1/tts/speak") => match parse_body() {
            Ok(b) => {
                let text = b["text"].as_str().unwrap_or("");
                let interrupt = b["interrupt"].as_bool().unwrap_or(true);
                result_json(engine.speak_text(text, interrupt), 500)
            }
            Err(e) => result_json(Err(e), 400),
        },
        ("POST", "/voice/v1/tts/stop") => (200, engine.stop_tts()),
        ("POST", "/voice/v1/tts/synthesize") => match parse_body() {
            Ok(b) => result_json(
                engine.synthesize_only(b["text"].as_str().unwrap_or("")),
                500,
            ),
            Err(e) => result_json(Err(e), 400),
        },
        ("POST", "/voice/v1/inject_wav") => result_json(
            parse_body().and_then(|b| {
                if b.get("wav_path").is_some() {
                    return Err("http_requires_inline_wav".into());
                }
                engine.inject_wav(&b)
            }),
            400,
        ),
        _ => (404, json!({"ok": false, "error": "not_found"})),
    }
}

struct DeadlineRead<'a>(&'a TcpStream, Instant);

impl Read for DeadlineRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.1.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(remaining))?;
        self.0.read(buf)
    }
}

fn request_io_error(e: io::Error) -> RequestError {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => (408, "request_timeout"),
        _ => (400, "incomplete_or_invalid_request"),
    }
}

fn read_head_line(
    reader: &mut io::Take<impl BufRead>,
    line: &mut String,
) -> Result<(), RequestError> {
    line.clear();
    reader.read_line(line).map_err(request_io_error)?;
    if !line.ends_with('\n') {
        return Err(if reader.limit() == 0 {
            (431, "headers_too_large")
        } else {
            (400, "incomplete_request_headers")
        });
    }
    Ok(())
}

fn read_request(
    mut reader: impl BufRead,
    authorize: impl Fn(&str, &str, Option<&str>) -> Result<Role, RequestError>,
) -> Result<Option<Request>, RequestError> {
    match reader.fill_buf() {
        Ok([]) => return Ok(None),
        Ok(_) => {}
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(request_io_error(e)),
    }
    let mut head = reader.by_ref().take(MAX_HTTP_HEAD_BYTES);
    let mut line = String::new();
    read_head_line(&mut head, &mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts
        .next()
        .ok_or((400, "invalid_request_line"))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or((400, "invalid_request_line"))?
        .to_string();
    let mut keep_alive = match parts.next() {
        Some("HTTP/1.1") => true,
        Some("HTTP/1.0") => false,
        _ => return Err((400, "invalid_request_line")),
    };
    if parts.next().is_some() {
        return Err((400, "invalid_request_line"));
    }
    let mut length = None;
    let mut authorization = None;
    loop {
        read_head_line(&mut head, &mut line)?;
        if line == "\r\n" || line == "\n" {
            break;
        }
        let (key, value) = line.split_once(':').ok_or((400, "malformed_header"))?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        {
            return Err((400, "malformed_header"));
        }
        if key.eq_ignore_ascii_case("transfer-encoding") {
            return Err((400, "unsupported_transfer_encoding"));
        }
        if key.eq_ignore_ascii_case("origin") {
            return Err((403, "browser_origin_denied"));
        }
        if key.eq_ignore_ascii_case("authorization") {
            let value = value.trim_matches([' ', '\t', '\r', '\n']);
            if authorization.replace(value.to_owned()).is_some() {
                return Err((400, "duplicate_authorization"));
            }
        } else if key.eq_ignore_ascii_case("content-length") {
            let value = value.trim_matches([' ', '\t', '\r', '\n']);
            if !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err((400, "invalid_content_length"));
            }
            let n = value
                .parse::<usize>()
                .map_err(|_| (400, "invalid_content_length"))?;
            if length.replace(n).is_some() {
                return Err((400, "duplicate_content_length"));
            }
        } else if key.eq_ignore_ascii_case("connection")
            && value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("close"))
        {
            keep_alive = false;
        }
    }
    let role = authorize(&method, &target, authorization.as_deref())?;
    let length = length.unwrap_or_default();
    let limit = if target.split('?').next() == Some("/voice/v1/inject_wav") {
        MAX_HTTP_BODY_BYTES
    } else {
        1024 * 1024
    };
    if length > limit {
        return Err((413, "payload_too_large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(request_io_error)?;
    Ok(Some(Request {
        role,
        method,
        target,
        body,
        keep_alive,
    }))
}

fn parse_json_object(body: &[u8]) -> Result<Value, String> {
    if body.is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_slice(body).map_err(|e| format!("invalid_json: {e}"))?;
    if !value.is_object() {
        return Err("invalid_json: expected object".to_string());
    }
    Ok(value)
}

fn parse_query_u64(query: &str, key: &str) -> Option<u64> {
    for kv in query.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            if k == key {
                return v.parse::<u64>().ok();
            }
        }
    }
    None
}

fn write_json_response(
    stream: &mut impl Write,
    status: u16,
    keep_alive: bool,
    payload: &Value,
) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let connection = if keep_alive { "keep-alive" } else { "close" };
    let mut packet = Vec::with_capacity(body.len() + 320);
    write!(
        packet,
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: {connection}\r\n\r\n",
        body.len()
    )
    .map_err(|e| e.to_string())?;
    packet.extend_from_slice(&body);
    stream
        .write_all(&packet)
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[test]
fn json_response_writes_one_complete_utf8_packet() {
    #[derive(Default)]
    struct RecordingWriter {
        writes: Vec<Vec<u8>>,
        flushes: usize,
    }

    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.writes.push(buf.to_vec());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    let mut writer = RecordingWriter::default();
    write_json_response(&mut writer, 200, true, &json!({"text":"你好"})).unwrap();
    assert_eq!(writer.flushes, 1);
    let packet = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: application/json; charset=utf-8\r\n",
        "Content-Length: 17\r\n",
        "Cache-Control: no-store\r\n",
        "Connection: keep-alive\r\n\r\n",
        "{\"text\":\"你好\"}",
    );
    assert_eq!(writer.writes, [packet.as_bytes()]);
}

#[cfg(test)]
#[test]
fn read_request_preserves_body_and_rejects_bad_framing() {
    let request = b"POST /voice/v1/mode HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
    let parse = |bytes: &[u8]| read_request(bytes, |_, _, _| Ok(Role::Game));
    assert_eq!(parse(&request[..]).unwrap().unwrap().body, b"{}");
    for headers in [
        "Content-Length: bad\r\n\r\n",
        "Content-Length: +0\r\n\r\n",
        "Content-Length : 0\r\n\r\n",
        "Content-Length: 0\r\nContent-Length: 2\r\n\r\n",
        "Content-Length: 2\r\n\r\n{",
        "Transfer-Encoding: chunked\r\n\r\n",
    ] {
        let input = format!("POST / HTTP/1.1\r\n{headers}");
        assert_eq!(parse(input.as_bytes()).unwrap_err().0, 400);
    }
    let input = format!(
        "GET / HTTP/1.1\r\nX-Long: {}",
        "x".repeat(MAX_HTTP_HEAD_BYTES as usize)
    );
    assert_eq!(parse(input.as_bytes()).unwrap_err().0, 431);
}

#[cfg(test)]
#[test]
fn persistent_connection_preserves_framing_and_closes_cleanly() {
    use std::net::Shutdown;
    for (last_header, status, closes) in [
        ("HTTP/1.1\r\n", 200, false),
        ("HTTP/1.1\r\nConnection: keep-alive, ClOsE\r\n", 200, true),
        ("HTTP/1.0\r\nConnection: keep-alive\r\n", 200, true),
        ("HTTP/1.1\r\n", 404, true),
        (
            "HTTP/1.1\r\nContent-Length: 0\r\nContent-Length: 0\r\n",
            400,
            true,
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve_connection(
                stream,
                |_, _, _| Ok(Role::Game),
                |req| match req.target.as_str() {
                    "/first" => {
                        assert_eq!(req.body, b"{}");
                        (200, json!({"n": 1}))
                    }
                    "/second" => (status, json!({"n": 2})),
                    other => panic!("unexpected request: {other}"),
                },
                |_| {},
            )
            .unwrap();
        });
        write!(
            client,
            "POST /first HTTP/1.1\r\nContent-Length: 2\r\n\r\n{{}}GET /second {last_header}\r\n"
        )
        .unwrap();
        if !closes {
            client.shutdown(Shutdown::Write).unwrap();
        }
        let mut raw = String::new();
        client.read_to_string(&mut raw).unwrap();
        server.join().unwrap();
        assert_eq!(raw.matches("HTTP/1.1 ").count(), 2, "{raw:?}");
        let (first, second) = raw.split_once("{\"n\":1}").unwrap();
        assert!(first.contains("Content-Length: 7\r\n"));
        assert!(first.ends_with("Connection: keep-alive\r\n\r\n"));
        assert!(second.starts_with(&format!("HTTP/1.1 {status} ")));
        let (head, body) = second.split_once("\r\n\r\n").unwrap();
        assert!(head.ends_with(if closes {
            "Connection: close"
        } else {
            "Connection: keep-alive"
        }));
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            if status == 400 {
                json!({"ok": false, "error": "duplicate_content_length"})
            } else {
                json!({"n": 2})
            }
        );
    }
}

#[cfg(test)]
#[test]
fn json_action_body_requires_object_or_empty() {
    assert_eq!(parse_json_object(b"").unwrap(), json!({}));
    assert!(parse_json_object(br#"{"reason":"explicit"}"#).is_ok());
    for bad in [b"[".as_slice(), b"[]", b"null", b"false"] {
        assert!(parse_json_object(bad).is_err());
    }
}
