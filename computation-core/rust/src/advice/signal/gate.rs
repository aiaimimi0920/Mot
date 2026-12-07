use super::{Advice, Frame, Status, Value};

// The displayed colour code is opaque. Bind it to a named gate only while
// that gate is publicly traversable, and retain the evidence for one turn.
pub(super) struct Crossing {
    epoch: u64,
    turn: u64,
    rev: u64,
    code: u64,
    first: char,
    other: char,
}

fn colour(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let c = chars.next()?;
    (chars.next().is_none() && "红橙黄绿青蓝紫黑白".contains(c)).then_some(c)
}
fn rule(t: &Value) -> Option<char> {
    let (piece, rest) = t["objective"].as_str()?.split_once("子只能穿")?;
    let gate = rest.strip_suffix("门，换色会消耗本轮，穿过两道异色门到终点。")?;
    (piece == gate).then(|| colour(piece)).flatten()
}
fn traversable(f: &Frame) -> Option<(&str, char)> {
    let mut gates = f.legal.iter().filter(|a| a.starts_with('穿'));
    let a = gates.next()?;
    let c = colour(a.strip_prefix('穿')?.strip_suffix('门')?)?;
    gates.next().is_none().then_some((a, c))
}
impl Crossing {
    fn adjacent(&self, f: &Frame, t: &Value) -> bool {
        f.status == Status::Playing
            && t["status"] == "playing"
            && self.epoch == f.epoch
            && self.turn.checked_add(1) == Some(f.turn)
            && self.rev < f.rev
            && rule(t) == Some(self.first)
            && t["state"]["格"] == 1
            && t["state"]["色"].as_u64() == Some(self.code)
    }
}
pub(super) fn observe(slot: &mut Option<Crossing>, f: &Frame, t: &Value) {
    if slot.as_ref().is_some_and(|s| s.adjacent(f, t)) {
        return;
    }
    *slot = (|| {
        if f.status != Status::Playing || t["status"] != "playing" || t["state"]["格"] != 0 {
            return None;
        }
        let first = rule(t)?;
        if traversable(f)?.1 != first {
            return None;
        }
        let mut swaps = f.legal.iter().filter_map(|a| a.strip_prefix('换'));
        let a = colour(swaps.next()?)?;
        let b = colour(swaps.next()?)?;
        if swaps.next().is_some() || a == b || (first != a && first != b) {
            return None;
        }
        Some(Crossing {
            epoch: f.epoch,
            turn: f.turn,
            rev: f.rev,
            code: t["state"]["色"].as_u64()?,
            first,
            other: if first == a { b } else { a },
        })
    })();
}
pub(super) fn advice(slot: Option<&Crossing>, f: &Frame, t: &Value) -> Option<Option<Advice>> {
    let objective = t["objective"].as_str()?;
    if !objective.contains("子只能穿") || !objective.contains("换色") {
        return None;
    }
    Some((|| {
        let first = rule(t)?;
        let turns = t["remaining"].as_u64()?;
        t["state"]["色"].as_u64()?;
        if f.status != Status::Playing || t["status"] != "playing" || turns == 0 {
            return None;
        }
        let (choice, why) = match t["state"]["格"].as_u64()? {
            0 => {
                let (a, c) = traversable(f)?;
                if c != first {
                    return None;
                }
                (a, "这道门现在可穿，不必再花一拍换色")
            }
            1 if turns >= 2 => {
                let s = slot.filter(|s| s.adjacent(f, t))?;
                if f.legal.iter().any(|a| a.starts_with('穿')) {
                    return None;
                }
                if f.legal
                    .iter()
                    .filter_map(|a| a.strip_prefix('换'))
                    .any(|x| !colour(x).is_some_and(|c| c == s.first || c == s.other))
                {
                    return None;
                }
                let a = f
                    .legal
                    .iter()
                    .find(|a| a.strip_prefix('换').and_then(colour) == Some(s.other))?;
                (
                    a.as_str(),
                    "刚过第一道门，颜色没变；题面要求两道门异色，换色还要留一拍穿门",
                )
            }
            _ => return None,
        };
        Some(Advice {
            choice: choice.into(),
            reason: "public_gate_colour",
            explanation: Some(format!("{why}，可以考虑「{choice}」。")),
        })
    })())
}
