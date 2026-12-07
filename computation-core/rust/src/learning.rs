use crate::{
    context::{Frame, Status},
    id,
    memory::Memory,
    text, Result,
};
use serde_json::{json, Value};

/// One local review card per observed terminal transition. No serialization
/// to disk, no transcript, and no model-supplied key or value.
#[derive(Default)]
pub(crate) struct Learning {
    card: Option<(String, u64, Status)>,
    scene: Option<String>,
}
/// Only the public catalog coordinate, never titles, free text or game state.
pub(crate) fn scene_id(trial: &Value) -> Option<&str> {
    let s = trial["id"].as_str()?;
    valid_scene(s).then_some(s)
}
pub(crate) fn valid_scene(s: &str) -> bool {
    s.len() == 5
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 2 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}
impl Learning {
    pub fn update(
        &mut self,
        previous: Option<(u64, Status)>,
        current: &Frame,
        scene: Option<&str>,
    ) -> Result<()> {
        let same_scene = self.scene.as_deref() == scene;
        if previous == Some((current.epoch, current.status)) && same_scene {
            return Ok(());
        }
        self.card = None;
        self.scene = scene.map(str::to_owned);
        if same_scene
            && previous == Some((current.epoch, Status::Playing))
            && matches!(current.status, Status::Won | Status::Lost)
        {
            self.card = Some((id()?, current.epoch, current.status));
        }
        Ok(())
    }
    pub fn clear(&mut self) {
        self.card = None;
    }
    pub fn view(&self, current: &Frame, scene: Option<&str>) -> Value {
        self.card
            .as_ref()
            .filter(|(_, e, s)| (*e, *s) == (current.epoch, current.status) && self.scene.as_deref() == scene)
            .map_or(
                Value::Null,
                |(ticket, _, s)| json!({"ticket":ticket,"key":"milestone","value":fact(*s),"public_trial":scene}),
            )
    }
    pub fn decide(
        &mut self,
        v: &Value,
        current: &Frame,
        scene: Option<&str>,
        db: &Memory,
        ns: &str,
    ) -> Result<Value> {
        let ticket = text(v, "ticket")?;
        let approved = v["approved"]
            .as_bool()
            .ok_or("explicit_decision_required")?;
        let card = self.view(current, scene);
        if card["ticket"] != ticket {
            return Err("invalid_review");
        }
        if approved {
            let value = text(&card, "value")?;
            if let Some(scene) = scene {
                db.save_review(ns, scene, current.epoch, value)?;
            } else {
                db.save(ns, "milestone", value, true)?;
            }
        }
        self.clear();
        Ok(json!({"saved":approved}))
    }
}
fn fact(status: Status) -> &'static str {
    match status {
        Status::Won => "shared_win",
        Status::Lost => "shared_retry",
        _ => unreachable!(),
    }
}
