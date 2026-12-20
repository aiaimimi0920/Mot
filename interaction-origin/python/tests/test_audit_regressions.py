import copy
import http.client
import json
import os
import sys
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import urlsplit

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_origin import G2AOriginError, OriginExecuteRequest, OriginSDK, StartedExecuting
from g2a_origin.jcs import StrictJSONError, canonicalize_utf8, parse_strict_json


class ScriptedTransport:
    def __init__(self):
        self.posts = []
        self.sync_errors = []
        self.entered = None
        self.release = None

    def post_to_hub(self, operation, payload):
        self.posts.append((operation, copy.deepcopy(payload)))
        if operation == "origin.sync":
            if self.entered is not None:
                self.entered.set()
                if not self.release.wait(3):
                    raise AssertionError("sync release timed out")
            if self.sync_errors:
                raise self.sync_errors.pop(0)
        return {"ok": True}


def request(execution_id="one", kind="invoke"):
    return OriginExecuteRequest(
        "slot", 1, kind, execution_id,
        "#01" if kind == "invoke" else None,
        "companion" if kind == "invoke" else None, {},
    )


def envelope(payload=None):
    return {
        "g2a_version": "0.0.1", "request_id": "request-one",
        "operation": "origin.execute", "payload": vars(payload or request()),
    }


def http_post(url, value):
    parsed = urlsplit(url)
    connection = http.client.HTTPConnection(parsed.hostname, parsed.port, timeout=3)
    try:
        connection.request("POST", parsed.path, json.dumps(value), {"Content-Type": "application/json"})
        response = connection.getresponse()
        return response.status, json.loads(response.read())
    finally:
        connection.close()


class TestAuditRegressions(unittest.TestCase):
    def make_sdk(self, **kwargs):
        transport = ScriptedTransport()
        sdk = OriginSDK("slot", hub_transport=transport, **kwargs)
        sdk.bind_actor_subject("companion", {})
        self.addCleanup(sdk.close, False)
        return sdk, transport

    def test_http_rejects_missing_epoch_invalid_fields_and_request_id(self):
        sdk, _ = self.make_sdk()
        effects = []

        @sdk.capability("#01")
        def effect():
            effects.append(True)

        url = sdk.start_loopback_execute_listener()
        variants = [
            ("epoch", None), ("epoch", True), ("epoch", "1"), ("epoch", 0),
            ("kind", "other"), ("args", []), ("method_id", 17), ("actor", []),
        ]
        for key, value in variants:
            with self.subTest(key=key, value=value):
                document = envelope()
                if value is None:
                    document["payload"].pop(key)
                else:
                    document["payload"][key] = value
                status, reply = http_post(url, document)
                self.assertEqual(status, 400)
                self.assertEqual(reply["acceptance"], "not_accepted")
                self.assertEqual(reply["request_id"], "request-one")
                self.assertIsNone(reply["result"])
        for bad_id in (None, "", 7, " "):
            document = envelope()
            document["request_id"] = bad_id
            status, reply = http_post(url, document)
            self.assertEqual(status, 400)
            self.assertEqual(reply["acceptance"], "not_accepted")
        self.assertEqual(effects, [])

    def test_http_effect_sync_failure_is_unknown_and_duplicate_does_not_repeat(self):
        sdk, transport = self.make_sdk()
        effects = []

        @sdk.capability("#01")
        def effect():
            effects.append("done")
            return {"done": True}

        for _ in range(2):
            transport.sync_errors.append(G2AOriginError("unavailable", 503, "offline"))
        url = sdk.start_loopback_execute_listener()
        for _ in range(2):
            status, reply = http_post(url, envelope())
            self.assertEqual((status, reply["acceptance"]), (504, "unknown"))
            self.assertEqual(reply["error"]["code"], "outcome_unknown")
            self.assertEqual(sdk.current_rev, 0)
        status, reply = http_post(url, envelope())
        self.assertEqual((status, reply["result"]["state"]), (200, "succeeded"))
        self.assertEqual(sdk.current_rev, 1)
        self.assertEqual(len(transport.posts), 3)
        self.assertEqual(effects, ["done"])

    def test_followup_effect_waits_for_previous_ack_outside_dispatcher(self):
        sdk, transport = self.make_sdk()
        changed = threading.Event()
        effects = []
        sdk.bind_state_module("chest", lambda: {"opened":len(effects)}, lambda: [])

        @sdk.capability("#01")
        def effect():
            effects.append("one")
            changed.set()
            return {"done": True}

        url = sdk.start_loopback_execute_listener()
        transport.entered, transport.release = threading.Event(), threading.Event()
        with ThreadPoolExecutor(max_workers=2) as pool:
            baseline = pool.submit(sdk.flush_full_sync)
            try:
                self.assertTrue(transport.entered.wait(3))
                execution = pool.submit(http_post, url, envelope())
                self.assertTrue(changed.wait(2))
                self.assertFalse(execution.done())
                # Direct calls from a game thread must still fail fast. Neither
                # the original effect nor its unsynced receipt may be replayed.
                with self.assertRaises(G2AOriginError) as pending:
                    sdk.handle_origin_execute(request())
                self.assertEqual(pending.exception.code,"outcome_unknown")
            finally:
                transport.release.set()
            baseline.result(timeout=3)
            status, reply = execution.result(timeout=3)
        self.assertEqual((status,reply["result"]["state"]),(200,"succeeded"))
        self.assertEqual(effects, ["one"])
        self.assertEqual([frame["rev"] for _,frame in transport.posts], [1,2])
        self.assertEqual(transport.posts[-1][1]["base_rev"], 1)
        self.assertFalse(sdk._unsynced_effects)

    def test_chat_duplicate_is_delivered_once(self):
        chats = []
        sdk, _ = self.make_sdk(chat_ui_handler=lambda audience, text, verified: chats.append((audience, text, verified)))
        req = request("chat", "deliver_chat")
        req.args = {"audience": "player_only", "text": "hello", "ai_provenance": True}
        self.assertEqual(sdk.handle_origin_execute(req).state, "succeeded")
        self.assertEqual(sdk.handle_origin_execute(req).state, "succeeded")
        self.assertEqual(chats, [("player_only", "hello", True)])

    def test_full_failure_and_delta_recovery_failure_preserve_settlements(self):
        sdk, transport = self.make_sdk()

        @sdk.capability("#01", sustained=True)
        def effect():
            return StartedExecuting()

        sdk.publish_capabilities_and_baseline()
        sdk.handle_origin_execute(request())
        transport.sync_errors.append(G2AOriginError("unavailable", 503, "delta offline"))
        with self.assertRaises(G2AOriginError):
            sdk.complete_step("one", True)
        baseline = (sdk.current_rev, sdk.last_sent_brief_digest, copy.deepcopy(sdk.last_sent_methods))
        settled = sdk.pending_settled_executions[0]
        transport.sync_errors.append(G2AOriginError("unavailable", 503, "full offline"))
        with self.assertRaises(G2AOriginError):
            sdk.flush_full_sync()
        transport.sync_errors.extend([
            G2AOriginError("stale_context", 409, "delta stale"),
            G2AOriginError("unavailable", 503, "recovery full offline"),
        ])
        with self.assertRaises(G2AOriginError):
            sdk.flush_dirty_sync()
        self.assertEqual((sdk.current_rev, sdk.last_sent_brief_digest, sdk.last_sent_methods), baseline)
        self.assertEqual(sdk.pending_settled_executions, [settled])
        self.assertEqual([op for op, _ in transport.posts[-3:]], ["origin.sync", "origin.capabilities", "origin.sync"])
        self.assertEqual(transport.posts[-1][1]["mode"], "full")
        sdk.flush_dirty_sync()
        self.assertEqual(sdk.pending_settled_executions, [])
        self.assertEqual(transport.posts[-1][1]["settled_executions"][0]["execution_id"], "one")

    def test_concurrent_sync_and_epoch_are_rejected_without_baseline_mutation(self):
        sdk, transport = self.make_sdk()
        transport.entered, transport.release = threading.Event(), threading.Event()
        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(sdk.flush_full_sync)
            try:
                self.assertTrue(transport.entered.wait(3))
                for operation in (sdk.flush_dirty_sync, sdk.flush_full_sync, sdk.advance_epoch):
                    with self.assertRaises(G2AOriginError) as rejected:
                        operation()
                    self.assertEqual(rejected.exception.code, "resource_limit")
                self.assertEqual((sdk.current_epoch, sdk.current_rev), (1, 0))
            finally:
                transport.release.set()
            future.result(timeout=3)
        self.assertEqual((sdk.current_epoch, sdk.current_rev), (1, 1))

    def test_failed_epoch_baseline_retries_as_full_not_delta(self):
        sdk, transport = self.make_sdk()
        sdk.flush_full_sync()
        transport.sync_errors.append(G2AOriginError("unavailable", 503, "offline"))
        with self.assertRaises(G2AOriginError):
            sdk.advance_epoch()
        self.assertEqual((sdk.current_epoch, sdk.current_rev), (2, 0))
        sdk.flush_dirty_sync()
        self.assertEqual(transport.posts[-1][1]["mode"], "full")
        self.assertNotIn("base_rev", transport.posts[-1][1])
        self.assertEqual((sdk.current_epoch, sdk.current_rev), (2, 1))

    def test_strict_json_depth_limit_is_64_for_parse_and_canonicalize(self):
        accepted = "[" * 64 + "0" + "]" * 64
        self.assertEqual(canonicalize_utf8(parse_strict_json(accepted)), accepted.encode())
        rejected = "[" * 65 + "0" + "]" * 65
        with self.assertRaisesRegex(StrictJSONError, "64"):
            parse_strict_json(rejected)
        value = 0
        for _ in range(65):
            value = [value]
        with self.assertRaisesRegex(StrictJSONError, "64"):
            canonicalize_utf8(value)
