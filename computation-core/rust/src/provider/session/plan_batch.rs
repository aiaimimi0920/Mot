//! Buffer complete steps only. A time limit may end coalescing, never the
//! required wait for a distinguishing step of a previously failed route.
use super::{
    Duration, GoalFence, Instant, PlanOutput, Receiver, RecvTimeoutError, StreamPlanEvent, Value,
    VecDeque,
};
use std::sync::mpsc::TryRecvError;

const CHECK_LIVE: Duration = Duration::from_millis(25);

pub(super) fn window(first: bool, player_opening: bool) -> Duration {
    // Keep a short grace for back-to-back model deltas: an immediate flush can
    // turn one command into two synchronous Hub transactions. Later queues
    // favour throughput; proactive and corrective openings keep their cadence.
    Duration::from_millis(match (first, player_opening) {
        (true, true) => 10,
        (true, false) => 24,
        (false, _) => 130,
    })
}

#[derive(Default)]
pub(super) struct Pending {
    pub(super) steps: VecDeque<Value>,
    pub(super) closed: bool,
    pub(super) done: Option<Result<PlanOutput, String>>,
}

impl Pending {
    pub(super) fn open(&self) -> bool {
        !self.closed && self.done.is_none()
    }

    pub(super) fn accept(&mut self, event: StreamPlanEvent, reply: impl FnOnce(String)) {
        match event {
            StreamPlanEvent::EarlyReply(text) => reply(text),
            StreamPlanEvent::Steps(steps) => self.steps.extend(steps),
            StreamPlanEvent::StepsClosed(steps) => {
                self.steps.extend(steps);
                self.closed = true;
            }
            StreamPlanEvent::Done(result) => self.finish(result),
        }
    }

    fn finish(&mut self, result: Result<PlanOutput, String>) {
        // A failed stream isn't a closing bracket. Don't release an
        // undecided prefix of a previously failed path on disconnect.
        if !self.closed && result.is_err() {
            self.steps.clear();
        }
        self.done = Some(result);
    }

    pub(super) fn disconnected(&mut self) {
        self.finish(Err("ai_stream_worker_disconnected".into()));
    }

    pub(super) fn drain(&mut self, rx: &Receiver<StreamPlanEvent>, mut reply: impl FnMut(String)) {
        while self.done.is_none() {
            match rx.try_recv() {
                Ok(event) => self.accept(event, &mut reply),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.disconnected(),
            }
        }
    }

    /// False yields to the caller's generation/epoch check before waiting again.
    pub(super) fn collect(
        &mut self,
        rx: &Receiver<StreamPlanEvent>,
        fence: &GoalFence,
        waiting_for_branch: usize,
        window: Duration,
        mut reply: impl FnMut(String),
    ) -> bool {
        self.drain(rx, &mut reply);
        if self.done.is_none()
            && (self.steps.is_empty() || (!self.closed && self.steps.len() < waiting_for_branch))
        {
            match rx.recv_timeout(CHECK_LIVE) {
                Ok(event) => self.accept(event, &mut reply),
                Err(RecvTimeoutError::Timeout) => (),
                Err(RecvTimeoutError::Disconnected) => self.disconnected(),
            }
            return false;
        }
        if !self.open() {
            return true;
        }
        let deadline = Instant::now() + window;
        while self.open() && self.steps.len() < 4 {
            if !fence.is_live() {
                return false;
            }
            // A buffered closure can still turn four steps into a single larger
            // closed batch. Don't sleep for it once the batch or time is up.
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left.min(CHECK_LIVE)) {
                Ok(event) => self.accept(event, &mut reply),
                Err(RecvTimeoutError::Timeout) => (),
                Err(RecvTimeoutError::Disconnected) => self.disconnected(),
            }
            self.drain(rx, &mut reply);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc::channel, Arc, Mutex};

    fn live() -> GoalFence {
        let session = super::super::tests::make_session("fixture", 0, super::super::now_ms());
        GoalFence::new(&Arc::new(Mutex::new(session)), 0, 2)
    }

    #[test]
    fn only_player_openings_use_the_short_window() {
        assert_eq!(window(true, true).as_millis(), 10);
        assert_eq!(window(true, false).as_millis(), 24);
        for player in [false, true] {
            assert_eq!(window(false, player).as_millis(), 130);
        }
    }

    #[test]
    fn buffered_closure_and_reply_are_not_split_at_four_steps() {
        let (tx, rx) = channel();
        tx.send(StreamPlanEvent::Steps(vec![Value::Null; 4]))
            .unwrap();
        tx.send(StreamPlanEvent::StepsClosed(vec![Value::Null]))
            .unwrap();
        tx.send(StreamPlanEvent::EarlyReply("ok".into())).unwrap();
        tx.send(StreamPlanEvent::Done(Err("final error".into())))
            .unwrap();
        let mut pending = Pending::default();
        let mut replies = Vec::new();
        assert!(pending.collect(&rx, &live(), 0, Duration::ZERO, |r| replies.push(r)));
        assert!(pending.closed);
        assert_eq!(pending.steps.len(), 5);
        assert_eq!(replies, ["ok"]);
        assert!(matches!(pending.done, Some(Err(e)) if e == "final error"));
    }

    #[test]
    fn short_window_is_not_a_branch_deadline() {
        let (tx, rx) = channel();
        let mut pending = Pending::default();
        tx.send(StreamPlanEvent::Steps(vec![Value::Null])).unwrap();
        assert!(!pending.collect(&rx, &live(), 2, Duration::ZERO, |_| unreachable!()));
        assert!(pending.open());
        tx.send(StreamPlanEvent::StepsClosed(vec![])).unwrap();
        assert!(pending.collect(&rx, &live(), 2, Duration::ZERO, |_| unreachable!()));
        assert_eq!(pending.steps.len(), 1);
        let mut pending = Pending::default();
        tx.send(StreamPlanEvent::Steps(vec![Value::Null])).unwrap();
        drop(tx);
        assert!(pending.collect(&rx, &live(), 2, Duration::ZERO, |_| unreachable!()));
        assert!(pending.steps.is_empty());
        assert!(matches!(pending.done, Some(Err(e)) if e == "ai_stream_worker_disconnected"));
    }
}
