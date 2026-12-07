use crate::{
    hub::{Core, Hub},
    Result,
};
use g2a_origin::jcs;
use serde_json::{json, Value};

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub const SLOT: &str = "slot-godot-demo";
pub const TTL: Duration = Duration::from_secs(30);
pub fn digest(domain: &str, v: &Value) -> Result<String> {
    jcs::digest_sha256(
        domain,
        &jcs::parse_strict_json(&v.to_string()).map_err(|_| "invalid_payload")?,
    )
    .map_err(|_| "invalid_digest")
}
pub struct Session<'a> {
    pub hub: &'a Hub,
    pub sid: &'a str,
    pub scope: String,
    pub caps: String,
}
pub fn scope(a: &Value, chat: bool) -> Result<(String, String)> {
    let f = &a["frozen_scope"];
    let mut caps = a["capability_table"].as_array().ok_or("no_caps")?.clone();
    caps.sort_by(|x, y| x["method_id"].as_str().cmp(&y["method_id"].as_str()));
    for (m, name) in [("#01", "move_to"), ("#02", "interact")] {
        if !caps.iter().any(|c| {
            c["method_id"] == m
                && c["name"] == name
                && c["permitted_actors"] == json!(["companion"])
        }) {
            return Err("capability_mismatch");
        }
    }
    let caps = digest("g2a.cap.v1", &json!(caps))?;
    let scope = digest("g2a.scope.v1", f)?;
    if a["scope_digest"] != scope
        || a["capability_table_digest"] != caps
        || f["capability_table_digest"] != caps
        || f["core_id"] != "fixture-core"
        || f["slot_id"] != SLOT
        || f["permitted_methods"] != methods()
        || f["allow_chat"] != chat
        || f["allow_audio"] != false
        || f["allow_visual"] != false
    {
        return Err("scope_mismatch");
    }
    Ok((scope, caps))
}
pub fn methods() -> Value {
    json!({"#01":["companion"],"#02":["companion"]})
}
impl Session<'_> {
    pub fn proof(&self) -> Result<()> {
        let p = self.call("session.heartbeat", json!({}))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "clock")?
            .as_millis();
        if p["state"] != "active"
            || p["ready"] != true
            || p["scope_digest"] != self.scope
            || !p["lease_deadline_ms"]
                .as_u64()
                .is_some_and(|t| u128::from(t) > now)
        {
            return Err("no_active_proof");
        }
        Ok(())
    }
    pub fn call(&self, op: &str, v: Value) -> Result<Value> {
        self.hub.call(op, Some(self.sid), v)
    }
    pub fn view(&self) -> Result<Value> {
        self.proof()?;
        let v = self.call("context.pull", json!({}))?;
        if v["slot_id"] != SLOT
            || v["capability_table_digest"] != self.caps
            || v["epoch"].as_u64().is_none()
            || v["rev"].as_u64().is_none()
        {
            return Err("view_mismatch");
        }
        self.proof()?;
        Ok(v)
    }
    pub fn fresh(&self, base: &Value, m: &str, start: Instant) -> Result<()> {
        if start.elapsed() >= TTL {
            return Err("expired");
        }
        let v = self.view()?;
        if start.elapsed() >= TTL {
            return Err("expired");
        }
        if v["epoch"] != base["epoch"] || v["rev"] != base["rev"] || !ready(&v, m) {
            return Err("stale_context");
        }
        Ok(())
    }
    pub fn queue(&self, m: &str, base: &Value, qid: &str) -> Value {
        json!({"queue_id":qid,"epoch":base["epoch"],"based_on_rev":base["rev"],"trigger":"player_command","supersedes":false,"intent_summary":if m=="#01"{"Walk companion to chest_R"}else{"Open chest_R as companion"},"steps":[{"step_index":0,"method_id":m,"actor":"companion","args":{"target_id":"chest_R"}}]})
    }
    pub fn result(
        &self,
        m: &str,
        base: &Value,
        qid: &str,
        mut receipt: Value,
    ) -> Result<(Value, Value)> {
        let poll = Instant::now();
        loop {
            if receipt["queue_id"] != qid {
                return Err("wrong_queue");
            }
            if receipt["queue_state"] == "completed" {
                break;
            }
            if receipt["queue_state"] != "running" || poll.elapsed() > Duration::from_secs(5) {
                return Err("outcome_unknown");
            }
            std::thread::sleep(Duration::from_millis(150));
            self.proof()?;
            receipt = self.call("queue.query", json!({"queue_id":qid}))?;
        }
        let steps = receipt["step_receipts"].as_array().ok_or("no_receipt")?;
        let [r] = steps.as_slice() else {
            return Err("wrong_receipt_count");
        };
        let expected = if m == "#01" {
            json!({"arrived":"chest_R"})
        } else {
            json!({"loot":["gold_50"]})
        };
        if r["step_index"] != 0
            || r["actor"] != "companion"
            || r["method_id"] != m
            || r["state"] != "succeeded"
            || r["effect_summary"] != expected
        {
            return Err("wrong_game_receipt");
        }
        let v = self.view()?;
        if v["epoch"] != base["epoch"]
            || v["rev"].as_u64() <= base["rev"].as_u64()
            || (if m == "#01" {
                !ready(&v, "#02")
            } else {
                v["state_brief"]["godot_world"]["chest_opened"] != true
            })
        {
            return Err("no_new_public_result");
        }
        Ok((v, r.clone()))
    }
}
pub fn ready(v: &Value, m: &str) -> bool {
    let w = &v["state_brief"]["godot_world"];
    w["chest_opened"] == false
        && w["at_chest"] == (m == "#02")
        && v["active_methods"].as_array().is_some_and(|gs| {
            gs.iter().any(|g| {
                g["method_id"] == m
                    && g["actor"] == "companion"
                    && g["readiness"] == "ready"
                    && g["targets"].as_array().is_some_and(|ts| {
                        ts.iter()
                            .any(|t| t["target_id"] == "chest_R" && t["readiness"] == "ready")
                    })
            })
        })
}
