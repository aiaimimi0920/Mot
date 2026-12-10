use super::*;

pub(super) fn validate_token(token: &str) -> Result<(), String> {
    if token.chars().any(char::is_control) {
        Err("Invalid shared token".to_owned())
    } else {
        Ok(())
    }
}

pub(super) fn validate_hub_reply(reply: &JsonValue, request_id: &str) -> Result<(), String> {
    let obj = reply.as_object().ok_or("Hub reply must be an object")?;
    if obj.get("g2a_version").and_then(JsonValue::as_str) != Some(G2A_WIRE_VERSION)
        || obj.get("request_id").and_then(JsonValue::as_str) != Some(request_id)
    {
        return Err("Hub reply identity mismatch".to_owned());
    }
    if obj.get("acceptance").and_then(JsonValue::as_str) != Some("accepted")
        || !matches!(obj.get("error"), None | Some(JsonValue::Null))
    {
        return Err(format!(
            "Hub request not accepted: {}",
            canonicalize_utf8(reply)?
        ));
    }
    Ok(())
}

pub(super) fn validate_execute_envelope(
    obj: &JsonObject,
) -> Result<(), (&'static str, i64, &'static str)> {
    if obj.get("g2a_version").and_then(JsonValue::as_str) != Some(G2A_WIRE_VERSION) {
        return Err(("unsupported_version", 400, "Expected G2A 0.0.1"));
    }
    if obj.get("operation").and_then(JsonValue::as_str) != Some("origin.execute")
        || obj
            .get("request_id")
            .and_then(JsonValue::as_str)
            .map_or(true, str::is_empty)
    {
        return Err((
            "invalid_request",
            400,
            "Expected origin.execute and nonempty request_id",
        ));
    }
    Ok(())
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(super) fn parse_http_host_port_path(
    base_url: &str,
    suffix: &str,
) -> Result<(String, u16, String), String> {
    if base_url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("Invalid loopback URL".to_owned());
    }
    let trimmed = base_url.trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("Unsupported non-http loopback URL: {base_url}"))?;
    let (host_port, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (
            h.trim_matches(['[', ']']).to_owned(),
            p.parse::<u16>().map_err(|_| "Invalid port".to_owned())?,
        ),
        None => (host_port.to_owned(), 80),
    };
    let host = if host == "localhost" {
        "127.0.0.1".to_owned()
    } else {
        host
    };
    let ip = host
        .parse::<IpAddr>()
        .map_err(|_| "Expected loopback IP address".to_owned())?;
    if !ip.is_loopback() || port == 0 || base_path.contains(['?', '#']) {
        return Err(
            "Only loopback HTTP endpoints without query or fragment are supported".to_owned(),
        );
    }
    Ok((host, port, format!("{base_path}{suffix}")))
}

pub(super) fn connect_loopback(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let ip = host
        .parse::<IpAddr>()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(2))
}

pub fn discover_local_hub_origin_url(
    explicit_manifest_path: Option<&str>,
) -> Result<String, String> {
    let path = if let Some(p) = explicit_manifest_path {
        p.to_owned()
    } else if let Ok(env_p) = std::env::var("G2A_HUB_RUNTIME_FILE") {
        if !env_p.is_empty() {
            env_p
        } else {
            default_runtime_manifest_path()?
        }
    } else {
        default_runtime_manifest_path()?
    };
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("Local Hub runtime manifest not found at {path}: {e}"))?;
    let doc = parse_strict_json(&raw)?;
    let obj = doc
        .as_object()
        .ok_or_else(|| "Manifest root must be object".to_owned())?;
    obj.get("origin_url")
        .and_then(JsonValue::as_str)
        .map(|s| s.trim_end_matches('/').to_owned())
        .ok_or_else(|| "Missing origin_url in Hub runtime manifest".to_owned())
}

pub(super) fn default_runtime_manifest_path() -> Result<String, String> {
    if cfg!(windows) {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            if !local_app.is_empty() {
                return Ok(format!("{local_app}\\G2A\\hub.runtime.json"));
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return Ok(format!("{home}/.g2a/hub.runtime.json"));
        }
    }
    Err("Cannot determine G2A hub.runtime.json path".to_owned())
}

pub struct HttpHubTransportClient {
    host: String,
    port: u16,
    path: String,
    shared_token: String,
    conn: Mutex<Option<TcpStream>>,
    seq: Mutex<u64>,
}

impl HttpHubTransportClient {
    pub fn new(hub_origin_url: &str, shared_token: &str) -> Result<Self, String> {
        validate_token(shared_token)?;
        let (host, port, path) = parse_http_host_port_path(hub_origin_url, "/g2a/v1/origin")?;
        Ok(Self {
            host,
            port,
            path,
            shared_token: shared_token.to_owned(),
            conn: Mutex::new(None),
            seq: Mutex::new(0),
        })
    }

    pub fn from_local_hub_discovery(
        explicit_manifest: Option<&str>,
        shared_token: &str,
    ) -> Result<Self, String> {
        let url = discover_local_hub_origin_url(explicit_manifest)?;
        Self::new(&url, shared_token)
    }

    pub fn post_to_hub(&self, operation: &str, payload: &JsonValue) -> Result<JsonValue, String> {
        let req_num = {
            let mut g = self.seq.lock().map_err(|_| "Mutex poisoned".to_owned())?;
            *g += 1;
            *g
        };
        let mut env = JsonObject::new();
        env.insert("g2a_version".to_owned(), JsonValue::from(G2A_WIRE_VERSION));
        let request_id = format!("rs-orig-{}-{}", now_ms(), req_num);
        env.insert(
            "request_id".to_owned(),
            JsonValue::from(request_id.as_str()),
        );
        env.insert("timestamp_ms".to_owned(), JsonValue::from(now_ms()));
        env.insert("operation".to_owned(), JsonValue::from(operation));
        env.insert("payload".to_owned(), payload.clone());
        env.insert(
            "extensions".to_owned(),
            JsonValue::Object(JsonObject::new()),
        );

        let body_str = canonicalize_utf8(&JsonValue::Object(env))?;
        let body_bytes = body_str.as_bytes();
        let auth_hdr = if self.shared_token.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", self.shared_token)
        };
        let req_head = format!(
            "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nConnection: keep-alive\r\n{}Content-Length: {}\r\n\r\n",
            self.path, self.host, self.port, auth_hdr, body_bytes.len()
        );

        let mut guard = self.conn.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        for attempt in 0..2 {
            if guard.is_none() {
                let s = connect_loopback(&self.host, self.port)
                    .map_err(|e| format!("Connect failed to {}:{}: {e}", self.host, self.port))?;
                let _ = s.set_nodelay(true);
                let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(8)));
                *guard = Some(s);
            }
            let io_res = (|| -> Result<(u16, String, bool), std::io::Error> {
                let stream = guard.as_mut().unwrap();
                stream.write_all(req_head.as_bytes())?;
                stream.write_all(body_bytes)?;
                stream.flush()?;
                read_http_response(stream)
            })();
            match io_res {
                Ok((status, resp_body, peer_close)) => {
                    if peer_close {
                        *guard = None;
                    }
                    if !(200..300).contains(&status) {
                        return Err(format!("Hub HTTP {status}: {resp_body}"));
                    }
                    let reply = parse_strict_json(&resp_body)?;
                    validate_hub_reply(&reply, &request_id)?;
                    return Ok(reply);
                }
                Err(e) => {
                    *guard = None;
                    if attempt == 1 {
                        return Err(format!("HTTP transport error: {e}"));
                    }
                }
            }
        }
        Err("Unreachable transport retry exhaustion".to_owned())
    }
}

pub(super) fn read_http_response(
    stream: &mut TcpStream,
) -> Result<(u16, String, bool), std::io::Error> {
    let mut reader = BufReader::new(stream);
    let mut head = reader.by_ref().take(64 * 1024);
    let mut status_line = String::new();
    read_bounded_response_line(&mut head, &mut status_line)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "Invalid HTTP status")
        })?;
    let mut content_len = None;
    let mut close_conn = false;
    loop {
        let mut line = String::new();
        read_bounded_response_line(&mut head, &mut line)?;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                let length = v.trim().parse::<usize>().map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "Invalid Content-Length")
                })?;
                if content_len.replace(length).is_some() || length > 4 * 1024 * 1024 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Invalid HTTP body length",
                    ));
                }
            } else if k.eq_ignore_ascii_case("transfer-encoding") {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Transfer-Encoding is not supported",
                ));
            } else if k.eq_ignore_ascii_case("connection") && v.trim().eq_ignore_ascii_case("close")
            {
                close_conn = true;
            }
        }
    }
    let length = content_len.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "Missing Content-Length")
    })?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let s = String::from_utf8(body)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok((status, s, close_conn))
}

fn read_bounded_response_line(
    reader: &mut std::io::Take<impl BufRead>,
    line: &mut String,
) -> std::io::Result<()> {
    reader.read_line(line)?;
    if line.ends_with('\n') {
        return Ok(());
    }
    if reader.limit() == 0 {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HTTP headers too large",
        ))
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "EOF reading HTTP headers",
        ))
    }
}

#[cfg(test)]
#[test]
fn response_head_stops_before_unterminated_line_grows() {
    let mut input = std::io::Cursor::new(b"123456789").take(6);
    let mut line = String::new();
    assert_eq!(
        read_bounded_response_line(&mut input, &mut line)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(line, "123456");
}
