//! One-way journeys: derive the first unfinished prerequisite from the
//! current public meters. A stage is not a cached command or a win signal.
use super::{
    stages::{flag, Checkpoint, Plan, Step},
    Value,
};

struct Journey {
    gauge: &'static [&'static str],
    prepare: &'static [&'static str],
    depart: &'static [&'static str],
    origin: &'static str,
    result: &'static str,
    finish: &'static [&'static str],
}

fn recognize(text: &str) -> Option<Journey> {
    if text.starts_with("从入口") {
        let rule = text
            .replace("携带", "带上")
            .replace("通行牌", "铭牌")
            .replace("单向闸门", "单向闸");
        return (rule == "从入口带上铭牌通过单向闸，交给闸外管理员。").then_some(Journey {
            gauge: &["铭牌", "通行牌"],
            prepare: &["取牌", "领取通行牌"],
            depart: &["穿闸", "通过闸门"],
            origin: "房间",
            result: "交付",
            finish: &["交牌", "交付通行牌"],
        });
    }
    if text.starts_with("先乘支线") || text.starts_with("先搭乘支线") {
        let rule = text
            .replace("搭乘", "乘")
            .replace("检票", "验票")
            .replace("出发后", "发车后");
        return (rule == "先乘支线再换干线。联票只有验票后才能换乘，发车后验票口关闭。").then_some(
            Journey {
                gauge: &["验票", "已检票"],
                prepare: &["验联票", "检票"],
                depart: &["乘支线", "搭乘支线"],
                origin: "站",
                result: "目的地",
                finish: &["换干线", "换乘干线"],
            },
        );
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Milestone {
    Prepare,
    Depart,
    Finish,
    Stranded,
    AwaitResult,
}

pub(super) fn read(t: &Value, text: &str) -> Option<Plan> {
    use Milestone::*;
    let Some(task) = recognize(text) else {
        return Some(Plan::unknown());
    };
    let s = t["state"].as_object()?;
    let basis = flag(t, task.gauge)?;
    let at = s.get(task.origin)?.as_i64()?;
    // Older panels support the pair at the origin, not a handoff or a
    // transition into a full three-meter journey.
    if s.len() == 2 && at == 0 {
        return Some(Plan {
            at: None,
            next: Ok(Step::pair(basis.1 == 1, basis, task.prepare, task.depart)),
        });
    }
    let end = s.get(task.result)?.as_i64()?;
    let (position, next) = match (s.len(), at, basis.1, end) {
        (3, 0, 0, 0) => (
            Prepare,
            Ok(Step::new(task.prepare, "public_journey_prepare", basis, 3)),
        ),
        (3, 0, 1, 0) => (
            Depart,
            Ok(Step::new(task.depart, "public_journey_depart", basis, 2)),
        ),
        (3, 1, 1, 0) => (
            Finish,
            Ok(Step::new(
                task.finish,
                "public_journey_finish",
                (task.result, 0),
                1,
            )),
        ),
        (3, 1, 0, 0) => (
            Stranded,
            Err("已经离开起点，但准备条件不满足，不能直接收尾，也不能假设还能返回。"),
        ),
        (3, 1, _, 1) => (
            AwaitResult,
            Err("面板已有收尾标记，等游戏确认结果，不重复操作。"),
        ),
        _ => return None,
    };
    Some(Plan {
        at: Some(Checkpoint::Journey(position)),
        next,
    })
}

pub(in crate::field_hint) fn explain(
    reason: &str,
    label: &str,
    n: i64,
    choice: &str,
) -> Option<String> {
    let task = match (reason, label) {
        ("public_journey_prepare", "铭牌" | "通行牌") => {
            "第 1/3 阶段：拿到牌再过闸，最后交给管理员，至少还需 3 拍"
        }
        ("public_journey_prepare", _) => {
            "第 1/3 阶段：发车前先验票，再乘支线、换干线，至少还需 3 拍"
        }
        ("public_journey_depart", "铭牌" | "通行牌") => {
            "第 2/3 阶段：已拿到牌，过闸后还要交付，至少还需 2 拍"
        }
        ("public_journey_depart", _) => "第 2/3 阶段：票已验过，乘支线后还要换车，至少还需 2 拍",
        ("public_journey_finish", "交付") => "第 3/3 阶段：已带牌过闸，还没交给管理员",
        ("public_journey_finish", "目的地") => "第 3/3 阶段：已到换乘站，还没到目的地",
        _ => return None,
    };
    Some(format!(
        "{task}。面板上「{label}」是 {n}，可以考虑「{choice}」。"
    ))
}

impl Milestone {
    pub(super) fn transition(self, before: Self) -> &'static str {
        use Milestone::*;
        match (before, self) {
            (_, Stranded) => "出发后的准备条件未通过核对。",
            (_, AwaitResult) => "收尾标记已出现，以游戏结算为准。",
            (Depart | Finish, Prepare) => "准备条件已失效，回到准备阶段。",
            (Finish, Depart) => "位置回到起点，准备条件仍然有效。",
            (Prepare, Depart) => "准备条件已核实，仍在起点。",
            (Depart, Finish) => "已核实位置变化，收尾尚未完成。",
            (a, b) if a == b => "本拍结算后，所处阶段没有变化。",
            _ => "按当前读数重新定位阶段。",
        }
    }
}
