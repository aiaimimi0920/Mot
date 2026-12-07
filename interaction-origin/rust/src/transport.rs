//! Zero-dependency HTTP/1.1 Keep-Alive transport, loopback execute listener, and outbound SSE pull stream.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::jcs::{canonicalize_utf8, parse_strict_json, JsonObject, JsonValue};
use crate::sha256::constant_time_eq;
use crate::{OriginExecuteRequest, OriginSdk, G2A_WIRE_VERSION};

mod http;
use http::*;
pub use http::{discover_local_hub_origin_url, HttpHubTransportClient};
mod host;
#[cfg(test)]
mod tests;
pub use host::{OriginHostBuilder, RunningOriginHost};

pub const PULL_EXECUTE_SENTINEL: &str = "pull://origin.execute";

pub struct LoopbackExecuteListener {
    execute_url: String,
    stop_flag: Arc<AtomicBool>,
    bound_port: u16,
    worker: Option<JoinHandle<()>>,
}

impl LoopbackExecuteListener {
    pub fn start(sdk: Arc<OriginSdk>, port: u16, shared_token: &str) -> Result<Self, String> {
        validate_token(shared_token)?;
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Failed to bind loopback execute listener: {e}"))?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| format!("local_addr failed: {e}"))?
            .port();
        let execute_url = format!("http://127.0.0.1:{bound_port}/g2a/v1/origin/execute");
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let tok = shared_token.to_owned();

        let worker = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                if stop_clone.load(Ordering::Relaxed) {
                    break;
                }
                let sdk_ref = Arc::clone(&sdk);
                let tok_ref = tok.clone();
                let stop_inner = Arc::clone(&stop_clone);
                thread::spawn(move || handle_execute_client(stream, sdk_ref, &tok_ref, stop_inner));
            }
        });

        Ok(Self {
            execute_url,
            stop_flag,
            bound_port,
            worker: Some(worker),
        })
    }

    pub fn execute_url(&self) -> &str {
        &self.execute_url
    }
}

impl Drop for LoopbackExecuteListener {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.bound_port));
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn handle_execute_client(
    stream: TcpStream,
    sdk: Arc<OriginSdk>,
    shared_token: &str,
    stop_flag: Arc<AtomicBool>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);

    while !stop_flag.load(Ordering::Relaxed) {
        let mut req_line = String::new();
        match reader.read_line(&mut req_line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if req_line.trim_end_matches(['\r', '\n']) != "POST /g2a/v1/origin/execute HTTP/1.1" {
            let _ = write_json_reply(
                &mut writer,
                400,
                "",
                "not_accepted",
                None,
                Some(("invalid_request", 400, "Invalid execute request target")),
                true,
            );
            return;
        }
        let mut headers = HashMap::new();
        let mut header_size = req_line.len();
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            header_size += line.len();
            if header_size > 64 * 1024 {
                return;
            }
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if headers
                    .insert(k.trim().to_ascii_lowercase(), v.trim().to_owned())
                    .is_some()
                {
                    let _ = write_json_reply(
                        &mut writer,
                        400,
                        "",
                        "not_accepted",
                        None,
                        Some(("invalid_request", 400, "Duplicate HTTP header")),
                        true,
                    );
                    return;
                }
            }
        }
        let want_close = headers
            .get("connection")
            .map(|v| v.eq_ignore_ascii_case("close"))
            .unwrap_or(false);
        let content_len: Option<usize> = headers.get("content-length").and_then(|v| v.parse().ok());
        if content_len.is_none() || headers.contains_key("transfer-encoding") {
            let _ = write_json_reply(
                &mut writer,
                400,
                "",
                "not_accepted",
                None,
                Some((
                    "invalid_request",
                    400,
                    "Expected unambiguous Content-Length",
                )),
                true,
            );
            return;
        }
        let content_len = content_len.unwrap();
        if content_len > (4 << 20) {
            let _ = write_json_reply(
                &mut writer,
                413,
                "",
                "not_accepted",
                None,
                Some(("invalid_request", 413, "Payload exceeds 4 MiB")),
                true,
            );
            return;
        }
        let mut body = vec![0u8; content_len];
        if reader.read_exact(&mut body).is_err() {
            return;
        }

        if !shared_token.is_empty() {
            let expected = format!("Bearer {shared_token}");
            let got = headers
                .get("authorization")
                .map(String::as_str)
                .unwrap_or("");
            if !constant_time_eq(got.as_bytes(), expected.as_bytes()) {
                let _ = write_json_reply(
                    &mut writer,
                    401,
                    "",
                    "not_accepted",
                    None,
                    Some(("unauthenticated", 401, "Invalid Origin Bearer token")),
                    want_close,
                );
                if want_close {
                    return;
                }
                continue;
            }
        }

        let body_str = match String::from_utf8(body) {
            Ok(s) => s,
            Err(_) => {
                let _ = write_json_reply(
                    &mut writer,
                    400,
                    "",
                    "not_accepted",
                    None,
                    Some(("invalid_request", 400, "Invalid UTF-8")),
                    want_close,
                );
                if want_close {
                    return;
                }
                continue;
            }
        };

        let parsed = parse_strict_json(&body_str);
        match parsed {
            Ok(root) => {
                let Some(obj) = root.as_object() else {
                    let _ = write_json_reply(
                        &mut writer,
                        400,
                        "",
                        "not_accepted",
                        None,
                        Some(("invalid_request", 400, "Expected JSON object")),
                        want_close,
                    );
                    continue;
                };
                let req_id = obj
                    .get("request_id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned();
                if let Err((code, status, message)) = validate_execute_envelope(obj) {
                    let _ = write_json_reply(
                        &mut writer,
                        status as u16,
                        &req_id,
                        "not_accepted",
                        None,
                        Some((code, status, message)),
                        want_close,
                    );
                    if want_close {
                        return;
                    }
                    continue;
                }
                let op = obj
                    .get("operation")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                if op != "origin.execute" {
                    let _ = write_json_reply(
                        &mut writer,
                        400,
                        &req_id,
                        "not_accepted",
                        None,
                        Some(("invalid_request", 400, "Expected origin.execute")),
                        want_close,
                    );
                    continue;
                }
                let Some(payload_obj) = obj.get("payload").and_then(JsonValue::as_object) else {
                    let _ = write_json_reply(
                        &mut writer,
                        400,
                        &req_id,
                        "not_accepted",
                        None,
                        Some(("invalid_request", 400, "Missing payload")),
                        want_close,
                    );
                    continue;
                };
                match OriginExecuteRequest::from_json(payload_obj) {
                    Ok(exec_req) => match sdk.handle_origin_execute(&exec_req) {
                        Ok(rep) => {
                            let _ = write_json_reply(
                                &mut writer,
                                200,
                                &req_id,
                                "accepted",
                                Some(rep.to_json()),
                                None,
                                want_close,
                            );
                        }
                        Err(error) => {
                            let _ = write_json_reply(
                                &mut writer,
                                error.http_status,
                                &req_id,
                                "not_accepted",
                                None,
                                Some((error.code, error.http_status as i64, &error.message)),
                                want_close,
                            );
                        }
                    },
                    Err(msg) => {
                        let _ = write_json_reply(
                            &mut writer,
                            400,
                            &req_id,
                            "not_accepted",
                            None,
                            Some(("invalid_arguments", 400, &msg)),
                            want_close,
                        );
                    }
                }
            }
            Err(err) => {
                let _ = write_json_reply(
                    &mut writer,
                    400,
                    "",
                    "not_accepted",
                    None,
                    Some(("invalid_request", 400, &err)),
                    want_close,
                );
            }
        }
        if want_close {
            return;
        }
    }
}

fn write_json_reply(
    writer: &mut TcpStream,
    status: u16,
    req_id: &str,
    acceptance: &str,
    result: Option<JsonValue>,
    err_tuple: Option<(&str, i64, &str)>,
    close_conn: bool,
) -> std::io::Result<()> {
    let mut env = JsonObject::new();
    env.insert("g2a_version".to_owned(), JsonValue::from(G2A_WIRE_VERSION));
    env.insert("request_id".to_owned(), JsonValue::from(req_id));
    env.insert("timestamp_ms".to_owned(), JsonValue::from(now_ms()));
    env.insert("acceptance".to_owned(), JsonValue::from(acceptance));
    env.insert("result".to_owned(), result.unwrap_or(JsonValue::Null));
    if let Some((code, http_st, msg)) = err_tuple {
        let mut e = JsonObject::new();
        e.insert("code".to_owned(), JsonValue::from(code));
        e.insert("http_status".to_owned(), JsonValue::from(http_st));
        e.insert("message".to_owned(), JsonValue::from(msg));
        env.insert("error".to_owned(), JsonValue::Object(e));
    } else {
        env.insert("error".to_owned(), JsonValue::Null);
    }
    let body = canonicalize_utf8(&JsonValue::Object(env))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let conn_hdr = if close_conn { "close" } else { "keep-alive" };
    let wire = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {conn_hdr}\r\n\r\n{body}",
        body.len()
    );
    writer.write_all(wire.as_bytes())?;
    writer.flush()
}

pub struct OutboundExecuteStreamClient {
    stop_flag: Arc<AtomicBool>,
    active_socket: Arc<Mutex<Option<TcpStream>>>,
    last_error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl OutboundExecuteStreamClient {
    pub fn start(
        sdk: Arc<OriginSdk>,
        hub_origin_url: &str,
        slot_id: &str,
        shared_token: &str,
    ) -> Result<Self, String> {
        validate_token(shared_token)?;
        let encoded_slot: String = slot_id
            .as_bytes()
            .iter()
            .map(|b| {
                if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
                    (*b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        let (host, port, stream_path) = parse_http_host_port_path(
            hub_origin_url,
            &format!("/g2a/v1/origin/execute-stream?slot_id={encoded_slot}"),
        )?;
        let (_, _, reply_path) =
            parse_http_host_port_path(hub_origin_url, "/g2a/v1/origin/execute-reply")?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let active_socket = Arc::new(Mutex::new(None));
        let socket_clone = Arc::clone(&active_socket);
        let last_error = Arc::new(Mutex::new(None));
        let error_clone = Arc::clone(&last_error);
        let tok = shared_token.to_owned();

        let worker = thread::spawn(move || {
            let mut reply_conn: Option<TcpStream> = None;
            while !stop_clone.load(Ordering::Relaxed) {
                let Ok(mut sse_sock) = connect_loopback(&host, port) else {
                    thread::sleep(Duration::from_millis(120));
                    continue;
                };
                {
                    let mut active = socket_clone.lock().unwrap();
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    *active = sse_sock.try_clone().ok();
                }
                let _ = sse_sock.set_nodelay(true);
                let _ = sse_sock.set_read_timeout(Some(Duration::from_secs(30)));
                let _ = sse_sock.set_write_timeout(Some(Duration::from_secs(5)));
                let auth_hdr = if tok.is_empty() {
                    String::new()
                } else {
                    format!("Authorization: Bearer {tok}\r\n")
                };
                let get_req = format!(
                    "GET {stream_path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: text/event-stream\r\n{auth_hdr}\r\n"
                );
                if sse_sock.write_all(get_req.as_bytes()).is_err() {
                    thread::sleep(Duration::from_millis(120));
                    continue;
                }
                let mut reader = BufReader::new(sse_sock);
                // Skip HTTP response headers
                let mut ok_200 = false;
                let mut status_ln = String::new();
                if reader.read_line(&mut status_ln).unwrap_or(0) > 0 && status_ln.contains(" 200 ")
                {
                    ok_200 = true;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0
                        || h.trim_end_matches(['\r', '\n']).is_empty()
                    {
                        break;
                    }
                }
                if !ok_200 {
                    thread::sleep(Duration::from_millis(150));
                    continue;
                }

                let mut data_lines: Vec<String> = Vec::new();
                while !stop_clone.load(Ordering::Relaxed) {
                    let mut ln = String::new();
                    match reader.read_line(&mut ln) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let trimmed = ln.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        if !data_lines.is_empty() {
                            let joined = data_lines.join("\n");
                            data_lines.clear();
                            if let Ok(env_val) = parse_strict_json(&joined) {
                                if let Some(env_obj) = env_val.as_object() {
                                    let req_id = env_obj
                                        .get("request_id")
                                        .and_then(JsonValue::as_str)
                                        .unwrap_or("");
                                    let reply_body =
                                        if let Err(error) = validate_execute_envelope(env_obj) {
                                            build_reply_envelope_json(
                                                req_id,
                                                "not_accepted",
                                                None,
                                                Some(error),
                                            )
                                        } else if let Some(p_obj) =
                                            env_obj.get("payload").and_then(JsonValue::as_object)
                                        {
                                            match OriginExecuteRequest::from_json(p_obj) {
                                                Ok(ex_req) => {
                                                    match sdk.handle_origin_execute(&ex_req) {
                                                        Ok(rep) => build_reply_envelope_json(
                                                            req_id,
                                                            "accepted",
                                                            Some(rep.to_json()),
                                                            None,
                                                        ),
                                                        Err(error) => build_reply_envelope_json(
                                                            req_id,
                                                            "not_accepted",
                                                            None,
                                                            Some((
                                                                error.code,
                                                                error.http_status as i64,
                                                                &error.message,
                                                            )),
                                                        ),
                                                    }
                                                }
                                                Err(msg) => build_reply_envelope_json(
                                                    req_id,
                                                    "not_accepted",
                                                    None,
                                                    Some(("invalid_arguments", 400, &msg)),
                                                ),
                                            }
                                        } else {
                                            build_reply_envelope_json(
                                                req_id,
                                                "not_accepted",
                                                None,
                                                Some(("invalid_request", 400, "Missing payload")),
                                            )
                                        };
                                    match reply_body.and_then(|body| {
                                        post_keepalive_reply(
                                            &mut reply_conn,
                                            &host,
                                            port,
                                            &reply_path,
                                            &tok,
                                            &body,
                                        )
                                    }) {
                                        Ok(()) => *error_clone.lock().unwrap() = None,
                                        Err(error) => {
                                            *error_clone.lock().unwrap() = Some(error);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    } else if let Some(rest) = trimmed.strip_prefix("data:") {
                        data_lines.push(rest.trim_start_matches(' ').to_owned());
                    }
                }
            }
        });

        Ok(Self {
            stop_flag,
            active_socket,
            last_error,
            worker: Some(worker),
        })
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }
}

impl Drop for OutboundExecuteStreamClient {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(socket) = self.active_socket.lock().unwrap().take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn build_reply_envelope_json(
    req_id: &str,
    acceptance: &str,
    result: Option<JsonValue>,
    err_tuple: Option<(&str, i64, &str)>,
) -> Result<String, String> {
    let mut env = JsonObject::new();
    env.insert("g2a_version".to_owned(), JsonValue::from(G2A_WIRE_VERSION));
    env.insert("request_id".to_owned(), JsonValue::from(req_id));
    env.insert("timestamp_ms".to_owned(), JsonValue::from(now_ms()));
    env.insert("acceptance".to_owned(), JsonValue::from(acceptance));
    env.insert("result".to_owned(), result.unwrap_or(JsonValue::Null));
    if let Some((code, st, msg)) = err_tuple {
        let mut e = JsonObject::new();
        e.insert("code".to_owned(), JsonValue::from(code));
        e.insert("http_status".to_owned(), JsonValue::from(st));
        e.insert("message".to_owned(), JsonValue::from(msg));
        env.insert("error".to_owned(), JsonValue::Object(e));
    } else {
        env.insert("error".to_owned(), JsonValue::Null);
    }
    canonicalize_utf8(&JsonValue::Object(env))
}

fn post_keepalive_reply(
    conn_slot: &mut Option<TcpStream>,
    host: &str,
    port: u16,
    reply_path: &str,
    tok: &str,
    body_str: &str,
) -> Result<(), String> {
    let auth_hdr = if tok.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {tok}\r\n")
    };
    let head = format!(
        "POST {reply_path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nConnection: keep-alive\r\n{auth_hdr}Content-Length: {}\r\n\r\n",
        body_str.len()
    );
    for _ in 0..2 {
        if conn_slot.is_none() {
            if let Ok(s) = connect_loopback(host, port) {
                let _ = s.set_nodelay(true);
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                *conn_slot = Some(s);
            } else {
                return Err("Execute reply connection failed".to_owned());
            }
        }
        let ok = (|| -> std::io::Result<(u16, String, bool)> {
            let s = conn_slot.as_mut().unwrap();
            s.write_all(head.as_bytes())?;
            s.write_all(body_str.as_bytes())?;
            s.flush()?;
            read_http_response(s)
        })();
        match ok {
            Ok((status, body, peer_close)) => {
                if peer_close {
                    *conn_slot = None;
                }
                if !(200..300).contains(&status) {
                    return Err(format!("Execute reply HTTP {status}: {body}"));
                }
                return Ok(());
            }
            Err(_) => {
                *conn_slot = None;
            }
        }
    }
    Err("Execute reply transport retry exhausted".to_owned())
}
