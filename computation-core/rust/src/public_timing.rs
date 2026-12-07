//! Optional author-published panel in a read-only trial snapshot, never an action grant.
use crate::context::{Frame, Status};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct Timing {
    // Epoch-local watermark. No raw observations, strings or persistent storage.
    last: Option<(u64, u64, Option<Panel>, bool)>,
}
#[derive(Copy, Clone, PartialEq, Eq)]
enum Panel {
    NextBeat,
    Open,
}

impl Timing {
    pub fn note(&mut self, frame: &Frame, t: &Value) -> Option<&'static str> {
        let panel = decode(frame, t);
        if let Some((rev, turn, old, conflict)) = &mut self.last {
            if frame.rev < *rev || frame.turn < *turn {
                return None;
            }
            if frame.rev == *rev {
                *conflict |= old != &panel || frame.turn != *turn;
                if *conflict {
                    return None;
                }
            }
        }
        self.last = Some((frame.rev, frame.turn, panel, false));
        panel.map(|p| match p {
            Panel::NextBeat => "面板还剩一拍，取片口尚未开放。等计数归零，再看按钮是否亮起。",
            Panel::Open => "面板倒计时已归零，取片按钮现在亮着。是否取片由你决定。",
        })
    }
}

fn decode(f: &Frame, t: &Value) -> Option<Panel> {
    // Never echo author prose, follow arbitrary state pointers, or read receipts.
    let p = t.get("mot_public_timing")?.as_object()?;
    if p.len() != 4
        || p.get("kind")? != "pickup_window_v1"
        || p.get("choice")? != "取片"
        || p.get("for_turn")?.as_u64()? != f.turn
        || f.status != Status::Playing
    {
        return None;
    }
    let left = p.get("opens_at_turn")?.as_u64()?.checked_sub(f.turn)?;
    if t["state"]["取片倒计时"].as_u64()? != left {
        return None;
    }
    // UI availability, not Core permission to execute.
    let offered = t["legal"].as_array()?.iter().any(|a| a == "取片");
    match (left, offered) {
        (1, false) if t["remaining"].as_u64()? > 1 => Some(Panel::NextBeat),
        (0, true) if t["remaining"].as_u64()? > 0 => Some(Panel::Open),
        _ => None,
    }
}
