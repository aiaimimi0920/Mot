use crate::{id, strict, Result};
use g2a_origin::{jcs, G2A_WIRE_VERSION};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read},
    net::SocketAddr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub trait Core {
    fn call(&self, op: &str, session: Option<&str>, payload: Value) -> Result<Value>;
    fn confirmed(&self, session: &str, q: &Value) -> Result<()>;
}
pub struct Hub {
    addr: SocketAddr,
    token: String,
}
impl Hub {
    pub fn new(addr: SocketAddr, token: String) -> Result<Self> {
        if !addr.ip().is_loopback()
            || token.is_empty()
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("invalid_pairing");
        }
        Ok(Self { addr, token })
    }
    fn request(&self, method: &str, path: &str) -> ureq::Request {
        // A fresh agent per request: no pooled connection retry or redirects.
        ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(35))
            .build()
            .request(method, &format!("http://{}/g2a/v1/core{}", self.addr, path))
            .set("Authorization", &format!("Bearer {}", self.token))
    }
    fn exchange(&self, op: &str, session: Option<&str>, payload: &Value) -> Result<Value> {
        let req = id()?;
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "clock_error")?
            .as_millis() as u64;
        let mut env = json!({"g2a_version":G2A_WIRE_VERSION,"request_id":req,"timestamp_ms":ms,"operation":op,"payload":payload,"extensions":{}});
        if let Some(s) = session {
            env["session_id"] = json!(s);
        }
        let raw = jcs::canonicalize_utf8(
            &jcs::parse_strict_json(&env.to_string()).map_err(|_| "invalid_request")?,
        )
        .map_err(|_| "invalid_request")?;
        let request = self
            .request("POST", "")
            .set("Content-Type", "application/json");
        // A resident tick can be ahead of the player on the serial control loop.
        // Bound snapshot/proof/close calls separately from human confirmation.
        let request = match op {
            "session.heartbeat" | "context.pull" | "session.close" => {
                request.timeout(Duration::from_secs(3))
            }
            _ => request,
        };
        let response = match request.send_string(&raw) {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            _ => return Err("outcome_unknown"),
        };
        let success = (200..300).contains(&response.status());
        let mut raw = String::new();
        response
            .into_reader()
            .take(262145)
            .read_to_string(&mut raw)
            .map_err(|_| "outcome_unknown")?;
        if raw.len() > 262144 {
            return Err("oversize_reply");
        }
        let v = strict(&raw)?;
        if v["request_id"] != req
            || v["g2a_version"] != G2A_WIRE_VERSION
            || session.is_some_and(|s| v["session_id"] != s)
            || (op == "session.authorize"
                && v["acceptance"] == "accepted"
                && v["session_id"] != v["result"]["session_id"])
            || (!success && v["acceptance"] == "accepted")
        {
            return Err("reply_mismatch");
        }
        Ok(v)
    }
}
impl Core for Hub {
    fn call(&self, op: &str, session: Option<&str>, payload: Value) -> Result<Value> {
        let mut v = self.exchange(op, session, &payload)?;
        // A background observation can consume the pull window immediately
        // before confirm's fresh read. Honor only a bounded read-only retry.
        // Never replay queue.submit (including an ambiguous reply).
        if v["error"]["code"] == "resource_limit" {
            let wait = v["error"]["retry_after_ms"].as_u64();
            // The Hub's default MaxIdleSleepIntervalMs is 10_000. Longer
            // backoffs are returned to the caller instead of blocking control.
            if let Some(ms) = wait.filter(|&ms| op == "context.pull" && ms <= 10_000) {
                std::thread::sleep(Duration::from_millis(ms + 1));
                v = self.exchange(op, session, &payload)?;
            }
        }
        if v["acceptance"] == "accepted" && v["result"].is_object() && v["error"].is_null() {
            return Ok(v["result"].clone());
        }
        Err(match v["error"]["code"].as_str() {
            Some("confirmation_required") => "confirmation_required",
            Some("resource_limit") => "resource_limit",
            Some("permission_denied") => "permission_denied",
            Some("stale_context") => "stale_context",
            Some("revoked") => "revoked",
            _ => "hub_rejected_or_unknown",
        })
    }
    fn confirmed(&self, session: &str, q: &Value) -> Result<()> {
        let expected = json!({"session_id":session,"queue_id":q["queue_id"],"steps":q["steps"]});
        let digest = jcs::digest_sha256(
            "g2a.confirm.v1",
            &jcs::parse_strict_json(&expected.to_string()).map_err(|_| "invalid_queue")?,
        )
        .map_err(|_| "invalid_queue")?;
        let response = self
            .request("GET", "/events")
            .query("session_id", session)
            .query("replay", "1")
            .call()
            .map_err(|_| "confirmation_unavailable")?;
        let mut reader = BufReader::new(response.into_reader().take(524288));
        let mut line = String::new();
        loop {
            line.clear();
            if reader
                .read_line(&mut line)
                .map_err(|_| "confirmation_unavailable")?
                == 0
            {
                return Err("confirmation_unavailable");
            }
            let Some(raw) = line.strip_prefix("data: ") else {
                continue;
            };
            let ev = strict(raw.trim_end())?;
            if ev["session_id"] != session
                || ev["g2a_version"] != G2A_WIRE_VERSION
                || ev["payload"]["queue_id"] != q["queue_id"]
            {
                continue;
            }
            match ev["event"].as_str() {
                Some("queue.declined") => return Err("declined"),
                Some("queue.confirmed") if ev["payload"]["queue_digest"] == digest => return Ok(()),
                Some("queue.confirmed") => return Err("confirmation_digest_mismatch"),
                _ => {}
            }
        }
    }
}
