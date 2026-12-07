//! Ephemeral input to the local decision, not a Hub grant or a memory record.
use super::{Frame, Scope, Status};
use crate::Result;
use serde_json::{json, Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionBoard {
    pub frame: Frame,
    trial: Option<Value>,
}

impl DecisionBoard {
    pub fn project(scope: &Scope, context: &Value) -> Result<Self> {
        let frame = scope.project(context)?;
        let trial = if matches!(scope.slot.as_str(), "trial" | "slot-field-trials") {
            Some(panel(&frame, &context["state_brief"]["trial"])?)
        } else {
            None
        };
        Ok(Self { frame, trial })
    }

    pub fn trial(&self) -> Option<&Value> {
        self.trial.as_ref()
    }

    /// The public brief reserves a resource before an event. Neither a positive
    /// integer gauge nor an enabled button declares that reservation satisfied.
    /// Until a rule binds the resource, unit and threshold, no offer is sound.
    pub fn unresolved_reservation(&self) -> bool {
        if self.frame.status != Status::Playing || self.frame.legal.is_empty() {
            return false;
        }
        self.trial()
            .and_then(|t| t["objective"].as_str())
            .is_some_and(|text| {
                text.split(['。', '；', '，', ';', ',']).any(|clause| {
                    clause.split_once('拍').is_some_and(|(_, event)| {
                        event.split_once('前').is_some_and(|(_, obligation)| {
                            obligation.starts_with("留出") || obligation.starts_with("预留")
                        })
                    })
                })
            })
    }
}

// Keep the existing rules' JSON field vocabulary, but not the wire object.
// Only world.observe()'s numeric gauges are public strategy inputs. Unknown
// readings stay unknown (never 0); no title, catalog ID, transcript or outcome.
fn panel(frame: &Frame, wire: &Value) -> Result<Value> {
    let mut gauges = Map::new();
    if let Some(state) = wire["state"].as_object() {
        for (k, v) in state.iter().filter(|(k, _)| !k.starts_with('_')) {
            if gauges.len() >= 128 || k.len() > 256 || k.chars().any(char::is_control) {
                return Err("invalid_public_projection");
            }
            gauges.insert(k.clone(), json!(v.as_i64()));
        }
    }
    let objective = wire["objective"].as_str();
    if objective.is_some_and(|s| s.len() > 4096) {
        return Err("invalid_public_projection");
    }
    Ok(json!({
        "state":gauges,"objective":objective,"remaining":wire["remaining"].as_u64(),
        "turn":frame.turn,"status":match frame.status {
            Status::Playing=>"playing",Status::Won=>"won",Status::Lost=>"lost"
        }
    }))
}
