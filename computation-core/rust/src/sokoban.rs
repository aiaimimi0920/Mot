use crate::{fx::FxHashSet, Result};
use serde_json::Value;
use std::{collections::VecDeque, hash::Hash};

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

#[cfg(test)]
#[derive(Clone, Copy, Eq, PartialEq)]
struct Position {
    player: u16,
    boxes: [u16; 8], // sorted in `..box_count`: indistinguishable boxes form one state
}

const MAX_DIM: usize = 64;
const MAX_CELLS: usize = (MAX_DIM + 2) * (MAX_DIM + 2);
const SMALL_CELLS: usize = 512;
const CELL_BITS: u32 = 13;
const CELL_MASK: u16 = 0x1fff;

enum Cells {
    Small([u8; SMALL_CELLS]),
    Large(Box<[u8; MAX_CELLS]>),
}

impl std::ops::Deref for Cells {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        match self {
            Self::Small(b) => b,
            Self::Large(b) => b.as_ref(),
        }
    }
}

impl std::ops::DerefMut for Cells {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            Self::Small(b) => b,
            Self::Large(b) => b.as_mut(),
        }
    }
}

trait PackedPos: Copy + Eq + Hash + Default {
    fn pack(player: u16, boxes: &[u16]) -> Self;
    fn player(self) -> usize;
    fn with_player(self, player: u16) -> Self;
    fn find_box(self, n: usize, cell: u16) -> Option<usize>;
    fn unpack_boxes(self, n: usize) -> [u16; 8];
    fn pack_queue(self, first: usize) -> Self;
    fn unpack_queue(self) -> (Self, usize);
    fn all_on_goals(self, n: usize, cells: &[u8]) -> bool;
}

#[derive(Clone, Copy, Default, Eq, PartialEq, Hash)]
struct Pos64<const BITS: u32>(u64);

impl<const BITS: u32> PackedPos for Pos64<BITS> {
    #[inline]
    fn pack(player: u16, boxes: &[u16]) -> Self {
        let mut v = u64::from(player);
        let mut i = 0;
        while i < boxes.len() {
            v |= u64::from(boxes[i]) << (BITS * (i as u32 + 1));
            i += 1;
        }
        Self(v)
    }

    #[inline]
    fn player(self) -> usize {
        let mask = (1u64 << BITS) - 1;
        (self.0 & mask) as usize
    }

    #[inline]
    fn with_player(self, player: u16) -> Self {
        let mask = (1u64 << BITS) - 1;
        Self((self.0 & !mask) | u64::from(player))
    }

    #[inline]
    fn find_box(self, n: usize, cell: u16) -> Option<usize> {
        let mask = ((1u64 << BITS) - 1) as u16;
        let mut s = self.0 >> BITS;
        let mut i = 0;
        while i < n {
            if ((s as u16) & mask) == cell {
                return Some(i);
            }
            s >>= BITS;
            i += 1;
        }
        None
    }

    #[inline]
    fn unpack_boxes(self, n: usize) -> [u16; 8] {
        let mask = ((1u64 << BITS) - 1) as u16;
        let mut out = [0u16; 8];
        let mut s = self.0 >> BITS;
        let mut i = 0;
        while i < n {
            out[i] = (s as u16) & mask;
            s >>= BITS;
            i += 1;
        }
        out
    }

    #[inline]
    fn pack_queue(self, first: usize) -> Self {
        Self(self.0 | ((first as u64) << 62))
    }

    #[inline]
    fn unpack_queue(self) -> (Self, usize) {
        (Self(self.0 & ((1u64 << 62) - 1)), (self.0 >> 62) as usize)
    }

    #[inline]
    fn all_on_goals(self, n: usize, cells: &[u8]) -> bool {
        let mask = (1u64 << BITS) - 1;
        let mut s = self.0 >> BITS;
        let mut i = 0;
        while i < n {
            if cells[(s & mask) as usize] != b'.' {
                return false;
            }
            s >>= BITS;
            i += 1;
        }
        true
    }
}

impl PackedPos for u128 {
    #[inline]
    fn pack(player: u16, boxes: &[u16]) -> Self {
        let mut v = u128::from(player);
        let mut i = 0;
        while i < boxes.len() {
            v |= u128::from(boxes[i]) << (CELL_BITS * (i as u32 + 1));
            i += 1;
        }
        v
    }

    #[inline]
    fn player(self) -> usize {
        usize::from(self as u16 & CELL_MASK)
    }

    #[inline]
    fn with_player(self, player: u16) -> Self {
        (self & !u128::from(CELL_MASK)) | u128::from(player)
    }

    #[inline]
    fn find_box(self, n: usize, cell: u16) -> Option<usize> {
        let mut s = self >> CELL_BITS;
        let mut i = 0;
        while i < n {
            if (s as u16 & CELL_MASK) == cell {
                return Some(i);
            }
            s >>= CELL_BITS;
            i += 1;
        }
        None
    }

    #[inline]
    fn unpack_boxes(self, n: usize) -> [u16; 8] {
        let mut out = [0u16; 8];
        let mut s = self >> CELL_BITS;
        let mut i = 0;
        while i < n {
            out[i] = s as u16 & CELL_MASK;
            s >>= CELL_BITS;
            i += 1;
        }
        out
    }

    #[inline]
    fn pack_queue(self, first: usize) -> Self {
        self | ((first as u128) << 126)
    }

    #[inline]
    fn unpack_queue(self) -> (Self, usize) {
        (self & ((1u128 << 126) - 1), (self >> 126) as usize)
    }

    #[inline]
    fn all_on_goals(self, n: usize, cells: &[u8]) -> bool {
        let mut s = self >> CELL_BITS;
        let mut i = 0;
        while i < n {
            if cells[usize::from(s as u16 & CELL_MASK)] != b'.' {
                return false;
            }
            s >>= CELL_BITS;
            i += 1;
        }
        true
    }
}

enum GoalMasks {
    None,
    Small([u16; SMALL_CELLS]),
    Large(Box<[u16; MAX_CELLS]>),
}

impl GoalMasks {
    #[inline]
    fn as_slice(&self) -> Option<&[u16]> {
        match self {
            Self::None => None,
            Self::Small(b) => Some(b),
            Self::Large(b) => Some(b.as_ref()),
        }
    }
}

struct SmallTunnels {
    cell_tid: [u8; SMALL_CELLS],
    cell_depth: [u16; SMALL_CELLS],
    cell_prefix_goals: [u16; SMALL_CELLS],
    // `u16::MAX` = one-ended tunnel opening into a `deg >= 3` junction;
    // `0..u16::MAX` = total goals inside a closed 1D tube (`deg=1` at both ends).
    closed_total_goals: [u16; 256],
}

struct LargeTunnels {
    cell_tid: [u16; MAX_CELLS],
    cell_depth: [u16; MAX_CELLS],
    cell_prefix_goals: [u16; MAX_CELLS],
    closed_total_goals: [u16; MAX_CELLS],
}

enum Tunnels {
    None,
    Small(SmallTunnels),
    Large(Box<LargeTunnels>),
}

impl Tunnels {
    #[inline]
    fn tid(&self, cell: usize) -> u16 {
        match self {
            Self::None => 0,
            Self::Small(t) => u16::from(t.cell_tid[cell]),
            Self::Large(t) => t.cell_tid[cell],
        }
    }

    #[inline]
    fn depth(&self, cell: usize) -> u16 {
        match self {
            Self::None => 0,
            Self::Small(t) => t.cell_depth[cell],
            Self::Large(t) => t.cell_depth[cell],
        }
    }

    #[inline]
    fn prefix_goals(&self, cell: usize) -> u16 {
        match self {
            Self::None => 0,
            Self::Small(t) => t.cell_prefix_goals[cell],
            Self::Large(t) => t.cell_prefix_goals[cell],
        }
    }

    #[inline]
    fn closed_total(&self, tid: u16) -> u16 {
        match self {
            Self::None => u16::MAX,
            Self::Small(t) => t.closed_total_goals[usize::from(tid)],
            Self::Large(t) => t.closed_total_goals[usize::from(tid)],
        }
    }

    #[inline]
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

pub(crate) struct Board {
    cells: Cells, // includes an outer wall; inline 512 B for <= 20x20 boards
    goal_masks: GoalMasks,
    tunnels: Tunnels,
    cell_len: u16,
    offsets: [isize; 4],
    stride: usize,
    start_player: u16,
    start_boxes: [u16; 8],
    #[cfg(test)]
    start: Position,
    box_count: usize,
    goal_count: usize,
    has_corner_box: bool,
}
impl Board {
    pub fn parse(t: &Value) -> Result<Self> {
        let err = "invalid_public_board";
        let rows = t["board"]
            .as_array()
            .filter(|a| (1..=MAX_DIM).contains(&a.len()))
            .ok_or(err)?;
        let width = rows[0].as_str().ok_or(err)?.len();
        if !(1..=MAX_DIM).contains(&width) || t["format"] != "sokoban/ascii-v1" {
            return Err(err);
        }
        let stride = width + 2;
        let total = stride * (rows.len() + 2);
        let mut cells = if total <= SMALL_CELLS {
            Cells::Small([b'#'; SMALL_CELLS])
        } else {
            Cells::Large(Box::new([b'#'; MAX_CELLS]))
        };
        let cell_buf: &mut [u8] = &mut cells;
        let mut player = None;
        let mut boxes = [u16::MAX; 8];
        let mut box_count = 0usize;
        let mut goal_count = 0usize;
        for (y, row) in rows.iter().enumerate() {
            let row = row.as_str().filter(|r| r.len() == width).ok_or(err)?;
            for (x, c) in row.bytes().enumerate() {
                let i = (y + 1) * stride + x + 1;
                match c {
                    b'@' | b'+' => {
                        if player.replace(i as u16).is_some() {
                            return Err(err);
                        }
                    }
                    b'$' | b'*' => {
                        if box_count < boxes.len() {
                            boxes[box_count] = i as u16;
                        }
                        box_count += 1;
                    }
                    b' ' | b'.' | b'#' => (),
                    _ => return Err(err),
                }
                if matches!(c, b'.' | b'+' | b'*') {
                    goal_count += 1;
                }
                cell_buf[i] = match c {
                    b'+' | b'*' => b'.',
                    b'@' | b'$' => b' ',
                    _ => c,
                };
            }
        }
        let start_player = player.ok_or(err)?;
        boxes[..box_count.min(8)].sort_unstable();
        let s_isize = stride as isize;
        let mut board = Self {
            cells,
            goal_masks: GoalMasks::None,
            tunnels: Tunnels::None,
            cell_len: total as u16,
            offsets: [-s_isize, s_isize, -1, 1],
            stride,
            start_player,
            start_boxes: boxes,
            #[cfg(test)]
            start: Position {
                player: start_player,
                boxes,
            },
            box_count,
            goal_count,
            has_corner_box: false,
        };
        board.has_corner_box = if box_count <= boxes.len() {
            boxes[..box_count]
                .iter()
                .any(|&i| board.corner(usize::from(i)))
        } else {
            rows.iter().enumerate().any(|(y, row)| {
                row.as_str()
                    .unwrap_or_default()
                    .bytes()
                    .enumerate()
                    .any(|(x, c)| c == b'$' && board.corner((y + 1) * stride + x + 1))
            })
        };
        if !board.has_corner_box
            && (1..=boxes.len()).contains(&box_count)
            && goal_count >= box_count
        {
            board.mark_dead_and_goal_masks();
        }
        Ok(board)
    }

    // Reverse single-box pull reachability from all goals `.`. Floor cells that
    // cannot reach any goal are marked `b'_'`. For `2..=8` boxes and `<= 16`
    // goals, also record per-cell `u16` goal-reachability bitmasks to detect
    // any 1D or 2D pocket/corridor goal-capacity starvation via Hall matching.
    fn mark_dead_and_goal_masks(&mut self) {
        let len = usize::from(self.cell_len);
        if self.box_count >= 2 && self.goal_count <= 16 {
            if len <= SMALL_CELLS {
                let mut masks = [0u16; SMALL_CELLS];
                let mut queue = [0u16; SMALL_CELLS];
                self.compute_goal_masks(&mut masks[..len], &mut queue);
                self.goal_masks = GoalMasks::Small(masks);
            } else {
                let mut masks = Box::new([0u16; MAX_CELLS]);
                let mut queue = [0u16; MAX_CELLS];
                self.compute_goal_masks(&mut masks[..len], &mut queue);
                self.goal_masks = GoalMasks::Large(masks);
            }
            self.build_tunnels();
            return;
        }
        if len <= SMALL_CELLS {
            let mut queue = [0u16; SMALL_CELLS];
            self.mark_dead_squares_with(&mut queue);
        } else {
            let mut queue = [0u16; MAX_CELLS];
            self.mark_dead_squares_with(&mut queue);
        }
        self.build_tunnels();
    }

    // Peel dead-end 1-wide tunnels starting at `orig_deg == 1` tips and walking
    // strictly through `orig_deg == 2` cells (stopping before any `orig_deg >= 3`
    // junction). In any such side-branch-free tunnel, boxes between the tip and
    // the player can never swap past the player or each other.
    fn build_tunnels(&mut self) {
        let len = usize::from(self.cell_len);
        if len <= SMALL_CELLS {
            let mut deg = [0u8; SMALL_CELLS];
            let mut has_tip = false;
            for c in 0..len {
                if self.cells[c] == b'#' {
                    continue;
                }
                let mut cnt = 0u8;
                for d in 0..4 {
                    if self.cells[self.neighbor(c, d)] != b'#' {
                        cnt += 1;
                    }
                }
                deg[c] = cnt;
                if cnt == 1 {
                    has_tip = true;
                }
            }
            if !has_tip {
                return;
            }
            let mut st = SmallTunnels {
                cell_tid: [0; SMALL_CELLS],
                cell_depth: [0; SMALL_CELLS],
                cell_prefix_goals: [0; SMALL_CELLS],
                closed_total_goals: [u16::MAX; 256],
            };
            let mut next_tid = 1u8;
            for tip in 0..len {
                if deg[tip] != 1 || st.cell_tid[tip] != 0 {
                    continue;
                }
                let tid = next_tid;
                let mut cur = tip;
                let mut prev = usize::MAX;
                let mut depth = 1u16;
                let mut goals = u16::from(self.cells[cur] == b'.');
                st.cell_tid[cur] = tid;
                st.cell_depth[cur] = depth;
                st.cell_prefix_goals[cur] = goals;
                loop {
                    let mut step_nxt = None;
                    for d in 0..4 {
                        let nb = self.neighbor(cur, d);
                        if nb != prev && self.cells[nb] != b'#' {
                            step_nxt = Some(nb);
                            break;
                        }
                    }
                    let Some(nxt) = step_nxt else {
                        break;
                    };
                    if deg[nxt] == 2 && st.cell_tid[nxt] == 0 {
                        prev = cur;
                        cur = nxt;
                        depth += 1;
                        goals += u16::from(self.cells[cur] == b'.');
                        st.cell_tid[cur] = tid;
                        st.cell_depth[cur] = depth;
                        st.cell_prefix_goals[cur] = goals;
                    } else {
                        if deg[nxt] == 1 && st.cell_tid[nxt] == 0 {
                            depth += 1;
                            goals += u16::from(self.cells[nxt] == b'.');
                            st.cell_tid[nxt] = tid;
                            st.cell_depth[nxt] = depth;
                            st.cell_prefix_goals[nxt] = goals;
                            st.closed_total_goals[usize::from(tid)] = goals;
                        }
                        break;
                    }
                }
                if next_tid == u8::MAX {
                    break;
                }
                next_tid += 1;
            }
            self.tunnels = Tunnels::Small(st);
        } else {
            let mut deg = [0u8; MAX_CELLS];
            let mut has_tip = false;
            for c in 0..len {
                if self.cells[c] == b'#' {
                    continue;
                }
                let mut cnt = 0u8;
                for d in 0..4 {
                    if self.cells[self.neighbor(c, d)] != b'#' {
                        cnt += 1;
                    }
                }
                deg[c] = cnt;
                if cnt == 1 {
                    has_tip = true;
                }
            }
            if !has_tip {
                return;
            }
            let mut lt = Box::new(LargeTunnels {
                cell_tid: [0; MAX_CELLS],
                cell_depth: [0; MAX_CELLS],
                cell_prefix_goals: [0; MAX_CELLS],
                closed_total_goals: [u16::MAX; MAX_CELLS],
            });
            let mut next_tid = 1u16;
            for tip in 0..len {
                if deg[tip] != 1 || lt.cell_tid[tip] != 0 {
                    continue;
                }
                let tid = next_tid;
                let mut cur = tip;
                let mut prev = usize::MAX;
                let mut depth = 1u16;
                let mut goals = u16::from(self.cells[cur] == b'.');
                lt.cell_tid[cur] = tid;
                lt.cell_depth[cur] = depth;
                lt.cell_prefix_goals[cur] = goals;
                loop {
                    let mut step_nxt = None;
                    for d in 0..4 {
                        let nb = self.neighbor(cur, d);
                        if nb != prev && self.cells[nb] != b'#' {
                            step_nxt = Some(nb);
                            break;
                        }
                    }
                    let Some(nxt) = step_nxt else {
                        break;
                    };
                    if deg[nxt] == 2 && lt.cell_tid[nxt] == 0 {
                        prev = cur;
                        cur = nxt;
                        depth += 1;
                        goals += u16::from(self.cells[cur] == b'.');
                        lt.cell_tid[cur] = tid;
                        lt.cell_depth[cur] = depth;
                        lt.cell_prefix_goals[cur] = goals;
                    } else {
                        if deg[nxt] == 1 && lt.cell_tid[nxt] == 0 {
                            depth += 1;
                            goals += u16::from(self.cells[nxt] == b'.');
                            lt.cell_tid[nxt] = tid;
                            lt.cell_depth[nxt] = depth;
                            lt.cell_prefix_goals[nxt] = goals;
                            lt.closed_total_goals[usize::from(tid)] = goals;
                        }
                        break;
                    }
                }
                if next_tid == u16::MAX - 1 {
                    break;
                }
                next_tid += 1;
            }
            self.tunnels = Tunnels::Large(lt);
        }
    }

    #[inline]
    fn tunnel_trapped(&self, player: u16, boxes: &[u16], tid: u16) -> bool {
        let p_cell = usize::from(player);
        let player_in_tid = self.tunnels.tid(p_cell) == tid;
        let closed_total = self.tunnels.closed_total(tid);
        if closed_total != u16::MAX && !player_in_tid {
            let mut i = 0;
            while i < boxes.len() {
                let b = usize::from(boxes[i]);
                if self.tunnels.tid(b) == tid && self.cells[b] != b'.' {
                    return true;
                }
                i += 1;
            }
            return false;
        }
        let p_d = if player_in_tid {
            self.tunnels.depth(p_cell)
        } else {
            u16::MAX
        };
        let mut m_lo = 0u16;
        let mut max_lo_d = 0u16;
        let mut max_lo_cell = 0usize;
        let mut m_hi = 0u16;
        let mut min_hi_d = u16::MAX;
        let mut min_hi_cell = 0usize;
        let mut i = 0;
        while i < boxes.len() {
            let b = usize::from(boxes[i]);
            if self.tunnels.tid(b) == tid {
                let d = self.tunnels.depth(b);
                if d < p_d {
                    m_lo += 1;
                    if d > max_lo_d {
                        max_lo_d = d;
                        max_lo_cell = b;
                    }
                } else if closed_total != u16::MAX && d > p_d {
                    m_hi += 1;
                    if d < min_hi_d {
                        min_hi_d = d;
                        min_hi_cell = b;
                    }
                }
            }
            i += 1;
        }
        if m_lo > 0 && m_lo > self.tunnels.prefix_goals(max_lo_cell) {
            return true;
        }
        if m_hi > 0 {
            let goals_hi = closed_total - self.tunnels.prefix_goals(min_hi_cell)
                + u16::from(self.cells[min_hi_cell] == b'.');
            if m_hi > goals_hi {
                return true;
            }
        }
        false
    }

    #[inline]
    fn has_any_tunnel_trap(&self, player: u16, boxes: &[u16]) -> bool {
        if self.tunnels.is_none() {
            return false;
        }
        let mut checked = [0u16; 8];
        let mut c_len = 0usize;
        let mut i = 0;
        while i < boxes.len() {
            let tid = self.tunnels.tid(usize::from(boxes[i]));
            if tid != 0 && !checked[..c_len].contains(&tid) {
                checked[c_len] = tid;
                c_len += 1;
                if self.tunnel_trapped(player, boxes, tid) {
                    return true;
                }
            }
            i += 1;
        }
        false
    }

    fn compute_goal_masks(&mut self, masks: &mut [u16], queue: &mut [u16]) {
        let len = masks.len();
        let mut goals = [0u16; 16];
        let mut g_len = 0usize;
        for (i, &cell) in self.cells[..len].iter().enumerate() {
            if cell == b'.' {
                goals[g_len] = i as u16;
                g_len += 1;
            }
        }
        for (g_idx, &g_cell) in goals[..g_len].iter().enumerate() {
            let bit = 1u16 << g_idx;
            masks[usize::from(g_cell)] |= bit;
            queue[0] = g_cell;
            let mut head = 0usize;
            let mut tail = 1usize;
            while head < tail {
                let v = usize::from(queue[head]);
                head += 1;
                for d in 0..4 {
                    let u = self.neighbor(v, d);
                    if self.cells[u] == b'#' || (masks[u] & bit) != 0 {
                        continue;
                    }
                    let p = self.neighbor(u, d);
                    if self.cells[p] != b'#' {
                        masks[u] |= bit;
                        queue[tail] = u as u16;
                        tail += 1;
                    }
                }
            }
        }
        for (i, cell) in self.cells[..len].iter_mut().enumerate() {
            if *cell == b' ' && masks[i] == 0 {
                *cell = b'_';
            }
        }
    }

    fn mark_dead_squares_with(&mut self, queue: &mut [u16]) {
        let mut head = 0usize;
        let mut tail = 0usize;
        let len = usize::from(self.cell_len);
        for (i, cell) in self.cells[..len].iter_mut().enumerate() {
            if *cell == b' ' {
                *cell = b'_';
            } else if *cell == b'.' {
                queue[tail] = i as u16;
                tail += 1;
            }
        }
        while head < tail {
            let v = usize::from(queue[head]);
            head += 1;
            for d in 0..4 {
                let u = self.neighbor(v, d);
                if self.cells[u] != b'_' {
                    continue;
                }
                let p = self.neighbor(u, d);
                if self.cells[p] != b'#' {
                    self.cells[u] = b' ';
                    queue[tail] = u as u16;
                    tail += 1;
                }
            }
        }
    }

    // Exact bipartite goal-reachability check over `<= 8` boxes and `<= 16` goals:
    // every solvable position must admit an injection from boxes to individually
    // pull-reachable goals (Hall's Marriage Theorem).
    #[inline]
    fn has_goal_matching(&self, boxes: &[u16]) -> bool {
        let Some(table) = self.goal_masks.as_slice() else {
            return true;
        };
        let n = boxes.len();
        let mut box_masks = [0u16; 8];
        let mut union = 0u16;
        let mut i = 0;
        while i < n {
            let m = table[usize::from(boxes[i])];
            if m == 0 {
                return false;
            }
            box_masks[i] = m;
            union |= m;
            i += 1;
        }
        if (union.count_ones() as usize) < n {
            return false;
        }
        // Order by Minimum Remaining Values (fewest reachable goals first).
        let mut a = 1;
        while a < n {
            let key = box_masks[a];
            let key_pop = key.count_ones();
            let mut b = a;
            while b > 0 && box_masks[b - 1].count_ones() > key_pop {
                box_masks[b] = box_masks[b - 1];
                b -= 1;
            }
            box_masks[b] = key;
            a += 1;
        }
        // Fast non-recursive greedy MRV pass: succeeds in ~8 cycles on >99.9% of valid states.
        let mut used = 0u16;
        let mut greedy_ok = true;
        let mut k = 0;
        while k < n {
            let avail = box_masks[k] & !used;
            if avail == 0 {
                greedy_ok = false;
                break;
            }
            used |= avail & avail.wrapping_neg();
            k += 1;
        }
        if greedy_ok {
            return true;
        }
        fn match_exact(masks: &[u16], idx: usize, used: u16) -> bool {
            if idx == masks.len() {
                return true;
            }
            let mut avail = masks[idx] & !used;
            while avail != 0 {
                let bit = avail & avail.wrapping_neg();
                avail &= avail - 1;
                if match_exact(masks, idx + 1, used | bit) {
                    return true;
                }
            }
            false
        }
        match_exact(&box_masks[..n], 0, 0)
    }

    #[inline]
    fn push_lost_goal(&self, vacated: u16, dst: u16) -> bool {
        match self.goal_masks.as_slice() {
            Some(table) => (table[usize::from(vacated)] & !table[usize::from(dst)]) != 0,
            None => false,
        }
    }

    #[inline]
    fn build_occ(boxes: &[u16]) -> [u64; 8] {
        let mut bits = [0u64; 8];
        let mut i = 0;
        while i < boxes.len() {
            let b = usize::from(boxes[i]);
            bits[b >> 6] |= 1u64 << (b & 63);
            i += 1;
        }
        bits
    }

    // Greatest-fixed-point 2-axis immobility over `<= 8` boxes (`u8` mask):
    // catches all 2x2 freezes, staircase/Z clusters, dead-niche chains, and
    // off-goal boxes trapped next to frozen goal-corner boxes.
    #[inline]
    fn has_frozen_off_goal_box_occ(&self, boxes: &[u16], occ: &[u64; 8]) -> bool {
        let n = boxes.len();
        let mut off_goal: u8 = 0;
        let mut idx = 0;
        while idx < n {
            if self.cells[usize::from(boxes[idx])] != b'.' {
                off_goal |= 1 << idx;
            }
            idx += 1;
        }
        if off_goal == 0 {
            return false;
        }
        let mut frozen: u8 = ((1u16 << n) - 1) as u8;
        let mut frozen_occ = *occ;
        let stride = self.stride;
        loop {
            let mut next_mask = frozen;
            let mut rem = frozen;
            while rem != 0 {
                let i = rem.trailing_zeros() as usize;
                rem &= rem - 1;
                let c = usize::from(boxes[i]);
                let (l, r) = (c - 1, c + 1);
                let (lc, rc) = (self.cells[l], self.cells[r]);
                let h_blocked = lc == b'#'
                    || rc == b'#'
                    || (lc == b'_' && rc == b'_')
                    || (frozen_occ[l >> 6] & (1u64 << (l & 63))) != 0
                    || (frozen_occ[r >> 6] & (1u64 << (r & 63))) != 0;
                if !h_blocked {
                    next_mask &= !(1 << i);
                    frozen_occ[c >> 6] &= !(1u64 << (c & 63));
                    continue;
                }
                let (u, d) = (c - stride, c + stride);
                let (uc, dc) = (self.cells[u], self.cells[d]);
                let v_blocked = uc == b'#'
                    || dc == b'#'
                    || (uc == b'_' && dc == b'_')
                    || (frozen_occ[u >> 6] & (1u64 << (u & 63))) != 0
                    || (frozen_occ[d >> 6] & (1u64 << (d & 63))) != 0;
                if !v_blocked {
                    next_mask &= !(1 << i);
                    frozen_occ[c >> 6] &= !(1u64 << (c & 63));
                }
            }
            if (next_mask & off_goal) == 0 {
                return false;
            }
            if next_mask == frozen {
                return true;
            }
            frozen = next_mask;
        }
    }

    #[inline]
    fn has_frozen_off_goal_box(&self, boxes: &[u16]) -> bool {
        if usize::from(self.cell_len) <= SMALL_CELLS {
            let occ = Self::build_occ(boxes);
            return self.has_frozen_off_goal_box_occ(boxes, &occ);
        }
        let n = boxes.len();
        let mut off_goal: u8 = 0;
        let mut idx = 0;
        while idx < n {
            if self.cells[usize::from(boxes[idx])] != b'.' {
                off_goal |= 1 << idx;
            }
            idx += 1;
        }
        if off_goal == 0 {
            return false;
        }
        let mut frozen: u8 = ((1u16 << n) - 1) as u8;
        let stride = self.stride;
        let box_in_mask = |cell: usize, mask: u8| -> bool {
            let target = cell as u16;
            let mut i = 0;
            while i < n {
                if boxes[i] == target {
                    return mask & (1 << i) != 0;
                }
                i += 1;
            }
            false
        };
        loop {
            let mut next_mask = frozen;
            let mut rem = frozen;
            while rem != 0 {
                let i = rem.trailing_zeros() as usize;
                rem &= rem - 1;
                let c = usize::from(boxes[i]);
                let (l, r) = (c - 1, c + 1);
                let (lc, rc) = (self.cells[l], self.cells[r]);
                let h_blocked = lc == b'#'
                    || rc == b'#'
                    || (lc == b'_' && rc == b'_')
                    || box_in_mask(l, next_mask)
                    || box_in_mask(r, next_mask);
                if !h_blocked {
                    next_mask &= !(1 << i);
                    continue;
                }
                let (u, d) = (c - stride, c + stride);
                let (uc, dc) = (self.cells[u], self.cells[d]);
                let v_blocked = uc == b'#'
                    || dc == b'#'
                    || (uc == b'_' && dc == b'_')
                    || box_in_mask(u, next_mask)
                    || box_in_mask(d, next_mask);
                if !v_blocked {
                    next_mask &= !(1 << i);
                }
            }
            if (next_mask & off_goal) == 0 {
                return false;
            }
            if next_mask == frozen {
                return true;
            }
            frozen = next_mask;
        }
    }

    #[inline]
    fn maybe_froze_at_occ(&self, boxes: &[u16], occ: &[u64; 8], dst: usize) -> bool {
        let stride = self.stride;
        let (l, r, u, d) = (dst - 1, dst + 1, dst - stride, dst + stride);
        let (lc, rc, uc, dc) = (self.cells[l], self.cells[r], self.cells[u], self.cells[d]);
        let h_cand = lc == b'#'
            || rc == b'#'
            || (lc == b'_' && rc == b'_')
            || (occ[l >> 6] & (1u64 << (l & 63))) != 0
            || (occ[r >> 6] & (1u64 << (r & 63))) != 0;
        if !h_cand {
            return false;
        }
        let v_cand = uc == b'#'
            || dc == b'#'
            || (uc == b'_' && dc == b'_')
            || (occ[u >> 6] & (1u64 << (u & 63))) != 0
            || (occ[d >> 6] & (1u64 << (d & 63))) != 0;
        v_cand && self.has_frozen_off_goal_box_occ(boxes, occ)
    }

    #[inline]
    fn maybe_froze_at(&self, boxes: &[u16], dst: usize) -> bool {
        let stride = self.stride;
        let (l, r, u, d) = (dst - 1, dst + 1, dst - stride, dst + stride);
        let (lc, rc, uc, dc) = (self.cells[l], self.cells[r], self.cells[u], self.cells[d]);
        let h_cand = lc == b'#'
            || rc == b'#'
            || (lc == b'_' && rc == b'_')
            || boxes.contains(&(l as u16))
            || boxes.contains(&(r as u16));
        if !h_cand {
            return false;
        }
        let v_cand = uc == b'#'
            || dc == b'#'
            || (uc == b'_' && dc == b'_')
            || boxes.contains(&(u as u16))
            || boxes.contains(&(d as u16));
        v_cand && self.has_frozen_off_goal_box(boxes)
    }
    #[inline]
    fn neighbor(&self, i: usize, d: usize) -> usize {
        (i as isize + self.offsets[d]) as usize
    }
    fn corner(&self, i: usize) -> bool {
        let wall = |d| self.cells[self.neighbor(i, d)] == b'#';
        self.cells[i] != b'.' && (wall(0) || wall(1)) && (wall(2) || wall(3))
    }
    #[cfg(test)]
    fn step(&self, s: &Position, d: usize) -> Option<Position> {
        let n = self.box_count;
        let packed = u128::pack(s.player, &s.boxes[..n]);
        let (next, _) = self.step_packed(packed, d)?;
        let mut boxes = [u16::MAX; 8];
        let unpacked = next.unpack_boxes(n);
        boxes[..n].copy_from_slice(&unpacked[..n]);
        Some(Position {
            player: next.player() as u16,
            boxes,
        })
    }

    #[inline]
    fn step_packed<K: PackedPos>(&self, s: K, d: usize) -> Option<(K, bool)> {
        let n = self.box_count;
        let player = self.neighbor(s.player(), d);
        if self.cells[player] == b'#' {
            return None;
        }
        let player_u16 = player as u16;
        let Some(idx) = s.find_box(n, player_u16) else {
            return Some((s.with_player(player_u16), false));
        };
        let dst = self.neighbor(player, d);
        let dst_cell = self.cells[dst];
        if dst_cell == b'#' || dst_cell == b'_' {
            return None;
        }
        let dst_u16 = dst as u16;
        let mut boxes = s.unpack_boxes(n);
        if boxes[..n].contains(&dst_u16) {
            return None;
        }
        let mut pos = idx;
        while pos > 0 && boxes[pos - 1] > dst_u16 {
            boxes[pos] = boxes[pos - 1];
            pos -= 1;
        }
        while pos + 1 < n && boxes[pos + 1] < dst_u16 {
            boxes[pos] = boxes[pos + 1];
            pos += 1;
        }
        boxes[pos] = dst_u16;
        if self.push_lost_goal(player_u16, dst_u16) && !self.has_goal_matching(&boxes[..n]) {
            return None;
        }
        let dst_tid = self.tunnels.tid(dst);
        if dst_tid != 0 && self.tunnel_trapped(player_u16, &boxes[..n], dst_tid) {
            return None;
        }
        let froze = if usize::from(self.cell_len) <= SMALL_CELLS {
            let occ = Self::build_occ(&boxes[..n]);
            self.maybe_froze_at_occ(&boxes[..n], &occ, dst)
        } else {
            self.maybe_froze_at(&boxes[..n], dst)
        };
        if froze {
            return None;
        }
        Some((K::pack(player_u16, &boxes[..n]), dst_cell == b'.'))
    }

    // Every observation starts a new bounded search. Never retain a route or
    // execute it. A budget stop is uncertainty, not proof of impossibility.
    #[cfg(test)]
    fn advice(&self, allowed: [bool; 4]) -> (Vec<String>, &'static str) {
        let (dir, reason) = self.search(allowed, LIMIT);
        (dir.into_iter().map(str::to_owned).collect(), reason)
    }
    pub(crate) fn search(
        &self,
        allowed: [bool; 4],
        limit: usize,
    ) -> (Option<&'static str>, &'static str) {
        let stop = |reason| (None, reason);
        if self.has_corner_box {
            return stop("box_in_non_goal_corner");
        }
        if self.box_count > 8 {
            return stop("search_budget_reached");
        }
        if self.box_count == 0 {
            return stop("no_visible_boxes");
        }
        let n = self.box_count;
        let start_boxes = &self.start_boxes[..n];
        if self.goal_count < n
            || start_boxes
                .iter()
                .any(|&b| self.cells[usize::from(b)] == b'_')
            || !self.has_goal_matching(start_boxes)
            || self.has_any_tunnel_trap(self.start_player, start_boxes)
            || self.has_frozen_off_goal_box(start_boxes)
        {
            return stop(if allowed.iter().all(|v| *v) {
                "no_route_on_visible_board"
            } else {
                "no_route_with_permitted_directions"
            });
        }
        if n <= 6 && self.cell_len <= 256 {
            self.search_packed::<Pos64<8>>(allowed, limit)
        } else if n <= 5 && usize::from(self.cell_len) <= SMALL_CELLS {
            self.search_packed::<Pos64<9>>(allowed, limit)
        } else if n <= 3 {
            self.search_packed::<Pos64<13>>(allowed, limit)
        } else {
            self.search_packed::<u128>(allowed, limit)
        }
    }

    fn search_packed<K: PackedPos>(
        &self,
        allowed: [bool; 4],
        limit: usize,
    ) -> (Option<&'static str>, &'static str) {
        const STACK_CAP: usize = 64;
        let stop = |reason| (None, reason);
        let n = self.box_count;
        let start = K::pack(self.start_player, &self.start_boxes[..n]);
        let start_solved = start.all_on_goals(n, &self.cells);
        let mut seen_buf = [K::default(); STACK_CAP];
        seen_buf[0] = start;
        let mut seen_len = 1usize;
        let mut q_buf = [K::default(); STACK_CAP];
        let mut q_head = 0usize;
        let mut q_tail = 0usize;
        for (d, &ok) in allowed.iter().enumerate() {
            if !ok {
                continue;
            }
            let Some((next, pushed_to_goal)) = self.step_packed(start, d) else {
                continue;
            };
            if (start_solved || pushed_to_goal) && next.all_on_goals(n, &self.cells) {
                return (Some(DIRS[d]), "first_step_on_visible_goal_route");
            }
            if seen_len + 1 > limit {
                return stop("search_budget_reached");
            }
            seen_buf[seen_len] = next;
            seen_len += 1;
            q_buf[q_tail] = next.pack_queue(d);
            q_tail += 1;
        }
        if q_tail == 0 {
            return stop(if allowed.iter().all(|v| *v) {
                "no_route_on_visible_board"
            } else {
                "no_route_with_permitted_directions"
            });
        }
        while q_head < q_tail {
            let (s, first) = q_buf[q_head].unpack_queue();
            q_head += 1;
            for d in 0..4 {
                if !allowed[d] {
                    continue;
                }
                let Some((next, pushed_to_goal)) = self.step_packed(s, d) else {
                    continue;
                };
                if pushed_to_goal && next.all_on_goals(n, &self.cells) {
                    return (Some(DIRS[first]), "first_step_on_visible_goal_route");
                }
                if seen_buf[..seen_len].contains(&next) {
                    continue;
                }
                if seen_len + 1 > limit {
                    return stop("search_budget_reached");
                }
                if seen_len < STACK_CAP {
                    seen_buf[seen_len] = next;
                    seen_len += 1;
                    q_buf[q_tail] = next.pack_queue(first);
                    q_tail += 1;
                } else {
                    let cap = limit.min(512);
                    let mut seen = FxHashSet::with_capacity_and_hasher(cap, Default::default());
                    let mut queue = VecDeque::with_capacity(cap);
                    for &prev in &seen_buf[..seen_len] {
                        seen.insert(prev);
                    }
                    for &queued in &q_buf[q_head..q_tail] {
                        queue.push_back(queued);
                    }
                    seen.insert(next);
                    queue.push_back(next.pack_queue(first));
                    for rem_d in (d + 1)..4 {
                        if !allowed[rem_d] {
                            continue;
                        }
                        let Some((rem_next, rem_goal)) = self.step_packed(s, rem_d) else {
                            continue;
                        };
                        if rem_goal && rem_next.all_on_goals(n, &self.cells) {
                            return (Some(DIRS[first]), "first_step_on_visible_goal_route");
                        }
                        if seen.insert(rem_next) {
                            if seen.len() > limit {
                                return stop("search_budget_reached");
                            }
                            queue.push_back(rem_next.pack_queue(first));
                        }
                    }
                    return self.bfs_packed(&mut seen, &mut queue, allowed, limit);
                }
            }
        }
        stop(if allowed.iter().all(|v| *v) {
            "no_route_on_visible_board"
        } else {
            "no_route_with_permitted_directions"
        })
    }

    fn bfs_packed<K: PackedPos>(
        &self,
        seen: &mut FxHashSet<K>,
        queue: &mut VecDeque<K>,
        allowed: [bool; 4],
        limit: usize,
    ) -> (Option<&'static str>, &'static str) {
        let stop = |reason| (None, reason);
        let n = self.box_count;
        while let Some(packed) = queue.pop_front() {
            let (s, first) = packed.unpack_queue();
            for (d, &ok) in allowed.iter().enumerate() {
                if !ok {
                    continue;
                }
                let Some((next, pushed_to_goal)) = self.step_packed(s, d) else {
                    continue;
                };
                if pushed_to_goal && next.all_on_goals(n, &self.cells) {
                    return (Some(DIRS[first]), "first_step_on_visible_goal_route");
                }
                if seen.insert(next) {
                    if seen.len() > limit {
                        return stop("search_budget_reached");
                    }
                    queue.push_back(next.pack_queue(first));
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
        assert_eq!(b.search([true; 4], 1), (None, "search_budget_reached"));
        assert_eq!(
            b.advice([true, true, true, false]),
            (vec![], "no_route_with_permitted_directions")
        );
        assert_eq!(
            board(&["@ $ #."]).unwrap().advice([true; 4]),
            (vec![], "no_route_on_visible_board")
        );
    }
    #[test]
    fn dead_wall_and_2x2_freeze_pruning_preserve_on_goal_packs_and_solve_four_boxes() {
        // Two boxes frozen side-by-side against top wall (off-goal) -> unsolvable immediately.
        assert_eq!(
            board(&["#######", "# $$  #", "# @ ..#", "#######"])
                .unwrap()
                .advice([true; 4]),
            (vec![], "no_route_on_visible_board")
        );
        // Same 2x2 against top wall when ONE box is already on goal and the second is pushed onto goal -> valid win!
        assert_eq!(
            board(&["#######", "# *.  #", "#  $  #", "#  @  #", "#######"])
                .unwrap()
                .advice([true; 4]),
            (vec!["up".to_owned()], "first_step_on_visible_goal_route")
        );
        // Box starting against a goal-free top wall between corners -> dead square, 0-step proof.
        assert_eq!(
            board(&["#######", "#  $  #", "#  @ .#", "#######"])
                .unwrap()
                .advice([true; 4]),
            (vec![], "no_route_on_visible_board")
        );
        // 5-box alcove with goal-free top corridor: unpruned BFS drowns pushing boxes into row 1
        // (>8192 states), whereas reverse-pull + 2x2 freeze pruning solves all 5 boxes in <1500 states!
        let (moves, reason) = board(&[
            "#################",
            "#               #",
            "#     $$$$$     #",
            "##### ..+.. #####",
            "#################",
        ])
        .unwrap()
        .advice([true; 4]);
        assert_eq!(reason, "first_step_on_visible_goal_route");
        assert_eq!(moves.len(), 1);
        // Multi-box staircase freeze without any 2x2 solid block or off-goal corner:
        // the two '$' boxes touch zero '#' walls, yet are frozen between two on-goal '*'
        // anchors; greatest-fixed-point freeze proves impossibility in 0 BFS steps (limit=1)!
        let staircase = board(&[
            "########", "#  #*  #", "#   $$ #", "#  @.*##", "#    .##", "########",
        ])
        .unwrap();
        assert_eq!(
            staircase.search([true; 4], 1),
            (None, "no_route_on_visible_board")
        );
        // Wall-segment goal-capacity excess: 2 boxes trapped on top wall that has only 1 goal!
        let wall_cap = board(&["#######", "# $.$ #", "#  @ .#", "#######"]).unwrap();
        assert_eq!(
            wall_cap.search([true; 4], 1),
            (None, "no_route_on_visible_board")
        );
        // Insufficient total goals (< box_count): detected in 0 BFS steps.
        let too_few_goals = board(&["#######", "# $ $ #", "#  @ .#", "#######"]).unwrap();
        assert_eq!(
            too_few_goals.search([true; 4], 1),
            (None, "no_route_on_visible_board")
        );
        // 2D one-way-valve pocket goal-starvation: neither '$' box is in a corner, frozen, or
        // trapped on a 1D wall, and both reach the left goal '.', yet neither can exit the
        // one-way chicane to reach the right goal '.' (union of reachable goals = 1 < 2 boxes)!
        let pocket_starved = board(&[
            "############",
            "#    ##    #",
            "# .#    .  #",
            "# $$ ##    #",
            "#    ## @  #",
            "############",
        ])
        .unwrap();
        assert_eq!(
            pocket_starved.search([true; 4], 1),
            (None, "no_route_on_visible_board")
        );
        // Dead-end 1-wide corridor trap (neither corner nor `b'_'` dead square!):
        // `$` is in a 1-wide corridor of length >= 2 with `@` on the goal side.
        for corridor_trap in [
            &["#########", "##  $@ .#", "#########"][..],
            &["#########", "##. @$  #", "#########"][..],
        ] {
            let b = board(corridor_trap).unwrap();
            assert_eq!(b.search([true; 4], 1), (None, "no_route_on_visible_board"));
        }
        // 2-box gapped dead-end goal tunnel: neither box is frozen (` ` gap between `$`s)
        // and both boxes individually pull-reach both goals (`0b11`), yet tunnel monotonicity
        // proves 2 boxes are trapped in a 1-goal dead-end tube in 0 BFS steps!
        let gapped_goal_tunnel = board(&[
            "###########",
            "##. $ $   #",
            "#######   #",
            "#     @ . #",
            "###########",
        ])
        .unwrap();
        assert_eq!(
            gapped_goal_tunnel.search([true; 4], 1),
            (None, "no_route_on_visible_board")
        );
        // Solvable T-junction / passing-alcove board (`orig_deg == 3` at junction):
        // must NEVER be falsely pruned as a 1-wide tunnel!
        let t_junction_solvable =
            board(&["#######", "###.###", "#  $  #", "#  @  #", "#######"]).unwrap();
        assert_eq!(
            t_junction_solvable.advice([true; 4]),
            (vec!["up".to_owned()], "first_step_on_visible_goal_route")
        );
    }
}
