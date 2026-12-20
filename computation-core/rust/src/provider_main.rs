#![forbid(unsafe_code)]

use g2a_companion_core::provider::http::serve;
use g2a_companion_core::provider::llm::AiEndpointConfig;
use g2a_companion_core::provider::session::{AiSettings, ProviderService};
use g2a_companion_core::provider::{MemorySearchConfig, PricingConfig, ProviderConfig};
use std::env;
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("mot-providerd: {e}");
        std::process::exit(1);
    }
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

fn run() -> Result<(), String> {
    let mut listen_addr = env_or("MOT_PROVIDER_LISTEN", "127.0.0.1:19400");
    let mut provider_id = env_or("MOT_PROVIDER_ID", "mot-rust-provider");
    let mut provider_name = env_or("MOT_PROVIDER_NAME", "Mot Rust Companion Provider");
    let mut api_key = env_or("MOT_PROVIDER_API_KEY", "");
    let mut relay_token = env_or("MOT_PROVIDER_RELAY_TOKEN", "");
    let mut planner_mode = env_or("MOT_PROVIDER_PLANNER", "llm");
    let mut ai_url = env_or(
        "MOT_AI_BASE_URL",
        &env_or("G2A_LLM_URL", &env_or("OPENAI_BASE_URL", "")),
    );
    let mut ai_key = env_or(
        "MOT_AI_API_KEY",
        &env_or("G2A_LLM_API_KEY", &env_or("OPENAI_API_KEY", "")),
    );
    let mut ai_model = env_or("MOT_AI_MODEL", &env_or("G2A_LLM_MODEL", "gpt-6.2-sol"));
    let mut ai_timeout_ms: u64 = env_or("MOT_AI_TIMEOUT_MS", "90000")
        .parse()
        .unwrap_or(90_000);
    let mut ai_profile = env_or("MOT_AI_PROFILE", "standard");
    let mut ai_style = env_or("MOT_AI_STYLE", "auto");
    let mut ai_settings = AiSettings::Persistent;
    let mut desktop_owner = None;
    let mut db_path = env_or("MOT_PROVIDER_DB", "provider-companion.sqlite");
    let mut base_credits: i64 = env_or("MOT_PRICE_PER_CALL", "2").parse().unwrap_or(2);
    let mut token_credits: i64 = env_or("MOT_PRICE_PER_1K_TOKENS", "5").parse().unwrap_or(5);
    let mut heartbeat_sec: u64 = env_or("MOT_HEARTBEAT_SEC", "5").parse().unwrap_or(5);
    let mut idle_evict_ms: u64 = env_or("MOT_IDLE_EVICT_MS", "15000")
        .parse()
        .unwrap_or(15_000);

    let args: Vec<String> = env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if flag == "--help" || flag == "-h" {
            print_usage();
            return Ok(());
        }
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("missing value for {flag}"))?;
        match flag {
            "--listen" => listen_addr = val.clone(),
            "--provider-id" => provider_id = val.clone(),
            "--provider-name" => provider_name = val.clone(),
            "--api-key" => api_key = val.clone(),
            "--relay-token" => relay_token = val.clone(),
            "--planner" => planner_mode = val.clone(),
            "--ai-url" => ai_url = val.clone(),
            "--ai-key" => ai_key = val.clone(),
            "--ai-model" => ai_model = val.clone(),
            "--ai-timeout-ms" => {
                ai_timeout_ms = val.parse().map_err(|_| "invalid --ai-timeout-ms")?
            }
            "--ai-profile" => ai_profile = val.clone(),
            "--ai-style" => ai_style = val.clone(),
            "--ai-settings" => {
                ai_settings = match val.as_str() {
                    "session" => AiSettings::Session,
                    "persistent" => AiSettings::Persistent,
                    _ => return Err("invalid --ai-settings".into()),
                }
            }
            "--db" => db_path = val.clone(),
            "--desktop-billing-user" => desktop_owner = Some(val.clone()),
            "--price-per-call" => {
                base_credits = val.parse().map_err(|_| "invalid --price-per-call")?
            }
            "--price-per-1k-tokens" => {
                token_credits = val.parse().map_err(|_| "invalid --price-per-1k-tokens")?
            }
            "--heartbeat-sec" => {
                heartbeat_sec = val.parse().map_err(|_| "invalid --heartbeat-sec")?
            }
            "--idle-evict-ms" => {
                idle_evict_ms = val.parse().map_err(|_| "invalid --idle-evict-ms")?
            }
            _ => return Err(format!("unknown argument: {flag}")),
        }
        i += 2;
    }

    if !matches!(planner_mode.as_str(), "auto" | "llm") {
        return Err(
            "planner must be auto or llm (rule-based game logic is prohibited in provider agent)"
                .to_string(),
        );
    }
    if relay_token.is_empty() && !api_key.is_empty() {
        relay_token = api_key.clone();
    }

    let ai = if ai_url.trim().is_empty() {
        None
    } else {
        Some(AiEndpointConfig {
            base_url: ai_url.trim().to_string(),
            api_key: ai_key,
            model: ai_model,
            timeout_ms: ai_timeout_ms,
            request_profile: ai_profile,
            api_style: ai_style,
        })
    };

    let cfg = ProviderConfig {
        provider_id,
        provider_name,
        listen_addr: listen_addr.clone(),
        api_key,
        relay_token,
        planner_mode,
        ai,
        db_path,
        pricing: PricingConfig {
            base_credits_per_call: base_credits,
            credits_per_1k_tokens: token_credits,
        },
        heartbeat_interval_sec: heartbeat_sec,
        idle_evict_ms,
    };

    let listener =
        TcpListener::bind(&listen_addr).map_err(|e| format!("bind {listen_addr} failed: {e}"))?;
    let bound = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?;
    let memory = MemorySearchConfig::cohere(
        &env_or("MOT_MEMORY_API_ORIGIN", ""),
        env_or("MOT_MEMORY_API_KEY", ""),
        &env_or("MOT_MEMORY_EMBED_MODEL", ""),
        &env_or("MOT_MEMORY_RERANK_MODEL", ""),
    )?
    .with_local_embedding(
        &env_or("MOT_MEMORY_LOCAL_ADDRESS", ""),
        &env_or("MOT_MEMORY_LOCAL_MODEL", ""),
    )?;
    let service = ProviderService::start(cfg, memory, ai_settings, desktop_owner)?;
    service.preload_local_memory_model();
    println!("MOT_PROVIDER_READY {bound}");
    let stop_flag = Arc::new(AtomicBool::new(false));
    serve(listener, service, stop_flag)
}

fn print_usage() {
    println!(
        "mot-providerd — Mot Rust Service-Provider Companion Agent (G2A V0.0.1)\n\
         Options:\n\
         \x20 --listen <HOST:PORT>           Listen address (default 127.0.0.1:19400, supports 0.0.0.0:19400)\n\
         \x20 --provider-id <ID>             Provider identifier (default mot-rust-provider)\n\
         \x20 --provider-name <NAME>         Human-readable provider name\n\
         \x20 --api-key <TOKEN>              Bearer token authenticating Hub/Platform clients\n\
         \x20 --relay-token <TOKEN>          Bearer token authenticating outbound relay tunnels\n\
         \x20 --planner <auto|llm|rules>     Planning mode (default auto)\n\
         \x20 --ai-url <URL>                 External OpenAI-compatible base URL (HTTP or HTTPS)\n\
         \x20 --ai-key <KEY>                 API key for external AI inference service\n\
         \x20 --ai-settings <MODE>           persistent (default) or session (no AI settings on disk)\n\
         \x20 --ai-model <MODEL>             External AI model ID (default gpt-4o-mini)\n\
         \x20 --ai-timeout-ms <MS>           External AI timeout in ms (default 45000)\n\
         \x20 Memory retrieval: configure MOT_MEMORY_API_ORIGIN, MOT_MEMORY_API_KEY,\n\
         \x20 MOT_MEMORY_EMBED_MODEL and/or MOT_MEMORY_RERANK_MODEL (disabled by default).\n\
         \x20 Local embedding alternative: MOT_MEMORY_LOCAL_ADDRESS (IPv4 loopback:port)\n\
         \x20 and MOT_MEMORY_LOCAL_MODEL (Ollama model, disabled by default).\n\
         \x20 --db <PATH>                    SQLite multi-tenant memory store path\n\
         \x20 --price-per-call <CREDITS>     Advertised base credits per call (default 2)\n\
         \x20 --price-per-1k-tokens <CRED>   Advertised credits per 1K AI tokens (default 5)\n\
         \x20 --idle-evict-ms <MS>           Idle context RAM eviction threshold in ms (default 15000, 0 disables)"
    );
}
