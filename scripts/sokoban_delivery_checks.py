"""Independent rule replay for release verification, not an Agent planner."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import zipfile


def check_packaged_sources(release: Path, demo: Path) -> dict:
    """Check the default entry and addon before any import or overlay can hide drift."""
    project = (demo / "project.godot").read_text(encoding="utf-8")
    assert 'run/main_scene="res://scenes/sokoban.tscn"' in project
    with zipfile.ZipFile(release / "godot-plugin-v0.0.1.zip") as archive:
        expected = {
            name: archive.read(name) for name in archive.namelist()
            if name.startswith("addons/g2a_origin/") and not name.endswith("/")
        }
    actual = {
        path.relative_to(demo).as_posix(): path.read_bytes()
        for path in (demo / "addons/g2a_origin").rglob("*") if path.is_file()
    }
    assert expected and actual == expected, "Bundled addon differs from independent plugin"
    manifest = json.loads((release / "release-manifest.json").read_text(encoding="utf-8"))
    hashes = manifest["source_sha256"]
    with zipfile.ZipFile(release / "corresponding-source.zip") as archive:
        assert len(archive.namelist()) == len(hashes) and set(archive.namelist()) == set(hashes)
        for name, digest in hashes.items():
            assert hashlib.sha256(archive.read(name)).hexdigest() == digest, f"Source mismatch: {name}"
    return {"addon_files": len(expected), "source_files": len(hashes), "default_scene": "sokoban.tscn"}


def check_move_records(moves: list[dict], directions: list[str], final: dict) -> None:
    assert len(moves) == len(directions), "Each queue step must have one actual game move"
    assert len({move["execution_id"] for move in moves}) == len(moves)
    assert [move["direction"] for move in moves] == directions
    assert [move["world"]["moves"] for move in moves] == list(range(1, len(moves) + 1))
    assert moves[-1]["world"] == final


def replay_queue(initial: dict, final: dict, ledger_queue: dict) -> list[str]:
    """Reject false wins, illegal moves, missing receipts, and hidden world edits."""
    board = initial["board"]
    assert board and all(len(row) == len(board[0]) for row in board)
    tiles = {(x, y): cell for y, row in enumerate(board) for x, cell in enumerate(row)}
    floors = {pos for pos, cell in tiles.items() if cell != "#"}
    goals = {pos for pos, cell in tiles.items() if cell in ".+*"}
    boxes = {pos for pos, cell in tiles.items() if cell in "$*"}
    players = [pos for pos, cell in tiles.items() if cell in "@+"]
    assert len(players) == 1 and len(boxes) == len(goals) > 0
    position = players[0]
    steps = ledger_queue["queue"]["steps"]
    receipts = ledger_queue["step_receipts"]
    assert ledger_queue["state"] == "completed"
    assert ledger_queue["queue"]["trigger"] == "player_command"
    assert 0 < len(steps) <= 32 and len(receipts) == len(steps)
    directions = []
    pushes = 0
    vectors = {"up": (0, -1), "down": (0, 1), "left": (-1, 0), "right": (1, 0)}
    for index, (step, receipt) in enumerate(zip(steps, receipts)):
        assert step["step_index"] == receipt["step_index"] == index
        assert step["method_id"] == receipt["method_id"] == "#20"
        assert step["actor"] == receipt["actor"] == "player"
        assert receipt["state"] == "succeeded"
        assert set(step["args"]) == {"direction"}
        direction = step["args"]["direction"]
        dx, dy = vectors[direction]
        target = (position[0] + dx, position[1] + dy)
        assert target in floors, "Queue walked through a wall"
        if target in boxes:
            beyond = (target[0] + dx, target[1] + dy)
            assert beyond in floors and beyond not in boxes, "Queue made an illegal push"
            boxes.remove(target)
            boxes.add(beyond)
            pushes += 1
        position = target
        directions.append(direction)
    assert boxes == goals, "Actual action sequence does not solve the board"
    rendered = []
    for y, row in enumerate(board):
        cells = []
        for x in range(len(row)):
            pos = (x, y)
            cell = "#" if pos not in floors else ("." if pos in goals else " ")
            if pos in boxes:
                cell = "*" if pos in goals else "$"
            if pos == position:
                cell = "+" if pos in goals else "@"
            cells.append(cell)
        rendered.append("".join(cells))
    assert final["board"] == rendered, "Game board disagrees with independent queue replay"
    assert final["won"] is True and initial["won"] is False
    assert final["moves"] - initial["moves"] == len(steps)
    assert final["pushes"] - initial["pushes"] == pushes
    return directions
