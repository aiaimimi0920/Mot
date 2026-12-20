"""Attribute onset for cached local Windows test speech. No microphone or PCM files.

The residual is an estimate, not hardware latency: besides the mixer and loopback
it includes request dispatch, threshold/gain differences and packet delivery.
"""

import argparse
from array import array
import base64
import io
import os
from pathlib import Path
import statistics
import sys
import wave

from probe_voice_latency import sidecar, synthesize
from probe_wasapi_playback import PEAK, loopback, play


TEXTS = ("收到，马上过去。", "我已经检查过左边的房间。", "请跟着路上的蓝色标记往前走。",
         "注意脚下的台阶。", "好，我在门口等你。", "钥匙就在书桌上。")


def source_onset(wav):
    with wave.open(io.BytesIO(wav), "rb") as audio:
        if (audio.getnchannels(), audio.getsampwidth(), audio.getcomptype()) != (1, 2, "NONE"):
            raise ValueError("expected local mono PCM16")
        rate = audio.getframerate()
        samples = array("h", audio.readframes(audio.getnframes()))
    if sys.byteorder != "little":
        samples.byteswap()
    first = next(i for i, sample in enumerate(samples) if sample != 0)
    peak = next(i for i, sample in enumerate(samples) if abs(sample) >= 32768 * PEAK)
    return 1000 * first / rate, 1000 * (peak - first) / rate


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sidecar", type=Path)
    parser.add_argument("loopback", type=Path)
    parser.add_argument("phase_log", type=Path)
    parser.add_argument("--kept-zero-ms", type=int, required=True,
                        help="first-clause leading zero budget in the binary under test")
    args = parser.parse_args()
    if args.kept_zero_ms < 0 or any(k in os.environ for k in (
        "MOT_VOICE_DISABLE_HW_AUDIO", "MOT_VOICE_SILENT_SPEAKER"
    )):
        parser.error("requires hardware playback and a nonnegative leading-zero budget")
    rows = []
    env = dict(os.environ, MOT_VOICE_DISABLE_HW_MIC="1", MOT_VOICE_TRACE_OUTPUT="1")
    with args.phase_log.open("x", encoding="utf-8") as log, \
            sidecar(args.sidecar, require_sherpa=False, stderr=log, env=env) as client, \
            loopback(args.loopback) as packets:
        for text in TEXTS:
            response, _ = synthesize(client, text)
            original_zero, quiet_attack = source_onset(base64.b64decode(response["wav_base64"], validate=True))
            ready, onset, *_ = play(client, packets, text, single_clause=True)
            rows.append((original_zero, quiet_attack, ready, onset))

    phases = [line.split()[1:] for line in args.phase_log.read_text(encoding="utf-8").splitlines()
              if line.startswith("tts_output_phase ")]
    if len(phases) != len(rows):
        raise RuntimeError(f"expected {len(rows)} first-buffer traces, got {len(phases)}")
    residuals = []
    for (zero, attack, ready, onset), fields in zip(rows, phases):
        phase = dict(field.split("=") for field in fields)
        first_buffer = ready + sum(float(phase[key]) for key in (
            "decode_ms", "open_wait_ms", "render_ms", "submit_to_first_buffer_ms"))
        residual = onset - first_buffer - min(zero, args.kept_zero_ms) - attack
        residuals.append(residual)
        print(f"source_zero_ms={zero:.1f} quiet_attack_ms={attack:.1f} "
              f"estimated_first_buffer_ms={first_buffer:.1f} observed_onset_ms={onset:.1f} "
              f"residual_ms={residual:.1f}")
    print(f"median residual_ms={statistics.median(residuals):.1f}")


if __name__ == "__main__":
    main()
