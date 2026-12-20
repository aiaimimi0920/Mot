"""Offline, deterministic test player. No game files, route fixtures or model access."""
import json
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "computation-core/src"))
from g2a_core.core_sdk import CoreSDK
from g2a_core.desktop_agent_config import discover_hub


def main():
    pair = discover_hub(sys.argv[1])
    sdk = CoreSDK(allow_loopback=True)
    sdk.connect(pair.core_url, pair.core_token, "slot-field-trials",
                requested_scope={"allow_chat": False})
    try:
        for turn in range(3):
            deadline = time.monotonic() + 8
            while True:
                ctx = sdk.pull_context_if_due() or sdk.latest_context
                if ctx is None:
                    if time.monotonic() >= deadline:
                        raise RuntimeError("No context")
                    time.sleep(.1)
                    continue
                obs = ctx.state_brief["trial"]
                if obs["turn"] == turn:
                    break
                if time.monotonic() >= deadline:
                    raise RuntimeError("Missing fresh trial observation")
                time.sleep(.2)
            assert obs["id"] == "01-01"
            if turn == 2:
                assert obs["status"] == "won" and obs["state"]["体力"] == 2
                print("TRIAL_FINAL " + json.dumps(obs), flush=True)
                break
            action = "过桥" if obs["state"]["索桥"] else "固定索桥"
            assert action in obs["legal"]
            receipt = sdk.build_queue(ctx).add_step("#40", "player", {"choice": action}).submit_and_wait()
            assert receipt and receipt.queue_state == "completed" and len(receipt.step_receipts) == 1 and receipt.step_receipts[0].state == "succeeded", receipt
            effect = receipt.step_receipts[0].effect_summary or {}
            applied_turn = effect.get("turn")
            if type(applied_turn) is not int or applied_turn != turn + 1:
                raise RuntimeError(f"Queue did not confirm the expected game turn {turn + 1}")
            print("TRIAL_RECEIPT " + json.dumps({
                "queue": receipt.queue_id, "state": receipt.queue_state,
                "choice": action, "applied_turn": applied_turn,
            }, ensure_ascii=False), flush=True)
    finally:
        sdk.shutdown_session_cleanly()


if __name__ == "__main__":
    main()
