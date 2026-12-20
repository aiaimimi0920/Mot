import asyncio
import json
import os
import sys
import unittest
from urllib.parse import urlsplit

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_origin import G2AOriginError, StartedExecuting
from g2a_origin.async_sdk import AsyncOriginSDK
from test_audit_regressions import ScriptedTransport, envelope, request


async def async_http_post(url, value):
    parsed = urlsplit(url)
    reader, writer = await asyncio.open_connection(parsed.hostname, parsed.port)
    try:
        body = json.dumps(value).encode()
        head = (
            f"POST {parsed.path} HTTP/1.1\r\nHost: localhost\r\n"
            f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n"
        ).encode()
        writer.write(head + body)
        await writer.drain()
        status = int((await reader.readline()).split()[1])
        length = 0
        while True:
            line = await reader.readline()
            if line in (b"\r\n", b"\n", b""):
                break
            key, value = line.decode().split(":", 1)
            if key.lower() == "content-length":
                length = int(value.strip())
        return status, json.loads(await reader.readexactly(length))
    finally:
        writer.close()
        await writer.wait_closed()


class TestAsyncAuditRegressions(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.sdk = AsyncOriginSDK("slot")
        self.transport = ScriptedTransport()
        self.sdk._core.hub_transport = self.transport
        self.sdk.bind_actor_subject("companion", {})

    async def asyncTearDown(self):
        await self.sdk.close(notify_offline=False)

    async def test_concurrent_duplicate_invokes_handler_once(self):
        entered, release = asyncio.Event(), asyncio.Event()
        effects = []

        @self.sdk.capability("#01")
        async def effect():
            effects.append("done")
            entered.set()
            await release.wait()
            return {"done": True}

        first = asyncio.create_task(self.sdk.handle_origin_execute(request()))
        await asyncio.wait_for(entered.wait(), 3)
        second = asyncio.create_task(self.sdk.handle_origin_execute(request()))
        await asyncio.sleep(0)
        release.set()
        replies = await asyncio.wait_for(asyncio.gather(first, second), 3)
        self.assertEqual([reply.state for reply in replies], ["succeeded", "succeeded"])
        self.assertEqual(effects, ["done"])

    async def test_cancel_sync_failure_is_http_unknown_not_not_accepted(self):
        cancelled = []

        @self.sdk.capability("#01", sustained=True)
        async def effect():
            return StartedExecuting(lambda: cancelled.append(True))

        await self.sdk.handle_origin_execute(request())
        self.transport.sync_errors.append(G2AOriginError("unavailable", 503, "offline"))
        url = await self.sdk.start_loopback_execute_listener()
        status, reply = await asyncio.wait_for(async_http_post(url, envelope(request(kind="cancel"))), 3)
        self.assertEqual((status, reply["acceptance"]), (504, "unknown"))
        self.assertEqual(reply["error"]["code"], "outcome_unknown")
        status, reply = await asyncio.wait_for(async_http_post(url, envelope(request(kind="cancel"))), 3)
        self.assertEqual((status, reply["result"]["state"]), (200, "cancelled"))
        self.assertEqual(cancelled, [True])
        self.assertEqual(len(self.sdk._core.pending_settled_executions), 1)

    async def test_effect_sync_failure_is_unknown_and_retry_uses_ledger(self):
        effects = []

        @self.sdk.capability("#01")
        async def effect():
            effects.append(True)
            return {"done": True}

        for _ in range(2):
            self.transport.sync_errors.append(G2AOriginError("unavailable", 503, "offline"))
            with self.assertRaises(G2AOriginError) as result:
                await self.sdk.handle_origin_execute(request())
            self.assertEqual((result.exception.code, result.exception.http_status), ("outcome_unknown", 504))
        self.assertEqual((await self.sdk.handle_origin_execute(request())).state, "succeeded")
        self.assertEqual(effects, [True])
        self.assertEqual(self.sdk._core.current_rev, 1)
        self.assertEqual(len(self.transport.posts), 3)

    async def test_http_rejects_missing_epoch_and_preserves_request_id(self):
        url = await self.sdk.start_loopback_execute_listener()
        body = envelope()
        body["payload"].pop("epoch")
        status, reply = await asyncio.wait_for(async_http_post(url, body), 3)
        self.assertEqual((status, reply["acceptance"]), (400, "not_accepted"))
        self.assertEqual(reply["request_id"], "request-one")

    async def test_async_chat_duplicate_is_delivered_once(self):
        delivered = []

        async def chat(audience, text, verified):
            await asyncio.sleep(0)
            delivered.append((audience, text, verified))

        self.sdk._core.chat_ui_handler = chat
        req = request("chat", "deliver_chat")
        req.args = {"audience": "player_only", "text": "hello", "ai_provenance": True}
        replies = await asyncio.wait_for(asyncio.gather(
            self.sdk.handle_origin_execute(req), self.sdk.handle_origin_execute(req),
        ), 3)
        self.assertEqual([reply.state for reply in replies], ["succeeded", "succeeded"])
        self.assertEqual(delivered, [("player_only", "hello", True)])
