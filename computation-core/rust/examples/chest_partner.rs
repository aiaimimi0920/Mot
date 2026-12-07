//! Historical stdin fixture; shares the production demo wire checks.
use g2a_companion_core::chest_wire::{methods, ready, scope, Session, SLOT};
use g2a_companion_core::{
    hub::{Core, Hub},
    id, Result,
};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Read},
    time::Instant,
};
fn step(s: &Session, m: &str, base: &Value) -> Result<Value> {
    if !ready(base, m) {
        return Err("not_ready");
    }
    let start = Instant::now();
    let qid = id()?;
    println!(
        "{}",
        json!({"offer":m,"actor":"companion","target":"chest_R","ticket":qid,"epoch":base["epoch"],"rev":base["rev"]})
    );
    // A private local player's explicit input, never a game chat or model reply.
    let mut line = String::new();
    io::stdin()
        .lock()
        .take(128)
        .read_line(&mut line)
        .map_err(|_| "input_error")?;
    let body = line.strip_prefix('\u{feff}').unwrap_or(&line);
    if !body.ends_with('\n') || body.trim_end_matches(['\n', '\r']) != format!("approve {m} {qid}")
    {
        return Err("not_confirmed");
    }
    s.fresh(base, m, start)?;
    let q = s.queue(m, base, &qid);
    // The independent trusted player sets both method policies to confirm.
    // Never retry an ambiguous submission. Only continue an awaiting queue
    // after Hub::confirmed checks the session, exact queue ID and step digest.
    match s.call("queue.submit", q.clone()) {
        Err("confirmation_required") => s.hub.confirmed(s.sid, &q)?,
        Ok(_) => return Err("unexpected_policy_check_receipt"),
        Err(e) => return Err(e),
    }
    s.fresh(base, m, start)?;
    let receipt = s.call("queue.submit", q)?;
    let (v, r) = s.result(m, base, &qid, receipt)?;
    println!(
        "{}",
        json!({"receipt":r,"queue_id":qid,"epoch":v["epoch"],"rev":v["rev"],"feedback":if m=="#01"{"我到箱旁了，先等你决定开不开。"}else{"箱子打开了。"}})
    );
    Ok(v)
}
fn run() -> Result<()> {
    let var = |k| std::env::var(k).map_err(|_| "missing_configuration");
    let hub = Hub::new(
        var("MOT_CORE_ADDR")?.parse().map_err(|_| "invalid_addr")?,
        var("MOT_CORE_TOKEN")?,
    )?;
    let methods = methods();
    let a = hub.call(
        "session.authorize",
        None,
        json!({"slot_id":SLOT,"requested_scope":{"allow_chat":false,"permitted_methods":methods}}),
    )?;
    let sid = a["session_id"].as_str().ok_or("missing_session")?;
    let result: Result<()> = (|| {
        let (scope, caps) = scope(&a, false)?;
        let s = Session {
            hub: &hub,
            sid,
            scope,
            caps,
        };
        let start = s.view()?;
        let at = step(&s, "#01", &start)?;
        step(&s, "#02", &at)?;
        Ok(())
    })();
    let close = hub.call("session.close", Some(sid), json!({}));
    result?;
    close?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
