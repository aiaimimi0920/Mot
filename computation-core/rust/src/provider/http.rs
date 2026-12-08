use crate::provider::session::ProviderService;
use g2a_origin::sha256::constant_time_eq;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::time::Duration;

struct HttpRequest {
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
    mut stream: TcpStream,
    service: Arc<ProviderService>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(180)));

    let req = parse_http_request(&stream)?;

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
        return serve_relay_downlink(stream, service, hub_id, stop_flag);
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
        let frame: Value = serde_json::from_slice(&req.body)
            .map_err(|_| "invalid_uplink_json".to_string())?;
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

    if req.method == "POST" && req.path == "/mot/v1/config/ai" {
        let body = parse_json_body(&req.body)?;
        return match service.update_ai_config(body) {
            Ok(info) => write_json_response(&mut stream, 200, &info),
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
                    Ok(res) => write_json_response(&mut stream, 200, &json!({"ok": true, "session": res})),
                    Err(e) => write_json_response(&mut stream, 400, &json!({"ok": false, "error": e})),
                }
            }
            _ => write_json_response(&mut stream, 405, &json!({"ok": false, "error": "method_not_allowed"})),
        };
    }

    if let Some(rest) = req.path.strip_prefix("/mot/v1/sessions/") {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        match (req.method.as_str(), parts.as_slice()) {
            ("GET", [psid]) => match service.get_session(psid) {
                Ok(res) => return write_json_response(&mut stream, 200, &json!({"ok": true, "session": res})),
                Err(e) => return write_json_response(&mut stream, 404, &json!({"ok": false, "error": e})),
            },
            ("DELETE", [psid]) => match service.close_session(psid) {
                Ok(res) => return write_json_response(&mut stream, 200, &json!({"ok": true, "result": res})),
                Err(e) => return write_json_response(&mut stream, 404, &json!({"ok": false, "error": e})),
            },
            ("POST", [psid, "invoke"]) | ("POST", [psid, "events"]) => {
                let body = if req.body.is_empty() {
                    json!({})
                } else {
                    parse_json_body(&req.body)?
                };
                match service.invoke_session(psid, body) {
                    Ok(res) => return write_json_response(&mut stream, 200, &json!({"ok": true, "result": res})),
                    Err(e) => {
                        let code = if e.starts_with("session_not_found") { 404 } else { 400 };
                        return write_json_response(&mut stream, code, &json!({"ok": false, "error": e}));
                    }
                }
            }
            ("POST", [psid, "state"]) => {
                let body = parse_json_body(&req.body)?;
                let st = body["state"].as_str().unwrap_or("");
                match service.set_session_state(psid, st) {
                    Ok(res) => return write_json_response(&mut stream, 200, &json!({"ok": true, "session": res})),
                    Err(e) => return write_json_response(&mut stream, 400, &json!({"ok": false, "error": e})),
                }
            }
            ("GET", [psid, "activity"]) => {
                let since_seq = req
                    .query
                    .get("since_seq")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                match service.get_activity_since(psid, since_seq) {
                    Ok(res) => return write_json_response(&mut stream, 200, &json!({"ok": true, "result": res})),
                    Err(e) => return write_json_response(&mut stream, 404, &json!({"ok": false, "error": e})),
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

fn serve_relay_downlink(
    mut stream: TcpStream,
    service: Arc<ProviderService>,
    hub_id: &str,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream\r\n",
        "Cache-Control: no-cache\r\n",
        "Connection: keep-alive\r\n",
        "Access-Control-Allow-Origin: *\r\n",
        "\r\n",
        ": mot-provider-relay-ready\n\n"
    );
    stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("sse_init_error: {e}"))?;

    let rx = service.relay.subscribe_downlink(hub_id);
    while !stop_flag.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(payload) => {
                let frame = format!("data: {payload}\n\n");
                if stream
                    .write_all(frame.as_bytes())
                    .and_then(|_| stream.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if stream
                    .write_all(b": keepalive\n\n")
                    .and_then(|_| stream.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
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

fn parse_json_body(raw: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(raw).map_err(|_| "invalid_json_body".to_string())
}

fn parse_http_request(stream: &TcpStream) -> Result<HttpRequest, String> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|e| format!("read_request_line: {e}"))?;
    if n == 0 {
        return Err("empty_request".to_string());
    }
    let parts: Vec<&str> = request_line.trim_end().split_whitespace().collect();
    if parts.len() < 2 {
        return Err("malformed_request_line".to_string());
    }
    let method = parts[0].to_ascii_uppercase();
    let raw_target = parts[1];
    let (raw_path, query_str) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };
    let path = percent_decode(raw_path);
    let query = parse_query(query_str);

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        let read_n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read_header: {e}"))?;
        if read_n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
        if headers.len() > 64 {
            return Err("too_many_headers".to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > (4 << 20) {
        return Err("body_too_large".to_string());
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|e| format!("read_body: {e}"))?;
    }

    Ok(HttpRequest {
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

fn write_json_response(stream: &mut TcpStream, status: u16, body: &Value) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let payload = if status == 204 {
        Vec::new()
    } else {
        body.to_string().into_bytes()
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\n\r\n",
        payload.len()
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
