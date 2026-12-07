//! One public reading, owned by the authorized Session. Never serialized.
use super::Advice;
use crate::context::{Frame, Status};
use serde_json::Value;
mod gate;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Berth,
    Frost,
}
impl Kind {
    fn recognize(t: &Value) -> Option<Self> {
        let text = t["objective"].as_str()?;
        if text.contains("泊位笛声：短为零、长为一") && text.contains("第三拍结束前")
        {
            Some(Self::Berth)
        } else if text.contains("若降霜须点炉，不降霜则要通风") && text.contains("第三拍夜检")
        {
            Some(Self::Frost)
        } else {
            None
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Berth => "笛",
            Self::Frost => "预报",
        }
    }
}
struct Reading {
    kind: Kind,
    bit: usize,
    epoch: u64,
    turn: u64,
    rev: u64,
}
#[derive(Default)]
pub(crate) struct Signal {
    pub(crate) repair: crate::field_hint::RepairWatch,
    source: Option<Reading>,
    gate: Option<gate::Crossing>,
}
impl Signal {
    // Only accepted observations seed memory. Asking alone never changes it.
    pub(crate) fn observe(&mut self, f: &Frame, t: &Value) {
        gate::observe(&mut self.gate, f, t);
        let Some(k) = Kind::recognize(t) else {
            self.source = None;
            return;
        };
        let v = t["state"][k.label()].as_i64();
        if f.status == Status::Playing && f.turn == 1 && matches!(v, Some(0 | 1)) {
            self.source = Some(Reading {
                kind: k,
                bit: v.unwrap() as usize,
                epoch: f.epoch,
                turn: f.turn,
                rev: f.rev,
            });
        } else if v != Some(-1) || !self.adjacent(f, k) {
            self.source = None;
        }
    }
    fn adjacent(&self, f: &Frame, k: Kind) -> bool {
        self.source.as_ref().is_some_and(|s| {
            f.status == Status::Playing
                && s.kind == k
                && s.epoch == f.epoch
                && f.rev > s.rev
                && s.turn.checked_add(1) == Some(f.turn)
        })
    }
    // Outer None: not a signal-dependent choice. Inner None: refuse to guess.
    pub(crate) fn advice(&self, f: &Frame, t: &Value) -> Option<Option<Advice>> {
        if let Some(answer) = gate::advice(self.gate.as_ref(), f, t) {
            return Some(answer);
        }
        let k = Kind::recognize(t)?;
        if f.status != Status::Playing {
            return Some(None);
        }
        let choices = match k {
            Kind::Berth
                if f.legal
                    .iter()
                    .any(|a| matches!(a.as_str(), "靠一" | "靠零")) =>
            {
                ["靠零", "靠一"]
            }
            Kind::Frost if f.turn >= 1 => ["通风", "点炉"],
            _ => return None,
        };
        Some((|| {
            let label = k.label();
            let (bit, basis) = match t["state"][label].as_i64()? {
                n @ (0 | 1) if (1..=2).contains(&f.turn) => {
                    (n as usize, format!("当前公开面板上的「{label}」是 {n}"))
                }
                -1 if self.adjacent(f, k) => {
                    let s = self.source.as_ref()?;
                    (
                        s.bit,
                        format!(
                            "上一拍（回合 {}）公开面板上的「{label}」是 {}，现在这一格已不再显示",
                            s.turn, s.bit
                        ),
                    )
                }
                _ => return None,
            };
            let choice = f.legal.iter().find(|s| s.as_str() == choices[bit])?;
            Some(Advice {
                choice: choice.clone(),
                reason: "public_signal",
                explanation: Some(format!("{basis}。按题面的对应关系，可以考虑「{choice}」。")),
            })
        })())
    }
}
