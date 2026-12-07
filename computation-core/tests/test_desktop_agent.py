import json
import os
import queue
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.desktop_agent_config import AgentConfigurationError, AgentSettings, discover_hub
from g2a_core.core_sdk import CoreSDK
from g2a_core.desktop_agent_controller import (
    AgentController, DesktopCoreSDK, DesktopLLMPlanner, ObservedPlanner, PlannerUnavailable, RejectLLMFallback,
)
from g2a_core.desktop_agent_ui import stopped_status_message
from g2a_core.schemas import (
    FrozenScope, G2AError, MethodCallQueue, PlanDecision, ProjectedContext, QueueReceipt, QueueStep,
)


class DesktopAgentTests(unittest.TestCase):
    def setUp(self):
        # Test products stay in this repository, not redirected Windows folders.
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1])
        self.addCleanup(self.temp.cleanup)
        self.runtime = Path(self.temp.name) / "hub.runtime.json"
        self.public = {
            "g2a_version": "0.0.1", "pid": 1234, "started_at_ms": 1,
            "origin_url": "http://127.0.0.1:19210",
            "core_url": "http://127.0.0.1:19220",
            "dashboard_url": "http://127.0.0.1:19230/",
        }
        self.private = dict(self.public, core_token="private-core", origin_token="private-origin")
        self.write_pairing()

    def write_pairing(self):
        self.runtime.write_text(json.dumps(self.public), encoding="utf-8")
        Path(str(self.runtime) + ".pairing.json").write_text(json.dumps(self.private), encoding="utf-8")

    def controller(self, **kwargs):
        return AgentController(AgentSettings(runtime_file=str(self.runtime), **kwargs))

    def context_event(self, event_id="context-1"):
        return {
            "event_id": event_id, "event": "context.push",
            "payload": {
                "slot_id": "slot-test", "epoch": 1, "rev": 1,
                "capability_table_digest": "sha256:test", "state_brief": {}, "active_methods": [],
                "player_command": "补充木材",
            },
        }

    def connected_sdk(self, controller, post):
        sdk = controller.sdk = DesktopCoreSDK(
            controller=controller, custom_post_fn=post,
            planner=lambda *_args: PlanDecision(planned_steps=[QueueStep(0, "#05", "player", {"qty": 20})]),
        )
        sdk.session_id = "session-test"
        sdk.scope = FrozenScope(
            "player-test", "core-test", "game-test", "slot-test", "companion", "free",
            {"#05": ["player"]}, "sha256:test", allow_chat=False,
        )
        sdk.on_receipt_callback = controller._on_receipt
        self.addCleanup(sdk.shutdown_session_cleanly)
        return sdk

    def test_cooldown_rejection_is_visible_without_replay_or_stream_failure(self):
        controller = self.controller()
        calls = []
        rejection = G2AError(
            "resource_limit", 429, "secret upstream body", retry_after_ms=59000, cooldown_ms=60000,
        )

        def post(_endpoint, operation, payload, _token, _session_id):
            calls.append((operation, payload))
            raise rejection

        sdk = self.connected_sdk(controller, post)
        with patch("g2a_core.core_sdk.time.sleep") as sleep:
            sdk.handle_event_envelope(self.context_event())
            sdk.handle_event_envelope(self.context_event())
            self.assertEqual(len(calls), 1)
            sdk.handle_event_envelope(self.context_event("context-2"))
            self.assertEqual(len(calls), 2)
        sleep.assert_not_called()
        self.assertTrue(all(operation == "queue.submit" for operation, _ in calls))
        self.assertTrue(all(payload["trigger"] == "player_command" for _, payload in calls))
        event = controller.events.get_nowait()
        self.assertEqual(event["event"], "request_rejected")
        self.assertEqual((event["code"], event["http_status"]), ("resource_limit", 429))
        self.assertEqual((event["retry_after_ms"], event["cooldown_ms"]), (59000, 60000))
        self.assertNotIn("secret upstream body", json.dumps(event))
        self.assertFalse(controller.failed)
        self.assertFalse(controller.stop_requested.is_set())
        self.assertFalse(sdk.actions_paused)
        self.assertFalse(sdk.closed)
        self.assertEqual(controller.events.get_nowait()["event"], "request_rejected")
        self.assertTrue(controller.events.empty())

    def test_cancelled_query_does_not_block_new_player_command_after_cooldown(self):
        controller = self.controller()
        submissions = []
        upstream_in_cooldown = True

        def post(_endpoint, operation, payload, _token, _session_id):
            if operation == "queue.query":
                return {
                    "queue_id": payload["queue_id"], "queue_state": "cancelled",
                    "step_receipts": [{"step_index": 0, "method_id": "#05", "actor": "player", "state": "cancelled"}],
                }
            self.assertEqual(operation, "queue.submit")
            submissions.append(payload)
            if upstream_in_cooldown:
                raise G2AError("resource_limit", 429, "refusal cooldown", cooldown_ms=60000)
            return {"queue_id": payload["queue_id"], "queue_state": "completed", "step_receipts": []}

        sdk = self.connected_sdk(controller, post)
        sdk.pending_confirm_queues["declined"] = MethodCallQueue(
            "declined", 1, 1, "proactive", False, "test", [QueueStep(0, "#05", "player", {"qty": 20})],
        )
        sdk.on_event_queue_declined("declined", 60000)
        sdk.query_queue("declined")
        self.assertFalse(sdk.goal_tracker.is_failed_repeat({}, "#05", "player", {"qty": 20}))
        sdk.handle_event_envelope(self.context_event("during-cooldown"))
        self.assertEqual(len(submissions), 1)
        self.assertEqual(controller.events.get_nowait()["state"], "cancelled")
        self.assertEqual(controller.events.get_nowait()["event"], "request_rejected")
        # Upstream now accepts; only a NEW explicit event is allowed to retry.
        upstream_in_cooldown = False
        sdk.handle_event_envelope(self.context_event("after-cooldown"))
        self.assertEqual(len(submissions), 2)
        self.assertNotEqual(submissions[0]["queue_id"], submissions[1]["queue_id"])
        self.assertTrue(all(item["trigger"] == "player_command" for item in submissions))
        self.assertEqual(controller.events.get_nowait()["state"], "completed")
        self.assertFalse(controller.failed)
        self.assertFalse(controller.stop_requested.is_set())

    def test_unknown_or_unexpected_stream_error_is_visible_and_stops_actions(self):
        for error in (G2AError("outcome_unknown", 504, "secret"), RuntimeError("secret")):
            with self.subTest(error=type(error).__name__):
                controller = self.controller()
                sdk = controller.sdk = DesktopCoreSDK(controller=controller)
                with patch.object(sdk, "on_context_received", side_effect=error) as receive:
                    sdk.handle_event_envelope(self.context_event())
                    sdk.handle_event_envelope(self.context_event())
                    self.assertEqual(receive.call_count, 1)
                self.assertTrue(controller.failed)
                self.assertTrue(controller.stop_requested.is_set())
                self.assertTrue(sdk.actions_paused)
                event = controller.events.get_nowait()
                self.assertEqual(event["event"], "error")
                self.assertNotIn("secret", json.dumps(event))
                sdk.shutdown_session_cleanly()

    def test_local_schema_error_does_not_claim_http_response_or_expose_raw_data(self):
        controller = self.controller()
        sdk = controller.sdk = DesktopCoreSDK(controller=controller)
        envelope = self.context_event()
        envelope["payload"]["state_brief"] = {"private": "secret-payload"}
        envelope["payload"]["active_methods"] = [
            {"method_id": "#05", "actor": "player", "readiness": "ready", "targets": None},
        ]
        with patch.object(sdk, "_post_envelope") as post:
            sdk.handle_event_envelope(envelope)
        post.assert_not_called()
        event = controller.events.get_nowait()
        self.assertEqual(event["message"], "G2A 协议/请求错误：invalid_request（状态码 400）。")
        for forbidden in ("Hub", "HTTP", "Invalid targets: expected list", "secret-payload"):
            self.assertNotIn(forbidden, json.dumps(event, ensure_ascii=False))
        self.assertTrue(controller.failed)
        self.assertTrue(controller.stop_requested.is_set())
        sdk.shutdown_session_cleanly()

    def test_pairing_retains_only_core_credential(self):
        pairing = discover_hub(self.runtime, verify_health=False)
        self.assertEqual(pairing.core_token, "private-core")
        self.assertNotIn("private-core", repr(pairing))
        self.assertFalse(hasattr(pairing, "origin_token"))
        self.assertEqual(pairing.memory_file, self.runtime.parent / "agent-memory.db")

    def test_rejects_pid_url_version_and_network_mismatch(self):
        for name, value in (
            ("pid", 77), ("g2a_version", "99"),
            ("core_url", "http://127.0.0.1:100"),
        ):
            with self.subTest(name=name):
                old = self.private[name]
                self.private[name] = value
                self.write_pairing()
                with self.assertRaises(AgentConfigurationError):
                    discover_hub(self.runtime, verify_health=False)
                self.private[name] = old
        for url in (
            "http://localhost:19220", "http://192.168.1.1:19220",
            "https://127.0.0.1:19220", "http://user:secret@127.0.0.1:19220",
            "http://127.0.0.1:19220/?token=secret",
        ):
            with self.subTest(url=url):
                self.public["core_url"] = self.private["core_url"] = url
                self.write_pairing()
                with self.assertRaises(AgentConfigurationError):
                    discover_hub(self.runtime, verify_health=False)

    def test_health_requires_matching_process_and_interface(self):
        response = SimpleNamespace(
            status=200, headers={"X-G2A-Hub-PID": "999"},
            read=lambda _: b'{"status":"ok","g2a_version":"0.0.1","interface":"origin"}',
        )
        from contextlib import contextmanager

        @contextmanager
        def fake_response(*_args, **_kwargs):
            yield response

        with patch("g2a_core.desktop_agent_config.open_http_response", fake_response):
            with self.assertRaises(AgentConfigurationError):
                discover_hub(self.runtime)

    def test_close_confirms_reply_not_local_shutdown(self):
        for accepted in (True, False):
            with self.subTest(accepted=accepted):
                controller = self.controller()
                calls = []
                controller.sdk = SimpleNamespace(
                    session_id="session-1", actions_paused=False,
                    _hb_thread=None, _sse_thread=None,
                    _post_envelope=lambda op, payload, session_id: calls.append(op) or {"closed": accepted},
                    shutdown_session_cleanly=lambda notify_hub: calls.append(("shutdown", notify_hub)),
                    _close_all_keepalive_conns=lambda: calls.append("network-close"),
                )
                self.assertEqual(controller._close_session(True), accepted)
                self.assertEqual(controller.session_close_state, "confirmed" if accepted else "unknown")
                self.assertTrue(controller.sdk.actions_paused)
                self.assertEqual(calls[0], "session.close")
                self.assertIn(("shutdown", False), calls)

    def test_unknown_close_is_not_retried_or_reported_as_confirmed(self):
        controller = self.controller()
        calls = []

        def lost_reply(*_args, **_kwargs):
            calls.append("close")
            raise G2AError("outcome_unknown", 504, "private-core secret upstream body")

        controller.sdk = SimpleNamespace(
            session_id="session-1", actions_paused=False, _hb_thread=None, _sse_thread=None,
            _post_envelope=lost_reply, shutdown_session_cleanly=lambda **_: None,
            _close_all_keepalive_conns=lambda: None,
        )
        self.assertFalse(controller._close_session(True))
        self.assertEqual(controller.session_close_state, "unknown")
        self.assertEqual(calls, ["close"])
        message = controller.events.get_nowait()["message"]
        self.assertIn("未重发", message)
        self.assertNotIn("private-core", message)

    def test_cancelled_planner_cannot_submit_late_decision(self):
        controller = self.controller()

        class Delegate:
            def plan(self, *_args):
                controller.stop()
                return PlanDecision(reply_text="must not send")

        plan = ObservedPlanner(Delegate(), controller).plan([], None, [])
        self.assertIsNone(plan.reply_text)
        self.assertTrue(controller.stop_requested.is_set())

    def test_llm_failure_is_visible_and_never_rule_fallback(self):
        controller = self.controller(planner="llm", llm_key="secret-api-key")

        class FailedLLM:
            def plan(self, *_args, **_kwargs):
                try:
                    raise RuntimeError("LLM HTTP 401")
                except RuntimeError:
                    return RejectLLMFallback().plan()

        result = ObservedPlanner(FailedLLM(), controller).plan([], None, [])
        records = list(controller.events.queue)
        self.assertFalse(result.planned_steps)
        self.assertTrue(controller.stop_requested.is_set())
        self.assertTrue(any("HTTP 401" in item.get("message", "") for item in records))
        self.assertNotIn("secret-api-key", json.dumps(records))

    def test_rejected_llm_plan_is_not_silently_empty(self):
        context = ProjectedContext("slot", 1, 1, "sha256:test", {}, [])
        with self.assertRaises(PlannerUnavailable):
            DesktopLLMPlanner._sanitize_llm_plan(
                {"steps": [{"method_id": "#99", "actor": "player"}]}, {}, context,
            )

    def test_queue_event_matches_wire_state_and_redacts_secrets(self):
        controller = self.controller(llm_key="secret-key")
        controller._on_receipt(QueueReceipt("queue-1", "completed", []))
        self.assertEqual(controller.events.get_nowait()["state"], "completed")
        controller.emit("context", brief={"api_key": "never", "text": "echo secret-key"})
        serialized = json.dumps(controller.events.get_nowait())
        self.assertNotIn("secret-key", serialized)
        self.assertNotIn("never", serialized)

    def test_receipt_poll_queries_only_unsettled_known_queues(self):
        controller = self.controller()
        calls = []
        import threading

        controller.sdk = SimpleNamespace(
            _state_lock=threading.Lock(),
            completed_receipts=[
                QueueReceipt("finished", "completed", []),
                QueueReceipt("running", "running", []),
            ],
            pending_confirm_queues={"waiting": object()},
            _declined_queue_ids={},
            query_queue=calls.append,
        )
        controller._poll_receipts()
        self.assertEqual(calls, ["running", "waiting"])

    def test_decline_before_first_poll_queries_terminal_receipt_once(self):
        controller = self.controller()
        calls = []

        def post(_endpoint, operation, payload, _token, _session_id):
            calls.append((operation, payload["queue_id"]))
            return {"queue_id": payload["queue_id"], "queue_state": "cancelled", "step_receipts": []}

        sdk = controller.sdk = CoreSDK(custom_post_fn=post)
        sdk.session_id = "session-test"
        sdk.on_receipt_callback = controller._on_receipt
        sdk.pending_confirm_queues["declined-early"] = MethodCallQueue(
            "declined-early", 1, 1, "player_command", False, "test", [],
        )
        sdk.on_event_queue_declined("declined-early", 60000)
        self.assertNotIn("declined-early", sdk.pending_confirm_queues)
        self.assertFalse(sdk.completed_receipts)
        controller._poll_receipts()
        event = controller.events.get_nowait()
        self.assertEqual((event["event"], event["queue_id"], event["state"]),
                         ("receipt", "declined-early", "cancelled"))
        controller._poll_receipts()
        self.assertEqual(calls, [("queue.query", "declined-early")])
        sdk.shutdown_session_cleanly()

    def test_worker_is_non_daemon_and_missing_hub_finishes(self):
        controller = self.controller()
        with patch(
            "g2a_core.desktop_agent_controller.discover_hub",
            side_effect=AgentConfigurationError("未找到 Hub。"),
        ):
            controller.start()
            controller.worker.join(2)
        self.assertFalse(controller.worker.daemon)
        self.assertFalse(controller.running)
        self.assertTrue(controller.done.is_set())
        self.assertTrue(controller.failed)
        stopped = list(controller.events.queue)[-1]
        self.assertEqual(stopped["event"], "stopped")
        self.assertEqual(stopped["session_close_state"], "no_session")
        self.assertTrue(stopped["close_confirmed"])  # Compatibility: no session needs closing.
        self.assertIn("未建立会话", stopped_status_message(stopped))
        self.assertNotIn("已确认关闭", stopped_status_message(stopped))

    def test_unknown_authorization_without_session_is_not_confirmed(self):
        controller = self.controller()
        controller.sdk = SimpleNamespace(
            session_id=None, actions_paused=False, _hb_thread=None, _sse_thread=None,
            shutdown_session_cleanly=lambda **_: None, _close_all_keepalive_conns=lambda: None,
        )
        self.assertFalse(controller._close_session(True))
        self.assertEqual(controller.session_close_state, "unknown")
        self.assertTrue(controller.failed)

    def test_stopped_ui_uses_explicit_session_state_not_compatibility_flag(self):
        for state, expected in (
            ("no_session", "未建立会话"),
            ("confirmed", "Hub 会话已确认关闭"),
            ("unknown", "Hub 会话关闭未确认"),
        ):
            with self.subTest(state=state):
                message = stopped_status_message({"session_close_state": state, "close_confirmed": True})
                self.assertIn(expected, message)
        self.assertIn("关闭未确认", stopped_status_message({"close_confirmed": True}))

    def test_full_event_queue_handles_ui_draining_before_drop(self):
        controller = self.controller()

        class DrainedOnFullQueue(queue.Queue):
            def __init__(self):
                super().__init__(maxsize=1)
                self.put_nowait({"event": "old"})

            def put_nowait(self, item):
                if self.full():
                    self.get_nowait()  # UI consumes between Full and producer's drop.
                    raise queue.Full
                return super().put_nowait(item)

        controller.events = DrainedOnFullQueue()
        controller.emit("stopped", close_confirmed=True, session_close_state="no_session")
        self.assertEqual(controller.events.get_nowait()["event"], "stopped")
        self.assertTrue(controller.events.empty())


if __name__ == "__main__":
    unittest.main()
