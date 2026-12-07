//! Retrieval has one ordering constraint: approach or wait, acquire, return.
//! Budget is a lower bound, not a promise of a route through unseen states.
use super::{budget, meter, number, Basis};
use serde_json::Value;

struct Pickup {
    held: Basis,
    take: &'static str,
    back: &'static str,
    before: Option<(&'static str, i64)>, // next step and minimum turns including return
    available: bool,
    time: i64,
}
impl Pickup {
    fn first<'a>(&self, mask: &'a [String]) -> Option<(&'a str, Basis)> {
        let (name, minimum) = match self.held.1 {
            1 => (self.back, 1),
            0 if self.available => (self.take, 2),
            0 => self.before?,
            _ => return None,
        };
        let choice = mask.iter().find(|s| s.as_str() == name)?;
        (self.time >= minimum).then_some((choice.as_str(), self.held))
    }
}
pub(in crate::field_hint) fn select<'a>(
    mask: &'a [String],
    t: &Value,
    text: &str,
) -> Option<Option<(&'a str, Basis)>> {
    if text.starts_with("下探矿井") {
        return Some((|| {
            if text != "下探矿井取样并返回井口。升降篮只能拉一次。" || meter(t, "升降券")? != 1
            {
                return None;
            }
            let depth = meter(t, "深度")?;
            let held = meter(t, "样本")?;
            let take = mask.iter().any(|s| s == "取样");
            if depth == 0 && (held != 0 || take) {
                return None;
            }
            Pickup {
                held: ("样本", held),
                take: "取样",
                back: "拉篮",
                available: take,
                before: Some(("下梯", 3)),
                time: budget(t)?,
            }
            .first(mask)
        })());
    }
    if !text.starts_with("包裹第") {
        return None;
    }
    Some((|| {
        let (arrival, s) = number(text, "包裹第", "拍后才到仓，门卫第")?;
        let (close, s) = number(s, "", "拍关门。提前走不能远程取件。")?;
        let turn = t["turn"].as_i64().filter(|v| (0..=999).contains(v))?;
        let place = meter(t, "位置")?;
        let arrived = meter(t, "到货")?;
        let held = meter(t, "货")?;
        if !s.is_empty()
            || arrival >= close
            || meter(t, "送达")? != 0
            || place > 1
            || arrived != i64::from(turn >= arrival)
            || (held == 1 && (place != 1 || arrived == 0))
        {
            return None;
        }
        let delay = (arrival - turn).max(0);
        let before = if place == 1 {
            ("候车", delay + 2)
        } else {
            ("去仓", delay.max(1) + 2)
        };
        Pickup {
            held: ("货", held),
            take: "取件",
            back: "返程",
            available: place == 1 && arrived == 1,
            before: Some(before),
            time: budget(t)?.min(close - turn - 1),
        }
        .first(mask)
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn ask(rule: &str, t: &Value, mask: &[&str]) -> Option<String> {
        select(
            &mask.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            t,
            rule,
        )
        .unwrap()
        .map(|a| a.0.to_owned())
    }
    #[test]
    fn retrieve_before_spending_the_only_return() {
        let r = "下探矿井取样并返回井口。升降篮只能拉一次。";
        let mut t = json!({"remaining":4,"state":{"深度":7,"升降券":1,"样本":0}});
        let mask = ["拉篮", "取样", "下梯"];
        assert_eq!(ask(r, &t, &mask).as_deref(), Some("取样"));
        assert_eq!(ask(r, &t, &["拉篮", "下梯"]).as_deref(), Some("下梯"));
        assert_eq!(ask(r, &t, &["拉篮"]), None);
        t["state"]["样本"] = json!(1);
        assert_eq!(ask(r, &t, &mask).as_deref(), Some("拉篮"));
        assert_eq!(ask(r, &t, &["取样"]), None);
        t["state"]["升降券"] = Value::Null;
        assert_eq!(ask(r, &t, &mask), None);
    }
    #[test]
    fn disclosed_arrival_and_close_change_the_choice_not_button_order() {
        let r = "包裹第三拍后才到仓，门卫第七拍关门。提前走不能远程取件。";
        let mut t = json!({"remaining":5,"turn":2,"state":{"位置":1,"到货":0,"货":0,"送达":0}});
        let mask = ["返程", "取件", "候车"];
        assert_eq!(ask(r, &t, &mask).as_deref(), Some("候车"));
        assert_eq!(ask(&r.replace("第七", "第五"), &t, &mask), None);
        t["state"]["到货"] = json!(1);
        assert_eq!(ask(r, &t, &mask), None);
        let earlier = r.replace("第三", "第二");
        assert_eq!(ask(&earlier, &t, &mask).as_deref(), Some("取件"));
        assert_eq!(ask(&earlier, &t, &["候车", "返程"]), None);
        t["state"]["货"] = json!(1);
        assert_eq!(ask(&earlier, &t, &mask).as_deref(), Some("返程"));
    }
}
