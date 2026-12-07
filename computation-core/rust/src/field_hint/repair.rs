use crate::context::{Frame, Status};
use serde_json::Value;

// Session-local witness, not an action receipt or a persisted achievement.
#[derive(Default)]
pub(crate) struct RepairWatch {
    open: Option<(u64, u64, u64, (i64, i64))>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn visible_repair_requires_two_adjacent_compatible_readings() {
        let f = Frame {
            epoch: 2,
            turn: 1,
            rev: 7,
            status: Status::Playing,
            legal: vec![],
            reason: None,
        };
        let rule = "首拍刺孔后每拍流失一气；堵漏后可以重新充气，满四气方可起浮。";
        let before = json!({"objective":rule,"state":{"孔":1,"起浮":0}});
        let after = json!({"objective":rule,"state":{"孔":0,"起浮":0}});
        let next = Frame {
            turn: 2,
            rev: 8,
            ..f.clone()
        };
        let mut watch = RepairWatch::default();
        assert!(watch.update(&next, &after).is_none());
        for (sample, panel) in [
            (
                Frame {
                    epoch: 3,
                    ..next.clone()
                },
                after.clone(),
            ),
            (
                Frame {
                    turn: 3,
                    ..next.clone()
                },
                after.clone(),
            ),
            (
                Frame {
                    rev: 7,
                    ..next.clone()
                },
                after.clone(),
            ),
            (
                Frame {
                    status: Status::Lost,
                    ..next.clone()
                },
                after.clone(),
            ),
            (next.clone(), json!({"objective":rule,"state":{"起浮":0}})),
            (
                next.clone(),
                json!({"objective":rule.replace('四',"五"),"state":{"孔":0,"起浮":0}}),
            ),
        ] {
            assert!(watch.update(&f, &before).is_none());
            assert!(watch.update(&sample, &panel).is_none());
            assert!(watch.update(&next, &after).is_none());
        }
        assert!(watch.update(&f, &before).is_none());
        assert!(watch.update(&next, &after).is_some());
        assert!(watch.update(&next, &after).is_none());
    }
}
impl RepairWatch {
    pub fn update(&mut self, f: &Frame, t: &Value) -> Option<&'static str> {
        let previous = self.open.take();
        let rule = super::transfer::leak_rule(t["objective"].as_str()?)?;
        if f.status != Status::Playing || t["state"]["起浮"] != 0 {
            return None;
        }
        match t["state"]["孔"].as_u64()? {
            1 => {
                self.open = Some((f.epoch, f.turn, f.rev, rule));
                None
            }
            0 if previous.is_some_and(|(e, b, r, k)| {
                e == f.epoch && b.checked_add(1) == Some(f.turn) && r < f.rev && k == rule
            }) =>
            {
                Some("漏孔从一处变成了零处，这一步稳住了。我们按你的节奏来。")
            }
            _ => None,
        }
    }
}
