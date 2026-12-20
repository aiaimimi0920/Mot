use crate::{fx::FxHashSet, text, Result};
use g2a_origin::jcs;
use serde_json::{json, Value};
mod decision;
pub(crate) use decision::{
    CalibrationRule, CalibrationState, CompassRule, CompassState, DecisionBoard, ExposureRule,
    ExposureState, PhaseRule, PhaseState, PhaseTiming, Reserve, ReserveRule, Review,
};
#[cfg(test)]
pub(crate) use decision::{DeadlinePhase, ReserveOp};

enum ChoiceRule {
    AllowAll,
    DenyAll,
    Bounds {
        min_len: Option<i64>,
        max_len: Option<i64>,
    },
    SmallEnum(Box<[Box<str>]>),
    LargeEnum(FxHashSet<Box<str>>),
}

impl ChoiceRule {
    // Exact specialization of `validate_args_against_schema` for a single-entry
    // `{key: JsonValue::Str(choice)}` object. Compiled once per authorized Scope
    // so per-frame projection performs zero temporary heap allocations.
    fn compile(schema: &jcs::JsonObject, key: &str) -> Self {
        if schema.is_empty() {
            return Self::AllowAll;
        }
        if let Some(req_arr) = schema.get("required").and_then(jcs::JsonValue::as_array) {
            if req_arr
                .iter()
                .filter_map(jcs::JsonValue::as_str)
                .any(|req_key| req_key != key)
            {
                return Self::DenyAll;
            }
        }
        let Some(props) = schema.get("properties").and_then(jcs::JsonValue::as_object) else {
            return Self::AllowAll;
        };
        let disallow_extra = schema
            .get("additionalProperties")
            .and_then(jcs::JsonValue::as_bool)
            == Some(false);
        if disallow_extra && !props.contains_key(key) {
            return Self::DenyAll;
        }
        let Some(spec) = props.get(key).and_then(jcs::JsonValue::as_object) else {
            return Self::AllowAll;
        };
        let Some(ptype) = spec.get("type").and_then(jcs::JsonValue::as_str) else {
            return Self::AllowAll;
        };
        match ptype {
            "boolean" | "integer" | "number" | "array" | "object" => Self::DenyAll,
            other if other != "string" => Self::AllowAll,
            _ => {
                let min_len = spec.get("minLength").and_then(jcs::JsonValue::as_i64);
                let max_len = spec.get("maxLength").and_then(jcs::JsonValue::as_i64);
                if min_len.zip(max_len).is_some_and(|(mn, mx)| mn > mx)
                    || max_len.is_some_and(|mx| mx < 0)
                {
                    return Self::DenyAll;
                }
                let len_ok = |s: &str| {
                    let n = s.chars().count() as i64;
                    min_len.is_none_or(|mn| n >= mn) && max_len.is_none_or(|mx| n <= mx)
                };
                if let Some(enums) = spec.get("enum").and_then(jcs::JsonValue::as_array) {
                    let mut allowed: Vec<Box<str>> = Vec::new();
                    for raw in enums.iter().filter_map(jcs::JsonValue::as_str) {
                        if len_ok(raw) && !allowed.iter().any(|existing| existing.as_ref() == raw) {
                            allowed.push(raw.into());
                        }
                    }
                    match allowed.len() {
                        0 => Self::DenyAll,
                        1..=8 => Self::SmallEnum(allowed.into_boxed_slice()),
                        _ => Self::LargeEnum(allowed.into_iter().collect()),
                    }
                } else if min_len.is_none() && max_len.is_none() {
                    Self::AllowAll
                } else {
                    Self::Bounds { min_len, max_len }
                }
            }
        }
    }

    fn permits(&self, choice: &str) -> bool {
        match self {
            Self::AllowAll => true,
            Self::DenyAll => false,
            Self::Bounds { min_len, max_len } => {
                let n = choice.chars().count() as i64;
                min_len.is_none_or(|mn| n >= mn) && max_len.is_none_or(|mx| n <= mx)
            }
            Self::SmallEnum(items) => items.iter().any(|item| item.as_ref() == choice),
            Self::LargeEnum(items) => items.contains(choice),
        }
    }
}

pub struct Scope {
    pub session: String,
    pub slot: String,
    pub namespace: String,
    pub chat: bool,
    digest: String,
    grant_digest: String,
    choice_rule: Option<ChoiceRule>,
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
#[inline]
fn valid_choice_str(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.is_ascii() {
        return s.len() <= 64 && !s.bytes().any(|b| b.is_ascii_control());
    }
    let mut count = 0usize;
    for ch in s.chars() {
        count += 1;
        if count > 64 || ch.is_control() {
            return false;
        }
    }
    true
}

#[inline]
fn hash_choice_slot(s: &str) -> usize {
    use std::hash::Hasher;
    let mut h = crate::fx::FxHasher::default();
    h.write(s.as_bytes());
    h.finish() as usize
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
        let choice_rule = if has(&f["permitted_methods"][selector], "player") {
            cap.map(|c| -> Result<ChoiceRule> {
                let parsed = sdk(&c["params_schema"])?;
                let obj = parsed.as_object().ok_or("invalid_schema")?;
                Ok(ChoiceRule::compile(obj, argument(slot)))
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
            choice_rule,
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
        let epoch = n(&c["epoch"])?;
        let rev = n(&c["rev"])?;
        let mut legal = Vec::new();
        if self.slot == "slot-sokoban" {
            let t = &c["state_brief"]["sokoban"];
            let won = t["won"].as_bool().ok_or("public_board_unavailable")?;
            let board = crate::sokoban::Board::parse(t);
            let reason = if let Some(rule) = self.choice_rule.as_ref().filter(|_| ready && !won) {
                let allowed = crate::sokoban::DIRS.map(|d| rule.permits(d));
                let (dir, reason) = match board {
                    Ok(board) => board.search(allowed, self.search_limit),
                    Err(_) => (None, "public_board_unavailable"),
                };
                if let Some(d) = dir {
                    legal.reserve_exact(1);
                    legal.push(d.to_owned());
                }
                Some(reason)
            } else {
                // Without a readable board don't infer a welcome or win
                // from an otherwise incomplete staged/terminal snapshot.
                board.map_err(|_| "public_board_unavailable")?;
                None
            };
            let turn = t["moves"].as_u64().ok_or("public_board_unavailable")?;
            return Ok(Frame {
                epoch,
                rev,
                turn,
                reason,
                status: if won { Status::Won } else { Status::Playing },
                legal,
            });
        }

        let t = &c["state_brief"]["trial"];
        let status = match text(t, "status")? {
            "playing" => Status::Playing,
            "lost" => Status::Lost,
            "won" => Status::Won,
            _ => return Err("unknown_status"),
        };
        let turn = n(&t["turn"])?;
        let mask = t["legal"]
            .as_array()
            .filter(|a| a.len() <= 128)
            .ok_or("invalid_mask")?;
        let active_rule = self
            .choice_rule
            .as_ref()
            .filter(|_| ready && status == Status::Playing);
        if let Some(rule) = active_rule {
            if mask.len() > 16 {
                // `mask.len() <= 128`, so a 256-slot open-addressed stack table
                // stays <= 50% full and deduplicates in O(1) with zero heap allocs.
                let mut seen: [Option<&str>; 256] = [None; 256];
                for choice in mask {
                    let s = choice
                        .as_str()
                        .filter(|s| valid_choice_str(s))
                        .ok_or("invalid_choice")?;
                    if !rule.permits(s) {
                        continue;
                    }
                    let mut slot = hash_choice_slot(s) & 255;
                    let inserted = loop {
                        match seen[slot] {
                            Some(prev) if prev == s => break false,
                            Some(_) => slot = (slot + 1) & 255,
                            None => {
                                seen[slot] = Some(s);
                                break true;
                            }
                        }
                    };
                    if inserted {
                        if legal.is_empty() {
                            legal.reserve(mask.len());
                        }
                        legal.push(s.to_owned());
                    }
                }
            } else {
                for choice in mask {
                    let s = choice
                        .as_str()
                        .filter(|s| valid_choice_str(s))
                        .ok_or("invalid_choice")?;
                    if rule.permits(s) && !legal.iter().any(|v| v == s) {
                        if legal.is_empty() {
                            legal.reserve(mask.len());
                        }
                        legal.push(s.to_owned());
                    }
                }
            }
        } else {
            for choice in mask {
                choice
                    .as_str()
                    .filter(|s| valid_choice_str(s))
                    .ok_or("invalid_choice")?;
            }
        }
        Ok(Frame {
            epoch,
            rev,
            turn,
            reason: None,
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
impl Status {
    #[inline]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Lost => "Lost",
            Self::Won => "Won",
        }
    }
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
        let schema_obj = sdk(&json!({"type":"object","properties":{"direction":{"type":"string"}},"required":["direction"]}))
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        let scope = Scope {
            session: "s".into(),
            slot: "slot-sokoban".into(),
            namespace: "test".into(),
            chat: true,
            digest: "d".into(),
            grant_digest: "scope".into(),
            choice_rule: Some(ChoiceRule::compile(&schema_obj, "direction")),
            search_limit: 32,
        };
        let mut context = json!({"slot_id":"slot-sokoban","capability_table_digest":"d","epoch":1,"rev":2,"active_methods":[{"method_id":"#20","actor":"player","readiness":"ready","targets":[]}],"state_brief":{"sokoban":{"moves":7,"won":false}}});
        let f = scope.project(&context).unwrap();
        assert!(f.legal.is_empty());
        assert_eq!((f.turn, f.reason), (7, Some("public_board_unavailable")));
        context["state_brief"] = json!({});
        assert_eq!(scope.project(&context), Err("public_board_unavailable"));
    }
}
