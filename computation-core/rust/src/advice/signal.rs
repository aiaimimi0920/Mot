//! Bounded public readings owned by the authorized Session. Never serialized.
use super::Advice;
use crate::{
    context::{
        CalibrationRule, CalibrationState, CompassRule, CompassState, DecisionBoard, ExposureRule,
        ExposureState, Frame, PhaseRule, PhaseState, PhaseTiming, Status,
    },
    short_str::ShortStr,
};
use serde_json::Value;
mod gate;
mod history;
pub(crate) use history::DETOUR;
mod surface;

pub(crate) const PUBLIC_SIGNAL: &str = "public_signal";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Berth,
    Frost,
    Signpost,
    Valve,
}

fn signpost_choices(text: &str) -> Option<[&'static str; 2]> {
    let rest = text.strip_prefix("擦亮碑面读路标(")?;
    let (legend, tail) = rest.split_once(")，穿雾后碑文不可见。只能选一次岔路。")?;
    if !tail.is_empty() {
        return None;
    }
    let mut chars = legend.chars();
    let (d0, c0, d1, c1) = (chars.next()?, chars.next()?, chars.next()?, chars.next()?);
    if chars.next().is_some() {
        return None;
    }
    let idx = |d: char| match d {
        '0' => Some(0usize),
        '1' => Some(1usize),
        _ => None,
    };
    let act = |c: char| match c {
        '西' => Some("走西"),
        '东' => Some("走东"),
        _ => None,
    };
    let (i0, a0, i1, a1) = (idx(d0)?, act(c0)?, idx(d1)?, act(c1)?);
    if i0 == i1 || a0 == a1 {
        return None;
    }
    let mut out = [""; 2];
    out[i0] = a0;
    out[i1] = a1;
    Some(out)
}

fn valve_choices(text: &str) -> Option<[&'static str; 2]> {
    let rest = text.strip_prefix("管路有一处漏点。隔离左路后测压：")?;
    let (legend, tail) = rest.split_once("。维修前需恢复供水。")?;
    if !tail.is_empty() {
        return None;
    }
    let (p0, p1) = legend.split_once('，')?;
    let clause = |s: &str| {
        let mut chars = s.chars();
        let idx = match chars.next()? {
            '零' => 0usize,
            '一' => 1usize,
            _ => return None,
        };
        let act = match chars.as_str() {
            "为左路漏" => "修左",
            "为右路漏" => "修右",
            _ => return None,
        };
        Some((idx, act))
    };
    let ((i0, a0), (i1, a1)) = (clause(p0)?, clause(p1)?);
    if i0 == i1 || a0 == a1 {
        return None;
    }
    let mut out = [""; 2];
    out[i0] = a0;
    out[i1] = a1;
    Some(out)
}

impl Kind {
    fn recognize(t: &Value) -> Option<(Self, [&'static str; 2])> {
        let text = t["objective"].as_str()?;
        if text.contains("泊位笛声：短为零、长为一") && text.contains("第三拍结束前")
        {
            Some((Self::Berth, ["靠零", "靠一"]))
        } else if text.contains("若降霜须点炉，不降霜则要通风") && text.contains("第三拍夜检")
        {
            Some((Self::Frost, ["通风", "点炉"]))
        } else if let Some(choices) = signpost_choices(text) {
            Some((Self::Signpost, choices))
        } else {
            valve_choices(text).map(|choices| (Self::Valve, choices))
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Berth => "笛",
            Self::Frost => "预报",
            Self::Signpost => "碑文",
            Self::Valve => "压力",
        }
    }
}
struct Reading {
    kind: Kind,
    choices: [&'static str; 2],
    bit: usize,
    epoch: u64,
    turn: u64,
    rev: u64,
}
#[derive(Clone, Copy)]
struct PhaseSample {
    epoch: u64,
    sampled_beat: u64,
    last_turn: u64,
    last_rev: u64,
    gauge: ShortStr,
    safe_value: i64,
    hazard_value: i64,
    check_phase: PhaseTiming,
    value: i64,
}
#[derive(Clone, Copy)]
struct CalibrationSample {
    epoch: u64,
    sampled_turn: u64,
    last_turn: u64,
    last_rev: u64,
    rule: CalibrationRule,
    bias: i64,
}
#[derive(Clone, Copy)]
struct ExposureSample {
    epoch: u64,
    sampled_turn: u64,
    last_turn: u64,
    last_rev: u64,
    rule: ExposureRule,
    reading: i64,
}
#[derive(Clone, Copy)]
struct CompassSample {
    epoch: u64,
    sampled_turn: u64,
    last_turn: u64,
    last_rev: u64,
    rule: CompassRule,
    reading: i64,
}
#[derive(Default)]
pub(crate) struct Signal {
    pub(crate) repair: crate::field_hint::RepairWatch,
    pub(crate) steps: history::Steps,
    source: Option<Reading>,
    phase: Option<PhaseSample>,
    calibration: Option<CalibrationSample>,
    exposure: Option<ExposureSample>,
    compass: Option<CompassSample>,
    gate: Option<gate::Crossing>,
    surface: surface::Watch,
}
impl Signal {
    // Only accepted observations seed memory. Asking alone never changes it.
    #[cfg(test)]
    pub(crate) fn observe(&mut self, f: &Frame, t: &Value) {
        self.observe_raw(
            f,
            t,
            &PhaseState::Absent,
            &CalibrationState::Absent,
            &ExposureState::Absent,
            &CompassState::Absent,
        );
    }
    pub(crate) fn observe_board(&mut self, board: &DecisionBoard, t: &Value) {
        self.observe_raw(
            &board.frame,
            t,
            &board.phase,
            &board.calibration,
            &board.exposure,
            &board.compass,
        );
    }
    fn observe_raw(
        &mut self,
        f: &Frame,
        t: &Value,
        phase_state: &PhaseState,
        cal_state: &CalibrationState,
        exp_state: &ExposureState,
        comp_state: &CompassState,
    ) {
        self.observe_phase(f, phase_state);
        self.observe_calibration(f, cal_state);
        self.observe_exposure(f, exp_state);
        self.observe_compass(f, comp_state);
        gate::observe(&mut self.gate, f, t);
        self.surface.observe(f, t);
        let Some((k, choices)) = Kind::recognize(t) else {
            self.source = None;
            return;
        };
        let v = t["state"][k.label()].as_i64();
        let can_sample = match k {
            Kind::Berth | Kind::Frost => f.turn == 1,
            Kind::Signpost => f.turn >= 1 && t["state"]["雾"].as_i64() == Some(0),
            Kind::Valve => f.turn >= 1 && t["state"]["隔离"].as_i64() == Some(1),
        };
        if f.status == Status::Playing && can_sample && matches!(v, Some(0 | 1)) {
            self.source = Some(Reading {
                kind: k,
                choices,
                bit: v.unwrap() as usize,
                epoch: f.epoch,
                turn: f.turn,
                rev: f.rev,
            });
        } else if v != Some(-1) || !self.adjacent(f, k, choices) {
            self.source = None;
        }
    }
    fn observe_phase(&mut self, f: &Frame, phase_state: &PhaseState) {
        let Some(rule) = phase_state.published() else {
            self.phase = None;
            return;
        };
        if f.status != Status::Playing {
            self.phase = None;
            return;
        }
        if rule.reading != rule.unread_value && f.turn >= 1 {
            self.phase = Some(PhaseSample {
                epoch: f.epoch,
                sampled_beat: f.turn - 1,
                last_turn: f.turn,
                last_rev: f.rev,
                gauge: rule.gauge,
                safe_value: rule.safe_value,
                hazard_value: rule.hazard_value,
                check_phase: rule.check_phase,
                value: rule.reading,
            });
            return;
        }
        let Some(prev) = self.phase.as_mut() else {
            return;
        };
        let same_rule = prev.epoch == f.epoch
            && prev.gauge == rule.gauge
            && prev.safe_value == rule.safe_value
            && prev.hazard_value == rule.hazard_value
            && prev.check_phase == rule.check_phase
            && f.turn.saturating_sub(prev.sampled_beat) <= 4;
        if same_rule && f.turn == prev.last_turn && f.rev >= prev.last_rev {
            prev.last_rev = f.rev;
        } else if same_rule
            && prev.last_turn.checked_add(1) == Some(f.turn)
            && f.rev > prev.last_rev
        {
            prev.last_turn = f.turn;
            prev.last_rev = f.rev;
        } else {
            self.phase = None;
        }
    }
    pub(crate) fn phase_sample(&self, f: &Frame, rule: &PhaseRule) -> Option<(u64, i64)> {
        let prev = self.phase.as_ref()?;
        let continuous = prev.epoch == f.epoch
            && prev.gauge == rule.gauge
            && prev.safe_value == rule.safe_value
            && prev.hazard_value == rule.hazard_value
            && prev.check_phase == rule.check_phase
            && f.turn > prev.sampled_beat
            && f.turn.saturating_sub(prev.sampled_beat) <= 4
            && ((f.turn == prev.last_turn && f.rev >= prev.last_rev)
                || (prev.last_turn.checked_add(1) == Some(f.turn) && f.rev > prev.last_rev));
        continuous.then_some((prev.sampled_beat, prev.value))
    }
    pub(crate) fn supports_phase(&self, board: &DecisionBoard, choice: &str) -> bool {
        let Some(rule) = board.phase.published() else {
            return false;
        };
        let Some((beat, val)) = self.phase_sample(&board.frame, rule) else {
            return false;
        };
        let Some(active) = rule.active_value_at(beat, val, board.frame.turn) else {
            return false;
        };
        if active == rule.safe_value {
            choice == rule.act_choice.as_str()
        } else {
            rule.wait_choice.as_deref() == Some(choice) || choice == rule.sample_choice.as_str()
        }
    }
    fn observe_calibration(&mut self, f: &Frame, cal_state: &CalibrationState) {
        let Some(rule) = cal_state.published() else {
            self.calibration = None;
            return;
        };
        if f.status != Status::Playing {
            self.calibration = None;
            return;
        }
        if rule.stage == rule.base_stage {
            if rule.reading != rule.unread_value && f.turn >= 1 {
                self.calibration = Some(CalibrationSample {
                    epoch: f.epoch,
                    sampled_turn: f.turn,
                    last_turn: f.turn,
                    last_rev: f.rev,
                    rule: *rule,
                    bias: rule.reading,
                });
            } else {
                self.calibration = None;
            }
            return;
        }
        let Some(prev) = self.calibration.as_mut() else {
            return;
        };
        let same_rule = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 6;
        if same_rule && f.turn == prev.last_turn && f.rev >= prev.last_rev {
            prev.last_rev = f.rev;
        } else if same_rule
            && prev.last_turn.checked_add(1) == Some(f.turn)
            && f.rev > prev.last_rev
        {
            prev.last_turn = f.turn;
            prev.last_rev = f.rev;
        } else {
            self.calibration = None;
        }
    }
    pub(crate) fn calibration_sample(
        &self,
        f: &Frame,
        rule: &CalibrationRule,
    ) -> Option<(u64, i64)> {
        let prev = self.calibration.as_ref()?;
        let continuous = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && rule.stage == rule.target_stage
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 6
            && ((f.turn == prev.last_turn && f.rev >= prev.last_rev)
                || (prev.last_turn.checked_add(1) == Some(f.turn) && f.rev > prev.last_rev));
        continuous.then_some((prev.sampled_turn, prev.bias))
    }
    pub(crate) fn supports_calibration(&self, board: &DecisionBoard, choice: &str) -> bool {
        let Some(rule) = board.calibration.published() else {
            return false;
        };
        let Some((_, bias)) = self.calibration_sample(&board.frame, rule) else {
            return false;
        };
        let Some(true_drop) = rule.bias_mode.true_drop(rule.reading, bias) else {
            return false;
        };
        if rule.rope == true_drop {
            choice == rule.descend_choice.as_str()
        } else if rule.rope < true_drop && (true_drop - rule.rope) % rule.adjust_delta == 0 {
            choice == rule.adjust_choice.as_str()
        } else {
            false
        }
    }
    fn observe_exposure(&mut self, f: &Frame, exp_state: &ExposureState) {
        let Some(rule) = exp_state.published() else {
            self.exposure = None;
            return;
        };
        if f.status != Status::Playing {
            self.exposure = None;
            return;
        }
        if rule.exposure == 0 {
            if rule.reading != rule.unread_value && f.turn >= 1 {
                self.exposure = Some(ExposureSample {
                    epoch: f.epoch,
                    sampled_turn: f.turn,
                    last_turn: f.turn,
                    last_rev: f.rev,
                    rule: *rule,
                    reading: rule.reading,
                });
            } else {
                self.exposure = None;
            }
            return;
        }
        let Some(prev) = self.exposure.as_mut() else {
            return;
        };
        let same_rule = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 6;
        if same_rule && f.turn == prev.last_turn && f.rev >= prev.last_rev {
            prev.last_rev = f.rev;
        } else if same_rule
            && prev.last_turn.checked_add(1) == Some(f.turn)
            && f.rev > prev.last_rev
        {
            prev.last_turn = f.turn;
            prev.last_rev = f.rev;
        } else {
            self.exposure = None;
        }
    }
    pub(crate) fn exposure_sample(&self, f: &Frame, rule: &ExposureRule) -> Option<(u64, i64)> {
        let prev = self.exposure.as_ref()?;
        let continuous = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && rule.exposure > 0
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 6
            && ((f.turn == prev.last_turn && f.rev >= prev.last_rev)
                || (prev.last_turn.checked_add(1) == Some(f.turn) && f.rev > prev.last_rev));
        continuous.then_some((prev.sampled_turn, prev.reading))
    }
    pub(crate) fn supports_exposure(&self, board: &DecisionBoard, choice: &str) -> bool {
        let Some(rule) = board.exposure.published() else {
            return false;
        };
        let Some(left) = board.trial().and_then(|t| t["remaining"].as_u64()) else {
            return false;
        };
        let Some((_, sampled_reading)) = self.exposure_sample(&board.frame, rule) else {
            return false;
        };
        let Some(target) = rule.required_stops(sampled_reading) else {
            return false;
        };
        if rule.exposure == target {
            left >= 1 && choice == rule.develop_choice.as_str()
        } else if rule.exposure < target && (target - rule.exposure) % rule.shutter_delta == 0 {
            let needed = ((target - rule.exposure) / rule.shutter_delta) as u64 + 1;
            needed <= left && choice == rule.shutter_choice.as_str()
        } else {
            false
        }
    }
    fn observe_compass(&mut self, f: &Frame, comp_state: &CompassState) {
        let Some(rule) = comp_state.published() else {
            self.compass = None;
            return;
        };
        if f.status != Status::Playing {
            self.compass = None;
            return;
        }
        if rule.stage == rule.bench_stage {
            if rule.reading != rule.unread_value && f.turn >= 1 {
                self.compass = Some(CompassSample {
                    epoch: f.epoch,
                    sampled_turn: f.turn,
                    last_turn: f.turn,
                    last_rev: f.rev,
                    rule: *rule,
                    reading: rule.reading,
                });
            } else {
                self.compass = None;
            }
            return;
        }
        let Some(prev) = self.compass.as_mut() else {
            return;
        };
        let same_rule = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 8;
        if same_rule && f.turn == prev.last_turn && f.rev >= prev.last_rev {
            prev.last_rev = f.rev;
        } else if same_rule
            && prev.last_turn.checked_add(1) == Some(f.turn)
            && f.rev > prev.last_rev
        {
            prev.last_turn = f.turn;
            prev.last_rev = f.rev;
        } else {
            self.compass = None;
        }
    }
    pub(crate) fn compass_sample(&self, f: &Frame, rule: &CompassRule) -> Option<(u64, i64)> {
        let prev = self.compass.as_ref()?;
        let continuous = prev.epoch == f.epoch
            && prev.rule.same_contract(rule)
            && rule.stage == rule.march_stage
            && f.turn > prev.sampled_turn
            && f.turn.saturating_sub(prev.sampled_turn) <= 8
            && ((f.turn == prev.last_turn && f.rev >= prev.last_rev)
                || (prev.last_turn.checked_add(1) == Some(f.turn) && f.rev > prev.last_rev));
        continuous.then_some((prev.sampled_turn, prev.reading))
    }
    pub(crate) fn supports_compass(&self, board: &DecisionBoard, choice: &str) -> bool {
        let Some(rule) = board.compass.published() else {
            return false;
        };
        let Some(left) = board.trial().and_then(|t| t["remaining"].as_u64()) else {
            return false;
        };
        let Some((_, sampled_reading)) = self.compass_sample(&board.frame, rule) else {
            return false;
        };
        let Some(march_btn) = rule.required_choice(sampled_reading) else {
            return false;
        };
        if rule.progress < 0 || rule.progress >= rule.target_distance {
            return false;
        }
        let diff = rule.target_distance - rule.progress;
        if diff % rule.step_delta != 0 {
            return false;
        }
        let needed = (diff / rule.step_delta) as u64;
        needed <= left && choice == march_btn.as_str()
    }
    fn adjacent(&self, f: &Frame, k: Kind, choices: [&'static str; 2]) -> bool {
        self.source.as_ref().is_some_and(|s| {
            f.status == Status::Playing
                && s.kind == k
                && s.choices == choices
                && s.epoch == f.epoch
                && f.rev > s.rev
                && s.turn.checked_add(1) == Some(f.turn)
        })
    }
    pub(crate) fn supports_signal(&self, board: &DecisionBoard, choice: &str) -> bool {
        board
            .trial()
            .and_then(|t| self.advice(&board.frame, t))
            .flatten()
            .is_some_and(|a| a.reason == PUBLIC_SIGNAL && a.choice == choice)
    }
    // Outer None: not a signal-dependent choice. Inner None: refuse to guess.
    pub(crate) fn advice(&self, f: &Frame, t: &Value) -> Option<Option<Advice>> {
        if let Some(answer) = gate::advice(self.gate.as_ref(), f, t) {
            return Some(answer);
        }
        if let Some(answer) = self.surface.advice(f, t) {
            return Some(answer);
        }
        let text = t["objective"].as_str()?;
        let Some((k, choices)) = Kind::recognize(t) else {
            // Known post-erasure family with malformed legend must abstain, never guess.
            if (text.starts_with("擦亮碑面读路标(") && t["state"]["雾"].as_i64() == Some(1))
                || (text.starts_with("管路有一处漏点。隔离左路后测压：")
                    && t["state"]["隔离"].as_i64() == Some(0))
            {
                return Some(None);
            }
            return None;
        };
        if f.status != Status::Playing {
            return Some(None);
        }
        match k {
            Kind::Berth
                if f.legal
                    .iter()
                    .any(|a| matches!(a.as_str(), "靠一" | "靠零")) => {}
            Kind::Frost if f.turn >= 1 => {}
            Kind::Signpost if t["state"]["雾"].as_i64() == Some(1) => {
                if t["status"] != "playing"
                    || t["remaining"].as_u64().is_none_or(|n| n == 0)
                    || t["state"]["出口"].as_i64() != Some(-1)
                    || t["state"]["抵达"].as_i64() != Some(0)
                    || t["state"]["迷失"].as_i64() != Some(0)
                    || t["state"]["碑文"].as_i64() != Some(-1)
                {
                    return Some(None);
                }
            }
            Kind::Valve if t["state"]["隔离"].as_i64() == Some(0) => {
                let Some(left @ 1..) = t["remaining"].as_u64() else {
                    return Some(None);
                };
                if t["status"] != "playing"
                    || t["state"]["修左"].as_i64() != Some(-1)
                    || t["state"]["误修"].as_i64() != Some(0)
                    || t["state"]["压力"].as_i64() != Some(-1)
                {
                    return Some(None);
                }
                if !self.adjacent(f, k, choices) {
                    if left >= 4 {
                        if let Some(choice) = f.legal.iter().find(|s| s.as_str() == "隔左") {
                            return Some(Some(Advice {
                                choice: choice.clone(),
                                reason: "public_prerequisite",
                                explanation: Some(format!(
                                    "尚未测得漏点压力，还剩 {left} 回合，够先「隔左」测压、恢复供水后再定位维修。"
                                )),
                            }));
                        }
                    }
                    return Some(None);
                }
            }
            _ => return None,
        }
        Some((|| {
            let label = k.label();
            let (bit, basis) = match t["state"][label].as_i64()? {
                n @ (0 | 1)
                    if matches!(k, Kind::Berth | Kind::Frost) && (1..=2).contains(&f.turn) =>
                {
                    (n as usize, format!("当前公开面板上的「{label}」是 {n}"))
                }
                -1 if self.adjacent(f, k, choices) => {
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
                reason: PUBLIC_SIGNAL,
                explanation: Some(format!("{basis}。按题面的对应关系，可以考虑「{choice}」。")),
            })
        })())
    }
}
