use crate::id;
use crate::provider::now_ms;
use g2a_origin::{jcs, G2A_WIRE_VERSION};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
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
type EventKey = (String, String, String);
type RelayReply = Result<(u16, Value), String>;
const SEEN_EVENT_CAPACITY: usize = 512;

struct RelayState {
    downlinks: HashMap<String, Vec<Arc<SyncSender<String>>>>,
    pending_replies: HashMap<String, PendingReply>,
    seen_events: VecDeque<EventKey>,
    seen_events_set: HashSet<EventKey>,
    event_callback: Option<HubEventCallback>,
}

struct PendingReply {
    hub_id: String,
    sender: SyncSender<RelayReply>,
}

pub struct RelayBridge {
    inner: Mutex<RelayState>,
}

// A stream can fail on its initial write or race another connection for the
// same Hub. Remove only this registration, without waiting for another RPC.
pub(super) struct HttpDownlink<'a> {
    relay: &'a RelayBridge,
    hub_id: &'a str,
    tx: Arc<SyncSender<String>>,
    pub(super) rx: Receiver<String>,
}

impl Drop for HttpDownlink<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.relay.inner.lock() {
            if let Some(links) = state.downlinks.get_mut(self.hub_id) {
                links.retain(|tx| !Arc::ptr_eq(tx, &self.tx));
                if links.is_empty() {
                    state.downlinks.remove(self.hub_id);
                }
            }
        }
    }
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
                seen_events_set: HashSet::new(),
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
                .push(Arc::new(tx));
        }
        rx
    }

    pub(super) fn http_downlink<'a>(&'a self, hub_id: &'a str) -> Result<HttpDownlink<'a>, String> {
        let (tx, rx) = sync_channel(64);
        let tx = Arc::new(tx);
        // Prefer a new stream over an old TCP connection which may be waiting
        // for its next keepalive to notice EOF. Never resend an accepted frame.
        self.inner
            .lock()
            .map_err(|_| "relay_poisoned".to_string())?
            .downlinks
            .entry(hub_id.to_string())
            .or_default()
            .insert(0, tx.clone());
        Ok(HttpDownlink {
            relay: self,
            hub_id,
            tx,
            rx,
        })
    }

    pub fn handle_uplink(&self, hub_id: &str, mut frame: Value) -> Result<(), String> {
        let kind = frame["kind"].as_str().unwrap_or("");
        match kind {
            "reply" => {
                let req_id = frame["tunnel_req_id"]
                    .as_str()
                    .ok_or_else(|| "missing_tunnel_req_id".to_string())?;
                let status = frame["http_status"].as_u64().unwrap_or(200) as u16;
                let tx = self.inner.lock().ok().and_then(|mut g| {
                    if g.pending_replies.get(req_id)?.hub_id != hub_id {
                        return None;
                    }
                    g.pending_replies.remove(req_id)
                });
                if let Some(pending) = tx {
                    let reply = frame
                        .get_mut("reply")
                        .map(Value::take)
                        .unwrap_or(Value::Null);
                    let reply = match reply {
                        Value::String(raw) => {
                            serde_json::from_str(&raw).map_err(|e| format!("core_bad_json: {e}"))
                        }
                        value => Ok(value),
                    };
                    let _ = pending.sender.send(reply.map(|value| (status, value)));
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
                        if !guard.seen_events_set.insert(key.clone()) {
                            return Ok(());
                        }
                        guard.seen_events.push_back(key);
                        if guard.seen_events.len() > SEEN_EVENT_CAPACITY {
                            if let Some(oldest) = guard.seen_events.pop_front() {
                                guard.seen_events_set.remove(&oldest);
                            }
                        }
                    }
                    guard.event_callback.clone()
                };
                if let Some(callback) = cb {
                    callback(hub_id.to_string(), ev);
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
        envelope: Value,
        timeout: Duration,
    ) -> RelayReply {
        // A Value already guarantees valid JSON strings, unique keys and finite
        // numbers in this crate. Preserve the strict request depth limit.
        if !relay_envelope_depth_is_valid(&envelope, 0) {
            return Err("invalid_request_json".to_string());
        }
        let tunnel_req_id = format!("treq-{}", id().map_err(|e| e.to_string())?);
        let mut frame = json!({
            "tunnel_req_id": tunnel_req_id,
            "core_bearer": core_bearer,
        });
        frame["body"] = envelope;
        let downlink_frame = frame.to_string();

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
            let mut backpressured = false;
            senders.retain(|tx| {
                if delivered {
                    return true;
                }
                match tx.try_send(downlink_frame.clone()) {
                    Ok(()) => {
                        delivered = true;
                        true
                    }
                    Err(TrySendError::Full(_)) => {
                        backpressured = true;
                        true
                    }
                    Err(TrySendError::Disconnected(_)) => false,
                }
            });
            if !delivered {
                if backpressured {
                    return Err(format!("hub_downlink_backpressured: {hub_id}"));
                }
                return Err(format!("hub_downlink_disconnected: {hub_id}"));
            }
            guard.pending_replies.insert(
                tunnel_req_id.clone(),
                PendingReply {
                    hub_id: hub_id.to_string(),
                    sender: reply_tx,
                },
            );
        }

        match reply_rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(_) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard.pending_replies.remove(&tunnel_req_id);
                }
                Err("relay_reply_timeout".to_string())
            }
        }
    }
}

fn relay_envelope_depth_is_valid(value: &Value, depth: usize) -> bool {
    depth <= 64
        && match value {
            Value::Array(values) => values
                .iter()
                .all(|v| relay_envelope_depth_is_valid(v, depth + 1)),
            Value::Object(fields) => fields
                .values()
                .all(|v| relay_envelope_depth_is_valid(v, depth + 1)),
            _ => true,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn relay_passes_native_values_and_decodes_legacy_string_replies() {
        let relay = RelayBridge::new();
        let down = relay.subscribe_downlink("hub-a");
        let envelope = json!({"payload": {"nested": ["text", null, {"count": 42}]}});
        let result = json!({"result": {"present": true}});
        for reply in [result.clone(), json!(result.to_string()), json!("{invalid")] {
            std::thread::scope(|scope| {
                let expected_error = reply == "{invalid";
                let call = scope.spawn(|| {
                    relay.call_via_relay(
                        "hub-a",
                        "test-token",
                        envelope.clone(),
                        Duration::from_secs(2),
                    )
                });
                let raw = down.recv_timeout(Duration::from_secs(2)).unwrap();
                let frame: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(frame["body"], envelope);
                assert_eq!(frame["core_bearer"], "test-token");
                relay
                    .handle_uplink(
                        "hub-a",
                        json!({
                            "kind": "reply", "tunnel_req_id": frame["tunnel_req_id"],
                            "http_status": 202, "reply": reply,
                        }),
                    )
                    .unwrap();
                let received = call.join().unwrap();
                if expected_error {
                    assert!(received.unwrap_err().starts_with("core_bad_json:"));
                } else {
                    assert_eq!(received.unwrap(), (202, result.clone()));
                }
            });
        }
    }

    #[test]
    fn relay_deduplicates_events_in_a_bounded_fifo() {
        let relay = RelayBridge::new();
        let delivered = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&delivered);
        relay.set_event_callback(Arc::new(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
        }));
        let send = |hub: &str, session: &str, id: &str| {
            relay
                .handle_uplink(
                    hub,
                    json!({
                        "kind": "event", "event": {"session_id": session, "event_id": id}
                    }),
                )
                .unwrap();
        };
        send("hub-b", "s1", "same-id");
        send("hub-a", "s2", "same-id");
        send("hub-a", "s1", "same-id");
        send("hub-a", "s1", "same-id");
        send("hub-a", "s1", "");
        send("hub-a", "s1", "");
        assert_eq!(delivered.load(Ordering::Relaxed), 5);

        for i in 0..509 {
            send("hub-a", "s1", &i.to_string());
        }
        send("hub-b", "s1", "same-id"); // Still present; duplicate does not move it to the back.
        assert_eq!(delivered.load(Ordering::Relaxed), 514);
        send("hub-a", "s1", "new");
        send("hub-b", "s1", "same-id"); // The 513th unique event evicted this key.
        send("hub-a", "s1", "same-id"); // Still present, scoped to this hub and session.
        assert_eq!(delivered.load(Ordering::Relaxed), 516);
        let state = relay.inner.lock().unwrap();
        assert_eq!(state.seen_events.len(), 512);
        assert_eq!(state.seen_events_set.len(), 512);
        assert!(state
            .seen_events
            .iter()
            .all(|key| state.seen_events_set.contains(key)));
    }

    #[test]
    fn full_downlink_can_deliver_after_draining() {
        let relay = RelayBridge::new();
        let rx = relay.subscribe_downlink("hub-a");
        let tx = relay.inner.lock().unwrap().downlinks["hub-a"][0].clone();
        for _ in 0..64 {
            tx.try_send(String::new()).unwrap();
        }
        assert_eq!(
            relay
                .call_via_relay("hub-a", "", json!({}), Duration::ZERO)
                .unwrap_err(),
            "hub_downlink_backpressured: hub-a"
        );
        rx.try_recv().unwrap();
        assert_eq!(
            relay
                .call_via_relay("hub-a", "", json!({}), Duration::ZERO)
                .unwrap_err(),
            "relay_reply_timeout"
        );
        assert_eq!(relay.connected_hubs_count(), 1);
    }

    #[test]
    fn unrelated_hub_cannot_consume_pending_reply() {
        let relay = RelayBridge::new();
        let (sender, rx) = sync_channel(1);
        relay.inner.lock().unwrap().pending_replies.insert(
            "test".into(),
            PendingReply {
                hub_id: "hub-a".into(),
                sender,
            },
        );
        let reply = json!({"kind": "reply", "tunnel_req_id": "test", "reply": {"ok": true}});
        relay.handle_uplink("hub-b", reply.clone()).unwrap();
        assert!(rx.try_recv().is_err());
        relay.handle_uplink("hub-a", reply).unwrap();
        assert_eq!(rx.try_recv().unwrap().unwrap().0, 200);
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
        let is_fast = matches!(
            op,
            "session.heartbeat" | "context.pull" | "context.query" | "session.close"
        );
        let timeout = if is_fast {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(35)
        };

        let (status, v) = match self {
            Self::Direct {
                core_url,
                core_token,
            } => {
                let canonical = jcs::canonicalize_utf8(
                    &jcs::parse_strict_json(&env.to_string())
                        .map_err(|_| "invalid_request_json")?,
                )
                .map_err(|_| "jcs_canonicalize_failed")?;
                let agent = direct_agent(is_fast);
                let mut req = agent.post(core_url).set("Content-Type", "application/json");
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
                let reply =
                    serde_json::from_str(&buf).map_err(|e| format!("core_bad_json: {e}"))?;
                (code, reply)
            }
            Self::Relay {
                hub_id,
                core_token,
                relay,
            } => relay.call_via_relay(hub_id, core_token, env, timeout)?,
        };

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
            Ok(v["result"].take())
        } else if v["error"].is_object() {
            Err(v["error"].take())
        } else {
            Err(json!({"code": "hub_rejected", "message": "Core call not accepted"}))
        }
    }
}
