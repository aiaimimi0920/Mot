# Mot repository development efficiency

This guidance applies across Mot; follow the stricter module instructions (including `Talk/AGENTS.md`) and all existing contracts and release gates.

- Identify the owning component before exploring: Talk (Rust), intelligent-hub (Go), `computation-core/rust` (provider and companion), `voice-engine/rust`, G2A Python/SDK, game and Godot integration, or another module. Read and modify only the affected source and direct consumers. Batch related files and changes, and reuse the latest verified result.
- For a component-only change, start with its own focused test/typecheck/build in its existing workspace and persistent cache. Test the directly affected integration with its actual interface. Do not routinely invoke `scripts/verify_v0_0_1_all.py`, `scripts/build_releases.py` or a full desktop package for each small edit; use them when required for cross-SDK behavior, a milestone or formal delivery. Never substitute targeted evidence for required full validation.
- Keep heavy builds serialized. Use existing virtual environments, lockfiles and toolchains; no gratuitous dependency reinstalls, clean builds, or disposable Cargo target per task. Godot behavior requires actual Godot evidence when in scope, not merely a synthetic or SDK test.
- Stop once scoped acceptance and mandatory checks pass. Report component, exact tests, and remaining cross-engine/packaging limitations. Do not change SDK formats or release policy to save time.
