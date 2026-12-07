use crate::Result;
use serde_json::{json, Value};

pub(crate) const SLOT: &str = "slot-web-hybrid";

/// Local response to an authorized pull. Never forward raw module data, IDs,
/// player commands or grants. The workshop has revisions but no public turn.
pub(crate) fn observe(c: &Value) -> Result<Value> {
    if !c["active_methods"].as_array().is_some_and(Vec::is_empty) {
        return Err("read_only_scope_mismatch");
    }
    let epoch = c["epoch"].as_u64().ok_or("invalid_counter")?;
    let rev = c["rev"].as_u64().ok_or("invalid_counter")?;
    let brief = &c["state_brief"];
    let err = "public_workshop_unavailable";
    let spatial = &brief["spatial"];
    let props = spatial["visible_props"].as_array().ok_or(err)?;
    // Only the two public chests from this pinned demo; no invented visibility.
    let mut seen = [false; 2];
    let mut opened = 0;
    for p in props {
        let index = match p["id"].as_str() {
            Some("chest_left") => 0,
            Some("chest_right") => 1,
            _ => return Err(err),
        };
        if seen[index] {
            return Err(err);
        }
        seen[index] = true;
        opened += usize::from(p["opened"].as_bool().ok_or(err)?);
    }
    let w = &brief["workshop"];
    let timber = w["timber"].as_u64().ok_or(err)?;
    let gold = w["gold"].as_u64().ok_or(err)?;
    let (line, note) = match w["line_A_status"].as_str() {
        Some("running") => (
            "running",
            format!(
                "锯木线正在运转。眼前还有 {} 个可见宝箱没打开。",
                props.len() - opened
            ),
        ),
        Some("halted_no_material") => (
            "halted_no_material",
            format!("锯木线因缺料暂停了。当前木材为 {timber}；可以先看看工坊库存。"),
        ),
        _ => return Err(err),
    };
    Ok(
        json!({"mode":"read_only","epoch":epoch,"rev":rev,"status":line,
        "public":{"visible_chests":props.len(),"opened_chests":opened,"gold":gold,"timber":timber},
        "local_note":note,"suggestion":null,"companion":null,"chat_delivered":false}),
    )
}
