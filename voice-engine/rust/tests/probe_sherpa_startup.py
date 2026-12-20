"""Sequential Windows acceptance probe for real Sherpa cold and warm ASR.

Pass the release daemon and a local model fixture directory with speech WAVs.
No recorder, playback, or cloud service is used. Each trial starts a new daemon
and its worker; this is a process cold start, not a cold filesystem cache.
"""

import argparse
import base64
from contextlib import nullcontext
import json
import os
from pathlib import Path
import statistics
import time

from probe_voice_latency import call, launch_sidecar
from voice_controller import controller


def wait_for_status(client, proc, predicate, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"sidecar exited ({proc.returncode})")
        try:
            status = call(client, "status")
            if predicate(status):
                return status
        except ConnectionRefusedError:
            client.close()
        time.sleep(0.02)
    raise RuntimeError("timed out waiting for sidecar status")


def recognize(client, wav, mode):
    started = time.perf_counter()
    reply = call(client, "inject_wav", {"mode": mode, "wav_base64": wav})
    wall_ms = round((time.perf_counter() - started) * 1000, 1)
    engine, text = reply["asr_engine"], reply["text"]
    print(json.dumps({"mode": mode, "wall_ms": wall_ms, "latency_ms": reply.get("latency_ms"),
                      "engine": engine, "text": text}, ensure_ascii=False), flush=True)
    if not engine.startswith("sherpa-onnx/") or not text.strip():
        raise RuntimeError("did not receive a real, nonempty Sherpa transcript")
    return wall_ms, (engine, text)


def trial(exe, wavs, overlap, legacy):
    started = time.perf_counter()
    with launch_sidecar(exe) as (client, proc):
        status = wait_for_status(client, proc, lambda _: True, 5)
        if status["mic_hw_active"] or not status["sherpa_discovered"]:
            raise RuntimeError("expected a local Sherpa bundle with the microphone disabled")
        if overlap:
            if status["sherpa_ready"]:
                raise RuntimeError("worker already warm; cold overlap was not exercised")
            cold_ms, cold = recognize(client, wavs[0], "ptt")
        wait_for_status(client, proc, lambda s: s["sherpa_ready"], 25)
        ready_ms = round((time.perf_counter() - started) * 1000, 1)
        timings = [recognize(client, wav, "ptt") for wav in wavs]
        if overlap and cold != timings[0][1]:
            raise RuntimeError("cold and warm PTT transcripts differ")
        with nullcontext() if legacy else controller(client) as epoch:
            call(client, "mode", {"mode": "dual"} if legacy else {"mode": "dual", "controller_epoch": epoch})
            vad = [recognize(client, wav, "vad") for wav in wavs]
        print(json.dumps({"ready_observed_ms": ready_ms,
                          "cold_ptt_wall_ms": cold_ms if overlap else None,
                          "hot_ptt_p50_ms": statistics.median(t[0] for t in timings),
                          "hot_vad_p50_ms": statistics.median(t[0] for t in vad)}), flush=True)
        return ([t[1] for t in timings], [t[1] for t in vad])


def idle_stop(exe, wavs, legacy):
    # Keep the microphone and speaker off. Only an idle TTS stop separates the
    # two deliveries of the same VAD fixture; neither should use barge-in gating.
    with launch_sidecar(exe) as (client, proc):
        wait_for_status(client, proc, lambda s: s["sherpa_ready"], 25)
        with nullcontext() if legacy else controller(client) as epoch:
            call(client, "mode", {"mode": "dual"} if legacy else {"mode": "dual", "controller_epoch": epoch})
            for wav in wavs:
                _, first = recognize(client, wav, "vad")
                started = time.monotonic()
                if call(client, "tts/stop", {})["was_speaking"]:
                    raise RuntimeError("expected an idle speaker")
                if time.monotonic() - started >= .220:
                    raise RuntimeError("stop acknowledgement missed the echo window")
                _, stopped = recognize(client, wav, "vad")
                if first != stopped:
                    raise RuntimeError("idle stop changed the VAD transcript")
    print("PASS idle stop preserved VAD transcripts")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("wavs", type=Path, nargs="+")
    parser.add_argument("--trials", type=int, default=4, help="at least two, alternating warm/overlap")
    parser.add_argument("--idle-stop", action="store_true", help="compare VAD before/after idle TTS stop instead")
    parser.add_argument("--legacy-baseline", action="store_true", help="only for a pre-controller daemon")
    args = parser.parse_args()
    if args.trials < 2:
        parser.error("--trials must be at least 2")
    wavs = [base64.b64encode(p.read_bytes()).decode("ascii") for p in args.wavs]
    os.environ["MOT_VOICE_DISABLE_HW_AUDIO"] = "1"
    if args.idle_stop:
        idle_stop(args.exe, wavs, args.legacy_baseline)
        return 0
    failures = 0
    expected = None
    for index in range(args.trials):
        overlap = index % 2 != 0
        print(f"trial={index + 1} cold_overlap={overlap}", flush=True)
        try:
            result = trial(args.exe, wavs, overlap, args.legacy_baseline)
            if expected is not None and result != expected:
                raise RuntimeError("Sherpa transcripts changed across trials")
            expected = result
        except (RuntimeError, OSError) as error:
            failures += 1
            print(f"FAIL: {error}", flush=True)
    print(f"real Sherpa trials passed: {args.trials - failures}/{args.trials}", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
