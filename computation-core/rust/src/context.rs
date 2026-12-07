use crate::{text, Result};
use g2a_origin::{jcs, validate_args_against_schema};
use serde_json::{json, Value};
mod decision;
pub(crate) use decision::DecisionBoard;

pub struct Scope {
    pub session: String,
    pub slot: String,
    pub namespace: String,
    pub chat: bool,
    digest: String,
    grant_digest: String,
    schema: Option<jcs::JsonObject>,
    pub(crate) search_limit: usize,
}
pub fn method(slot: &str) -> Result<&'static str> {
    match slot {
        "slot-sokoban" => Ok("#20"),
        "slot-field-trials" | "trial" => Ok("#40"),
        crate::workshop::SLOT => Ok("#01"), // authorization selector only; zero actors
        _ => Err("unsupported_game"),
    }
}
pub fn argument(slot: &str) -> &'static str {
    if slot == "slot-sokoban" {
        "direction"
    } else {
        "choice"
    }
}
fn sdk(v: &Value) -> Result<jcs::JsonValue> {
    jcs::parse_strict_json(&v.to_string()).map_err(|_| "invalid_wire_json")
}
fn has(v: &Value, s: &str) -> bool {
    v.as_array().is_some_and(|a| a.iter().any(|x| x == s))
}
impl Scope {
    pub fn authorized(slot: &str, r: &Value) -> Result<Self> {
        let selector = method(slot)?;
        let f = &r["frozen_scope"];
        text(f, "core_id")?;
        text(f, "role_kind")?;
        text(f, "billing_mode")?;
        if !f["allow_audio"].is_boolean()
            || !f["allow_visual"].is_boolean()
            || !f["permitted_methods"].as_object().is_some_and(|m| {
                m.values()
                    .all(|v| v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
            })
        {
            return Err("scope_mismatch");
        }
        let grant_digest =
            jcs::digest_sha256("g2a.scope.v1", &sdk(f)?).map_err(|_| "invalid_digest")?;
        if r["scope_digest"] != grant_digest {
            return Err("scope_mismatch");
        }
        let mut caps = r["capability_table"]
            .as_array()
            .ok_or("missing_capabilities")?
            .clone();
        for c in &caps {
            text(c, "method_id")?;
        }
        caps.sort_by(|a, b| a["method_id"].as_str().cmp(&b["method_id"].as_str()));
        if caps
            .windows(2)
            .any(|p| p[0]["method_id"] == p[1]["method_id"])
        {
            return Err("duplicate_capability");
        }
        let digest =
            jcs::digest_sha256("g2a.cap.v1", &sdk(&json!(&caps))?).map_err(|_| "invalid_digest")?;
        if f["slot_id"] != slot
            || f["capability_table_digest"] != digest
            || r["capability_table_digest"] != digest
        {
            return Err("scope_mismatch");
        }
        let cap = caps.iter().find(|c| {
            slot != crate::workshop::SLOT
                && c["method_id"] == selector
                && c["name"]
                    == if slot == "slot-sokoban" {
                        "sokoban_move"
                    } else {
                        "trial_action"
                    }
                && has(&c["permitted_actors"], "player")
                && matches!(c["default_policy"].as_str(), Some("allow" | "confirm"))
        });
        let schema = if has(&f["permitted_methods"][selector], "player") {
            cap.map(|c| {
                sdk(&c["params_schema"])?
                    .as_object()
                    .cloned()
                    .ok_or("invalid_schema")
            })
            .transpose()?
        } else {
            None
        };
        let namespace = jcs::digest_sha256(
            "mot.memory.v1",
            &sdk(&json!([
                text(f, "player_id")?,
                text(f, "game_instance_id")?,
                slot
            ]))?,
        )
        .map_err(|_| "invalid_namespace")?;
        Ok(Self {
            session: text(r, "session_id")?.into(),
            slot: slot.into(),
            namespace,
            chat: f["allow_chat"].as_bool().ok_or("invalid_scope")?,
            digest,
            grant_digest,
            schema,
            search_limit: crate::sokoban::LIMIT,
        })
    }
    pub(crate) fn verify_grant(&self, reply: &Value) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "permission_denied")?
            .as_millis();
        if reply["state"] == "active"
            && reply["ready"] == true
            && reply["scope_digest"] == self.grant_digest
            && reply["lease_deadline_ms"]
                .as_u64()
                .is_some_and(|ms| u128::from(ms) > now)
        {
            Ok(())
        } else {
            Err("permission_denied")
        }
    }
    pub(crate) fn validate_binding(&self, c: &Value) -> Result<()> {
        if c["slot_id"] != self.slot || c["capability_table_digest"] != self.digest {
            return Err("context_mismatch");
        }
        Ok(())
    }
    pub fn project(&self, c: &Value) -> Result<Frame> {
        self.validate_binding(c)?;
        let selector = method(&self.slot)?;
        if self.slot == crate::workshop::SLOT {
            return Err("not_a_turn_game");
        }
        let n = |v: &Value| v.as_u64().ok_or("invalid_counter");
        let grants = c["active_methods"].as_array().ok_or("invalid_grants")?;
        let ready = grants.iter().any(|g| {
            g["method_id"] == selector
                && g["actor"] == "player"
                && g["readiness"] == "ready"
                && g["targets"].as_array().is_some_and(Vec::is_empty)
        });
        let mut legal = Vec::new();
        let (turn, status, mask, reason) = if self.slot == "slot-sokoban" {
            let t = &c["state_brief"]["sokoban"];
            let won = t["won"].as_bool().ok_or("public_board_unavailable")?;
            let board = crate::sokoban::Board::parse(t);
            let (dirs, reason) =
                if let Some(schema) = self.schema.as_ref().filter(|_| ready && !won) {
                    let mut allowed = [false; 4];
                    for (i, d) in crate::sokoban::DIRS.iter().enumerate() {
                        let args = sdk(&json!({"direction":d}))?;
                        allowed[i] =
                            validate_args_against_schema(args.as_object().unwrap(), schema).is_ok();
                    }
                    let (dirs, reason) = match board {
                        Ok(board) => board.search(allowed, self.search_limit),
                        Err(_) => (Vec::new(), "public_board_unavailable"),
                    };
                    (dirs, Some(reason))
                } else {
                    // Without a readable board don't infer a welcome or win
                    // from an otherwise incomplete staged/terminal snapshot.
                    board.map_err(|_| "public_board_unavailable")?;
                    (Vec::new(), None)
                };
            (
                t["moves"].as_u64().ok_or("public_board_unavailable")?,
                if won { Status::Won } else { Status::Playing },
                json!(dirs),
                reason,
            )
        } else {
            let t = &c["state_brief"]["trial"];
            let status = match text(t, "status")? {
                "playing" => Status::Playing,
                "lost" => Status::Lost,
                "won" => Status::Won,
                _ => return Err("unknown_status"),
            };
            (n(&t["turn"])?, status, t["legal"].clone(), None)
        };
        let mask = mask
            .as_array()
            .filter(|a| a.len() <= 128)
            .ok_or("invalid_mask")?;
        for choice in mask {
            let s = choice
                .as_str()
                .filter(|s| {
                    !s.is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control)
                })
                .ok_or("invalid_choice")?;
            if let Some(schema) = self
                .schema
                .as_ref()
                .filter(|_| ready && status == Status::Playing)
            {
                let args = sdk(&json!({(argument(&self.slot)):s}))?;
                if validate_args_against_schema(args.as_object().unwrap(), schema).is_ok()
                    && !legal.iter().any(|v| v == s)
                {
                    legal.push(s.to_owned());
                }
            }
        }
        Ok(Frame {
            epoch: n(&c["epoch"])?,
            rev: n(&c["rev"])?,
            turn,
            reason: reason.filter(|_| legal.len() == mask.len()),
            status,
            legal,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Playing,
    Lost,
    Won,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub reason: Option<&'static str>,
    pub epoch: u64,
    pub rev: u64,
    pub turn: u64,
    pub status: Status,
    pub legal: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_public_board_never_supplies_a_move_or_invents_a_turn() {
        let scope=Scope{session:"s".into(),slot:"slot-sokoban".into(),namespace:"test".into(),chat:true,digest:"d".into(),grant_digest:"scope".into(),schema:Some(sdk(&json!({"type":"object","properties":{"direction":{"type":"string"}},"required":["direction"]})).unwrap().as_object().unwrap().clone()),search_limit:32};
        let mut context = json!({"slot_id":"slot-sokoban","capability_table_digest":"d","epoch":1,"rev":2,"active_methods":[{"method_id":"#20","actor":"player","readiness":"ready","targets":[]}],"state_brief":{"sokoban":{"moves":7,"won":false}}});
        let f = scope.project(&context).unwrap();
        assert!(f.legal.is_empty());
        assert_eq!((f.turn, f.reason), (7, Some("public_board_unavailable")));
        context["state_brief"] = json!({});
        assert_eq!(scope.project(&context), Err("public_board_unavailable"));
    }
}
