"""Run one isolated Godot + Hub + Agent session per scenario and build."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import re
import subprocess
import uuid

from follow_score import check_matrix, report, report_replay, require

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
SPEC = json.loads((ROOT / "tests/follow_cases.json").read_text(encoding="utf-8"))
CASES = SPEC["cases"]
BUILDS = [*SPEC["history"], "current"]
SIZES = {"base": 20, "dev": 3, "holdout": 6, "bounds": 8}
SUITES = {name: CASES if name == "base" else SPEC[name] for name in SIZES}


def cases_for(manifest):
    name = manifest.get("suite", "base")
    all_cases = sum(SUITES.values(), [])
    require(name in SUITES and all(len(SUITES[k]) == n for k, n in SIZES.items())
            and len(set(all_cases)) == len(all_cases), "invalid scenario set")
    return SUITES[name]


def guid(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{32}", value), "invalid evidence id")
    return value


def receipt(run):
    return (TARGET / f"live-{guid(run)}" / "receipt.json").read_bytes()


def record(build, case, run):
    raw = receipt(run)
    data = json.loads(raw)
    require((data["schema"], data["build"], data["profile"]) == ("mot.follow.v1", build, case),
            f"wrong receipt: {run}")
    return {"build": build, "case": case, "id": run, "sha256": sha256(raw).hexdigest()}


def read_runs(manifest):
    builds = manifest["builds"]
    require(manifest["schema"] == "mot.follow-suite.v1" and isinstance(builds, list)
            and builds and len(set(builds)) == len(builds) and set(builds) <= set(BUILDS),
            "invalid build list")
    cases = cases_for(manifest)
    runs, ids = {}, set()
    for entry in manifest["runs"]:
        build, case, uid = entry["build"], entry["case"], guid(entry["id"])
        key = build, case
        require(build in builds and case in cases and key not in runs and uid not in ids,
                f"duplicate or unknown run: {key}")
        raw = receipt(uid)
        require(sha256(raw).hexdigest() == entry["sha256"], f"receipt changed: {uid}")
        runs[key] = json.loads(raw)
        ids.add(uid)
    return runs


def unchanged(previous, manifest, runs):
    path = TARGET / f"follow-{guid(previous)}.json"
    baseline = json.loads(path.read_text(encoding="utf-8"))
    cases = cases_for(manifest)
    old = read_runs(baseline)
    require(cases_for(baseline) == cases and "current" in baseline["builds"]
            and manifest["builds"] == ["current"], "compare current runs of the same suite")
    check_matrix(old, baseline["builds"], cases, SPEC["history"])
    for key, data in runs.items():
        changed = [k for k in data.keys() | old[key].keys()
                   if k != "exe_sha256" and (k not in data or k not in old[key] or data[k] != old[key][k])]
        require(not changed, f"changed receipt {key}: {sorted(changed)}")
    print(f"unchanged except Agent hash: {len(runs)}/{len(cases)}")


def launch(args, build, case):
    env = dict(os.environ, MOT_TEST_PACE_PROFILE=f"follow-{case}", MOT_TEST_FOLLOW_BUILD=build)
    cmd = ["pwsh", "-NoLogo", "-NoProfile", "-File", "./tests/live.ps1",
           "-ExplicitLoopback", "-HealthyPair", "-PaceUI", "-Release", str(args.release),
           "-Godot", str(args.godot)]
    result = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, encoding="utf-8")
    ids = re.findall(r"^Evidence: .*live-([0-9a-f]{32})$", result.stdout, re.M)
    require(result.returncode == 0 and len(ids) == 1,
            f"exit={result.returncode} evidence={ids} {result.stderr[-700:]}")
    return record(build, case, ids[0])


def save(path, manifest):
    path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


def complete(args, path, manifest):
    prior = read_runs(manifest)
    pending = [(b, c) for c in cases_for(manifest) for b in manifest["builds"] if (b, c) not in prior]
    if not path.exists():
        save(path, manifest)
    failures = []
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        tasks = {pool.submit(launch, args, b, c): (b, c) for b, c in pending}
        for task in as_completed(tasks):
            build, case = tasks[task]
            try:
                entry = task.result()
            except (OSError, ValueError, KeyError) as exc:
                failures.append(f"{build} {case}: {exc}")
                print(f"FAILED {failures[-1]}", flush=True)
                continue
            manifest["runs"].append(entry)
            save(path, manifest)
            print(f"{build} {case}: {entry['id']}", flush=True)
    require(not failures, f"{len(failures)} sessions failed; no score. Retry gaps: --resume {path.stem[7:]}")


def replay(godot, manifest, runs):
    with godot.open("rb") as binary:
        require(file_digest(binary, "sha256").hexdigest().upper() ==
                next(iter(runs.values()))["godot_sha256"], "replay Godot differs from live sessions")
    keys = {entry["id"]: (entry["build"], entry["case"]) for entry in manifest["runs"]}
    # Observed paths alone cannot detect changes on an unplayed branch.
    # The matrix already enforces a single staged script digest for all runs.
    game = ROOT.parents[1] / "games/field_trials"
    snapshot = TARGET / f"live-{next(iter(keys))}" / "game"
    scripts = ["pace_player.gd", "risk_card.gd"]
    if manifest.get("suite", "base") != "base":
        scripts.append("pace_bounds.gd" if manifest["suite"] == "bounds" else "pace_general.gd")
    pairs = [(ROOT / "tests" / s, snapshot / "online" / s) for s in scripts]
    for source, staged in [(game / "world.gd", snapshot / "world.gd"), *pairs]:
        require(source.read_bytes() == staged.read_bytes(), f"replay rules changed: {source}")
    log = TARGET / f"follow-replay-{uuid.uuid4().hex}.log"
    cmd = [str(godot), "--headless", "--path", str(game),
           "--log-file", str(log), "--script", str(ROOT / "tests/follow_replay.gd"), "--",
           manifest.get("suite", "base"), *keys]
    result = subprocess.run(cmd, capture_output=True, encoding="utf-8", timeout=60)
    lines = re.findall(r"^FOLLOW_REPLAY (.+)$", result.stdout, re.M)
    require(result.returncode == 0 and len(lines) == 1 and "SCRIPT ERROR" not in result.stderr + result.stdout,
            f"world replay failed: {log} {result.stderr[-700:]}")
    costs = json.loads(lines[0])
    require(costs.keys() == keys.keys(), "incomplete replay")
    by_case = {keys[uid]: value for uid, value in costs.items()}
    report_replay(runs, manifest["builds"], by_case)
    if manifest.get("suite", "base") != "base" and "current" in manifest["builds"]:
        # These static cards disclose every change. Require exact optimal
        # completion, or an immediate hold when the full game has no solution.
        for case in cases_for(manifest):
            key = "current", case
            best, _ = by_case[key]
            data = runs[key]
            require(len(data["buttons"]) == best and data["outcome"] == ("Won" if best else "Hold"),
                    f"non-optimal decision: {case}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--score", metavar="ID", help="score saved receipts; add --godot to verify offline")
    mode.add_argument("--resume", metavar="ID", help="only run missing sessions in a partial matrix")
    mode.add_argument("--build", nargs="+", choices=BUILDS, default=["current"])
    parser.add_argument("--suite", choices=SUITES, help="new matrix only; default: base")
    parser.add_argument("--unchanged-from", metavar="ID", help="compare all fields except the Agent digest")
    parser.add_argument("--jobs", type=int, choices=range(1, 4), default=3)
    parser.add_argument("--release", type=Path)
    parser.add_argument("--godot", type=Path)
    args = parser.parse_args()
    existing = args.score if args.score is not None else args.resume
    uid = guid(existing) if existing is not None else uuid.uuid4().hex
    path = TARGET / f"follow-{uid}.json"
    print(f"Matrix: {path}", flush=True)
    if args.resume or args.score:
        if args.suite:
            parser.error("saved matrices already specify the suite")
        manifest = json.loads(path.read_text(encoding="utf-8"))
    else:
        manifest = {"schema": "mot.follow-suite.v1", "suite": args.suite or "base",
                    "builds": args.build, "runs": []}
    if not args.score:
        if not (args.release and args.godot):
            parser.error("--release and --godot are required for live sessions")
        args.release, args.godot = args.release.resolve(strict=True), args.godot.resolve(strict=True)
        require((args.release / "GodotDemo/addons").is_dir() and args.godot.is_file(), "missing SDK or Godot")
        require((TARGET / "grant-check/intelligent-hub.exe").is_file(), "missing local Hub")
        if "current" in manifest["builds"]:
            require((TARGET / "debug/mot-companiond.exe").is_file(), "missing current Agent")
        for build in manifest["builds"]:
            if build in SPEC["history"]:
                kit = SPEC["history"][build]
                exe = TARGET / f"test-{guid(kit['id'])}.local-kit" / "mot-companiond.exe"
                with exe.open("rb") as binary:
                    require(file_digest(binary, "sha256").hexdigest().upper() == kit["sha256"],
                            f"wrong kit: {build}")
        complete(args, path, manifest)
    runs = read_runs(manifest)
    report(runs, manifest["builds"], cases_for(manifest), SPEC["history"])
    if args.unchanged_from:
        unchanged(args.unchanged_from, manifest, runs)
    if args.godot:
        replay(args.godot.resolve(strict=True), manifest, runs)


if __name__ == "__main__":
    main()
