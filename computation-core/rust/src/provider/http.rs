use crate::provider::session::ProviderService;
use g2a_origin::sha256::constant_time_eq;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod downlink;

const HEADER_LIMIT: u64 = 32 * 1024;
const BODY_LIMIT: usize = 4 << 20;

struct HttpRequest {
    keep_alive: bool,
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

pub fn serve(
    listener: TcpListener,
    service: Arc<ProviderService>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let hb_service = service.clone();
    let hb_stop = stop_flag.clone();
    let hb_sec = service.config.heartbeat_interval_sec.max(2);
    std::thread::spawn(move || {
        while !hb_stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(hb_sec));
            if hb_stop.load(Ordering::Relaxed) {
                break;
            }
            hb_service.heartbeat_all();
        }
    });

    for incoming in listener.incoming() {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        let Ok(stream) = incoming else {
            continue;
        };
        let svc = service.clone();
        let stop = stop_flag.clone();
        std::thread::spawn(move || {
            let _ = handle_connection(stream, svc, stop);
        });
    }
    Ok(())
}

fn handle_connection(
    stream: TcpStream,
    service: Arc<ProviderService>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(180)));

    let mut reader = BufReader::new(DeadlineRead(&stream, Instant::now()));
    while !stop_flag.load(Ordering::Relaxed) {
        reader.get_mut().1 = Instant::now() + Duration::from_secs(20);
        match reader.fill_buf() {
            Ok([]) => return Ok(()),
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                return Ok(())
            }
            Err(_) => return Err("read_request_failed".into()),
        }
        let req = match parse_http_request(&mut reader) {
            Ok(req) => req,
            Err((status, error)) => {
                return write_json_response(
                    &stream,
                    status,
                    &json!({"ok": false, "error": error}),
                    false,
                );
            }
        };
        let keep_alive =
            req.keep_alive && !(req.method == "GET" && req.path == "/g2a/v1/relay/down");
        match handle_request(&stream, &service, &stop_flag, req, keep_alive) {
            Ok(()) if keep_alive => {}
            Err(error) if matches!(error.as_str(), "invalid_json_body" | "invalid_uplink_json") => {
                return write_json_response(
                    &stream,
                    400,
                    &json!({"ok": false, "error": error}),
                    false,
                );
            }
            result => return result,
        }
    }
    Ok(())
}

fn handle_request(
    mut stream: &TcpStream,
    service: &ProviderService,
    stop_flag: &AtomicBool,
    req: HttpRequest,
    keep_alive: bool,
) -> Result<(), String> {
    let write_json_response = |stream: &mut &TcpStream, status, body: &Value| {
        write_json_response(stream, status, body, keep_alive)
    };
    if req.method == "OPTIONS" {
        return write_json_response(&mut stream, 204, &Value::Null);
    }

    // Public health probe
    if req.method == "GET" && (req.path == "/mot/v1/health" || req.path == "/g2a/v1/health") {
        return write_json_response(
            &mut stream,
            200,
            &json!({
                "ok": true,
                "status": "ok",
                "provider_id": service.config.provider_id,
                "g2a_version": g2a_origin::G2A_WIRE_VERSION,
            }),
        );
    }

    // Relay endpoints (authenticated with relay_token if non-empty)
    if req.path == "/g2a/v1/relay/down" && req.method == "GET" {
        if !check_bearer(&req, &service.config.relay_token) {
            return write_json_response(
                &mut stream,
                401,
                &json!({"ok": false, "error": "unauthenticated_relay"}),
            );
        }
        let Some(hub_id) = req.query.get("hub_id").filter(|s| !s.is_empty()) else {
            return write_json_response(
                &mut stream,
                400,
                &json!({"ok": false, "error": "hub_id_required"}),
            );
        };
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| format!("sse_write_timeout: {e}"))?;
        return downlink::serve(stream, &service.relay, hub_id, stop_flag);
    }

    if req.path == "/g2a/v1/relay/up" && req.method == "POST" {
        if !check_bearer(&req, &service.config.relay_token) {
            return write_json_response(
                &mut stream,
                401,
                &json!({"ok": false, "error": "unauthenticated_relay"}),
            );
        }
        let Some(hub_id) = req.query.get("hub_id").filter(|s| !s.is_empty()) else {
            return write_json_response(
                &mut stream,
                400,
                &json!({"ok": false, "error": "hub_id_required"}),
            );
        };
        let frame: Value =
            serde_json::from_slice(&req.body).map_err(|_| "invalid_uplink_json".to_string())?;
        return match service.relay.handle_uplink(hub_id, frame) {
            Ok(()) => write_json_response(&mut stream, 200, &json!({"ok": true})),
            Err(e) => write_json_response(&mut stream, 400, &json!({"ok": false, "error": e})),
        };
    }

    // Provider API endpoints (authenticated with api_key if non-empty)
    if !check_bearer(&req, &service.config.api_key) {
        return write_json_response(
            &mut stream,
            401,
            &json!({"ok": false, "error": "unauthenticated"}),
        );
    }

    if req.method == "GET" && req.path == "/mot/v1/info" {
        return write_json_response(&mut stream, 200, &service.info_json());
    }

    if req.path == "/mot/v1/desktop/charges" {
        let (status, body) = service.store.billing_response(&req.method, &req.body);
        return write_json_response(&mut stream, status, &body);
    }

    if req.method == "GET" && req.path == "/mot/v1/memory_stats" {
        return write_json_response(&mut stream, 200, &service.memory_stats_json());
    }

    if req.method == "POST" && req.path == "/mot/v1/sessions/evict_idle" {
        let body = if req.body.is_empty() {
            json!({})
        } else {
            parse_json_body(&req.body)?
        };
        let max_idle_ms = body["max_idle_ms"]
            .as_u64()
            .unwrap_or(service.config.idle_evict_ms);
        let res = service.evict_idle_sessions(max_idle_ms);
        return write_json_response(&mut stream, 200, &json!({"ok": true, "result": res}));
    }

    if req.method == "POST" && req.path == "/mot/v1/config/ai" {
        let body = parse_json_body(&req.body)?;
        return match service.update_ai_config(body) {
            Ok(info) => write_json_response(&mut stream, 200, &info),
            Err(e) => write_json_response(&mut stream, 400, &json!({"ok": false, "error": e})),
        };
    }

    if req.method == "POST" && req.path == "/mot/v1/memories/clear" {
        return match clear_selected_slot(&service, &req.body) {
            Ok(res) => write_json_response(&mut stream, 200, &json!({"ok": true, "result": res})),
            Err(e) => write_json_response(&mut stream, 400, &json!({"ok": false, "error": e})),
        };
    }

    if req.path == "/mot/v1/sessions" {
        return match req.method.as_str() {
            "GET" => {
                let tf = req.query.get("tenant_id").map(String::as_str);
                write_json_response(&mut stream, 200, &service.list_sessions(tf))
            }
            "POST" => {
                let body = parse_json_body(&req.body)?;
                match service.open_session(body) {
                    Ok(res) => {
                        write_json_response(&mut stream, 200, &json!({"ok": true, "session": res}))
                    }
                    Err(e) => {
                        write_json_response(&mut stream, 400, &json!({"ok": false, "error": e}))
                    }
                }
            }
            _ => write_json_response(
                &mut stream,
                405,
                &json!({"ok": false, "error": "method_not_allowed"}),
            ),
        };
    }

    if let Some(rest) = req.path.strip_prefix("/mot/v1/sessions/") {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        match (req.method.as_str(), parts.as_slice()) {
            ("GET", [psid]) => match service.get_session(psid) {
                Ok(res) => {
                    return write_json_response(
                        &mut stream,
                        200,
                        &json!({"ok": true, "session": res}),
                    )
                }
                Err(e) => {
                    return write_json_response(&mut stream, 404, &json!({"ok": false, "error": e}))
                }
            },
            ("DELETE", [psid]) => match service.close_session(psid) {
                Ok(res) => {
                    return write_json_response(
                        &mut stream,
                        200,
                        &json!({"ok": true, "result": res}),
                    )
                }
                Err(e) => {
                    return write_json_response(&mut stream, 404, &json!({"ok": false, "error": e}))
                }
            },
            ("POST", [psid, op @ ("commands" | "command-receipt")]) => {
                let (status, response) =
                    service.command_response(psid, &req.body, *op == "command-receipt");
                return write_json_response(&mut stream, status, &response);
            }
            ("POST", [psid, "invoke"]) | ("POST", [psid, "events"]) => {
                let body = if req.body.is_empty() {
                    json!({})
                } else {
                    parse_json_body(&req.body)?
                };
                match service.invoke_session(psid, body) {
                    Ok(res) => {
                        return write_json_response(
                            &mut stream,
                            200,
                            &json!({"ok": true, "result": res}),
                        )
                    }
                    Err(e) => {
                        let code = if e.starts_with("session_not_found") {
                            404
                        } else {
                            400
                        };
                        return write_json_response(
                            &mut stream,
                            code,
                            &json!({"ok": false, "error": e}),
                        );
                    }
                }
            }
            ("POST", [psid, "state"]) => {
                let body = parse_json_body(&req.body)?;
                let st = body["state"].as_str().unwrap_or("");
                match service.set_session_state(psid, st) {
                    Ok(res) => {
                        return write_json_response(
                            &mut stream,
                            200,
                            &json!({"ok": true, "session": res}),
                        )
                    }
                    Err(e) => {
                        return write_json_response(
                            &mut stream,
                            400,
                            &json!({"ok": false, "error": e}),
                        )
                    }
                }
            }
            ("GET", [psid, "activity"]) => {
                let since_seq = req
                    .query
                    .get("since_seq")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                match service.get_activity_since(psid, since_seq) {
                    Ok(res) => {
                        return write_json_response(
                            &mut stream,
                            200,
                            &json!({"ok": true, "result": res}),
                        )
                    }
                    Err(e) => {
                        return write_json_response(
                            &mut stream,
                            404,
                            &json!({"ok": false, "error": e}),
                        )
                    }
                }
            }
            _ => {}
        }
    }

    write_json_response(
        &mut stream,
        404,
        &json!({"ok": false, "error": "not_found"}),
    )
}

fn check_bearer(req: &HttpRequest, expected: &str) -> bool {
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    if let Some(auth) = req.headers.get("authorization") {
        if let Some(tok) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            return constant_time_eq(tok.trim().as_bytes(), expected.as_bytes());
        }
    }
    if let Some(tok) = req.query.get("token") {
        return constant_time_eq(tok.trim().as_bytes(), expected.as_bytes());
    }
    false
}

fn clear_selected_slot(service: &ProviderService, raw: &[u8]) -> Result<Value, String> {
    let body = parse_json_body(raw)?;
    let slot_id = body
        .get("slot_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|slot_id| !slot_id.is_empty())
        .ok_or_else(|| "slot_id_required".to_string())?;
    service.clear_slot_memories(slot_id)
}

fn parse_json_body(raw: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(raw).map_err(|_| "invalid_json_body".to_string())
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

type RequestError = (u16, &'static str);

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

fn parse_http_request(mut reader: impl BufRead) -> Result<HttpRequest, RequestError> {
    let mut head = reader.by_ref().take(HEADER_LIMIT);
    let mut request_line = String::new();
    read_head_line(&mut head, &mut request_line)?;
    let parts: Vec<&str> = request_line.trim_end().split_whitespace().collect();
    if parts.len() != 3 || !matches!(parts[2], "HTTP/1.0" | "HTTP/1.1") {
        return Err((400, "malformed_request_line"));
    }
    let method = parts[0].to_ascii_uppercase();
    let mut keep_alive = parts[2] == "HTTP/1.1";
    let raw_target = parts[1];
    let (raw_path, query_str) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };
    let path = percent_decode(raw_path);
    let query = parse_query(query_str);

    let mut headers = HashMap::new();
    let mut line = String::new();
    let mut count = 0;
    loop {
        read_head_line(&mut head, &mut line)?;
        if line == "\r\n" || line == "\n" {
            break;
        }
        count += 1;
        if count > 64 {
            return Err((431, "too_many_headers"));
        }
        let (key, value) = line.split_once(':').ok_or((400, "malformed_header"))?;
        let key = key.trim().to_ascii_lowercase();
        if key == "transfer-encoding" {
            return Err((400, "unsupported_transfer_encoding"));
        }
        if key == "connection"
            && value
                .split(',')
                .any(|v| v.trim().eq_ignore_ascii_case("close"))
        {
            keep_alive = false;
        }
        let duplicate = headers
            .insert(key.clone(), value.trim().to_string())
            .is_some();
        if duplicate && matches!(key.as_str(), "content-length" | "authorization") {
            return Err((400, "duplicate_header"));
        }
    }

    let content_len = headers
        .get("content-length")
        .map(|v| {
            v.parse::<usize>()
                .map_err(|_| (400, "invalid_content_length"))
        })
        .transpose()?
        .unwrap_or(0);
    if content_len > BODY_LIMIT {
        return Err((413, "body_too_large"));
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).map_err(request_io_error)?;
    }

    Ok(HttpRequest {
        keep_alive,
        method,
        path,
        query,
        headers,
        body,
    })
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn write_json_response(
    mut stream: &TcpStream,
    status: u16,
    body: &Value,
    keep_alive: bool,
) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let payload = if status == 204 {
        Vec::new()
    } else {
        body.to_string().into_bytes()
    };
    let length = if status == 204 {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", payload.len())
    };
    let connection = if keep_alive { "keep-alive" } else { "close" };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\n{length}Connection: {connection}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\n\r\n"
    );
    stream
        .write_all(header.as_bytes())
        .and_then(|_| {
            if payload.is_empty() {
                Ok(())
            } else {
                stream.write_all(&payload)
            }
        })
        .and_then(|_| stream.flush())
        .map_err(|e| format!("write_response: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http11_reuses_connection_and_preserves_a_buffered_request_after_post_body() {
        let service = ProviderService::new(crate::provider::ProviderConfig {
            provider_id: "fixture".into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: None,
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        })
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (server, _) = listener.accept().unwrap();
        let worker = std::thread::spawn(move || {
            handle_connection(server, service, Arc::new(AtomicBool::new(false))).unwrap()
        });
        let body = r#"{"kind":"reply","tunnel_req_id":"fixture"}"#;
        write!(
            client,
            "POST /g2a/v1/relay/up?hub_id=fixture HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}GET /g2a/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: upgrade, CLOSE\r\nConnection: keep-alive\r\n\r\n",
            body.len()
        )
        .unwrap();
        let mut reader = BufReader::new(client);
        for (connection, expected) in [
            ("keep-alive", json!({"ok": true})),
            (
                "close",
                json!({"ok": true, "status": "ok", "provider_id": "fixture",
                "g2a_version": g2a_origin::G2A_WIRE_VERSION}),
            ),
        ] {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "HTTP/1.1 200 OK\r\n");
            let mut length = None;
            let mut actual_connection = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.strip_prefix("Content-Length: ") {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
                if let Some(value) = line.strip_prefix("Connection: ") {
                    actual_connection = Some(value.trim().to_owned());
                }
            }
            assert_eq!(actual_connection.as_deref(), Some(connection));
            let mut payload = vec![0; length.unwrap()];
            reader.read_exact(&mut payload).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap(), expected);
        }
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
        worker.join().unwrap();
    }

    #[test]
    fn invalid_memory_clear_scope_preserves_all_save_slots() {
        let service = ProviderService::new(crate::provider::ProviderConfig {
            provider_id: "fixture".into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: None,
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        })
        .unwrap();
        for (namespace, slot) in [("ns-one", "save-one"), ("ns-two", "save-two")] {
            service
                .store
                .append_memory(namespace, "tenant", "player", slot, "seen", slot)
                .unwrap();
        }
        for invalid in [
            "",
            "{",
            "{}",
            "[]",
            r#"{"slot_id":null}"#,
            r#"{"slot_id":7}"#,
            r#"{"slot_id":false}"#,
            r#"{"slot_id":[]}"#,
            r#"{"slot_id":""}"#,
            r#"{"slot_id":"  "}"#,
            r#"{"all":true}"#,
        ] {
            assert!(
                clear_selected_slot(&service, invalid.as_bytes()).is_err(),
                "{invalid:?}"
            );
            assert_eq!(service.store.recall_recent("ns-one", 5), ["save-one"]);
            assert_eq!(service.store.recall_recent("ns-two", 5), ["save-two"]);
        }
        let result = clear_selected_slot(&service, br#"{"slot_id":" save-one "}"#).unwrap();
        assert_eq!(result["deleted_rows"], 1);
        assert!(service.store.recall_recent("ns-one", 5).is_empty());
        assert_eq!(service.store.recall_recent("ns-two", 5), ["save-two"]);
    }

    #[test]
    fn request_head_is_bounded_and_body_buffer_survives() {
        let req =
            parse_http_request(&b"POST /path?x=y HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}"[..])
                .ok()
                .unwrap();
        assert_eq!(req.query["x"], "y");
        assert_eq!(req.body, b"{}");
        assert!(req.keep_alive);
        assert!(
            !parse_http_request(&b"GET / HTTP/1.0\r\n\r\n"[..])
                .unwrap()
                .keep_alive
        );
        let oversized = format!(
            "GET / HTTP/1.1\r\nX-Long: {}",
            "x".repeat(HEADER_LIMIT as usize)
        );
        assert_eq!(
            parse_http_request(oversized.as_bytes()).err().unwrap().0,
            431
        );
        for headers in [
            "Content-Length: invalid\r\n\r\n",
            "Content-Length: 0\r\nContent-Length: 1\r\n\r\n",
            "Transfer-Encoding: chunked\r\n\r\n",
            "Content-Length: 2\r\n\r\n{",
        ] {
            let request = format!("POST / HTTP/1.1\r\n{headers}");
            assert_eq!(parse_http_request(request.as_bytes()).err().unwrap().0, 400);
        }
    }
}
