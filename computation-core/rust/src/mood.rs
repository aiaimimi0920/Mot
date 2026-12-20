use crate::{
    context::{Frame, Status},
    strict, Result,
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Cue {
    Welcome,
    Progress,
    Retry,
    Win,
    AdviceStop(&'static str),
}
#[derive(Clone, Copy, PartialEq)]
pub enum Voice {
    NotAuthorized,
    Quiet,
    Warm,
}
impl Cue {
    fn words(self) -> (&'static str, [&'static str; 2]) {
        match self {
            Self::AdviceStop(reason) => (
                reason,
                [crate::sokoban::explanation(reason).expect("known stop"); 2],
            ),
            Self::Welcome => (
                "first_public_view",
                [
                    "我来陪你看这一局。先看看现在能做什么。",
                    "先不急着走，我们看看眼前的选择。",
                ],
            ),
            Self::Progress => (
                "public_turn_advanced",
                [
                    "又走了一步。看看现在多了哪些选择？",
                    "这一步走完了，我们看看接下来的局面。",
                ],
            ),
            Self::Retry => (
                "public_loss",
                [
                    "这次没过。想再试一遍，还是先歇一会儿？",
                    "这局可以先放下；想再试时，我们换个走法。",
                ],
            ),
            Self::Win => (
                "public_win",
                [
                    "过关了！刚才这几步走到了终点。",
                    "这一局拿下了！要不要一起回顾最后一步？",
                ],
            ),
        }
    }
}
/// Loopback ranker receives only a public cue, never actions or player text.
/// A hard total deadline bounds connect, write and the entire reply.
pub struct Ranker(pub SocketAddr);
/// Trusted local adapters can rank two fixed phrases, never return text or actions.
pub trait CompanionModel {
    fn pick(&self, cue: &str) -> Option<usize>;
}
impl CompanionModel for Ranker {
    fn pick(&self, cue: &str) -> Option<usize> {
        if !self.0.ip().is_loopback() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(180);
        let mut s =
            TcpStream::connect_timeout(&self.0, deadline.saturating_duration_since(Instant::now()))
                .ok()?;
        s.set_write_timeout(Some(deadline.checked_duration_since(Instant::now())?))
            .ok()?;
        writeln!(s, "{}", json!({"cue":cue,"variants":2})).ok()?;
        let mut reader = BufReader::new(s);
        let mut buf = Vec::new();
        loop {
            reader
                .get_ref()
                .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
                .ok()?;
            let bytes = reader.fill_buf().ok()?;
            if bytes.is_empty() {
                return None;
            }
            let end = bytes.iter().position(|b| *b == b'\n');
            let n = end.unwrap_or(bytes.len());
            if buf.len() + n > 96 {
                return None;
            }
            buf.extend_from_slice(&bytes[..n]);
            if end.is_some() {
                break;
            }
            reader.consume(n);
        }
        let v = strict(std::str::from_utf8(&buf).ok()?).ok()?;
        if v.as_object()?.len() != 1 {
            return None;
        }
        v["variant"].as_u64().filter(|i| *i < 2).map(|i| i as usize)
    }
}
#[derive(Default)]
pub struct Round {
    history: VecDeque<(Frame, Option<Cue>)>,
    last: Option<(Cue, Instant, usize)>,
    explained_stop: bool,
    model_retry_after: Option<Instant>,
}
impl Round {
    pub fn current(&self) -> Option<&Frame> {
        self.history.back().map(|x| &x.0)
    }
    pub fn suggestion(&self) -> Option<(&str, &'static str)> {
        self.suggestion_for(self.current()?)
    }
    pub(crate) fn suggestion_for<'a>(&self, f: &'a Frame) -> Option<(&'a str, &'static str)> {
        if let Some(reason) = f.reason {
            return f.legal.first().map(|s| (s.as_str(), reason));
        }
        if let Some((p, _)) = self
            .history
            .iter()
            .rev()
            .nth(usize::from(self.current() == Some(f)))
            .filter(|(p, _)| p.epoch == f.epoch && p.turn.checked_add(1) == Some(f.turn))
        {
            if let Some(s) = f.legal.iter().find(|s| !p.legal.contains(s)) {
                return Some((s, "newly_available_choice"));
            }
        }
        f.legal
            .first()
            .map(|s| (s.as_str(), "first_current_legal_choice"))
    }
    pub(crate) fn validate(&self, f: &Frame) -> Result<()> {
        if self.current().is_some_and(|old| {
            f.epoch < old.epoch
                || (f.epoch == old.epoch
                    && (f.turn < old.turn || f.rev < old.rev || (f.rev == old.rev && f != old)))
        }) {
            return Err("stale_context");
        }
        Ok(())
    }
    pub fn observe(
        &mut self,
        f: Frame,
        now: Instant,
        voice: Voice,
        prior_win: bool,
        model: Option<&dyn CompanionModel>,
    ) -> Result<Value> {
        self.observe_cow(Cow::Owned(f), now, voice, prior_win, model)
    }

    pub(crate) fn observe_ref(
        &mut self,
        f: &Frame,
        now: Instant,
        voice: Voice,
        prior_win: bool,
        model: Option<&dyn CompanionModel>,
    ) -> Result<Value> {
        self.observe_cow(Cow::Borrowed(f), now, voice, prior_win, model)
    }

    fn observe_cow(
        &mut self,
        f: Cow<'_, Frame>,
        now: Instant,
        voice: Voice,
        prior_win: bool,
        model: Option<&dyn CompanionModel>,
    ) -> Result<Value> {
        let f_ref = f.as_ref();
        self.validate(f_ref)?;
        if let Some(old) = self.current() {
            if *f_ref == *old {
                return Ok(Value::Null);
            }
            // A lease/availability refresh with identical public content isn't
            // a new turn. Keep the adjacent frame that explains a new choice.
            if old.epoch == f_ref.epoch
                && old.turn == f_ref.turn
                && old.status == f_ref.status
                && old.legal == f_ref.legal
                && old.reason == f_ref.reason
            {
                self.history.back_mut().expect("current frame").0.rev = f_ref.rev;
                return Ok(Value::Null);
            }
            if f_ref.epoch != old.epoch {
                *self = Self::default();
            }
        }
        if !f_ref.legal.is_empty() {
            self.explained_stop = false;
        }
        let stop = f_ref
            .reason
            .filter(|r| f_ref.legal.is_empty() && crate::sokoban::explanation(r).is_some());
        let prev = self.history.back().map(|entry| &entry.0);
        let cue = match f_ref.status {
            Status::Playing if stop.is_some() || self.explained_stop => {
                stop.filter(|_| !self.explained_stop).map(Cue::AdviceStop)
            }
            Status::Won if witnessed(prev, f_ref) => Some(Cue::Win),
            Status::Lost if witnessed(prev, f_ref) => Some(Cue::Retry),
            Status::Playing if prev.is_none() => Some(Cue::Welcome),
            Status::Playing if prev.is_some_and(|p| p.turn.checked_add(1) == Some(f_ref.turn)) => {
                Some(Cue::Progress)
            }
            _ => None,
        };
        let speak = cue.filter(|c| {
            (voice == Voice::Warm
                || (voice == Voice::Quiet && prev.is_some() && matches!(c, Cue::Win | Cue::Retry)))
                && self.last.is_none_or(|(last, t, _)| {
                    let critical =
                        matches!(c, Cue::Win | Cue::Retry | Cue::AdviceStop(_)) && *c != last;
                    critical || now.saturating_duration_since(t) >= Duration::from_secs(12)
                })
        });
        let mut msg = Value::Null;
        if let Some(c) = speak {
            let (reason, words) = c.words();
            let pick = if let Some(m) = model.filter(|_| {
                voice == Voice::Warm
                    && !matches!(c, Cue::AdviceStop(_))
                    && self.model_retry_after.is_none_or(|t| now >= t)
            }) {
                match m.pick(reason).filter(|i| *i < 2) {
                    Some(n) => {
                        self.model_retry_after = None;
                        n
                    }
                    None => {
                        self.model_retry_after = now.checked_add(Duration::from_secs(60));
                        0
                    }
                }
            } else {
                0
            };
            let pick = if self.last.is_some_and(|(last, _, i)| last == c && i == pick) {
                1 - pick
            } else {
                pick
            };
            let line = match (c, voice) {
                (Cue::Win, Voice::Quiet) => "过关了！",
                (Cue::Retry, Voice::Quiet) => "这局先歇一下也好。",
                (Cue::Welcome, _) if prior_win => "上次一起过了关。这次也按你的节奏来。",
                (Cue::Win, _) if prev.is_none() => "看到这局已经过关了。",
                (Cue::Win, _)
                    if prev
                        .is_some_and(|p| p.reason == Some("first_step_on_visible_goal_route")) =>
                {
                    "最后一个箱子也到位了！这一关过了。"
                }
                (Cue::Retry, _) if prev.is_none() => "这局已经结束了。不着急开始下一局。",
                (Cue::Progress, _)
                    if f_ref.reason.is_none()
                        && prev
                            .is_some_and(|p| f_ref.legal.iter().any(|s| !p.legal.contains(s))) =>
                {
                    [
                        "现在多了一个可选走法。你来决定要不要试。",
                        "刚才那一步之后，有了新的选择。",
                    ][pick]
                }
                _ => words[pick],
            };
            msg = json!({"reason":reason,"text":line,"source":"simulated_companion"});
            self.last = Some((c, now, pick));
            if matches!(c, Cue::AdviceStop(_)) {
                self.explained_stop = true;
            }
        }
        if self.history.len() == 16 {
            self.history.pop_front();
        }
        self.history.push_back((f.into_owned(), speak));
        Ok(msg)
    }
}
fn witnessed(prev: Option<&Frame>, current: &Frame) -> bool {
    prev.is_none_or(|p| p.status == Status::Playing && current.turn.saturating_sub(p.turn) <= 1)
}
