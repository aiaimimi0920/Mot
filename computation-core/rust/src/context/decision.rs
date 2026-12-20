//! Ephemeral input to the local decision, not a Hub grant or a memory record.
use super::{Frame, Scope, Status};
use crate::{
    short_str::{KeyStr, ShortStr},
    Result,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;
mod calibration_rule;
mod compass_rule;
mod effects;
mod exposure_rule;
mod phase_rule;
mod reserve;
pub(crate) use calibration_rule::{CalibrationRule, CalibrationState};
pub(crate) use compass_rule::{CompassRule, CompassState};
use effects::Preview;
pub(crate) use effects::Review;
pub(crate) use exposure_rule::{ExposureRule, ExposureState};
pub(crate) use phase_rule::{PhaseRule, PhaseState, PhaseTiming};
#[cfg(test)]
pub(crate) use reserve::{DeadlinePhase, ReserveOp};
pub(crate) use reserve::{Reserve, ReserveRule};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionBoard {
    pub frame: Frame,
    trial: Option<Arc<Value>>,
    pub preview: Preview,
    pub reserve: Reserve,
    pub phase: PhaseState,
    pub calibration: CalibrationState,
    pub exposure: ExposureState,
    pub compass: CompassState,
    pub player_step: Option<PlayerStep>,
}

/// A local button shown by the hall, not an execution receipt. A null
/// choice is an explicit baseline (restart or non-button transition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlayerStep {
    pub scene: ShortStr,
    pub choice: Option<KeyStr>,
}

impl PlayerStep {
    fn project(frame: &Frame, wire: &Value) -> Option<Self> {
        let step = wire.get("player_step")?.as_object()?;
        if step.len() != 2 || step.get("turn")?.as_u64()? != frame.turn {
            return None;
        }
        let choice = match step.get("choice")? {
            Value::Null => None,
            Value::String(name)
                if frame.turn > 0
                    && !name.is_empty()
                    && name.chars().count() <= 64
                    && !name.chars().any(char::is_control) =>
            {
                Some(KeyStr::from_str(name))
            }
            _ => return None,
        };
        Some(Self {
            scene: ShortStr::try_new(crate::learning::scene_id(wire)?)?,
            choice,
        })
    }
}

impl DecisionBoard {
    pub fn project(scope: &Scope, context: &Value) -> Result<Self> {
        let frame = scope.project(context)?;
        let (trial, preview, reserve, phase, calibration, exposure, compass, player_step) =
            if matches!(scope.slot.as_str(), "trial" | "slot-field-trials") {
                let wire = &context["state_brief"]["trial"];
                let trial = panel(&frame, wire)?;
                let preview = Preview::project(&frame, &trial, wire);
                let reserve = Reserve::project(&frame, &trial, wire);
                let phase = PhaseState::project(&frame, &trial, wire);
                let calibration = CalibrationState::project(&frame, &trial, wire);
                let exposure = ExposureState::project(&frame, &trial, wire);
                let compass = CompassState::project(&frame, &trial, wire);
                let player_step = PlayerStep::project(&frame, wire);
                (
                    Some(Arc::new(trial)),
                    preview,
                    reserve,
                    phase,
                    calibration,
                    exposure,
                    compass,
                    player_step,
                )
            } else {
                (
                    None,
                    Preview::Absent,
                    Reserve::Absent,
                    PhaseState::Absent,
                    CalibrationState::Absent,
                    ExposureState::Absent,
                    CompassState::Absent,
                    None,
                )
            };
        Ok(Self {
            frame,
            trial,
            preview,
            reserve,
            phase,
            calibration,
            exposure,
            compass,
            player_step,
        })
    }

    pub fn trial(&self) -> Option<&Value> {
        self.trial.as_deref()
    }

    pub(crate) fn trial_arc(&self) -> Option<&Arc<Value>> {
        self.trial.as_ref()
    }

    pub fn has_preview(&self) -> bool {
        !matches!(self.preview, Preview::Absent)
    }

    /// The public brief reserves a resource before an event. Neither a positive
    /// integer gauge nor an enabled button declares that reservation satisfied.
    /// Until a rule binds the resource, unit and threshold, no offer is sound.
    pub fn unresolved_reservation(&self) -> bool {
        if self.frame.status != Status::Playing
            || self.frame.legal.is_empty()
            || !self.reserve.is_absent()
        {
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
