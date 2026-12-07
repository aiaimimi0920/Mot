"""Compare rule structure, not titles, coordinates, goal prose, or action labels."""
import re
from collections import defaultdict


def check(game):
    groups = defaultdict(list)
    for path in sorted((game / "levels").glob("*.txt")):
        for row in path.read_text(encoding="utf-8").splitlines():
            if not row:
                continue
            id_, _, _, _, initial, goal, loss, rules = row.split("|")
            fields = {a.split("=")[0]: f"@{i}" for i, a in enumerate(initial.split(","))}
            def structure(s):
                return re.sub(r"[\w]+", lambda m: "#" if m[0].isdigit() else fields.get(m[0], m[0]), s)
            signatures = []
            for rule in rules.split(";"):
                name, guard, effect = rule.split(":")
                if name != "*" and "_" in guard:
                    raise ValueError(f"{id_}: private action availability")
                signatures.append((name == "*", structure(guard), structure(effect)))
            groups[(structure(goal), structure(loss), tuple(sorted(s for s in signatures if not s[0])),
                    tuple(s for s in signatures if s[0]))].append(id_)
    return [ids for ids in groups.values() if len(ids) > 1]
