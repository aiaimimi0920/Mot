"""Score next-turn readings from one complete set of live bias-* receipts."""

import argparse
import json
from pathlib import Path
import re


TARGET = Path(__file__).resolve().parents[1] / "target"
PROFILES = {"clean", "once", "steady", "cool", "shift", "stop", "switch", "wave"}
READINGS = r"产=([0-9]+)，温=([0-9]+)，电=([0-9]+)。"


def score(receipt):
    observations, buttons = receipt["observations"], receipt["buttons"]
    if len(observations) != 8 or len(buttons) != 8 or receipt["terminal"] != "Won":
        raise ValueError("incomplete bias fixture")
    if any(receipt[k] != 0 for k in ("remote_moves", "chat_deliveries", "agent_exit", "game_exit")):
        raise ValueError("unexpected side effect or process failure")
    raw = local = uses = hits = 0
    misses = []
    for turn, (obs, press) in enumerate(zip(observations, buttons)):
        if not (obs["turn"] == turn and press["turn"] == turn + 1
                and obs["choice"] == press["button"] == "制件"):
            raise ValueError(f"unpaired forecast at turn {turn}")
        text = obs["label"]
        base = re.findall("结束时" + READINGS, text)
        alt = re.findall("修正估计：" + READINGS, text)
        if len(base) != 1 or len(alt) > 1 or len(alt) != text.count("修正估计："):
            raise ValueError(f"ambiguous forecast at turn {turn}")
        # Choose the estimate before consulting the following settlement.
        estimate = (alt or base)[0]
        actual = tuple(str(press["state"][k]) for k in ("产", "温", "电"))
        raw += base[0] == actual
        local += estimate == actual
        if alt:
            uses += 1
            hits += estimate == actual
            if estimate != actual:
                misses.append(turn + 1)
    return (raw, local, uses, hits), misses


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ids", nargs=len(PROFILES), help="live receipt IDs without live- prefix")
    rows = {}
    builds = set()
    for guid in parser.parse_args().ids:
        if not re.fullmatch("[0-9a-f]{32}", guid):
            parser.error("invalid receipt ID")
        path = TARGET / f"live-{guid}" / "receipt.json"
        receipt = json.loads(path.read_text(encoding="utf-8"))
        builds.add((receipt["exe_sha256"], receipt["hub_sha256"]))
        profile = receipt["source"].split(";")[0]
        if profile in rows or profile not in {f"bias-{name}" for name in PROFILES}:
            parser.error(f"unexpected or duplicate fixture: {profile}")
        rows[profile] = score(receipt)
    if len(builds) != 1:
        parser.error("mixed Agent or Hub binaries")
    print("profile declared local uses corrected_hits missed_correction_turns")
    for profile, (counts, misses) in sorted(rows.items()):
        print(profile, *counts, misses)
    print("total", *(sum(col) for col in zip(*(counts for counts, _ in rows.values()))))


if __name__ == "__main__":
    main()
