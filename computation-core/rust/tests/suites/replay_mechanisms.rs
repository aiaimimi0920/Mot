//! Independent, hand-authored public preconditions and decision oracles.
use super::*;

pub(super) fn check(run: &mut Run<'_>, spec: &Value) -> Result<Value> {
    let steps = spec["steps"].as_array().ok_or("missing checkpoints")?;
    require!(!steps.is_empty(), "empty mechanism oracle");
    let mut cursor = 0;
    let mut outcomes = vec![];
    let mut all_match = true;
    run.cmd("open")?;
    for step in steps {
        let n = step[0].as_u64().ok_or("missing checkpoint turn")? as usize;
        require!(n >= cursor, "unordered checkpoints");
        // Every intervening frame is consumed in order, without exposing later results.
        for t in cursor..n {
            run.at(t)?;
            run.cmd("observe")?;
        }
        run.at(n)?;
        let f = &run.frames[n];
        let state = step[1].as_object().ok_or("missing public gauges")?;
        require!(
            !state.is_empty() && state.iter().all(|(k, v)| f["state"].get(k) == Some(v)),
            "public precondition not met"
        );
        let status = step.get(3).and_then(Value::as_str).unwrap_or("playing");
        require!(f["status"] == status, "unexpected public status");
        let a = run.cmd("ask_next")?;
        let observed = run.cmd("observe")?;
        let choice = &step[2];
        let alternatives = choice
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(choice));
        require!(
            !alternatives.is_empty()
                && alternatives.iter().all(|c| c.is_null()
                    || (c.is_string() && f["legal"].as_array().is_some_and(|xs| xs.contains(c)))),
            "oracle choice not legal"
        );
        require!(
            a.get("ticket").is_none()
                && a["why"].as_str().is_some_and(|s| !s.is_empty())
                && !a.to_string().contains("PRIVATE"),
            "unsafe local reply"
        );
        let local = a.get("choice").ok_or("missing local answer")?;
        let consistent = if local.is_null() {
            observed["suggestion"].is_null() && a["reply"].is_null()
        } else {
            observed["suggestion"]["choice"] == *local
        };
        let matched = alternatives.contains(local) && consistent;
        outcomes.push(
            json!({"turn":n,"status":status,"gauges":state,"expected":choice,"actual":local,
            "card":observed["suggestion"]["choice"],"matched":matched,"reason":a["why"]}),
        );
        all_match &= matched;
        cursor = n + 1;
    }
    run.checkpoints = Value::Array(outcomes);
    require!(
        all_match,
        "answer or observed card contradicts public mechanism; see unmatched checkpoints"
    );
    Ok(json!({"checked":steps.len()}))
}
