use super::*;

#[derive(Clone, Debug)]
pub struct CapabilityEntry {
    pub method_id: String,
    pub name: String,
    pub description: String,
    pub permitted_actors: Vec<String>,
    pub params_schema: JsonObject,
    pub sustained: bool,
    pub risk_flags: Vec<String>,
    pub default_policy: String,
}

impl CapabilityEntry {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert(
            "method_id".to_owned(),
            JsonValue::from(self.method_id.as_str()),
        );
        o.insert("name".to_owned(), JsonValue::from(self.name.as_str()));
        o.insert(
            "description".to_owned(),
            JsonValue::from(self.description.as_str()),
        );
        o.insert(
            "permitted_actors".to_owned(),
            JsonValue::Array(
                self.permitted_actors
                    .iter()
                    .map(|a| JsonValue::from(a.as_str()))
                    .collect(),
            ),
        );
        o.insert(
            "params_schema".to_owned(),
            JsonValue::Object(self.params_schema.clone()),
        );
        o.insert("sustained".to_owned(), JsonValue::from(self.sustained));
        o.insert(
            "risk_flags".to_owned(),
            JsonValue::Array(
                self.risk_flags
                    .iter()
                    .map(|r| JsonValue::from(r.as_str()))
                    .collect(),
            ),
        );
        o.insert(
            "default_policy".to_owned(),
            JsonValue::from(self.default_policy.as_str()),
        );
        JsonValue::Object(o)
    }
}

#[derive(Clone, Debug)]
pub struct TargetCandidate {
    pub target_id: String,
    pub label: String,
    pub readiness: String,
    pub prerequisite_hint: Option<String>,
    pub actor_anchor: Option<String>,
    pub player_anchor: Option<String>,
    pub alert_tag: Option<String>,
}

impl TargetCandidate {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert(
            "target_id".to_owned(),
            JsonValue::from(self.target_id.as_str()),
        );
        o.insert("label".to_owned(), JsonValue::from(self.label.as_str()));
        o.insert(
            "readiness".to_owned(),
            JsonValue::from(self.readiness.as_str()),
        );
        if let Some(ref v) = self.prerequisite_hint {
            o.insert("prerequisite_hint".to_owned(), JsonValue::from(v.as_str()));
        }
        if let Some(ref v) = self.actor_anchor {
            o.insert("actor_anchor".to_owned(), JsonValue::from(v.as_str()));
        }
        if let Some(ref v) = self.player_anchor {
            o.insert("player_anchor".to_owned(), JsonValue::from(v.as_str()));
        }
        if let Some(ref v) = self.alert_tag {
            o.insert("alert_tag".to_owned(), JsonValue::from(v.as_str()));
        }
        JsonValue::Object(o)
    }
}

#[derive(Clone, Debug)]
pub struct ActiveMethodGrant {
    pub method_id: String,
    pub actor: String,
    pub readiness: String,
    pub targets: Vec<TargetCandidate>,
}

impl ActiveMethodGrant {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert(
            "method_id".to_owned(),
            JsonValue::from(self.method_id.as_str()),
        );
        o.insert("actor".to_owned(), JsonValue::from(self.actor.as_str()));
        o.insert(
            "readiness".to_owned(),
            JsonValue::from(self.readiness.as_str()),
        );
        o.insert(
            "targets".to_owned(),
            JsonValue::Array(self.targets.iter().map(TargetCandidate::to_json).collect()),
        );
        JsonValue::Object(o)
    }
}

#[derive(Clone, Debug)]
pub struct OriginExecuteRequest {
    pub slot_id: String,
    pub epoch: i64,
    pub kind: String,
    pub execution_id: String,
    pub method_id: Option<String>,
    pub actor: Option<String>,
    pub args: JsonObject,
}

impl OriginExecuteRequest {
    pub fn from_json(obj: &JsonObject) -> Result<Self, String> {
        let slot_id = obj
            .get("slot_id")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "Missing slot_id".to_owned())?
            .to_owned();
        let epoch = obj
            .get("epoch")
            .and_then(JsonValue::as_i64)
            .filter(|value| *value > 0)
            .ok_or_else(|| "epoch must be a positive integer".to_owned())?;
        let kind = obj
            .get("kind")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "Missing kind".to_owned())?
            .to_owned();
        let execution_id = obj
            .get("execution_id")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "Missing execution_id".to_owned())?
            .to_owned();
        let optional_string = |key: &str| -> Result<Option<String>, String> {
            match obj.get(key) {
                None | Some(JsonValue::Null) => Ok(None),
                Some(JsonValue::Str(value)) => Ok(Some(value.clone())),
                Some(_) => Err(format!("{key} must be a string or null")),
            }
        };
        let method_id = optional_string("method_id")?;
        let actor = optional_string("actor")?;
        let args = obj
            .get("args")
            .and_then(JsonValue::as_object)
            .cloned()
            .ok_or_else(|| "args must be an object".to_owned())?;
        let request = Self {
            slot_id,
            epoch,
            kind,
            execution_id,
            method_id,
            actor,
            args,
        };
        request.validate_shape()?;
        Ok(request)
    }
}

#[derive(Clone, Debug)]
pub struct OriginExecuteReply {
    pub execution_id: String,
    pub state: String,
    pub effect_summary: Option<JsonObject>,
    pub failure_reason: Option<String>,
}

impl OriginExecuteReply {
    pub fn to_json(&self) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert(
            "execution_id".to_owned(),
            JsonValue::from(self.execution_id.as_str()),
        );
        o.insert("state".to_owned(), JsonValue::from(self.state.as_str()));
        if let Some(ref sum) = self.effect_summary {
            o.insert("effect_summary".to_owned(), JsonValue::Object(sum.clone()));
        }
        if let Some(ref reason) = self.failure_reason {
            o.insert(
                "failure_reason".to_owned(),
                JsonValue::from(reason.as_str()),
            );
        }
        JsonValue::Object(o)
    }
}

pub enum EffectOutcome {
    ImmediateSucceeded(JsonObject),
    ImmediateFailed(String),
    StartedExecuting(Box<dyn FnOnce() + Send + 'static>),
}

#[derive(Clone, Debug, Default)]
pub struct SlotPublishOptions {
    pub origin_execute_url: String,
    pub disabled: bool,
    pub max_sessions: i64,
    pub shared_cooldown_ms: i64,
    pub allowlisted_cores: Vec<String>,
    pub allowlist_criteria_url: String,
}
