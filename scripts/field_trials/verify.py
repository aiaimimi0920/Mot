"""Run actual Godot on the playable trial rules. No model or network."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from catalog_check import check

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
GAME = ROOT / "games/field_trials"


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--godot", required=True)
    p.add_argument("--seeds", nargs="+", type=int, default=[42, 43, 44, 45])
    args = p.parse_args()
    base = ROOT / "build/field-trials"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(dir=base))
    print(work, flush=True)
    report = {"rule_collisions": check(GAME), "runs": [], "errors": [], "ui_selections": 0}
    for seed in [*args.seeds, None]:
        name = "ui_probe" if seed is None else "probe"
        result = subprocess.run([args.godot, "--headless", "--log-file", str(work / f"{name}-{seed}.log"),
                                 "--path", str(GAME), "--script", str(HERE / f"{name}.gd")],
                                env={**os.environ, "MOT_TRIAL_ROUTES": str(HERE / "routes"), "MOT_TRIAL_SEED": str(seed)},
                                capture_output=True, encoding="utf-8", timeout=60)
        lines = (result.stdout + result.stderr).splitlines()
        report["errors"].extend(s for s in lines if "ERROR:" in s and s != "ERROR: Failed to read the root certificate store.")
        if result.returncode:
            report["errors"].append(f"{name}/{seed}: exit {result.returncode}")
        if seed is None:
            report["ui_selections"] = 100 if "TRIAL_UI 100" in lines else 0
        else:
            report["runs"].extend(json.loads(s[13:]) for s in lines if s.startswith("TRIAL_RESULT "))
    (work/"report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    print(report)
    if (report["rule_collisions"] or report["errors"] or report["ui_selections"] != 100
        or [r["seed"] for r in report["runs"]] != args.seeds
        or any((r["implemented"], r["tested"], r["passed_paths"], r["failures"]) != (100,100,200,[]) for r in report["runs"])):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
