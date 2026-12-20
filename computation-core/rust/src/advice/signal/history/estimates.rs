//! A break in an observed trend need not be caused by the button itself.
//! Never combine a pre-break dose with a post-break one in the same path.
use super::{Forecast, Sample, Steps, VecDeque};

type Point = (i64, i64);
const INITIAL: usize = 2;
const RELEARN: usize = 3;

impl Sample {
    fn comparable(&self) -> Option<Point> {
        self.measured.filter(|_| self.same_menu)
    }

    pub(super) fn starts_segment(&self, recent: &VecDeque<Sample>) -> bool {
        let Some(net) = self.comparable() else {
            return false;
        };
        for older in recent.iter().rev() {
            let Some(prior) = older.comparable() else {
                break;
            };
            if older.choice == self.choice {
                return prior != net;
            }
            if older.changed {
                break;
            }
        }
        false
    }
}

// Each label has one vector within a segment by construction. An invalid
// reading, menu change or preview is a hard cut, not evidence of a shift.
struct Segment<'a> {
    rows: [(&'a str, Point, usize); super::WINDOW],
    len: usize,
    changed: bool,
}

impl<'a> Segment<'a> {
    fn collect(newest_first: impl Iterator<Item = &'a Sample>) -> Self {
        let mut rows = [("", (0, 0), 0usize); super::WINDOW];
        let mut len = 0usize;
        let mut changed = false;
        for sample in newest_first {
            let Some(net) = sample.comparable() else {
                break;
            };
            if let Some(row) = rows[..len]
                .iter_mut()
                .find(|row| row.0 == sample.choice.as_str())
            {
                debug_assert_eq!(row.1, net);
                row.2 += 1;
            } else if len < super::WINDOW {
                rows[len] = (sample.choice.as_str(), net, 1);
                len += 1;
            }
            if sample.changed {
                changed = true;
                break;
            }
        }
        Self { rows, len, changed }
    }

    fn as_slice(&self) -> &[(&'a str, Point, usize)] {
        &self.rows[..self.len]
    }

    fn retain(&mut self, mut keep: impl FnMut(&(&'a str, Point, usize)) -> bool) {
        let mut out = 0usize;
        for i in 0..self.len {
            if keep(&self.rows[i]) {
                self.rows[out] = self.rows[i];
                out += 1;
            }
        }
        self.len = out;
    }

    fn threshold(&self) -> usize {
        if self.changed {
            RELEARN
        } else {
            INITIAL
        }
    }
}

impl Steps {
    pub(super) fn estimate(&self, legal: &[String]) -> Option<(String, Option<Forecast>)> {
        let reading = self.last.as_ref()?;
        let target = reading.estimate?;
        let last = self.recent.back()?;
        if last.changed {
            // Look back only to explain the miss, never to seed the new plan.
            let prior = Segment::collect(self.recent.iter().rev().skip(1));
            let previous = prior
                .as_slice()
                .iter()
                .find(|&&(name, net, count)| {
                    name == last.choice && count >= prior.threshold() && net != (0, 0)
                })
                .map(|&(_, net, count)| (net, count));
            return Some((
                target.mismatch(&last.choice, last.measured?, previous),
                None,
            ));
        }
        let mut segment = Segment::collect(self.recent.iter().rev());
        let threshold = segment.threshold();
        let count = segment.as_slice().first()?.2;
        segment.retain(|&(_, net, n)| net != (0, 0) && n >= threshold);
        if let Some(report) = target.report(
            segment.as_slice(),
            legal,
            reading.remaining,
            segment.changed,
            self.prior.map(|p| (p, last.choice.as_str())),
        ) {
            return Some(report);
        }
        if !segment.changed {
            return None;
        }
        let name = &last.choice;
        let note = if count < threshold {
            format!("读数变化后，已重新观察「{name}」{count} 次，需要 {threshold} 次一致的整拍变化才能恢复估算。")
        } else {
            format!(
                "「{name}」最近 {count} 次整拍变化一致，但按当前读数和剩余回合还推不出完整路线。"
            )
        };
        Some((note, None))
    }
}
