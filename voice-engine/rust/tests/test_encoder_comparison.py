"""Contract tests only: synthetic values never count as a real performance run."""

import copy
from collections import Counter
import json
import os
from pathlib import Path
import unittest
from unittest.mock import patch

from paired_encoder_boot import command, report
from paired_encoder_ptt import analyze, cold_record, launch_env, read_leg, verify_leg
from paired_ptt_builds import ORDER, REFERENCE
from compare_ptt_tail import read_run
from probe_first_partial import read_anchors, read_stages
from probe_sherpa_bundle import MODEL


class EncoderComparisonTests(unittest.TestCase):
    def test_wire_partials_observed_only_after_release_do_not_count_as_subtitles(self):
        trial = Path(__file__).parent / "evidence/2026-12-13-encoder-dispatch/late-partials"
        baseline = REFERENCE.with_name("01-threads2.log")
        expected = read_stages(baseline, wire_only=True)
        with self.assertRaisesRegex(ValueError, "0-tail0.wav: no nonempty partial before release; first received in stop read"):
            read_leg(trial, "A1", expected, 0)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            analyze(trial)
        rows = read_run(trial / "A1.log", require_feedback=True)
        anchors = read_anchors(trial / "A1.log")
        self.assertEqual(rows.keys(), expected.keys())
        self.assertEqual(anchors.keys(), rows.keys())
        missed = Counter()
        phases = Counter()
        coalesced = {}
        for name, t in anchors.items():
            row, ref = rows[name], expected[name]
            self.assertEqual((row[0], row[1], row[6]), (ref["text"], ref["engine"], ref["packets"]))
            w, release = t["worker"], t["release_ticks"]
            self.assertEqual(w["frequency"], t["frequency"])
            self.assertEqual(w["clock"], t["clock"])
            self.assertIsNone(w["model_type"])
            self.assertLessEqual(w["input_ticks"], w["result_ticks"])
            self.assertLessEqual(w["result_ticks"], t["received_ticks"])
            if t["event_ticks"] is not None:
                self.assertLess(t["event_ticks"], release)
                if row[5][1] != w["text"]:
                    coalesced[name] = (w["text"], row[5][1])
                continue
            self.assertEqual(row[5], (None, None, []))
            self.assertGreaterEqual(t["received_ticks"], t["tail_ticks"])
            phases["stop" if t["received_ticks"] >= t["stop_ticks"] else "tail"] += 1
            if w["input_ticks"] >= release:
                missed["late_input"] += 1
            elif w["result_ticks"] >= release:
                missed["late_model"] += 1
            else:
                missed["late_read"] += 1
        self.assertEqual(missed, {"late_input": 7, "late_read": 1})
        self.assertEqual(phases, {"stop": 6, "tail": 2})
        self.assertEqual(coalesced, {"3.wav": ("第一句", "第一句是个什么")})

    def test_real_rust_success_with_missing_subtitles_stops_the_comparison(self):
        incomplete = Path(__file__).parent / "evidence/2026-12-13-encoder-dispatch/incomplete"
        expected = read_stages(REFERENCE.with_name("01-threads2.log"), wire_only=True)
        with self.assertRaisesRegex(ValueError, "1-tail300.wav: no nonempty partial"):
            read_leg(incomplete, "A1", expected, 0)
        self.assertEqual(len(read_leg(incomplete, "B1", expected, 0)[0]), 18)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            analyze(incomplete)

    def test_inherited_settings_do_not_swap_the_control_or_bundle(self):
        root = Path("fixture")
        with patch.dict(os.environ, MOT_SHERPA_BUNDLE_DIR="other", MOT_PTT_PROBE_MODEL_TYPE="zipformer2"):
            a = launch_env(root, root, "A2")
            b = launch_env(root, root, "B1")
        self.assertNotIn("MOT_SHERPA_BUNDLE_DIR", a)
        self.assertNotIn("MOT_PTT_PROBE_MODEL_TYPE", a)
        self.assertEqual(b, dict(a, MOT_PTT_PROBE_MODEL_TYPE="zipformer2"))

    def test_cold_press_requires_one_wire_final_and_one_successful_worker(self):
        expected = {"engine": "sherpa-onnx/" + MODEL, "text": "向右"}
        wire = 'ptt_wire_final="向右"'
        config = "ptt_config sherpa_threads=2"
        text = "\n".join([config, "ptt_model_type=auto", wire, "cold_press=" + json.dumps(expected),
                          "test result: ok. 1 passed;"])
        with patch.object(Path, "read_text", return_value=text):
            self.assertEqual(cold_record(Path("test"), expected, "A1"), expected)
            with self.assertRaisesRegex(ValueError, "dispatch"):
                cold_record(Path("test"), expected, "B1")
        for bad in [text.replace(wire, ""), text.replace(wire, 'ptt_wire_final="向左"'),
                    text + "\n" + config, text.replace("ok.", "FAILED.")]:
            with patch.object(Path, "read_text", return_value=bad), self.assertRaises(ValueError):
                cold_record(Path("test"), expected, "A2")

    def test_only_model_dispatch_differs(self):
        root = Path("fixture")
        a = command(root, root, "A1", 53171)
        b = command(root, root, "B2", 53171)
        self.assertNotIn("--online-model-type", a)
        self.assertEqual(b, a + ["--online-model-type", "zipformer2"])
        self.assertEqual(a[a.index("--online-tail-padding-ms") + 1], "0")
        self.assertEqual(a[a.index("--num-threads") + 1], "2")

    def test_missing_failed_or_reordered_boot_cannot_be_averaged_away(self):
        rows = [dict(leg=leg, load_ms=i + 1, load_cpu_ms=i, listen_window_ms=.1)
                for i, leg in enumerate(ORDER)]
        result = report(rows, 1)
        self.assertEqual(result["A"]["load_ms"], {"n": 2, "p50": 2.5, "p90": 4})
        for invalid in [rows[:-1], list(reversed(rows)), [dict(rows[0], failure="timeout"), *rows[1:]]]:
            with self.assertRaises(ValueError):
                report(invalid, 1)

    def test_worker_must_confirm_variant_and_match_frozen_final(self):
        expected = {"a.wav": {"text": "向右", "engine": "sherpa-onnx/" + MODEL}}
        original = copy.deepcopy(expected)
        original["a.wav"]["anchors"] = {"feed_ticks": 1, "event_ticks": 2, "worker": {}}
        with self.assertRaisesRegex(ValueError, "model type"):
            verify_leg("A1", original, expected, 0)
        for leg, hint in [("A1", None), ("B1", "zipformer2")]:
            rows = copy.deepcopy(original)
            rows["a.wav"]["anchors"]["worker"]["model_type"] = hint
            self.assertEqual(verify_leg(leg, rows, expected, 0), 2)
            with self.assertRaisesRegex(ValueError, "model type"):
                verify_leg("A2" if hint else "B2", rows, expected, 0)
            with self.assertRaisesRegex(ValueError, "out-of-order"):
                verify_leg(leg, rows, expected, 2)
            with self.assertRaisesRegex(ValueError, "coverage"):
                verify_leg(leg, {}, expected, 0)
            rows["a.wav"]["text"] = "向左"
            with self.assertRaisesRegex(ValueError, "frozen final"):
                verify_leg(leg, rows, expected, 0)


if __name__ == "__main__":
    unittest.main()
