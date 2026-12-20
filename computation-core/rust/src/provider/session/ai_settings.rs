use super::{
    warm_up_ai_endpoint_async, AiEndpointConfig, Arc, EndpointNegotiation, ProviderConfig,
    ProviderService, ProviderStore, Value,
};

const KEY: &str = "ai_endpoint_config";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AiSettings {
    Persistent,
    /// Neither consult nor modify the saved endpoint, credentials or protocol
    /// cache. Game memories and tenant usage still use the real profile.
    Session,
}

impl AiSettings {
    pub(super) fn initialize(
        self,
        config: &mut ProviderConfig,
        store: &Arc<ProviderStore>,
    ) -> Result<(Option<AiEndpointConfig>, Arc<EndpointNegotiation>), String> {
        if self == Self::Session {
            return Ok((
                config.ai.take(),
                Arc::new(EndpointNegotiation::session_only()),
            ));
        }
        let negotiation = Arc::new(EndpointNegotiation::load(store.clone()));
        let initial = if let Some(ai) = &config.ai {
            store.try_save_setting(KEY, &ai.to_persisted_json().to_string())?;
            Some(ai.clone())
        } else if let Some(raw) = store.load_setting(KEY) {
            let ai = serde_json::from_str(&raw)
                .ok()
                .and_then(|v| AiEndpointConfig::from_persisted_json(&v))
                .ok_or("invalid_saved_ai_config")?;
            if !negotiation.has_working_proto(&ai) {
                warm_up_ai_endpoint_async(negotiation.clone(), ai.clone());
            }
            Some(ai)
        } else {
            None
        };
        Ok((initial, negotiation))
    }
}

impl ProviderService {
    pub(super) fn replace_ai(&self, next: Option<AiEndpointConfig>) -> Result<(), String> {
        let mut current = self
            .runtime_ai
            .write()
            .map_err(|_| "ai_settings_lock_poisoned")?;
        if self.ai_settings == AiSettings::Persistent {
            match &next {
                Some(ai) => self
                    .store
                    .try_save_setting(KEY, &ai.to_persisted_json().to_string())?,
                None => self.store.try_delete_setting(KEY)?,
            }
        }
        *current = next;
        Ok(())
    }

    // Resolve before verification, background warmup or planner changes. The
    // UI's blank-key sentinel never authorizes reuse at another destination.
    pub(super) fn resolve_ai_key(&self, req: &Value) -> Result<String, String> {
        let Some(url) = req["base_url"].as_str().map(str::trim) else {
            return Ok(String::new());
        };
        if req["clear"].as_bool() == Some(true) || url.is_empty() {
            return Ok(String::new());
        }
        match req.get("api_key") {
            None => (),
            Some(Value::String(k)) if k == "__KEEP__" => (),
            Some(Value::String(k)) if k.is_empty() && req["keep_existing_key"] == true => (),
            Some(Value::String(k)) => return Ok(k.trim().into()),
            _ => return Err("invalid_ai_key".into()),
        }
        let current = self
            .runtime_ai
            .read()
            .map_err(|_| "ai_settings_lock_poisoned")?;
        let Some(prev) = current.as_ref() else {
            return Ok(String::new());
        };
        if !prev.api_key.is_empty()
            && prev.base_url.trim_end_matches('/') != url.trim_end_matches('/')
        {
            return Err("ai_endpoint_changed_requires_explicit_key".into());
        }
        Ok(prev.api_key.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::MemorySearchConfig;
    use serde_json::json;

    fn config() -> ProviderConfig {
        ProviderConfig {
            provider_id: "fixture".into(),
            provider_name: "Fixture".into(),
            listen_addr: "127.0.0.1:0".into(),
            api_key: String::new(),
            relay_token: String::new(),
            planner_mode: "llm".into(),
            db_path: ":memory:".into(),
            ai: AiEndpointConfig::from_persisted_json(&json!({
                "base_url":"http://127.0.0.1:1/v1", "api_key":"test-only"
            })),
            pricing: Default::default(),
            heartbeat_interval_sec: 5,
            idle_evict_ms: 0,
        }
    }

    #[test]
    fn private_session_never_reads_replaces_or_deletes_saved_ai() {
        let service = ProviderService::new_with_settings(
            config(),
            MemorySearchConfig::default(),
            AiSettings::Session,
        )
        .unwrap();
        assert!(service.config.ai.is_none());
        assert!(service.store.load_setting(KEY).is_none());
        service
            .store
            .try_save_setting(KEY, "unrelated-saved-value")
            .unwrap();
        let mut blank = config();
        blank.ai = None;
        assert!(AiSettings::Session
            .initialize(&mut blank, &service.store)
            .unwrap()
            .0
            .is_none());
        service.replace_ai(config().ai).unwrap();
        service.update_ai_config(json!({"clear":true})).unwrap();
        assert!(service.current_ai_config().is_none());
        assert_eq!(
            service.store.load_setting(KEY).as_deref(),
            Some("unrelated-saved-value")
        );
    }

    #[test]
    fn key_reuse_is_bound_to_current_url_before_probe_and_mutation() {
        let svc = ProviderService::new(config()).unwrap();
        assert!(svc.store.load_setting(KEY).is_some());
        let other = "http://127.0.0.1:2/v1";
        for req in [
            json!({"base_url":other, "planner_mode":"auto", "verify":true}),
            json!({"base_url":other, "api_key":"__KEEP__"}),
            json!({"base_url":other, "api_key":"", "keep_existing_key":true}),
        ] {
            assert_eq!(
                svc.update_ai_config(req).unwrap_err(),
                "ai_endpoint_changed_requires_explicit_key"
            );
        }
        assert_eq!(svc.current_planner_mode(), "llm");
        assert_eq!(
            svc.resolve_ai_key(&json!({"base_url":"http://127.0.0.1:1/v1/"}))
                .unwrap(),
            "test-only"
        );
        assert_eq!(
            svc.resolve_ai_key(&json!({"base_url":other, "api_key":"new"}))
                .unwrap(),
            "new"
        );
        svc.update_ai_config(json!({"clear":true})).unwrap();
        assert!(svc.store.load_setting(KEY).is_none());
    }
}
