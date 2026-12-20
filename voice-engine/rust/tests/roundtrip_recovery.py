"""Cold worker faults for the private game roundtrip; never target another daemon."""

import secrets
import time

from probe_sherpa_bundle import VERSION, ready
from probe_sherpa_startup import wait_for_status
from probe_voice_access import require
from probe_voice_latency import call
from sherpa_children import worker


def interrupt_boot(client, proc, bundle):
    # Interrupt the first startup and its only retry, before either can
    # recognize a frame. Each termination checks the process handle and path.
    for _ in range(2):
        state = wait_for_status(client, proc, lambda s: s["sherpa_verified_bundle"] == VERSION, 5)
        require(state["sherpa_warmup"] is None and not state["sherpa_ready"]
                and not state["mic_hw_active"], "missed cold worker")
        worker(proc, bundle, stop=True)

    def finished(status):
        require(not status["sherpa_verified_bundle"] and not status["sherpa_ready"],
                "unexpected third cold worker after two startup failures")
        return status["sherpa_warmup"] is not None

    state = wait_for_status(client, proc, finished, 5)
    report = state["sherpa_warmup"]
    require(report["failure"] == "worker_exited" and type(report["elapsed_ms"]) is int
            and not state["sherpa_ready"] and not state["sherpa_verified_bundle"]
            and state["interaction_mode"] == "off", "failed warm-up misreported")
    print("INJECT both cold workers exited, muted, failure=worker_exited", flush=True)


def cancel_first_press(client, proc, bundle, fault, epoch):
    if fault == "idle":
        worker(proc, bundle, stop=True)
    state = call(client, "status")
    require(not state["sherpa_ready"] and state["active_asr_route"] == "local-sherpa/not-ready"
            and not state["mic_hw_active"] and state["controller_epoch"] == epoch,
            "expected one connected game with no ready worker")
    capture = {"capture_id": secrets.token_hex(16), "controller_epoch": epoch}
    start = time.perf_counter()
    call(client, "ptt/start", capture)
    press = wait_for_status(client, proc, lambda s: any(
        e["kind"] == "ptt_started" and e["capture_id"] == capture["capture_id"]
        for e in s["events"]), 20)
    pressed_ms = (time.perf_counter() - start) * 1000
    call(client, "ptt/cancel", capture)
    canceled = wait_for_status(client, proc, lambda s: not s["capturing"], 1)
    total_ms = (time.perf_counter() - start) * 1000
    print(f"RECOVERY {fault} press={pressed_ms:.1f} ms press+cancel={total_ms:.1f} ms", flush=True)
    require(total_ms < 500 and not press["sherpa_ready"] and not canceled["total_utterances"]
            and not any(e["kind"] in ("asr_partial", "asr_final", "error") for e in canceled["events"]),
            "worker recovery blocked recording control or produced a canceled utterance")
    ready(client, proc)
    status = call(client, "status")
    require(status["controller_epoch"] == epoch and not status["total_utterances"]
            and status["sherpa_warmup"] == state["sherpa_warmup"],
            "recovery replaced the controller or overwrote the initial diagnostic")
    worker(proc, bundle)
