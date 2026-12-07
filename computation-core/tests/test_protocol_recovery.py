from __future__ import annotations

import asyncio
import http.client
import json
import os
import queue
import sqlite3
import sys
import threading
import unittest
from unittest.mock import AsyncMock, Mock, patch
from urllib.parse import urlsplit

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.async_sdk import AsyncCoreSDK
from g2a_core.core_sdk import CoreSDK, FunctionCognitivePlanner
from g2a_core.jcs import canonicalize_utf8, parse_strict_json
from g2a_core.llm_planner import OpenAICompatibleLLMPlanner
from g2a_core.mcp_bridge import G2AMCPServer
from g2a_core.memory import InMemoryCompanionStore, MemoryRecord, SpoilerGuard
from g2a_core.memory_server import MemoryHTTPServer
from g2a_core.relay_server import CloudRelayServer
from g2a_core.schemas import CapabilityEntry, FrozenScope, G2AError, MethodCallQueue, PlanDecision, ProjectedContext, QueueReceipt, QueueStep
from g2a_core.sqlite_memory import SQLiteCompanionStore
from g2a_core.websocket_frames import WebSocketMessages, validate_server_frame_header


def sample_queue() -> MethodCallQueue:
    return MethodCallQueue("Q-original", 1, 1, "player_command", True, "test", [QueueStep(0, "#1", "companion", {})])


def sample_context() -> ProjectedContext:
    return ProjectedContext("slot", 1, 2, "digest", {}, [])


def request(base: str, path: str, body: dict | None = None, token: str = "", headers: dict | None = None) -> tuple[int, bytes]:
    parsed = urlsplit(base)
    conn = http.client.HTTPConnection(parsed.hostname, parsed.port, timeout=2)
    hdr = {"Connection": "close", "Content-Type": "application/json", **(headers or {})}
    if token:
        hdr["Authorization"] = "Bearer " + token
    try:
        conn.request("POST" if body is not None else "GET", path, json.dumps(body) if body is not None else None, hdr)
        response = conn.getresponse()
        return response.status, response.read()
    finally:
        conn.close()


class ProtocolRecoveryTests(unittest.TestCase):
    def test_planner_typeerror_is_not_retried_and_optional_arguments_are_independent(self) -> None:
        calls = []

        def bad_planner(caps, ctx, memories, active_goal=None):
            calls.append(active_goal)
            raise TypeError("planner internal bug")

        sdk = CoreSDK(planner=bad_planner)
        with self.assertRaisesRegex(TypeError, "planner internal bug"):
            sdk._call_planner([], sample_context(), [])
        self.assertEqual(len(calls), 1)
        planner = FunctionCognitivePlanner(lambda caps, ctx, memories, recent_outcomes=None: PlanDecision(reply_text=str(recent_outcomes)))
        self.assertEqual(planner.plan([], sample_context(), [], recent_outcomes=["one"]).reply_text, "['one']")

    def test_wire_schema_rejects_boolean_integer_and_container_coercions(self) -> None:
        context = {"slot_id": "slot", "epoch": 1, "rev": 0, "capability_table_digest": "digest"}
        for field, value in (("epoch", True), ("rev", "1"), ("active_methods", {}), ("allowed_timeline_tags", "future"), ("extensions_data", {"bad": []})):
            with self.subTest(field=field), self.assertRaises(G2AError):
                ProjectedContext.from_dict({**context, field: value})
        for field, value in (("sustained", "false"), ("permitted_actors", "companion"), ("params_schema", [])):
            with self.subTest(field=field), self.assertRaises(G2AError):
                CapabilityEntry.from_dict({"method_id": "#1", "name": "act", field: value})
        scope = {"player_id": "p", "core_id": "c", "game_instance_id": "g", "slot_id": "s", "role_kind": "companion", "billing_mode": "free", "capability_table_digest": "d"}
        with self.assertRaises(G2AError):
            FrozenScope.from_dict({**scope, "allow_chat": "false"})
        self.assertEqual(ProjectedContext.from_dict({**context, "allowed_timeline_tags": []}).allowed_timeline_tags, [])

    def test_llm_rejects_redirect_status_and_duplicate_response_keys(self) -> None:
        planner = OpenAICompatibleLLMPlanner()
        fallback = Mock()
        fallback.plan.return_value = PlanDecision(reply_text="fallback")
        planner.fallback_planner = fallback
        conn = Mock()
        planner._get_conn = Mock(return_value=conn)
        try:
            for status, body in ((302, b'{"choices":[]}'), (200, b'{"choices":[],"choices":[]}')):
                conn.getresponse.return_value = Mock(status=status, read=Mock(return_value=body))
                self.assertEqual(planner.plan([], sample_context(), []).reply_text, "fallback")
            self.assertEqual(fallback.plan.call_count, 2)
        finally:
            planner.close()

    def test_stale_submit_preserves_original_error_without_planning_successor(self) -> None:
        fresh = sample_context()
        failure = G2AError("stale_context", 409, "stale", fresh_context=fresh)
        post = Mock(side_effect=failure)
        sdk = CoreSDK(custom_post_fn=post)
        sdk.session_id = "session"
        sdk.on_context_received = Mock()
        with self.assertRaises(G2AError) as caught:
            sdk.submit_queue_with_standard_recovery(sample_queue())
        self.assertIs(caught.exception, failure)
        self.assertIs(sdk.latest_context, fresh)
        sdk.on_context_received.assert_not_called()
        self.assertEqual(post.call_count, 1)

    def test_paused_direct_submit_never_sends(self) -> None:
        post = Mock()
        sdk = CoreSDK(custom_post_fn=post)
        sdk.session_id, sdk.actions_paused = "session", True
        with self.assertRaises(G2AError):
            sdk.submit_queue_with_standard_recovery(sample_queue())
        post.assert_not_called()

    def test_resource_limit_submit_preserves_error_without_sleep_or_replay(self) -> None:
        rejection = G2AError(
            "resource_limit", 429, "refusal cooldown", retry_after_ms=59000, cooldown_ms=60000,
        )
        post = Mock(side_effect=rejection)
        sdk = CoreSDK(custom_post_fn=post)
        sdk.session_id = "session"
        with patch("g2a_core.core_sdk.time.sleep") as sleep:
            with self.assertRaises(G2AError) as caught:
                sdk.submit_queue_with_standard_recovery(sample_queue())
        self.assertIs(caught.exception, rejection)
        self.assertEqual(caught.exception.retry_after_ms, 59000)
        self.assertEqual(caught.exception.cooldown_ms, 60000)
        self.assertEqual(post.call_count, 1)
        self.assertEqual(post.call_args.args[1], "queue.submit")
        sleep.assert_not_called()
        self.assertFalse(sdk.completed_receipts)
        self.assertFalse(sdk.closed)

    def test_failed_resume_propagates_to_stream_reconnect_loop(self) -> None:
        sdk = CoreSDK(custom_post_fn=Mock(side_effect=G2AError("unavailable", 503, "retry")))
        sdk.session_id = "session"
        with self.assertRaises(G2AError):
            sdk.on_stream_reconnected()
        self.assertFalse(sdk.closed)

    def test_terminal_wait_rejects_foreign_receipt_and_query_failure(self) -> None:
        sdk = CoreSDK()
        with self.assertRaises(G2AError):
            sdk.wait_for_queue_terminal("Q1", QueueReceipt("Q2", "completed", []))
        sdk.query_queue = Mock(side_effect=G2AError("revoked", 403, "closed"))
        with self.assertRaises(G2AError):
            sdk.wait_for_queue_terminal("Q1", QueueReceipt("Q1", "running", []))

    def test_strict_json_invalid_utf8_overflow_surrogate_and_depth(self) -> None:
        for raw in (b'"\xff"', b'{"x":1e999}', b'"\\ud800"', b"[" * 66 + b"0" + b"]" * 66):
            with self.subTest(raw=raw[:30]), self.assertRaises(G2AError):
                parse_strict_json(raw)
        self.assertEqual(parse_strict_json(b'"\\ud83d\\ude00"'), "\U0001f600")

    def test_jcs_expands_shortest_decimal_without_truncating_precision(self) -> None:
        self.assertEqual(canonicalize_utf8(1.2345678901234567e-6), b"0.0000012345678901234567")
        self.assertEqual(canonicalize_utf8(1e20), b"100000000000000000000")

    def test_schema_enum_boolean_and_additional_properties(self) -> None:
        validate = OpenAICompatibleLLMPlanner._validate_schema_value
        self.assertFalse(validate(3, {"type": "integer", "enum": [1, 2]}))
        self.assertFalse(validate(True, {"enum": [1]}))
        self.assertFalse(validate({"unexpected": 1}, {"type": "object", "additionalProperties": False}))
        self.assertFalse(validate({"inner": {"bad": 1}}, {
            "type": "object", "properties": {"inner": {"type": "object", "additionalProperties": False}},
        }))

    def test_websocket_fragments_keep_ping_separate(self) -> None:
        decoder = WebSocketMessages()
        self.assertIsNone(decoder.accept(0x01, b'{"x":'))
        self.assertEqual(decoder.accept(0x89, b"ping"), (9, b"ping"))
        self.assertEqual(decoder.accept(0x80, b"1}"), (1, b'{"x":1}'))
        with self.assertRaises(ConnectionError):
            decoder.accept(0x80, b"orphan")

    def test_websocket_rejects_mask_reserved_control_and_nonminimal(self) -> None:
        for first, second, length in ((0x81, 0x80, 0), (0xC1, 0, 0), (0x09, 0, 0), (0x89, 126, 126), (0x81, 126, 1)):
            with self.subTest(first=first, second=second), self.assertRaises(ConnectionError):
                validate_server_frame_header(first, second, length)

    def test_sqlite_compaction_rolls_back_failed_insert_and_preserves_pins(self) -> None:
        store = SQLiteCompanionStore(":memory:")
        try:
            original = MemoryRecord("old", 1, "agent_summary", False, "same_game_companion", "original")
            store.upsert_player_record("player", original)
            invalid = MemoryRecord("summary", 2, "agent_summary", False, "same_game_companion", None)
            with self.assertRaises(sqlite3.IntegrityError):
                store.autonomous_compact("player", invalid)
            self.assertEqual([r.memory_id for r in store.list_records("player")], ["old"])
            store.set_pinned("player", "old", True)
            with self.assertRaises(ValueError):
                store.autonomous_compact("player", original)
            self.assertTrue(store.list_records("player")[0].pinned_by_player)
        finally:
            store.close()

    def test_private_memories_are_not_given_to_companion(self) -> None:
        store = InMemoryCompanionStore()
        store.upsert_player_record("p", MemoryRecord("secret", 1, "player_stated", True, "private_player_only", "secret"))
        self.assertEqual(store.recall_safe("p", SpoilerGuard(1)), [])

    def test_memory_server_requires_explicit_token_mapping(self) -> None:
        store = SQLiteCompanionStore(":memory:")
        server = MemoryHTTPServer(store)
        try:
            base = server.start()
            self.assertEqual(request(base, "/g2a/v1/memory/records", token="alice")[0], 401)
            server.player_tokens["secret"] = "alice"
            self.assertEqual(request(base, "/g2a/v1/memory/records", {"content": "ok", "pinned_by_player": "false"}, "secret")[0], 400)
            self.assertEqual(request(base, "/g2a/v1/memory/records", {"content": "ok"}, "secret")[0], 200)
            bundle = json.loads(request(base, "/g2a/v1/memory/export", token="secret")[1])
            server.player_tokens["other"] = "bob"
            status, _ = request(base, "/g2a/v1/memory/import", {"bundle": bundle, "selected_ids": []}, "other")
            self.assertEqual(status, 200)
            self.assertEqual(store.list_records("bob"), [])
        finally:
            server.stop()
            store.close()

    def test_mcp_http_rejects_public_bind_browser_and_bad_schema(self) -> None:
        server = G2AMCPServer(CoreSDK())
        with self.assertRaises(ValueError):
            server.start_http("0.0.0.0")
        try:
            base = server.start_http()
            ping = {"jsonrpc": "2.0", "id": 1, "method": "ping"}
            self.assertEqual(request(base, "/mcp", ping)[0], 200)
            self.assertEqual(request(base, "/mcp", ping, headers={"Origin": "https://example.com"})[0], 403)
            self.assertEqual(request(base, "/mcp", ping, headers={"Host": "example.com"})[0], 403)
            reply = server.handle_jsonrpc({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "g2a_execute_goal", "arguments": {"objective": "test", "max_turns": 100000},
            }})
            self.assertTrue(reply["result"]["isError"])
        finally:
            server.stop_http()

    def test_relay_uplink_isolated_by_hub_and_shutdown_full_queue(self) -> None:
        relay = CloudRelayServer(relay_token="secret")
        wake, holder = threading.Event(), {}
        relay._pending_replies["req"] = ("hub-a", wake, holder)
        try:
            base = relay.start()
            request(base, "/g2a/v1/relay/up?hub_id=hub-b", {"kind": "reply", "tunnel_req_id": "req", "reply": {}}, "secret")
            self.assertFalse(wake.is_set())
            event = {"session_id": "same-session", "event": "context.push", "payload": {}}
            request(base, "/g2a/v1/relay/up?hub_id=hub-b", {"kind": "event", "event": event}, "secret")
            self.assertNotIn(("hub-a", "same-session"), relay._event_history)
            self.assertIn(("hub-b", "same-session"), relay._event_history)
            full = queue.Queue(maxsize=1)
            full.put({})
            relay._hub_downlinks["full"] = full
        finally:
            relay.stop()


class AsyncProtocolRecoveryTests(unittest.IsolatedAsyncioTestCase):
    async def test_async_planner_with_three_arguments_and_runtime_typeerror(self) -> None:
        class Planner:
            def __init__(self):
                self.calls = 0

            async def plan_async(self, caps, ctx, memories):
                self.calls += 1
                raise TypeError("async planner bug")

        planner = Planner()
        sdk = AsyncCoreSDK(planner=planner)
        with self.assertRaisesRegex(TypeError, "async planner bug"):
            await sdk._invoke_planner([], sample_context(), [])
        self.assertEqual(planner.calls, 1)

    async def test_close_called_by_stream_task_does_not_cancel_itself(self) -> None:
        sdk = AsyncCoreSDK()
        sdk._ws_task = asyncio.current_task()
        await sdk.close(notify_hub=False)
        self.assertTrue(sdk.closed)
        self.assertFalse(asyncio.current_task().cancelling())

    async def test_stale_submit_propagates_original_identity(self) -> None:
        sdk = AsyncCoreSDK()
        sdk._sync_delegate.session_id = "session"
        fresh = sample_context()
        failure = G2AError("stale_context", 409, "stale", fresh_context=fresh)
        sdk._sync_delegate._post_envelope = Mock(side_effect=failure)
        with self.assertRaises(G2AError) as caught:
            await sdk.submit_queue_with_standard_recovery(sample_queue())
        self.assertIs(caught.exception, failure)
        self.assertIs(sdk._sync_delegate.latest_context, fresh)

    async def test_failed_resume_does_not_open_replay_socket(self) -> None:
        sdk = AsyncCoreSDK()
        sdk._sync_delegate.session_id = "session"
        sdk._sync_delegate.hub_endpoint = "http://127.0.0.1:1"
        sdk.resume_session = AsyncMock(side_effect=[G2AError("unavailable", 503, "retry"), asyncio.CancelledError()])
        with patch("g2a_core.async_sdk.open_outbound_stream", new_callable=AsyncMock, side_effect=OSError("offline")) as dial:
            with patch("g2a_core.async_sdk.asyncio.sleep", new_callable=AsyncMock):
                with self.assertRaises(asyncio.CancelledError):
                    await sdk._ws_stream_loop()
        self.assertEqual(dial.await_count, 1)
        self.assertEqual(sdk.resume_session.await_count, 2)


if __name__ == "__main__":
    unittest.main()
