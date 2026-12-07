#![forbid(unsafe_code)]
use g2a_companion_core::chest::Chest;
use g2a_companion_core::{agent::Agent, hub::Hub, memory::Memory, mood::Ranker, strict};
use g2a_origin::sha256::constant_time_eq;
use serde_json::{json, Value};
use std::{
    env,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::mpsc::{sync_channel, RecvTimeoutError},
    time::{Duration, Instant},
};
enum Resident {
    Standard(Agent<Hub>),
    Partner(Chest),
}
impl Resident {
    fn command(&mut self, v: &Value) -> g2a_companion_core::Result<Value> {
        match self {
            Self::Standard(a) => a.command(v),
            Self::Partner(a) => a.command(v),
        }
    }
    fn tick(&mut self) -> g2a_companion_core::Result<()> {
        match self {
            Self::Standard(a) => a.tick(),
            Self::Partner(a) => a.tick(),
        }
    }
    fn shutdown(&mut self) -> g2a_companion_core::Result<Value> {
        match self {
            Self::Standard(a) => a.shutdown(),
            Self::Partner(a) => a.shutdown(),
        }
    }
}
fn main() {
    if let Err(e) = run() {
        eprintln!("mot-companiond: {e}");
        std::process::exit(1)
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let candidate = match args.as_slice() {
        [] => false,
        [s] if s == "start" => true,
        _ => return Err("usage: mot-companiond [start]".into()),
    };
    let setting = |name: &str, default: &str| -> Result<String, Box<dyn std::error::Error>> {
        Ok(match env::var(name) {
            Ok(v) => v,
            Err(env::VarError::NotPresent) => default.into(),
            Err(e) => return Err(e.into()),
        })
    };
    let mode = setting(
        "MOT_ASSIST_MODE",
        if candidate {
            "read_only"
        } else {
            "confirm_only"
        },
    )?;
    let read_only = match mode.as_str() {
        "read_only" => true,
        "confirm_only" => false,
        "chest_partner" if candidate => false,
        _ => return Err("invalid_assist_mode".into()),
    };
    let memory_enabled = match setting(
        "MOT_LONG_TERM_MEMORY",
        if candidate { "off" } else { "explicit_consent" },
    )?
    .as_str()
    {
        "off" => false,
        "explicit_consent" => true,
        _ => return Err("invalid_memory_mode".into()),
    };
    let key = env::var("MOT_COMPANION_TOKEN")?;
    if key.len() < 32 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("invalid_control_token".into());
    }
    let hub_key = env::var("MOT_CORE_TOKEN")?;
    if hub_key == key {
        return Err("separate_tokens_required".into());
    }
    // The sample game is not a trusted Hub dashboard or a service administrator.
    let panel_key = setting("MOT_CHEST_PANEL_TOKEN", "")?;
    let field_key = setting("MOT_FIELD_PANEL_TOKEN", "")?;
    if !field_key.is_empty()
        && (mode != "confirm_only"
            || setting("MOT_SLOT", "slot-field-trials")? != "slot-field-trials"
            || field_key.len() < 32
            || !field_key.bytes().all(|b| b.is_ascii_graphic())
            || field_key == key
            || field_key == hub_key
            || !panel_key.is_empty())
    {
        return Err("invalid_field_panel_configuration".into());
    }
    if !panel_key.is_empty()
        && (mode != "chest_partner"
            || panel_key == key
            || panel_key == hub_key
            || panel_key.len() < 32
            || !panel_key.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err("invalid_panel_configuration".into());
    }
    let hub = Hub::new(env::var("MOT_CORE_ADDR")?.parse()?, hub_key)?;
    let addr: SocketAddr = env::var("MOT_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:37640".into())
        .parse()?;
    if !addr.ip().is_loopback() {
        return Err("loopback_required".into());
    }
    let model = env::var("MOT_RANKER_ADDR")
        .ok()
        .map(|v| v.parse::<SocketAddr>())
        .transpose()?;
    if model.is_some_and(|a| !a.ip().is_loopback()) {
        return Err("loopback_ranker_required".into());
    }
    let slot = setting("MOT_SLOT", "slot-field-trials")?;
    let mut agent = if mode == "chest_partner" {
        if slot != g2a_companion_core::chest_wire::SLOT || model.is_some() || memory_enabled {
            return Err("invalid_partner_configuration".into());
        }
        Resident::Partner(Chest::new(hub))
    } else {
        let mut agent = Agent::new(
            hub,
            slot,
            Memory(
                env::var("MOT_MEMORY_DB")
                    .unwrap_or_else(|_| "companion.sqlite".into())
                    .into(),
            ),
            model.map(|a| Box::new(Ranker(a)) as Box<dyn g2a_companion_core::mood::CompanionModel>),
        )
        .local_policy(read_only, memory_enabled);
        if let Some(limit) = env::var_os("MOT_SOKOBAN_SEARCH_STATES") {
            agent =
                agent.with_search_limit(limit.to_str().ok_or("invalid_search_limit")?.parse()?)?;
        }
        Resident::Standard(agent)
    };
    let listener = TcpListener::bind(addr)?;
    if candidate {
        match agent.command(&json!({"op":"open"})) {
            // Unsupported slots have no Hub authority. Keep the authenticated
            // local health/stop surface available without attempting a fallback.
            Err("unsupported_game") | Ok(_) => (),
            Err(e) => return Err(e.into()),
        }
    }
    println!("READY {}", listener.local_addr()?);
    let (send, recv) = sync_channel(1);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if send.send(conn).is_err() {
                break;
            }
        }
    });
    let interval = Duration::from_secs(5);
    let mut next = Instant::now() + interval;
    loop {
        if Instant::now() >= next {
            if let Err(e) = agent.tick() {
                eprintln!("observation_tick: {e}");
            }
            next = Instant::now() + interval;
        }
        let mut sock = match recv.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(s) => s?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("listener_stopped".into()),
        };
        let mut stopping = false;
        let reply = match read(&mut sock) {
            Ok(v)
                if v["token"]
                    .as_str()
                    .is_some_and(|s| constant_time_eq(s.as_bytes(), key.as_bytes())) =>
            {
                if v["op"] == "stop" {
                    let result = agent.shutdown();
                    stopping = result.is_ok();
                    result
                } else {
                    agent.command(&v)
                }
            }
            Ok(v)
                if !panel_key.is_empty()
                    && v["token"]
                        .as_str()
                        .is_some_and(|s| constant_time_eq(s.as_bytes(), panel_key.as_bytes()))
                    && matches!(
                        v["op"].as_str(),
                        Some("chest_offer" | "chest_confirm" | "chest_result" | "cancel")
                    ) =>
            {
                agent.command(&v)
            }
            Ok(v)
                if !field_key.is_empty()
                    && v["token"]
                        .as_str()
                        .is_some_and(|s| constant_time_eq(s.as_bytes(), field_key.as_bytes())) =>
            {
                match v["op"].as_str() {
                    Some("ask_next" | "presence_status" | "presence_saved") => agent.command(&v),
                    Some("field_key_once") => {
                        agent.command(&json!({"op":"presence","value":"key_only"}))
                    }
                    Some("field_key_save") => {
                        agent.command(&json!({"op":"presence","value":"key_only","consent":true}))
                    }
                    Some("field_quiet_clear") => {
                        agent.command(&json!({"op":"presence","value":"on_request","consent":true}))
                    }
                    Some("field_quiet_once") => {
                        agent.command(&json!({"op":"presence","value":"on_request"}))
                    }
                    _ => Err("unauthenticated"),
                }
            }
            Ok(_) => Err("unauthenticated"),
            Err(e) => Err(e),
        };
        let body = match reply {
            Ok(v) => json!({"ok":true,"result":v}),
            Err(e) => json!({"ok":false,"error":e}),
        };
        if writeln!(sock, "{body}").is_err() {
            eprintln!("control_reply_unavailable");
        }
        if stopping {
            return Ok(());
        }
    }
}
fn read(s: &mut TcpStream) -> Result<Value, &'static str> {
    s.set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| "io")?;
    s.set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| "io")?;
    let mut b = Vec::new();
    let mut reader = BufReader::new(s);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        reader
            .get_ref()
            .set_read_timeout(Some(
                deadline
                    .checked_duration_since(std::time::Instant::now())
                    .ok_or("timeout")?,
            ))
            .map_err(|_| "io")?;
        let bytes = reader.fill_buf().map_err(|_| "io")?;
        if bytes.is_empty() {
            return Err("invalid_frame");
        }
        let end = bytes.iter().position(|b| *b == b'\n');
        let n = end.unwrap_or(bytes.len());
        if b.len() + n > 4096 {
            return Err("oversize_command");
        }
        b.extend_from_slice(&bytes[..n]);
        if end.is_some() {
            break;
        }
        reader.consume(n);
    }
    strict(std::str::from_utf8(&b).map_err(|_| "invalid_utf8")?)
}
