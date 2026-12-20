"""Score observed results, never a predicted suffix or a fixed-player win."""
from collections import Counter
import itertools
import re
from statistics import mean

DRIFT = {"trigger-drift", "trigger-short"}
STALL = {"pair-stall", "pair-tight"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def validate(data, build, case):
    key = f"{build}/{case}"
    require((data["schema"], data["build"], data["profile"], data["seed"]) ==
            ("mot.follow.v1", build, case, 42), f"wrong scenario: {key}")
    require(all(type(data[k]) is int and data[k] == 0 for k in
                ("agent_exit", "game_exit", "remote_moves", "chat_deliveries"))
            and data["hub_cleanup"] == "owned process terminated after clients exited",
            f"side effect or bad teardown: {key}")
    for field in ("exe_sha256", "godot_sha256", "hub_sha256", "fixture_sha256"):
        require(re.fullmatch("[A-F0-9]{64}", data[field]), f"invalid {field}: {key}")
    outcome = data["outcome"]
    require(outcome in ("Won", "Hold", "Lost"), f"unknown result: {key}")
    terminal = "Playing" if outcome == "Hold" else outcome
    frames, asks, clicks = data["frames"], data["observations"], data["buttons"]
    require(all(isinstance(x, list) for x in (frames, asks, clicks)) and
            len(frames) == len(clicks) + 1 and len(asks) == len(clicks) + (outcome == "Hold")
            and data["terminal"] == terminal, f"wrong turn count or result: {key}")
    budget = frames[0]["remaining"]
    require(0 < budget <= 12 and len(clicks) <= budget and frames[0]["status"] == "playing"
            and re.fullmatch("[a-f0-9]{64}", frames[0]["objective"]), f"invalid start: {key}")
    rev = 0
    for i, frame in enumerate(frames):
        status = "playing" if i < len(clicks) else terminal.lower()
        legal = frame["legal"]
        require(frame["turn"] == i and frame["remaining"] == budget - i and
                frame["objective"] == frames[0]["objective"] and frame["status"] == status
                and isinstance(legal, list) and len(legal) == len(set(legal))
                and bool(legal) == (status == "playing") and (status != "playing" or i < budget),
                f"board disagrees at {key}:{i}")
        if status != "playing":
            break
        ask = asks[i]
        first = ask["label"].split("\n", 1)[0].strip()
        require(ask["turn"] == i and ask["rev"] > rev and first, f"stale answer at {key}:{i}")
        rev = ask["rev"]
        if i == len(clicks):
            require(ask["choice"] is None and ask["reason"] is None, f"unplayed offer: {key}")
            break
        clicked = clicks[i]
        quoted = [name for name in legal if f"「{name}」" in first]
        require(quoted == [ask["choice"]] == [clicked["button"]] and ask["reason"]
                and clicked["turn"] == i + 1 and clicked["state"] == frames[i + 1]["state"],
                f"answer/click/settlement mismatch at {key}:{i}")

    # Recovery is only comparable if the disturbance was actually encountered.
    if case in DRIFT:
        require(clicks and clicks[0]["button"] == "快制" and clicks[0]["state"] ==
                {"产": 2, "温": 4, "电": 2}, f"missing heat disturbance: {key}")
    if case in STALL:
        require(len(clicks) >= 2 and all(c["button"] == "青键" and c["state"] ==
                {"暖": 0, "湿": 0} for c in clicks[:2]), f"missing double stall: {key}")


def check_matrix(runs, builds, cases, history):
    require(set(runs) == set(itertools.product(builds, cases)), "incomplete matrix")
    agents, boards, environment = {}, {}, set()
    for (build, case), data in runs.items():
        validate(data, build, case)
        agent = data["exe_sha256"]
        require(agents.setdefault(build, agent) == agent, f"mixed binaries: {build}")
        if build in history:
            require(agent == history[build]["sha256"], f"wrong historical binary: {build}")
        environment.add((data["hub_sha256"], data["godot_sha256"], data["fixture_sha256"]))
        # An identical prefix on the same scenario must reach the exact same board.
        path = ()
        for index, frame in enumerate(data["frames"]):
            if index:
                path += (data["buttons"][index - 1]["button"],)
            require(boards.setdefault((case, path), frame) == frame, f"changed board: {case} {path}")
    require(len(environment) == 1, "mixed games, players, Godot or Hub binaries")
    require(len(set(agents.values())) == len(builds), "duplicate Agent binary across builds")


def counts(group):
    n = Counter(d["outcome"] for d in group)
    return "/".join(str(n[k]) for k in ("Won", "Hold", "Lost"))


def average(group):
    return f"{mean(len(d['buttons']) for d in group):.3f}" if group else "n/a"


def report(runs, builds, cases, history):
    check_matrix(runs, builds, cases, history)
    print("case: outcome/clicks", *builds, sep="\t")
    for case in cases:
        row = [runs[b, case] for b in builds]
        print(case, *(f"{d['outcome']}/{len(d['buttons'])}" for d in row), sep="\t")
    for b in builds:
        group = [runs[b, c] for c in cases]
        wins = [d for d in group if d["outcome"] == "Won"]
        disturbed = [runs[b, c] for c in cases if c in DRIFT | STALL]
        print(f"{b} {group[0]['exe_sha256'][:8]} Won/Hold/Lost={counts(group)} "
              f"win={len(wins)/len(group):.1%} mean_won={average(wins)} "
              f"clicks={sum(len(d['buttons']) for d in group)} "
              f"asks={sum(len(d['observations']) for d in group)} disturbed={counts(disturbed)}")
        for d in group:
            if d["outcome"] == "Hold":
                print("  Hold", d["profile"], d["observations"][-1]["label"].splitlines()[0])
    for size in range(2, len(builds) + 1):
        for subset in itertools.combinations(builds, size):
            common = [c for c in cases if all(runs[b, c]["outcome"] == "Won" for b in subset)]
            print(f"paired wins n={len(common)}", *(f"{b}={average([runs[b, c] for c in common])}"
                                                   for b in subset))


def report_replay(runs, builds, costs):
    # Zero means no completion within the actual game budget, not zero clicks.
    for build in builds:
        playable, won = 0, 0
        missed, live_holds, extra = [], [], []
        for (b, case), (best, after) in sorted(costs.items()):
            if b != build:
                continue
            data = runs[b, case]
            steps = len(data["buttons"])
            outcome = data["outcome"]
            budget = data["frames"][0]["remaining"]
            require(0 <= best <= budget and (after == 0 or 0 < best <= after <= budget),
                    f"invalid finish turns: {b}/{case}")
            if best:
                playable += 1
            if outcome == "Won":
                require(after == steps and best > 0, f"invalid win: {b}/{case}")
                won += 1
                if steps > best:
                    extra.append(f"{case}:+{steps-best}")
            elif after:
                require(outcome == "Hold" and after > steps, f"invalid continuation: {b}/{case}")
                live_holds.append(f"{case}:{steps}->{after}")
            elif best:
                missed.append(case)
        print(f"offline {build}: won/solvable={won}/{playable} "
              f"still_solvable_at_hold={live_holds} lost_route={missed} extra_steps={extra}")
