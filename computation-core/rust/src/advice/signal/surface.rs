//! Avoid repeating a time-consuming preparation after a visible gain. This
//! is not a receipt for the player's action or a model of oxygen consumption.
use super::{Advice, Frame, Status, Value};
use crate::field_hint::digit;

#[derive(PartialEq)]
struct Reading {
    epoch: u64,
    turn: u64,
    rev: u64,
    segments: u64,
    remaining: u64,
    oxygen: u64,
    can_prepare: bool,
}

impl Reading {
    fn read(f: &Frame, t: &Value) -> Option<Self> {
        let (legs, tail) = digit(t["objective"].as_str()?.strip_prefix("往返各")?)?;
        if tail != "段，水下每拍耗氧。在水面可换大瓶但也占一拍。"
            || legs == 0
            || f.status != Status::Playing
            || f.legal.is_empty()
            || t["status"] != "playing"
            || t["state"]["深度"] != 0
            || t["state"]["标记"] != 0
        {
            return None;
        }
        Some(Self {
            epoch: f.epoch,
            turn: f.turn,
            rev: f.rev,
            segments: 2 * legs as u64,
            remaining: t["remaining"].as_u64().filter(|n| (1..=100).contains(n))?,
            oxygen: t["state"]["氧"].as_u64().filter(|n| *n <= 999)?,
            can_prepare: f.legal.iter().any(|a| a == "换瓶"),
        })
    }
}

#[derive(Default)]
pub(super) struct Watch {
    last: Option<(Reading, Option<u64>)>,
}

impl Watch {
    fn prior(&self, now: &Reading) -> Option<u64> {
        let (last, before) = self.last.as_ref()?;
        if last == now {
            return *before; // observe commits before choosing; ask_next never commits
        }
        (last.can_prepare
            && last.epoch == now.epoch
            && last.turn.checked_add(1) == Some(now.turn)
            && last.rev < now.rev
            && last.segments == now.segments
            && last.remaining == now.remaining + 1)
            .then_some(last.oxygen)
    }

    pub(super) fn observe(&mut self, f: &Frame, t: &Value) {
        self.last = Reading::read(f, t).map(|now| {
            let before = self.prior(&now);
            (now, before)
        });
    }

    pub(super) fn advice(&self, f: &Frame, t: &Value) -> Option<Option<Advice>> {
        if !t["objective"].as_str()?.contains("水下每拍耗氧")
            || t["state"]["深度"].as_u64().is_some_and(|n| n > 0)
            || t["state"]["标记"] == 1
        {
            return None;
        }
        Some((|| {
            let now = Reading::read(f, t)?;
            // Budget one beat per segment, not one oxygen unit per beat.
            if now.remaining < now.segments {
                return None;
            }
            let (action, reason, why) = if let Some(old) = self.prior(&now) {
                if now.oxygen <= old {
                    return None;
                }
                ("潜", "public_surface_gain", format!(
                    "水面氧量从 {old} 升到 {}，再换瓶还要花一拍。每拍耗氧量没标明，先核实够往返再考虑「潜」。", now.oxygen
                ))
            } else if now.turn == 0 && now.remaining > now.segments {
                ("换瓶", "public_surface_prepare", format!(
                    "往返共 {} 段。按每段先留一拍算，开局还有时间在水面「换瓶」，再看氧量变化。", now.segments
                ))
            } else {
                return None;
            };
            let choice = f.legal.iter().find(|a| a.as_str() == action)?;
            Some(Advice {
                choice: choice.clone(),
                reason,
                explanation: Some(why),
            })
        })())
    }
}
