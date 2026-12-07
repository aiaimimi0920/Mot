"""Recorder-only fixtures; these are never used as live model evidence."""
import json
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from llm_delivery_audit import ModelAudit


class ModelAuditTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[2] / "build"
        root.mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=root)
        self.log = Path(self.temp.name) / "model.jsonl"
        self.received = []
        self.status = 200
        self.raw_answer = None
        self.respond = threading.Event()
        self.respond.set()
        self.answer = {
            "id": "fixture-response", "model": "fixture-model",
            "choices": [{"message": {"content": '{"steps":[]}', "reasoning_content": "private"},
                         "finish_reason": "stop"}],
        }
        owner = self

        class Upstream(BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_POST(self):
                raw = self.rfile.read(int(self.headers["Content-Length"]))
                owner.received.append((self.path, raw, self.headers.get("Authorization")))
                if not owner.respond.wait(timeout=3):
                    return
                body = owner.raw_answer if owner.raw_answer is not None else json.dumps(owner.answer).encode()
                self.send_response(owner.status)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.upstream = ThreadingHTTPServer(("127.0.0.1", 0), Upstream)
        self.thread = threading.Thread(target=self.upstream.serve_forever)
        self.thread.start()
        self.audit = ModelAudit(
            f"http://127.0.0.1:{self.upstream.server_port}/v1", "fixture-model",
            "fixture-private-key", self.log,
        )
        self.audit.start()

    def tearDown(self):
        self.respond.set()
        self.audit.close()
        self.upstream.shutdown()
        self.thread.join()
        self.upstream.server_close()
        self.temp.cleanup()

    def post(self, body, token=None, timeout=3):
        request = urllib.request.Request(
            self.audit.url + "/chat/completions", data=body,
            headers={"Authorization": "Bearer " + (token or self.audit.token)},
        )
        return urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=timeout)

    def test_late_response_is_settled_before_evidence_snapshot(self):
        self.respond.clear()
        with self.assertRaises(TimeoutError):
            self.post(b'{"model":"fixture-model"}', timeout=0.1)
        with self.assertRaisesRegex(TimeoutError, "has not settled"):
            self.audit.completed_calls(0, timeout=0)
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(self.audit.completed_calls, 0)
            self.respond.set()
            calls = pending.result(timeout=3)
        self.assertEqual(calls[0]["status"], 200)
        self.assertTrue(calls[0]["agent_disconnected_before_response"])
        self.assertIn("finished_at_ms", calls[0])
        calls[0]["request"]["model"] = "mutated-copy"
        self.assertEqual(self.audit.calls[0]["request"]["model"], "fixture-model")

    def test_snapshot_rejects_invalid_call_offsets(self):
        for offset in (-1, 1):
            with self.assertRaises(ValueError):
                self.audit.completed_calls(offset)
        self.assertEqual(self.audit.completed_calls(0), [])

    def test_recorder_timeout_is_bounded_and_independent_of_goal_budget(self):
        for timeout in (False, True, 0, 131, "120", float("nan"), float("inf")):
            with self.subTest(timeout=timeout), self.assertRaises(ValueError):
                ModelAudit("http://127.0.0.1:1/v1", "fixture-model", "", self.log,
                           upstream_timeout=timeout)
        self.assertEqual(self.audit.upstream_timeout, 90)

    def test_request_and_response_are_byte_preserved_without_secret_or_reasoning_log(self):
        raw = b'{"model": "fixture-model", "messages": [], "temperature": 0.1}'
        with self.post(raw) as response:
            self.assertEqual(response.read(), json.dumps(self.answer).encode())
        self.audit.close()
        self.assertEqual(self.received, [("/v1/chat/completions", raw, "Bearer fixture-private-key")])
        saved = self.log.read_text(encoding="utf-8")
        self.assertNotIn("fixture-private-key", saved)
        self.assertNotIn("reasoning_content", saved)
        self.assertNotIn("private", saved)
        self.assertEqual(json.loads(saved)["content"], '{"steps":[]}')

    def test_unknown_token_or_code_tool_surface_never_reaches_upstream(self):
        for body, token, status in (
            (b'{"model":"fixture-model"}', "wrong-token", 403),
            (b'{"model":"fixture-model","tools":[{"type":"code_interpreter"}]}', None, 400),
            (b'{"model":"another-model"}', None, 400),
        ):
            with self.subTest(status=status), self.assertRaises(urllib.error.HTTPError) as caught:
                self.post(body, token)
            self.assertEqual(caught.exception.code, status)
        self.assertEqual(self.received, [])

    def test_upstream_failure_is_not_changed_to_success(self):
        self.status = 403
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.post(b'{"model":"fixture-model"}')
        self.assertEqual(caught.exception.code, 403)
        self.audit.close()
        record = json.loads(self.log.read_text(encoding="utf-8"))
        self.assertEqual(record["status"], 403)
        self.assertNotIn("content", record)

    def test_malformed_success_body_reaches_agent_unchanged(self):
        self.raw_answer = b'{"broken":'
        with self.post(b'{"model":"fixture-model"}') as response:
            self.assertEqual(response.status, 200)
            self.assertEqual(response.read(), self.raw_answer)
        self.audit.close()
        record = json.loads(self.log.read_text(encoding="utf-8"))
        self.assertEqual(record["status"], 200)
        self.assertEqual(record["response_parse_error"], "JSONDecodeError")
        self.assertNotIn("content", record)

    def test_request_prefix_is_bounded_and_header_safe(self):
        for prefix in ("bad\r\nheader:", "", "a" * 33):
            with self.assertRaises(ValueError):
                ModelAudit("http://127.0.0.1:1/v1", "fixture-model", "", self.log, request_prefix=prefix)
        self.audit.request_prefix = "g2a-cube-"
        with self.post(b'{"model":"fixture-model"}') as response:
            response.read()
        self.audit.close()
        self.assertTrue(json.loads(self.log.read_text(encoding="utf-8"))["request_id"].startswith("g2a-cube-"))

    def test_budget_validation_rejects_bool_non_integer_and_unbounded_values(self):
        for budget in (False, True, 0, -1, 101, 1.0, "12"):
            with self.subTest(budget=budget), self.assertRaises(ValueError):
                ModelAudit("http://127.0.0.1:1/v1", "fixture-model", "", self.log, max_calls=budget)

    def test_budget_rejection_is_logged_without_forwarding_or_fake_model_call(self):
        self.audit.max_calls = 1
        with self.post(b'{"model":"fixture-model"}') as response:
            response.read()
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.post(b'{"model":"fixture-model"}')
        self.assertEqual(caught.exception.code, 429)
        self.audit.close()
        self.assertEqual(len(self.received), 1)
        self.assertEqual(len(self.audit.calls), 1)
        records = [json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()]
        rejected = [record for record in records if record.get("event") == "audit_budget_rejected"]
        self.assertEqual(len(rejected), 1)
        self.assertEqual((rejected[0]["status"], rejected[0]["max_calls"]), (429, 1))
        self.assertNotIn("request_id", rejected[0])


if __name__ == "__main__":
    unittest.main()
