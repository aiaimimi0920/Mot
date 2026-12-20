"""Paired Windows probe: real local TTS, Sherpa batch ASR and first ready audio.

Pass binaries built from the baseline and the candidate. Does not use external
providers. Playback is stopped as soon as the first synthesized audio is ready.
"""

import argparse
import base64
from contextlib import contextmanager, nullcontext
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import statistics
import subprocess
import time

from voice_controller import controller


PREFIX = "/voice/v1/"


def call(client, path, data=None):
    payload = None if data is None else json.dumps(data, ensure_ascii=False).encode("utf-8")
    headers = {"Authorization": "Bearer " + client.voice_admin_token}
    if payload:
        headers["Content-Type"] = "application/json"
    client.request("GET" if data is None else "POST", PREFIX + path, payload, headers)
    response = client.getresponse()
    reply = json.loads(response.read())
    if response.status != 200 or not reply.get("ok"):
        raise RuntimeError(f"{path}: {response.status} {reply.get('error', '')}")
    return reply


@contextmanager
def launch_sidecar(exe, *, stderr=None, env=None):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ if env is None else env, MOT_VOICE_TOKEN=secrets.token_hex(32),
               MOT_VOICE_ADMIN_TOKEN=secrets.token_hex(32), MOT_VOICE_ALLOW_WAV_INJECTION="1",
               MOT_VOICE_DISABLE_HW_MIC="1")
    proc = subprocess.Popen(
        [str(exe.resolve(strict=True)), "--listen", f"127.0.0.1:{port}", "--no-config-file"],
        stderr=stderr, env=env,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=25)
    client.voice_admin_token = env["MOT_VOICE_ADMIN_TOKEN"]
    client.voice_game_token = env["MOT_VOICE_TOKEN"]
    try:
        yield client, proc
    finally:
        client.close()
        if proc.poll() is None:
            # Never enumerate and kill a PID tree. The standalone service owns
            # its worker Job; use the original daemon handle and verify exit.
            from sherpa_children import wait_for_exit
            proc.kill()
            proc.wait(timeout=10)
            wait_for_exit(proc)


@contextmanager
def sidecar(exe, require_sherpa=True, *, stderr=None, env=None):
    with launch_sidecar(exe, stderr=stderr, env=env) as (client, proc):
        deadline = time.monotonic() + 20
        disabled = False
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"{exe}: daemon exited with {proc.returncode}")
            try:
                if not disabled:
                    call(client, "mode", {"mode": "off"})
                    disabled = True
                status = call(client, "status")
                if status["local_tts_ready"] and (not require_sherpa or status["sherpa_discovered"]):
                    break
            except ConnectionRefusedError:
                client.close()
            time.sleep(0.05)
        else:
            requirement = "Sherpa and Windows TTS" if require_sherpa else "Windows TTS"
            raise RuntimeError(f"{exe}: timed out waiting for {requirement}")
        call(client, "tts/synthesize", {"text": "本地语音测试预热。"})
        yield client


def synthesize(client, text):
    reply = call(client, "tts/synthesize", {"text": text})
    if not reply["engine"].startswith("windows-tts/"):
        raise RuntimeError("expected Windows TTS")
    wav = base64.b64decode(reply["wav_base64"], validate=True)
    if wav[:4] != b"RIFF" or wav[8:12] != b"WAVE" or reply["duration_ms"] <= 0:
        raise RuntimeError("invalid synthesized WAV")
    return reply, hashlib.sha256(wav).hexdigest()


def first_ready_audio(client, text):
    seq = call(client, "status")["latest_seq"]
    reply = call(client, "tts/speak", {"text": text, "interrupt": True})
    try:
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            status = call(client, f"status?since_seq={seq}&wait_ms=420")
            seq = status["latest_seq"]
            for event in status["events"]:
                if event["kind"] == "tts_started" and event["text"] == reply["sanitized_text"]:
                    return event["latency_ms"], len(reply["clauses"])
                if event["kind"] == "error":
                    raise RuntimeError(event["detail"])
        raise RuntimeError("no tts_started event")
    finally:
        call(client, "tts/stop", {})


def report(label, pairs):
    for name, samples in zip(("before", "after"), zip(*pairs)):
        p90 = statistics.quantiles(samples, n=10, method="inclusive")[8]
        print(f"{label} {name}: n={len(samples)} p50={statistics.median(samples):.1f} ms "
              f"p90={p90:.1f} ms")


def compare_vad(clients, epochs):
    """Exercise real Sherpa streaming finalization with injected, unpaced 20 ms frames."""
    for client, epoch in zip(clients, epochs, strict=True):
        call(client, "mode", {"mode": "dual"} if epoch is None else {"mode": "dual", "controller_epoch": epoch})
    try:
        results = []
        for text in ("请往右走。", "把钥匙放在桌子上。", "先看看左边的箱子。"):
            wav, _ = synthesize(clients[0], text)
            transcripts = []
            for client in clients:
                reply = call(client, "inject_wav", {
                    "mode": "vad", "wav_base64": wav["wav_base64"],
                })
                if not reply["asr_engine"].startswith("sherpa-onnx/") or not reply["text"]:
                    raise RuntimeError(f"expected real VAD final transcript for {text}")
                transcripts.append(reply["text"])
            if transcripts[0] != transcripts[1]:
                raise RuntimeError(f"VAD transcript mismatch: {transcripts}")
            results.append(transcripts[0])
        return results
    finally:
        for client in clients:
            call(client, "mode", {"mode": "off"})


def compare_synthesis(clients, locations):
    def waveform_signature(reply):
        return tuple(reply[key] for key in ("engine", "duration_ms", "sample_rate_hz", "wav_bytes_len"))

    synth = []
    for index, location in enumerate(locations):
        paired = [None, None]
        for side in (index % 2, (index + 1) % 2):
            reply, digest = synthesize(
                clients[side], f"我已经检查了{location}边的通道，没有发现陷阱。"
                               "等我找到出口以后，请你记住这里的路线，不要走进右边的死胡同。",
            )
            paired[side] = reply["synth_latency_ms"], digest, waveform_signature(reply)
        if paired[0][1:] != paired[1][1:]:
            raise RuntimeError(f"changed full WAV, voice, duration, or sample rate for {location}")
        synth.append((paired[0][0], paired[1][0]))

    text = ("我已经检查过前面的通道了。请沿着左边的墙继续走，注意拐角和脚下的台阶。"
            "到达路口以后先停一下，等我确认前面的路线，再一起向右边的门走过去。")
    warmed = [synthesize(client, text)[0] for client in clients]
    if waveform_signature(warmed[0]) != waveform_signature(warmed[1]) or (
        warmed[0]["wav_base64"] != warmed[1]["wav_base64"]
    ):
        raise RuntimeError("cached WAV fixtures differ")
    cached = []
    for trial in range(24):
        timings = [None, None]
        for side in (trial % 2, (trial + 1) % 2):
            start = time.perf_counter_ns()
            reply = call(clients[side], "tts/synthesize", {"text": text})
            timings[side] = (time.perf_counter_ns() - start) / 1_000_000
            if waveform_signature(reply) != waveform_signature(warmed[side]) or (
                reply["wav_base64"] != warmed[side]["wav_base64"]
            ):
                raise RuntimeError("cached synthesize payload changed")
        cached.append(tuple(timings))
    print(f"Identical local TTS WAV/voice/metadata: {len(synth)}/{len(synth)} uncached, 24/24 cached pairs")
    report("uncached full WAV (server synthesis and metadata)", synth)
    report(f"cached {warmed[0]['wav_bytes_len']} byte WAV (loopback HTTP + JSON)", cached)


def paired(before, after, legacy_baseline):
    clients = [before, after]
    asr, first = [], []
    transcripts = []
    first_counts = [set(), set()]
    # Prove both workers really recognize PCM before timing. The baseline
    # incorrectly reports an empty decode during silence warm-up as not ready.
    warmup, _ = synthesize(before, "请往右走。")
    for client in clients:
        reply = call(client, "inject_wav", {"mode": "ptt", "wav_base64": warmup["wav_base64"]})
        if not reply["asr_engine"].startswith("sherpa-onnx/") or not reply["text"]:
            raise RuntimeError(f"expected nonempty Sherpa warm-up transcript; got {reply['asr_engine']}")
    for index, text in enumerate(("向右走一步。", "停一下，先看看左边的箱子。", "把钥匙放在桌子上。")):
        wav, _ = synthesize(before, text)
        readings = [None, None]
        timings = [None, None]
        for trial in range(4):
            for side in (index + trial, index + trial + 1):
                side %= 2
                reply = call(clients[side], "inject_wav", {
                    "mode": "ptt", "wav_base64": wav["wav_base64"],
                })
                if not reply["asr_engine"].startswith("sherpa-onnx/") or not reply["text"]:
                    raise RuntimeError("expected nonempty Sherpa transcript")
                timings[side] = reply["latency_ms"]
                readings[side] = reply["text"]
            if readings[0] != readings[1]:
                raise RuntimeError(f"ASR mismatch: {readings}")
            asr.append(tuple(timings))
        transcripts.append(readings[0])

    locations = "东 南 西 北 左 右 前 后 上 下 里 外".split()
    compare_synthesis(clients, locations)

    for index, location in enumerate(locations):
        timings = [None, None]
        for side in (index % 2, (index + 1) % 2):
            timings[side], count = first_ready_audio(
                clients[side], f"我找到{location}边的出口了。你先沿着右边的墙走，注意脚下。",
            )
            first_counts[side].add(count)
        first.append(tuple(timings))
    print(f"Equal real Sherpa transcripts: {json.dumps(transcripts, ensure_ascii=False)}")
    with (nullcontext() if legacy_baseline else controller(before)) as a, controller(after) as b:
        print(f"Equal real Sherpa VAD finals: {json.dumps(compare_vad(clients, [a, b]), ensure_ascii=False)}")
    print(f"First-audio clause counts before/after: {first_counts}")
    report("injected PTT batch", asr)
    report("first audio ready (not audible onset)", first)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--synthesis-only", action="store_true", help="skip Sherpa and playback checks")
    parser.add_argument("--legacy-baseline", action="store_true", help="before uses the pre-controller protocol")
    arguments = parser.parse_args()
    os.environ["MOT_VOICE_DISABLE_HW_AUDIO"] = "1"
    require_sherpa = not arguments.synthesis_only
    with (sidecar(arguments.before, require_sherpa) as baseline,
          sidecar(arguments.after, require_sherpa) as candidate):
        if arguments.synthesis_only:
            compare_synthesis((baseline, candidate), "东 南 西 北 左 右 前 后 上 下 里 外".split())
        else:
            paired(baseline, candidate, arguments.legacy_baseline)
