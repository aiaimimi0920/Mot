use crate::Result;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};

pub(crate) const DIRS: [&str; 4] = ["up", "down", "left", "right"];
pub(crate) const LIMIT: usize = 8192;

pub(crate) fn explanation(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "first_step_on_visible_goal_route" => {
            "根据当前公开棋盘，这一步在一条能把箱子推到目标上的路线上。"
        }
        "box_in_non_goal_corner" => {
            "有个箱子卡在不是目标的墙角，已经推不出来了。这盘我给不了通关提示。"
        }
        "no_route_on_visible_board" => {
            "按当前公开棋盘和推箱规则，我查完了能走到的局面，没有通关路线。"
        }
        "public_board_unavailable" | "no_visible_boxes" => {
            "我看不到足够的棋盘信息，没法判断下一步，也不能说这盘无解。"
        }
        "search_budget_reached" => "我这次没算出可靠的下一步，不代表这盘无解。",
        "no_route_with_permitted_directions" => {
            "用现在获准的方向，我找不到通关路线；这不代表棋盘本身无解。"
        }
        _ => return None,
    })
}

#[derive(Clone, Hash, Eq, PartialEq)]
struct Position {
    player: usize,
    boxes: Vec<usize>, // sorted: indistinguishable boxes form one state
}
pub(crate) struct Board {
    cells: Vec<u8>, // includes an outer wall
    stride: usize,
    start: Position,
}
impl Board {
    pub fn parse(t: &Value) -> Result<Self> {
        let err = "invalid_public_board";
        let rows = t["board"]
            .as_array()
            .filter(|a| (1..=64).contains(&a.len()))
            .ok_or(err)?;
        let width = rows[0].as_str().ok_or(err)?.len();
        if !(1..=64).contains(&width) || t["format"] != "sokoban/ascii-v1" {
            return Err(err);
        }
        let stride = width + 2;
        let mut cells = vec![b'#'; stride * (rows.len() + 2)];
        let mut player = None;
        let mut boxes = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            let row = row.as_str().filter(|r| r.len() == width).ok_or(err)?;
            for (x, c) in row.bytes().enumerate() {
                let i = (y + 1) * stride + x + 1;
                match c {
                    b'@' | b'+' => {
                        if player.replace(i).is_some() {
                            return Err(err);
                        }
                    }
                    b'$' | b'*' => boxes.push(i),
                    b' ' | b'.' | b'#' => (),
                    _ => return Err(err),
                }
                cells[i] = match c {
                    b'+' | b'*' => b'.',
                    b'@' | b'$' => b' ',
                    _ => c,
                };
            }
        }
        Ok(Self {
            cells,
            stride,
            start: Position {
                player: player.ok_or(err)?,
                boxes,
            },
        })
    }
    fn neighbor(&self, i: usize, d: usize) -> usize {
        match d {
            0 => i - self.stride,
            1 => i + self.stride,
            2 => i - 1,
            _ => i + 1,
        }
    }
    fn corner(&self, i: usize) -> bool {
        let wall = |d| self.cells[self.neighbor(i, d)] == b'#';
        self.cells[i] != b'.' && (wall(0) || wall(1)) && (wall(2) || wall(3))
    }
    fn step(&self, s: &Position, d: usize) -> Option<Position> {
        let player = self.neighbor(s.player, d);
        if self.cells[player] == b'#' {
            return None;
        }
        let mut boxes = s.boxes.clone();
        if let Ok(idx) = boxes.binary_search(&player) {
            let dst = self.neighbor(player, d);
            if self.cells[dst] == b'#' || boxes.binary_search(&dst).is_ok() {
                return None;
            }
            boxes[idx] = dst;
            boxes.sort_unstable();
        }
        Some(Position { player, boxes })
    }
    // Every observation starts a new bounded search. Never retain a route or
    // execute it. A budget stop is uncertainty, not proof of impossibility.
    #[cfg(test)]
    fn advice(&self, allowed: [bool; 4]) -> (Vec<String>, &'static str) {
        self.search(allowed, LIMIT)
    }
    pub(crate) fn search(&self, allowed: [bool; 4], limit: usize) -> (Vec<String>, &'static str) {
        let stop = |reason| (Vec::new(), reason);
        if self.start.boxes.iter().any(|&i| self.corner(i)) {
            return stop("box_in_non_goal_corner");
        }
        if self.start.boxes.len() > 8 {
            return stop("search_budget_reached");
        }
        if self.start.boxes.is_empty() {
            return stop("no_visible_boxes");
        }
        let mut seen = HashSet::from([self.start.clone()]);
        let mut queue = VecDeque::from([(self.start.clone(), None)]);
        while let Some((s, first)) = queue.pop_front() {
            for d in 0..4 {
                if !allowed[d] {
                    continue;
                }
                let Some(next) = self.step(&s, d) else {
                    continue;
                };
                if next.boxes.iter().any(|&i| self.corner(i)) {
                    continue;
                }
                let first = first.unwrap_or(d);
                if next.boxes.iter().all(|&i| self.cells[i] == b'.') {
                    return (
                        vec![DIRS[first].to_owned()],
                        "first_step_on_visible_goal_route",
                    );
                }
                if seen.insert(next.clone()) {
                    if seen.len() > limit {
                        return stop("search_budget_reached");
                    }
                    queue.push_back((next, Some(first)));
                }
            }
        }
        stop(if allowed.iter().all(|v| *v) {
            "no_route_on_visible_board"
        } else {
            "no_route_with_permitted_directions"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn board(rows: &[&str]) -> Result<Board> {
        Board::parse(&json!({"format":"sokoban/ascii-v1","board":rows}))
    }
    #[test]
    fn public_geometry_only() {
        let b = board(&[" @$."]).unwrap();
        assert_eq!(b.advice([true; 4]).0, ["right"]);
        assert!(b.step(&b.start, 0).is_none());
        let blocked = board(&["#@$$ "]).unwrap();
        assert!(blocked.step(&blocked.start, 3).is_none());
        assert!(board(&["@+"]).is_err());
    }
    #[test]
    fn stop_distinguishes_deadlock_permissions_and_budget() {
        assert_eq!(
            board(&["$ @."]).unwrap().advice([true; 4]),
            (vec![], "box_in_non_goal_corner")
        );
        let b = board(&["@ $ ."]).unwrap();
        assert_eq!(b.search([true; 4], 1), (vec![], "search_budget_reached"));
        assert_eq!(
            b.advice([true, true, true, false]),
            (vec![], "no_route_with_permitted_directions")
        );
        assert_eq!(
            board(&["@ $ #."]).unwrap().advice([true; 4]),
            (vec![], "no_route_on_visible_board")
        );
    }
}
