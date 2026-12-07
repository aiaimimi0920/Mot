"""Deterministic, bounded Sokoban reference planner; never executes game moves."""
from __future__ import annotations

import re
from collections import deque
from dataclasses import dataclass

from .llm_planner import OpenAICompatibleLLMPlanner
from .schemas import CapabilityEntry, PlanDecision, ProjectedContext, QueueStep

MAX_BOARD_SIDE = 16
MAX_SEARCH_STATES = 50000
MAX_PLAN_STEPS = 32
DIRECTIONS = (("up", 0, -1), ("right", 1, 0), ("down", 0, 1), ("left", -1, 0))
SYMBOLS = frozenset("# .@+$*")
State = tuple[int, tuple[int, ...]]


class SokobanBlocked(ValueError):
    """Only fixed, non-sensitive explanations cross the planner boundary."""


@dataclass(frozen=True)
class Board:
    initial: State
    goals: frozenset[int]
    neighbors: dict[int, dict[str, int]]

    def dead_corner(self, position: int) -> bool:
        adjacent = self.neighbors[position]
        return (
            position not in self.goals
            and ("up" not in adjacent or "down" not in adjacent)
            and ("left" not in adjacent or "right" not in adjacent)
        )


def parse_board(raw: object) -> Board:
    if not isinstance(raw, dict) or raw.get("format") != "sokoban/ascii-v1":
        raise SokobanBlocked("推箱子状态缺失或格式不支持。")
    rows = raw.get("board")
    if (
        type(rows) is not list or not 1 <= len(rows) <= MAX_BOARD_SIDE
        or any(type(row) is not str for row in rows)
        or not 1 <= len(rows[0]) <= MAX_BOARD_SIDE
        or any(len(row) != len(rows[0]) for row in rows)
    ):
        raise SokobanBlocked("棋盘必须是最大 16×16 的非空矩形字符串数组。")
    if any(character not in SYMBOLS for row in rows for character in row):
        raise SokobanBlocked("棋盘包含不支持的符号。")
    if (
        any(type(raw.get(key)) is not int or raw[key] < 0 for key in ("moves", "pushes"))
        or raw["pushes"] > raw["moves"] or type(raw.get("won")) is not bool
    ):
        raise SokobanBlocked("推箱子计数或胜利状态无效。")
    width, height = len(rows[0]), len(rows)
    cells = "".join(rows)
    players = [index for index, symbol in enumerate(cells) if symbol in "@+"]
    boxes = tuple(index for index, symbol in enumerate(cells) if symbol in "$*")
    goals = frozenset(index for index, symbol in enumerate(cells) if symbol in ".+*")
    if len(players) != 1 or not boxes or len(boxes) != len(goals):
        raise SokobanBlocked("棋盘必须有一名玩家，且非零箱子数与目标数相等。")
    if raw["won"] != (frozenset(boxes) == goals):
        raise SokobanBlocked("胜利标记与实际箱子位置不一致。")
    floors = {index for index, symbol in enumerate(cells) if symbol != "#"}
    neighbors = {}
    for position in floors:
        x, y = position % width, position // width
        neighbors[position] = {
            direction: (y + dy) * width + x + dx
            for direction, dx, dy in DIRECTIONS
            if 0 <= x + dx < width and 0 <= y + dy < height
            and (y + dy) * width + x + dx in floors
        }
    return Board((players[0], boxes), goals, neighbors)


def solve_board(board: Board, allowed_directions: tuple[str, ...]) -> list[str]:
    initial = board.initial
    if frozenset(initial[1]) == board.goals:
        return []
    if any(board.dead_corner(position) for position in initial[1]):
        raise SokobanBlocked("棋盘存在无法移出的非目标角落箱子。")
    frontier = deque([(initial, 0)])
    parents: dict[State, tuple[State, str] | None] = {initial: None}
    depth_limited = False
    while frontier:
        state, depth = frontier.popleft()
        if depth >= MAX_PLAN_STEPS:
            depth_limited = True
            continue
        player, boxes = state
        for direction in allowed_directions:
            next_player = board.neighbors[player].get(direction)
            if next_player is None:
                continue
            next_boxes = boxes
            if next_player in boxes:
                destination = board.neighbors[next_player].get(direction)
                if destination is None or destination in boxes or board.dead_corner(destination):
                    continue
                next_boxes = tuple(sorted(destination if box == next_player else box for box in boxes))
            successor = (next_player, next_boxes)
            if successor in parents:
                continue
            if len(parents) >= MAX_SEARCH_STATES:
                raise SokobanBlocked("已达到固定搜索状态预算，未找到完整解；不会执行部分路线。")
            parents[successor] = (state, direction)
            if frozenset(next_boxes) == board.goals:
                path = []
                cursor = successor
                while parents[cursor] is not None:
                    previous, move = parents[cursor]
                    path.append(move)
                    cursor = previous
                return list(reversed(path))
            frontier.append((successor, depth + 1))
    if depth_limited:
        raise SokobanBlocked("32 步以内未找到完整解；不会截断路线执行。")
    raise SokobanBlocked("在当前棋盘和可用方向下未找到解，可能存在死锁。")


def _movement_capability(capabilities: list[CapabilityEntry], context: ProjectedContext):
    matches = [cap for cap in capabilities if cap.name == "sokoban_move"]
    if len(matches) != 1:
        raise SokobanBlocked("缺少唯一的 sokoban_move 能力，无法安全规划。")
    capability = matches[0]
    grants = [
        grant for grant in context.active_methods
        if grant.method_id == capability.method_id and grant.actor == "player"
    ]
    if (
        "player" not in capability.permitted_actors or len(grants) != 1
        or grants[0].readiness != "ready" or capability.default_policy == "deny"
    ):
        raise SokobanBlocked("当前没有 ready 的玩家推箱子移动授权。")
    schema = capability.params_schema
    properties = schema.get("properties")
    direction_schema = properties.get("direction") if isinstance(properties, dict) else None
    enum = direction_schema.get("enum") if isinstance(direction_schema, dict) else None
    supported = {name for name, _, _ in DIRECTIONS}
    if (
        not isinstance(direction_schema, dict) or direction_schema.get("type") != "string"
        or type(enum) is not list or not enum
        or any(type(value) is not str or value not in supported for value in enum)
        or len(set(enum)) != len(enum)
    ):
        raise SokobanBlocked("移动能力必须提供合法的 direction 字符串枚举。")
    try:
        directions = tuple(
            name for name, _, _ in DIRECTIONS
            if name in enum and OpenAICompatibleLLMPlanner._validate_object_schema({"direction": name}, schema)
        )
    except (TypeError, ValueError, OverflowError):
        raise SokobanBlocked("移动能力的参数契约无效。") from None
    if not directions:
        raise SokobanBlocked("移动能力参数契约不允许任何受支持的方向。")
    return capability, directions


def plan_sokoban(capabilities: list[CapabilityEntry], context: ProjectedContext) -> PlanDecision | None:
    """None means another game genre; an idle Sokoban context never falls through."""
    if "sokoban" not in context.state_brief and not any(cap.name == "sokoban_move" for cap in capabilities):
        return None
    command = (context.player_command or "").lower()
    if not ("推箱" in command or "箱子" in command or re.search(r"\b(?:sokoban|solve)\b", command)):
        return PlanDecision()
    try:
        board = parse_board(context.state_brief.get("sokoban"))
        if frozenset(board.initial[1]) == board.goals:
            return PlanDecision(reply_text="棋盘已经完成，无需移动。")
        capability, directions = _movement_capability(capabilities, context)
        path = solve_board(board, directions)
        return PlanDecision(
            intent_summary=f"参考规则根据实际棋盘求得完整推箱子路径，共 {len(path)} 步",
            goal_status="completed",
            planned_steps=[
                QueueStep(index, capability.method_id, "player", {"direction": direction})
                for index, direction in enumerate(path)
            ],
            reply_text=f"已根据当前棋盘规划 {len(path)} 步完整路线；将通过 Hub 请求执行，等待游戏实际回执。",
        )
    except SokobanBlocked as error:
        return PlanDecision(goal_status="blocked", reply_text=str(error))
