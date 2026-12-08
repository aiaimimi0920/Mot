use crate::id;
use crate::provider::now_ms;
use g2a_origin::{jcs, G2A_WIRE_VERSION};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

fn direct_agent(fast: bool) -> &'static ureq::Agent {
    static FAST_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    static EXEC_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    if fast {
        FAST_AGENT.get_or_init(|| {
            ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(6))
                .build()
        })
    } else {
        EXEC_AGENT.get_or_init(|| {
            ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(35))
                .build()
        })
    }
}

pub type HubEventCallback = Arc<dyn Fn(String, Value) + Send + Sync>;

struct RelayState {
    downlinks: HashMap<String, Vec<SyncSender<String>>>,
    pending_replies: HashMap<String, SyncSender<(u16, String)>>,
    seen_events: VecDeque<(String, String, String)>,
    event_callback: Option<HubEventCallback>,
}

pub struct RelayBridge {
    inner: Mutex<RelayState>,
}

impl Default for RelayBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayBridge {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(RelayState {
                downlinks: HashMap::new(),
                pending_replies: HashMap::new(),
                seen_events: VecDeque::new(),
                event_callback: None,
            }),
        }
    }

    pub fn set_event_callback(&self, cb: HubEventCallback) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.event_callback = Some(cb);
        }
    }

    pub fn connected_hubs_count(&self) -> usize {
        let Ok(guard) = self.inner.lock() else {
            return 0;
        };
        guard
            .downlinks
            .values()
            .filter(|list| !list.is_empty())
            .count()
    }

    pub fn subscribe_downlink(&self, hub_id: &str) -> Receiver<String> {
        let (tx, rx) = sync_channel(64);
        if let Ok(mut guard) = self.inner.lock() {
            guard
                .downlinks
                .entry(hub_id.to_string())
                .or_default()
                .push(tx);
        }
        rx
    }

    pub fn handle_uplink(&self, hub_id: &str, frame: Value) -> Result<(), String> {
        let kind = frame["kind"].as_str().unwrap_or("");
        match kind {
            "reply" => {
                let req_id = frame["tunnel_req_id"]
                    .as_str()
                    .ok_or_else(|| "missing_tunnel_req_id".to_string())?;
                let status = frame["http_status"].as_u64().unwrap_or(200) as u16;
                let reply_raw = if frame["reply"].is_string() {
                    frame["reply"].as_str().unwrap_or("{}").to_string()
                } else {
                    frame["reply"].to_string()
                };
                let tx = self
                    .inner
                    .lock()
                    .ok()
                    .and_then(|mut g| g.pending_replies.remove(req_id));
                if let Some(sender) = tx {
                    let _ = sender.send((status, reply_raw));
                }
                Ok(())
            }
            "event" => {
                let ev = frame["event"].clone();
                if !ev.is_object() {
                    return Err("invalid_event_envelope".to_string());
                }
                let session_id = ev["session_id"].as_str().unwrap_or("").to_string();
                let event_id = ev["event_id"].as_str().unwrap_or("").to_string();
                let cb = {
                    let mut guard = self
                        .inner
                        .lock()
                        .map_err(|_| "relay_poisoned".to_string())?;
                    if !event_id.is_empty() {
                        let key = (hub_id.to_string(), session_id, event_id);
                        if guard.seen_events.contains(&key) {
                            return Ok(());
                        }
                        guard.seen_events.push_back(key);
                        while guard.seen_events.len() > 512 {
                            guard.seen_events.pop_front();
                        }
                    }
                    guard.event_callback.clone()
                };
                if let Some(callback) = cb {
                    let hid = hub_id.to_string();
                    std::thread::spawn(move || {
                        callback(hid, ev);
                    });
                }
                Ok(())
            }
            _ => Err("unknown_uplink_kind".to_string()),
        }
    }

    pub fn call_via_relay(
        &self,
        hub_id: &str,
        core_bearer: &str,
        envelope_raw: &str,
        timeout: Duration,
    ) -> Result<(u16, String), String> {
        let tunnel_req_id = format!("treq-{}", id().map_err(|e| e.to_string())?);
        let body_val: Value =
            serde_json::from_str(envelope_raw).map_err(|e| format!("bad_envelope: {e}"))?;
        let downlink_frame = json!({
            "tunnel_req_id": tunnel_req_id,
            "core_bearer": core_bearer,
            "body": body_val,
        })
        .to_string();

        let (reply_tx, reply_rx) = sync_channel(1);
        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| "relay_poisoned".to_string())?;
            let Some(senders) = guard.downlinks.get_mut(hub_id) else {
                return Err(format!("hub_not_connected_to_relay: {hub_id}"));
            };
            let mut delivered = false;
            senders.retain(|tx| {
                if !delivered {
                    if tx.try_send(downlink_frame.clone()).is_ok() {
                        delivered = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            });
            if !delivered {
                return Err(format!("hub_downlink_disconnected: {hub_id}"));
            }
            guard
                .pending_replies
                .insert(tunnel_req_id.clone(), reply_tx);
        }

        match reply_rx.recv_timeout(timeout) {
            Ok(pair) => Ok(pair),
            Err(_) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard.pending_replies.remove(&tunnel_req_id);
                }
                Err("relay_reply_timeout".to_string())
            }
        }
    }
}

#[derive(Clone)]
pub enum CoreEndpoint {
    Direct {
        core_url: String,
        core_token: String,
    },
    Relay {
        hub_id: String,
        core_token: String,
        relay: Arc<RelayBridge>,
    },
}

impl CoreEndpoint {
    pub fn describe(&self) -> Value {
        match self {
            Self::Direct { core_url, .. } => json!({
                "mode": "direct",
                "core_url": core_url,
            }),
            Self::Relay { hub_id, .. } => json!({
                "mode": "relay",
                "hub_id": hub_id,
            }),
        }
    }

    fn send_once(
        &self,
        op: &str,
        session: Option<&str>,
        payload: &Value,
    ) -> Result<(u16, String, Value), String> {
        let req_id = id().map_err(|e| e.to_string())?;
        let mut env = json!({
            "g2a_version": G2A_WIRE_VERSION,
            "request_id": req_id,
            "timestamp_ms": now_ms(),
            "operation": op,
            "payload": payload,
            "extensions": {},
        });
        if let Some(sid) = session {
            env["session_id"] = json!(sid);
        }
        let canonical = jcs::canonicalize_utf8(
            &jcs::parse_strict_json(&env.to_string()).map_err(|_| "invalid_request_json")?,
        )
        .map_err(|_| "jcs_canonicalize_failed")?;

        let is_fast = matches!(op, "session.heartbeat" | "context.pull" | "session.close");
        let timeout = if is_fast {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(35)
        };

        let (status, raw_reply) = match self {
            Self::Direct {
                core_url,
                core_token,
            } => {
                let agent = direct_agent(is_fast);
                let mut req = agent
                    .post(core_url)
                    .set("Content-Type", "application/json");
                if !core_token.trim().is_empty() {
                    req = req.set("Authorization", &format!("Bearer {}", core_token.trim()));
                }
                let resp = match req.send_string(&canonical) {
                    Ok(r) | Err(ureq::Error::Status(_, r)) => r,
                    Err(e) => return Err(format!("core_unreachable: {e}")),
                };
                let code = resp.status();
                let mut buf = String::new();
                resp.into_reader()
                    .take(1 << 20)
                    .read_to_string(&mut buf)
                    .map_err(|e| format!("core_read_failed: {e}"))?;
                (code, buf)
            }
            Self::Relay {
                hub_id,
                core_token,
                relay,
            } => relay.call_via_relay(hub_id, core_token, &canonical, timeout)?,
        };

        let v: Value =
            serde_json::from_str(&raw_reply).map_err(|e| format!("core_bad_json: {e}"))?;
        if v["request_id"].as_str() != Some(req_id.as_str())
            || v["g2a_version"].as_str() != Some(G2A_WIRE_VERSION)
        {
            return Err("core_reply_mismatch".to_string());
        }
        Ok((status, req_id, v))
    }

    pub fn call_core(
        &self,
        op: &str,
        session: Option<&str>,
        payload: Value,
    ) -> Result<Value, Value> {
        let (_, _, mut v) = self
            .send_once(op, session, &payload)
            .map_err(|msg| json!({"code": "transport_error", "message": msg}))?;

        for _ in 0..2 {
            if v["error"]["code"].as_str() != Some("resource_limit") {
                break;
            }
            let Some(wait_ms) = v["error"]["retry_after_ms"].as_u64() else {
                break;
            };
            if wait_ms > 5000 {
                break;
            }
            std::thread::sleep(Duration::from_millis(wait_ms + 10));
            match self.send_once(op, session, &payload) {
                Ok((_, _, retried)) => v = retried,
                Err(_) => break,
            }
        }

        if v["acceptance"].as_str() == Some("accepted")
            && v["result"].is_object()
            && v["error"].is_null()
        {
            Ok(v["result"].clone())
        } else if v["error"].is_object() {
            Err(v["error"].clone())
        } else {
            Err(json!({"code": "hub_rejected", "message": "Core call not accepted"}))
        }
    }
}
