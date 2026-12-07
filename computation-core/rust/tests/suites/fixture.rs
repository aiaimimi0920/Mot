use g2a_companion_core::{hub::Core, id, Result};
use g2a_origin::jcs::{digest_sha256, parse_strict_json};
use serde_json::{json, Value};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

pub fn db_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("test-{}.db", id().unwrap()))
}
pub fn seal(auth: &mut Value) {
    auth["scope_digest"] = json!(digest_sha256(
        "g2a.scope.v1",
        &parse_strict_json(&auth["frozen_scope"].to_string()).unwrap()
    )
    .unwrap());
}
pub fn active(auth: &Value) -> Value {
    json!({"state":"active","ready":true,"scope_digest":auth["scope_digest"],"lease_deadline_ms":4102444800000u64})
}
pub fn wire() -> (Value, Value) {
    let caps = json!([{"method_id":"#40","name":"trial_action","description":"public choice","sustained":false,"default_policy":"confirm","risk_flags":[],"permitted_actors":["player"],"params_schema":{"type":"object","properties":{"choice":{"type":"string","maxLength":64}},"required":["choice"],"additionalProperties":false}}]);
    let digest =
        digest_sha256("g2a.cap.v1", &parse_strict_json(&caps.to_string()).unwrap()).unwrap();
    let mut auth = json!({"session_id":"s1","capability_table":caps,"capability_table_digest":digest,"frozen_scope":{"core_id":"test-core","role_kind":"companion","billing_mode":"free","allow_audio":false,"allow_visual":false,"player_id":"private-player","game_instance_id":"private-game","slot_id":"trial","allow_chat":true,"permitted_methods":{"#40":["player"]},"capability_table_digest":digest}});
    seal(&mut auth);
    (
        auth,
        json!({"slot_id":"trial","epoch":1,"rev":1,"capability_table_digest":digest,"player_command":"PRIVATE-RAW-CHAT","active_methods":[{"method_id":"#40","actor":"player","readiness":"ready","targets":[]}],"state_brief":{"trial":{"state":{"_answer":"PRIVATE-ANSWER"},"token":"PRIVATE-CREDENTIAL","turn":0,"status":"playing","legal":["观察","等待"]}}}),
    )
}
pub struct Data {
    pub auth: Value,
    pub view: Value,
    pub calls: Vec<(String, Value)>,
    pub mode: &'static str,
    pub proof: Option<Value>,
}
#[derive(Clone)]
pub struct Mock(pub Rc<RefCell<Data>>);
impl Default for Mock {
    fn default() -> Self {
        let (auth, view) = wire();
        Self(Rc::new(RefCell::new(Data {
            auth,
            view,
            calls: vec![],
            mode: "success",
            proof: None,
        })))
    }
}
impl Core for Mock {
    fn call(&self, op: &str, _: Option<&str>, v: Value) -> Result<Value> {
        let mut d = self.0.borrow_mut();
        d.calls.push((op.into(), v.clone()));
        match op {
            "session.authorize" => Ok(d.auth.clone()),
            "context.pull" => Ok(d.view.clone()),
            "chat.send" => Ok(json!({"delivered":true})),
            "session.close" => Ok(json!({})),
            "session.heartbeat" => match d.mode {
                "revoked" => Err("revoked"),
                "offline" => Err("outcome_unknown"),
                _ => Ok(d.proof.clone().unwrap_or_else(|| active(&d.auth))),
            },
            "queue.submit" if d.mode == "unknown" => Err("outcome_unknown"),
            "queue.submit" if d.mode == "prompt" => Err("confirmation_required"),
            "queue.submit" | "queue.query" => Ok(
                json!({"queue_id":v["queue_id"],"queue_state":"completed","step_receipts":[{"step_index":0,"method_id":"#40","actor":"player","state":if d.mode=="bad"{"unknown"}else{"succeeded"}}]}),
            ),
            _ => panic!("unexpected operation {op}"),
        }
    }
    fn confirmed(&self, _: &str, q: &Value) -> Result<()> {
        let mut d = self.0.borrow_mut();
        d.calls
            .push(("matching_hub_confirmation".into(), q.clone()));
        d.mode = "success";
        Ok(())
    }
}
