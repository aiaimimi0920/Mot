use crate::{memory::Memory, mood::Voice, text, Result};
use serde_json::{json, Value};

/// Session-local choice wins. Absence, including a new identity, means ask only.
#[derive(Default)]
pub(crate) struct Presence(Option<Voice>);

impl Presence {
    pub fn status(&self, store: Option<&Memory>, ns: &str) -> Result<Value> {
        Ok(
            json!({"mode":match self.voice(store,ns)?{Voice::Quiet=>"key_only",Voice::Warm=>"timely",Voice::NotAuthorized=>"on_request"}}),
        )
    }
    pub fn for_frame(&self, store: Option<&Memory>, ns: &str, asking: bool) -> Result<Voice> {
        let pace = self.voice(store, ns)?;
        if !asking && pace == Voice::NotAuthorized {
            return Ok(pace);
        }
        if pace == Voice::Quiet
            || store
                .map(|db| db.get(ns, "style"))
                .transpose()?
                .flatten()
                .as_deref()
                == Some("quiet")
        {
            return Ok(Voice::Quiet);
        }
        Ok(Voice::Warm)
    }
    pub fn voice(&self, store: Option<&Memory>, ns: &str) -> Result<Voice> {
        match (self.0, store) {
            (Some(enabled), _) => Ok(enabled),
            (None, Some(db)) => Ok(match db.get(ns, "presence")?.as_deref() {
                Some("timely") => Voice::Warm,
                Some("key_only") => Voice::Quiet,
                _ => Voice::NotAuthorized,
            }),
            _ => Ok(Voice::NotAuthorized),
        }
    }

    pub fn select(&mut self, v: &Value, store: Option<&Memory>, ns: &str) -> Result<Value> {
        let enabled = match text(v, "value")? {
            "timely" => Voice::Warm,
            "key_only" => Voice::Quiet,
            "on_request" => Voice::NotAuthorized,
            _ => return Err("invalid_preference"),
        };
        let persist = match v.get("consent") {
            None => false,
            Some(value) => value.as_bool().ok_or("invalid_consent")?,
        };
        if persist {
            let db = store.ok_or("memory_disabled")?;
            if enabled != Voice::NotAuthorized {
                db.save(ns, "presence", text(v, "value")?, true)?;
            } else {
                db.forget(ns, "presence")?;
            }
        }
        self.0 = Some(enabled);
        Ok(json!({"mode":v["value"], "across_sessions":persist}))
    }
}
