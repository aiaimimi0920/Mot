"""Entry point: python -m g2a_core.desktop_agent (GUI by default)."""
from __future__ import annotations

import argparse
import math
import os
import time

from .desktop_agent_config import AgentSettings, local_path
from .desktop_agent_controller import AgentController


def run_headless(settings: AgentSettings, *, event_log=None, duration=0.0, stop_file=None) -> int:
    if not math.isfinite(duration) or duration < 0:
        raise ValueError("duration must be finite and nonnegative")
    stop_path = local_path(stop_file) if stop_file else None
    controller = AgentController(settings, event_log=event_log)
    controller.start()
    deadline = time.monotonic() + duration if duration > 0 else None
    try:
        while not controller.done.wait(0.1):
            if (deadline is not None and time.monotonic() >= deadline) or (stop_path and stop_path.exists()):
                controller.stop()
    except KeyboardInterrupt:
        controller.stop()
    finally:
        controller.stop()
        controller.worker.join()
    return 1 if controller.failed or not controller.close_confirmed else 0


def main(argv=None) -> int:
    defaults = AgentSettings()
    parser = argparse.ArgumentParser(description="Mot standalone G2A agent; never starts or approves the Hub")
    parser.add_argument("--headless", action="store_true")
    parser.add_argument("--runtime-file", default=defaults.runtime_file)
    parser.add_argument("--slot", default=defaults.slot)
    parser.add_argument("--planner", choices=("heuristic", "llm"), default="heuristic")
    parser.add_argument("--llm-url", default=defaults.llm_url)
    parser.add_argument("--llm-model", default=defaults.llm_model)
    parser.add_argument("--llm-timeout", type=float, default=defaults.llm_timeout_sec)
    parser.add_argument("--llm-request-profile", choices=("standard", "minimal"),
                        default=defaults.llm_request_profile)
    parser.add_argument("--event-log")
    parser.add_argument("--duration", type=float, default=0.0)
    parser.add_argument("--stop-file")
    args = parser.parse_args(argv)
    settings = AgentSettings(
        runtime_file=args.runtime_file, slot=args.slot, planner=args.planner,
        llm_url=args.llm_url, llm_model=args.llm_model, llm_key=os.environ.get("G2A_LLM_API_KEY", ""),
        llm_timeout_sec=args.llm_timeout,
        llm_request_profile=args.llm_request_profile,
    )
    if args.headless:
        return run_headless(
            settings, event_log=args.event_log, duration=args.duration, stop_file=args.stop_file,
        )
    from .desktop_agent_ui import run_gui

    return run_gui(settings)


if __name__ == "__main__":
    raise SystemExit(main())
