//! Lightweight loopback HTTP control server for `mot-voiced` (`127.0.0.1:19450`).

use crate::engine::VoiceEngine;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_HTTP_BODY_BYTES: usize = 24 * 1024 * 1024; // 24MB to allow WAV base64 injection
const MAX_HTTP_HEAD_BYTES: u64 = 16 * 1024;
type RequestError = (u16, &'static str);

#[derive(Debug)]
struct Request {
    method: String,
    target: String,
    body: Vec<u8>,
    keep_alive: bool,
}

pub fn serve_http(listen_addr: &str, engine: Arc<VoiceEngine>) -> Result<(), String> {
    let listener = TcpListener::bind(listen_addr)
        .map_err(|e| format!("failed to bind mot-voiced on {listen_addr}: {e}"))?;
    eprintln!("[mot-voiced] listening on http://{listen_addr}");

    for incoming in listener.incoming() {
        let Ok(stream) = incoming else {
            continue;
        };
        let eng = Arc::clone(&engine);
        std::thread::spawn(move || {
            let _ = handle_connection(stream, eng);
        });
    }
    Ok(())
}

fn handle_connection(stream: TcpStream, engine: Arc<VoiceEngine>) -> Result<(), String> {
    serve_connection(stream, |request| route_request(&engine, request))
}

fn serve_connection(
    stream: TcpStream,
    mut route: impl FnMut(&Request) -> (u16, Value),
) -> Result<(), String> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_nodelay(true);

    let mut reader = BufReader::new(DeadlineRead(&stream, Instant::now()));
    loop {
        reader.get_mut().1 = Instant::now() + Duration::from_secs(20);
        let request = match read_request(&mut reader) {
            Ok(Some(req)) => req,
            Ok(None) => return Ok(()),
            Err((status, error)) => {
                return write_json_response(
                    &mut &stream,
                    status,
                    false,
                    &json!({"ok": false, "error": error}),
                );
            }
        };
        let (status, body) = route(&request);
        let keep_alive = request.keep_alive && !(400..500).contains(&status);
        write_json_response(&mut &stream, status, keep_alive, &body)?;
        if !keep_alive {
            return Ok(());
        }
    }
}

fn route_request(engine: &Arc<VoiceEngine>, request: &Request) -> (u16, Value) {
    let (path, query) = match request.target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (request.target.as_str(), ""),
    };

    if request.method == "OPTIONS" {
        return (200, json!({"ok": true}));
    }

    let parse_body = || parse_json_object(&request.body);
    let result_json = |result, error_status| match result {
        Ok(body) => (200, body),
        Err(e) => (error_status, json!({"ok": false, "error": e})),
    };
    match (request.method.as_str(), path) {
        ("GET", "/health") | ("GET", "/voice/v1/health") => {
            (200, json!({"ok": true, "service": "mot-voiced"}))
        }
        ("GET", "/voice/v1/status") => (
            200,
            engine.status_json_with_wait(
                parse_query_u64(query, "since_seq").unwrap_or(0),
                parse_query_u64(query, "wait_ms").unwrap_or(0),
            ),
        ),
        ("GET", "/voice/v1/config") => (
            200,
            json!({"ok": true, "config": engine.redacted_config_json(&engine.current_config())}),
        ),
        ("POST", "/voice/v1/config") => {
            result_json(parse_body().and_then(|b| engine.update_config(&b)), 400)
        }
        ("POST", "/voice/v1/mode") => {
            result_json(parse_body().and_then(|b| engine.update_mode(&b)), 400)
        }
        ("POST", "/voice/v1/ptt/start") => result_json(engine.ptt_start(), 500),
        ("POST", "/voice/v1/ptt/stop") => result_json(engine.ptt_stop(), 500),
        ("POST", "/voice/v1/ptt/cancel") => result_json(engine.ptt_cancel(), 500),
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
        ("POST", "/voice/v1/inject_wav") => {
            result_json(parse_body().and_then(|b| engine.inject_wav(&b)), 400)
        }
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

fn read_request(mut reader: impl BufRead) -> Result<Option<Request>, RequestError> {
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
        if key.eq_ignore_ascii_case("content-length") {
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
    let length = length.unwrap_or_default();
    if length > MAX_HTTP_BODY_BYTES {
        return Err((413, "payload_too_large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(request_io_error)?;
    Ok(Some(Request {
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
        404 => "Not Found",
        408 => "Request Timeout",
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
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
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
        "Access-Control-Allow-Origin: *\r\n",
        "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n",
        "Access-Control-Allow-Headers: Content-Type, Authorization\r\n",
        "Connection: keep-alive\r\n\r\n",
        "{\"text\":\"你好\"}",
    );
    assert_eq!(writer.writes, [packet.as_bytes()]);
}

#[cfg(test)]
#[test]
fn read_request_preserves_body_and_rejects_bad_framing() {
    let request = b"POST /voice/v1/mode HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
    assert_eq!(read_request(&request[..]).unwrap().unwrap().body, b"{}");
    for headers in [
        "Content-Length: bad\r\n\r\n",
        "Content-Length: +0\r\n\r\n",
        "Content-Length : 0\r\n\r\n",
        "Content-Length: 0\r\nContent-Length: 2\r\n\r\n",
        "Content-Length: 2\r\n\r\n{",
        "Transfer-Encoding: chunked\r\n\r\n",
    ] {
        let input = format!("POST / HTTP/1.1\r\n{headers}");
        assert_eq!(read_request(input.as_bytes()).unwrap_err().0, 400);
    }
    let input = format!(
        "GET / HTTP/1.1\r\nX-Long: {}",
        "x".repeat(MAX_HTTP_HEAD_BYTES as usize)
    );
    assert_eq!(read_request(input.as_bytes()).unwrap_err().0, 431);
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
            serve_connection(stream, |req| match req.target.as_str() {
                "/first" => {
                    assert_eq!(req.body, b"{}");
                    (200, json!({"n": 1}))
                }
                "/second" => (status, json!({"n": 2})),
                other => panic!("unexpected request: {other}"),
            })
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
