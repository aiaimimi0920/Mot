#![forbid(unsafe_code)]
mod advice;
pub mod agent;
pub mod chest;
pub mod chest_wire;
pub mod context;
mod field_hint;
pub mod hub;
mod learning;
pub mod memory;
pub mod mood;
pub mod provider;
mod presence;
mod public_timing;
mod sokoban;
mod workshop;
use g2a_origin::jcs;
use serde_json::Value;

pub type Result<T> = std::result::Result<T, &'static str>;
pub fn strict(raw: &str) -> Result<Value> {
    // serde imposes a nesting limit before the SDK's recursive duplicate-key check.
    let v = serde_json::from_str(raw).map_err(|_| "invalid_json")?;
    jcs::parse_strict_json(raw).map_err(|_| "invalid_json")?;
    Ok(v)
}
pub fn id() -> Result<String> {
    let mut b = [0; 16];
    getrandom::getrandom(&mut b).map_err(|_| "random_unavailable")?;
    Ok(b.iter().map(|n| format!("{n:02x}")).collect())
}
pub(crate) fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or("invalid_field")
}
