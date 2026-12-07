//! Diagnostic only: this example has no queue, chat, model or execution path.
use g2a_companion_core::{
    hub::{Core, Hub},
    Result,
};
use g2a_origin::jcs;
use serde_json::{json, Value};

fn digest(domain: &str, v: &Value) -> Result<String> {
    jcs::digest_sha256(
        domain,
        &jcs::parse_strict_json(&v.to_string()).map_err(|_| "invalid_payload")?,
    )
    .map_err(|_| "invalid_digest")
}
fn run() -> Result<()> {
    let var = |k| std::env::var(k).map_err(|_| "missing_fixture_configuration");
    let mode = var("CHEST_CASE")?;
    let methods = match mode.as_str() {
        "read_only" => json!({}),
        "unconfirmed" | "player_requested" => json!({"#02":["companion"]}),
        _ => return Err("unknown_case"),
    };
    let hub = Hub::new(
        var("MOT_CORE_ADDR")?.parse().map_err(|_| "invalid_addr")?,
        var("MOT_CORE_TOKEN")?,
    )?;
    let slot = "slot-godot-demo";
    // Hub treats an empty request map as all game capabilities. Explicitly
    // request zero actors for a named method; the frozen result must be {}.
    let request = if mode == "read_only" {
        json!({"#02":[]})
    } else {
        methods.clone()
    };
    let a = hub.call(
        "session.authorize",
        None,
        json!({"slot_id":slot,"requested_scope":{"allow_chat":false,"permitted_methods":request}}),
    )?;
    let sid = a["session_id"].as_str().ok_or("no_session")?;
    let scope = &a["frozen_scope"];
    let proof = || {
        let p = hub.call("session.heartbeat", Some(sid), json!({}))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "clock")?
            .as_millis();
        if p["state"] != "active"
            || p["ready"] != true
            || p["scope_digest"] != a["scope_digest"]
            || !p["lease_deadline_ms"]
                .as_u64()
                .is_some_and(|t| u128::from(t) > now)
        {
            return Err("no_active_proof");
        }
        Ok(())
    };
    let check = (|| {
        if scope["slot_id"] != slot
            || scope["core_id"] != "fixture-core"
            || scope["permitted_methods"] != methods
            || scope["allow_chat"] != false
            || scope["allow_audio"] != false
            || scope["allow_visual"] != false
            || a["scope_digest"] != digest("g2a.scope.v1", scope)?
        {
            return Err("scope_mismatch");
        }
        proof()?;
        let caps = a["capability_table"].as_array().ok_or("no_table")?;
        let mut sorted = caps.clone();
        sorted.sort_by(|x, y| x["method_id"].as_str().cmp(&y["method_id"].as_str()));
        if digest("g2a.cap.v1", &json!(sorted))? != a["capability_table_digest"]
            || a["capability_table_digest"] != scope["capability_table_digest"]
            || !caps.iter().any(|c| {
                c["method_id"] == "#02"
                    && c["name"] == "interact"
                    && c["permitted_actors"] == json!(["companion"])
            })
        {
            return Err("wrong_capability");
        }
        let c = hub.call("context.pull", Some(sid), json!({}))?;
        proof()?;
        if c["slot_id"] != slot
            || c["capability_table_digest"] != scope["capability_table_digest"]
            || c["epoch"].as_u64().is_none()
            || c["rev"].as_u64().is_none()
        {
            return Err("view_mismatch");
        }
        let w = &c["state_brief"]["godot_world"];
        if w["at_chest"] != false || w["chest_opened"] != false {
            return Err("unexpected_board");
        }
        let active = c["active_methods"].as_array().ok_or("no_mask")?;
        let g = active
            .iter()
            .find(|g| g["method_id"] == "#02" && g["actor"] == "companion");
        let target = g.and_then(|g| {
            g["targets"]
                .as_array()?
                .iter()
                .find(|t| t["target_id"] == "chest_R")
        });
        if mode != "read_only"
            && !matches!((g,target),(Some(g),Some(t)) if g["readiness"]=="staged" && t["readiness"]=="staged" && t["prerequisite_hint"]=="requires_proximity")
        {
            return Err("staged_target_not_verified");
        }
        Ok(
            json!({"case":mode,"grant":methods,"epoch":c["epoch"],"rev":c["rev"],"at_chest":false,"chest_opened":false,"active_proof":true,
           "method_readiness":g.map(|g|&g["readiness"]),"target_readiness":target.map(|t|&t["readiness"]),"prerequisite":target.map(|t|&t["prerequisite_hint"]),"queue_submits":0}),
        )
    })();
    hub.call("session.close", Some(sid), json!({}))?;
    println!("{}", check?);
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
