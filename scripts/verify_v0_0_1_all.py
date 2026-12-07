"""Build current sources and verify the G2A V0.0.1 language matrix.

Unity dispatcher tests are not Unity Editor compatibility or Unreal UBT evidence.
Godot is required for a full language pass; supply --godot or G2A_GODOT_BIN.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))


def run_step(title: str, cmd: list[str], cwd: str) -> None:
    t0 = time.perf_counter()
    print(f"\n=== [{title}] ===", flush=True)
    res = subprocess.run(cmd, cwd=cwd)
    if res.returncode != 0:
        sys.exit(res.returncode)
    print(f"--- [PASS {time.perf_counter() - t0:.2f}s] {title} ---", flush=True)


def verify_godot(binary: str) -> None:
    project = os.path.join(ROOT, "interaction-origin", "gdscript", "demo_project")
    # On Windows the GUI-subsystem executable must be awaited and its logs checked:
    # Godot can exit 0 even if project scripts failed to parse.
    for name, arguments in (
        ("Godot import", ["--editor", "--quit"]),
        ("Godot regression", ["--script", "res://tests/engine_regressions.gd"]),
    ):
        result = subprocess.run(
            [binary, "--headless", "--path", project, *arguments],
            capture_output=True, text=True, encoding="utf-8", errors="strict", timeout=120,
        )
        output = result.stdout + result.stderr
        print(f"\n=== [{name}] ===\n{output}", flush=True)
        expected_injection = 'ERROR: Condition "!is_inside_tree()" is true. Returning: ERR_UNCONFIGURED'
        unexpected_errors = [
            line for line in output.splitlines() if "ERROR:" in line
            and not (name == "Godot regression" and line == expected_injection)
        ]
        if result.returncode != 0 or unexpected_errors or "FAIL:" in output:
            raise RuntimeError(f"{name} failed (exit {result.returncode})")
        if name == "Godot regression" and not any(
            line.startswith("GODOT_REGRESSIONS:") and line.endswith("; PASS")
            for line in output.splitlines()
        ):
            raise RuntimeError("Godot regression emitted no success receipt")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--godot", default=os.environ.get("G2A_GODOT_BIN") or shutil.which("godot"))
    parser.add_argument("--skip-godot", action="store_true", help="Explicitly run an incomplete, SDK-only matrix")
    args = parser.parse_args()
    if not args.godot and not args.skip_godot:
        parser.error("Godot is required: set --godot / G2A_GODOT_BIN, or explicitly use --skip-godot")
    suite_t0 = time.perf_counter()
    hub_dir = os.path.join(ROOT, "intelligent-hub")
    origin_dir = os.path.join(ROOT, "interaction-origin")
    origin_rust_dir = os.path.join(origin_dir, "rust")
    core_dir = os.path.join(ROOT, "computation-core")
    core_go_dir = os.path.join(core_dir, "go")
    cpp_build_dir = os.path.join(origin_dir, "cpp", "build")
    os.makedirs(cpp_build_dir, exist_ok=True)
    cpp_exe = os.path.join(cpp_build_dir, "self_test.exe" if os.name == "nt" else "self_test")
    hub_exe = os.path.join("bin", "intelligent-hub.exe" if os.name == "nt" else "intelligent-hub")

    cpp_cmd = ["g++", "-std=c++17", "-O2", "-Wall", "-Wextra", "-Werror", "cpp/tests/self_test.cpp", "-o", cpp_exe]
    if os.name == "nt":
        cpp_cmd.append("-lws2_32")

    # Phase 1: Build & verify Intelligent Hub binary first (required by live 3-tier E2E suites)
    run_step("1/9 Go Intelligent Hub Unit Tests", ["go", "test", "-v", "./..."], hub_dir)
    run_step("2/9 Go Intelligent Hub Standalone Binary Build", ["go", "build", "-o", hub_exe, "./cmd/intelligent-hub"], hub_dir)

    # One build owner avoids concurrent shared .NET outputs and nested compiler oversubscription.
    parallel_tracks: list[tuple[str, list[tuple[str, list[str], str]]]] = [
        (
            "C++17 Origin Track",
            [
                ("3/9 C++17 Interaction Origin SDK + HTTP Transport Build", cpp_cmd, origin_dir),
                ("3b/9 Execute C++17 Self-Test", [cpp_exe], origin_dir),
            ],
        ),
        (
            "Rust Origin Track",
            [
                ("4/9 Rust Interaction Origin Crate (g2a-origin) Unit & Keep-Alive Tests", ["cargo", "test"], origin_rust_dir),
            ],
        ),
        (
            "C# (.NET 8) Origin & Core Track",
            [
                ("5/9 C# (.NET 8) Interaction Origin Build & Self-Test", ["dotnet", "run", "--project", "csharp/G2A.InteractionOrigin.SelfTest"], origin_dir),
                ("Unity dispatcher logic (not Editor)", ["dotnet", "run", "--project", "csharp/UnityPackage/com.g2a.interaction-origin/Tests~/Dispatcher.SelfTest/Dispatcher.SelfTest.csproj"], origin_dir),
                ("8/9 C# (.NET 8) Computation Core SDK Unit & Live 3-Tier E2E Tests", ["dotnet", "run", "--project", "csharp/G2A.ComputationCore.SelfTest"], core_dir),
            ],
        ),
        (
            "TypeScript & Python Origin + Go Core Track",
            [
                ("TypeScript Origin build", ["node", "scripts/build.mjs"], os.path.join(origin_dir, "typescript")),
                ("TypeScript Core build", ["node", "scripts/build.mjs"], os.path.join(core_dir, "typescript")),
                ("6/9 TypeScript (@g2a/interaction-origin) Node Self-Test", ["node", "typescript/tests/self_test.mjs"], origin_dir),
                ("6b/9 Python Interaction Origin Unit Tests", [sys.executable, "-m", "unittest", "discover", "-s", "python/tests", "-v"], origin_dir),
                ("7/9 Go Computation Core SDK (g2acore) Unit & Live 3-Tier E2E Tests", ["go", "test", "-v", "./..."], core_go_dir),
                ("8b/9 TypeScript (@g2a/computation-core) Node Live 3-Tier E2E Tests", ["node", "typescript/tests/self_test.mjs"], core_dir),
            ],
        ),
    ]

    for name, steps in parallel_tracks:
        print(f"\n=== [{name}] ===", flush=True)
        for title, command, cwd in steps:
            run_step(title, command, cwd)
    if not args.skip_godot:
        verify_godot(args.godot)

    # Phase 3: Full Python Computation Core + 14-Error Conformance + NAT Relay + Polyglot E2E Suite
    run_step(
        "9/9 Python Computation Core + 14-Error Conformance + NAT Relay + Polyglot E2E Suite",
        [sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v"],
        core_dir,
    )

    total_dt = time.perf_counter() - suite_t0
    scope = "SDK MATRIX (Godot explicitly skipped)" if args.skip_godot else "LANGUAGE MATRIX + GODOT HEADLESS"
    print(f"\nG2A V0.0.1 {scope} PASSED in {total_dt:.2f}s; Unity Editor / Unreal UBT remain unverified.", flush=True)


if __name__ == "__main__":
    main()
