# TC03-derived loopback smoke

From the repository root, point Python at an already imported Mot testbed and an
explicit, trusted MiDot executable:

```powershell
python -B games/mot_testbed/tests/tc03_wire_smoke/run.py --project games/mot_testbed --midot <path-to-MiDot.exe>
```

The harness copies the testbed to a temporary directory and launches one
headless engine process with an allowlisted environment and disposable profile.
The mock binds an OS-assigned localhost port, the Origin callback checks the
engine's exact localhost endpoint, and voice requests receive deterministic
unavailable responses from the same private mock. No microphone, user
credentials, live daemon, or provider is used, and no executable is bundled.
The harness prints executable/source hashes, process logs, and the path to
`receipt.json`. The process has a timeout, and the mock shuts down on exit.

Checks a hint with no movement; one legal right move and idempotent replay;
per-frame board/position and move-count changes without pushing any crate;
Stop retaining the settled board; rapid A→B→A rejecting stale actions and chat;
and exactly one fresh reply. The action label is mandatory: `action_only_ok`
requires the expected right-move label and no new companion-chat signal for
that move. This is a scripted TC03-derived smoke, not all of TC03, a live
decision model, or a claim that Stop alone fences future actions.
