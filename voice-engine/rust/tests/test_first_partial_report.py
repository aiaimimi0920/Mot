"""Parser/gate regression tests only; synthetic clocks are not latency evidence."""
import copy
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import MagicMock, patch

from probe_first_partial import compare, read_stages, report, run_probe, summarize
from paired_ptt_builds import ORDER, check_load


def valid_stages():
    return {
        "clock": "QueryPerformanceCounter", "frequency": 1000, "feed_ticks": 0,
        "received_ticks": 1140, "event_ticks": 1141,
        "worker": {
            "clock": "QueryPerformanceCounter", "frequency": 1000,
            "input_ticks": 1100, "decode_started_ticks": 1101,
            "decode_finished_ticks": 1135, "result_ticks": 1136,
            "decode_ticks": 70, "decode_calls": 2, "samples": 17920,
            "sequence": 13, "text": "向右",
        },
    }


def read_fixture(stages, *, wire="向右走", reply="向右走", success=True, wire_only=False):
    log = "\n".join((
        'ptt_capture_packets=20',
        'ptt_wire_final=' + json.dumps(wire),
        'ptt_phase stop_to_final_ms=35.00',
        'ptt_feedback=' + json.dumps({"first_partial_ms": 1141, "first_partial_text": "向右",
                                      "partials": [[1141, "向右"]]}),
        'ptt_first_stages=' + json.dumps(stages),
        'fixture.wav reply_ms=36.00 event_ms=36.10 reply=' + json.dumps({
            "text": reply, "asr_engine": "sherpa-onnx/test", "event_seq": 3}) + ' event_seq=3',
        "test result: ok. 1 passed;" if success else "test result: FAILED.",
    ))
    with patch.object(Path, "read_text", return_value=log):
        return read_stages(Path("fixture.log"), wire_only)


class FirstPartialReportTests(unittest.TestCase):
    def test_three_stages_add_up_to_first_event(self):
        row = read_fixture(valid_stages())["fixture.wav"]
        self.assertEqual(row["first_partial_ms"], 1141)
        self.assertEqual(row["input_accumulation_ms"] + row["model_first_result_ms"]
                         + row["result_to_event_ms"], row["first_partial_ms"])
        self.assertEqual(row["input_audio_ms"], 1120)

    def test_missing_worker_measurement_is_not_zero(self):
        value = valid_stages()
        value["worker"] = None
        with self.assertRaisesRegex(ValueError, "worker clock"):
            read_fixture(value)

    def test_tail_only_partial_is_not_a_live_subtitle(self):
        value = valid_stages()
        value["event_ticks"] = None
        with self.assertRaisesRegex(ValueError, "no live subtitle emitted"):
            read_fixture(value, wire_only=True)
        value["received_ticks"] = None
        with self.assertRaisesRegex(ValueError, "no nonempty partial received"):
            read_fixture(value, wire_only=True)

    def test_release_is_a_strict_boundary_even_if_an_event_was_enqueued(self):
        value = dict(valid_stages(), release_ticks=1200, tail_ticks=1210, stop_ticks=1220)
        self.assertEqual(read_fixture(value)["fixture.wav"]["first_partial_ms"], 1141)
        with self.assertRaisesRegex(ValueError, "emitted after release"):
            read_fixture(dict(value, event_ticks=1200))
        for at, phase in [(1200, "release queue"), (1210, "tail poll"), (1221, "stop read")]:
            with self.assertRaisesRegex(ValueError, phase):
                read_fixture(dict(value, received_ticks=at, event_ticks=None))
        for bad in [{"tail_ticks": None}, {"release_ticks": 1212}, {"stop_ticks": 1201}]:
            with self.assertRaisesRegex(ValueError, "release anchors"):
                read_fixture(dict(value, **bad))

    def test_load_gate_rejects_missing_samples_and_mid_run_contention(self):
        rows = [dict(leg=leg, stage=stage, available_mib=6144, compilers=0)
                for leg in ORDER for stage in ("before", "after")]
        def check(observations):
            with patch.object(Path, "read_text", return_value="\n".join(map(json.dumps, observations))):
                check_load(Path("load.jsonl"))
        check(rows)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            check(rows[:-1])
        for change in ({"available_mib": 6143}, {"compilers": 1}, {"compilers": -1}):
            modified = copy.deepcopy(rows)
            modified[3].update(change)
            with self.assertRaises(ValueError):
                check(modified)

    def test_wire_only_does_not_invent_internal_model_timing(self):
        value = valid_stages()
        value["worker"] = None
        row = read_fixture(value, wire_only=True)["fixture.wav"]
        self.assertEqual(row["first_partial_ms"], 1141)
        self.assertNotIn("model_first_result_ms", row)

    def test_different_clock_and_reversed_anchors_are_rejected(self):
        for field, replacement in (("frequency", 10), ("result_ticks", 1142)):
            with self.subTest(field=field):
                value = valid_stages()
                value["worker"][field] = replacement
                with self.assertRaises(ValueError):
                    read_fixture(value)

    def test_upload_cadence_changes_are_rejected(self):
        value = valid_stages()
        value["worker"]["samples"] += 320
        with self.assertRaisesRegex(ValueError, "upload contract"):
            read_fixture(value)

    def test_coalesced_subtitle_cannot_stand_in_for_the_first_worker_result(self):
        value = valid_stages()
        value["worker"]["text"] = "向"
        with self.assertRaisesRegex(ValueError, "first text"):
            read_fixture(value)

    def test_fallback_final_and_incomplete_run_are_rejected(self):
        with self.assertRaises(ValueError):
            read_fixture(valid_stages(), wire="不同终稿")
        with self.assertRaises(ValueError):
            read_fixture(valid_stages(), success=False)

    def test_nearest_rank_p90_and_no_zero_for_empty_sample(self):
        self.assertEqual(summarize(range(10)), {"n": 10, "p50": 4.5, "p90": 8})
        with self.assertRaises(ValueError):
            summarize([])

    def test_faster_subtitle_does_not_hide_final_change_or_reply_regression(self):
        old = read_fixture(valid_stages())
        new = copy.deepcopy(old)
        new["fixture.wav"].update(first_partial_ms=1120, release_reply_ms=37, text="终稿变化")
        groups = {"2": [old], "1": [new]}
        with patch("builtins.print"):
            checks = compare(groups, report(groups), "2", "1")
        self.assertTrue(checks["first_p50_earlier"])
        self.assertFalse(checks["same_final"])
        self.assertFalse(checks["release_reply_p90_not_worse"])

    def test_timeout_terminates_only_the_owned_probe_tree(self):
        child = MagicMock(pid=1234)
        child.wait.side_effect = subprocess.TimeoutExpired(["probe.exe"], 600)
        child.poll.return_value = None
        process = MagicMock()
        process.__enter__.return_value = child
        with patch("subprocess.Popen", return_value=process), patch("probe_first_partial.probe_scope") as scope:
            with self.assertRaises(subprocess.TimeoutExpired):
                run_probe(["probe.exe"], {}, None)
            scope.assert_called_once_with(child)
            self.assertIs(scope.return_value.__exit__.call_args.args[0], subprocess.TimeoutExpired)

    def test_nonzero_probe_exit_is_not_reported_as_success(self):
        child = MagicMock()
        child.wait.return_value = 101
        process = MagicMock()
        process.__enter__.return_value = child
        with patch("subprocess.Popen", return_value=process), patch("probe_first_partial.probe_scope"):
            with self.assertRaises(subprocess.CalledProcessError):
                run_probe(["probe.exe"], {}, None)


if __name__ == "__main__":
    unittest.main()
