from __future__ import annotations

import asyncio
import os
import socket
import ssl
import sys
import unittest
from contextlib import contextmanager
from unittest.mock import AsyncMock, Mock, patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.async_sdk import AsyncCoreSDK
from g2a_core.network import open_outbound_stream
from g2a_core.schemas import G2AError


def addresses(*ips: str) -> list[tuple]:
    return [(socket.AF_INET, socket.SOCK_STREAM, socket.IPPROTO_TCP, "", (ip, 443)) for ip in ips]


@contextmanager
def patch_sockets(**kwargs):
    # Replace only this module's reference; changing socket.socket globally breaks
    # ProactorEventLoop's isinstance checks while an async mock is suspended.
    factory = Mock(**kwargs)
    with patch("g2a_core.network.socket", Mock(socket=factory)):
        yield factory


class AsyncNetworkBoundaryTests(unittest.IsolatedAsyncioTestCase):
    async def test_numeric_dial_keeps_sni_and_tls13_without_second_lookup(self) -> None:
        raw, reader, writer = Mock(), Mock(), Mock()
        context = Mock(minimum_version=ssl.TLSVersion.TLSv1_2, maximum_version=ssl.TLSVersion.MAXIMUM_SUPPORTED)
        with patch("g2a_core.ssrf.socket.getaddrinfo", side_effect=[addresses("8.8.8.8"), addresses("127.0.0.1")]) as resolve:
            with patch_sockets(return_value=raw):
                with patch.object(asyncio.get_running_loop(), "sock_connect", new_callable=AsyncMock) as connect:
                    with patch("g2a_core.network.asyncio.open_connection", new_callable=AsyncMock, return_value=(reader, writer)) as stream:
                        self.assertEqual(await open_outbound_stream("https://hub.example.test", ssl_context=context), (reader, writer))
        resolve.assert_called_once_with("hub.example.test", 443, type=socket.SOCK_STREAM)
        connect.assert_awaited_once_with(raw, ("8.8.8.8", 443))
        stream.assert_awaited_once_with(sock=raw, ssl=context, server_hostname="hub.example.test")
        self.assertEqual(context.minimum_version, ssl.TLSVersion.TLSv1_3)
        raw.setblocking.assert_called_once_with(False)
        raw.close.assert_not_called()

    async def test_mixed_dns_answer_rejected_before_socket_creation(self) -> None:
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=addresses("8.8.8.8", "127.0.0.1")):
            with patch_sockets() as factory:
                with self.assertRaises(G2AError):
                    await open_outbound_stream("https://hub.example.test")
        factory.assert_not_called()

    async def test_connection_retry_uses_same_approved_dns_answer(self) -> None:
        first, second = Mock(), Mock()
        context = Mock(minimum_version=ssl.TLSVersion.TLSv1_3, maximum_version=ssl.TLSVersion.MAXIMUM_SUPPORTED)
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=addresses("8.8.8.8", "1.1.1.1")) as resolve:
            with patch_sockets(side_effect=[first, second]):
                with patch.object(asyncio.get_running_loop(), "sock_connect", new_callable=AsyncMock, side_effect=[OSError("offline"), None]) as connect:
                    with patch("g2a_core.network.asyncio.open_connection", new_callable=AsyncMock, return_value=(Mock(), Mock())):
                        await open_outbound_stream("https://hub.example.test", ssl_context=context)
        resolve.assert_called_once()
        self.assertEqual(connect.await_args_list[-1].args, (second, ("1.1.1.1", 443)))
        first.close.assert_called_once()
        second.close.assert_not_called()

    async def test_cancellation_closes_socket_without_trying_next_candidate(self) -> None:
        raw = Mock()
        with patch_sockets(return_value=raw) as factory:
            with patch.object(asyncio.get_running_loop(), "sock_connect", new_callable=AsyncMock, side_effect=asyncio.CancelledError):
                with self.assertRaises(asyncio.CancelledError):
                    await open_outbound_stream("http://127.0.0.1:1", allow_loopback=True)
        factory.assert_called_once()
        raw.close.assert_called_once()

    async def test_handshake_timeout_closes_socket(self) -> None:
        raw = Mock()

        async def stalled_handshake(**kwargs):
            await asyncio.Event().wait()

        with patch_sockets(return_value=raw):
            with patch.object(asyncio.get_running_loop(), "sock_connect", new_callable=AsyncMock):
                with patch("g2a_core.network.asyncio.open_connection", side_effect=stalled_handshake):
                    with self.assertRaises(TimeoutError):
                        await open_outbound_stream("http://127.0.0.1:1", allow_loopback=True, timeout=0.1)
        raw.close.assert_called_once()

    async def test_real_loopback_stream_works_and_releases_writer(self) -> None:
        received = asyncio.get_running_loop().create_future()

        async def echo(reader, writer):
            try:
                data = await reader.readexactly(4)
                writer.write(data)
                await writer.drain()
                received.set_result(data)
            finally:
                writer.close()
                await writer.wait_closed()

        server = await asyncio.start_server(echo, "127.0.0.1", 0)
        async with server:
            port = server.sockets[0].getsockname()[1]
            reader, writer = await open_outbound_stream(f"http://127.0.0.1:{port}", allow_loopback=True)
            try:
                writer.write(b"ping")
                await writer.drain()
                self.assertEqual(await asyncio.wait_for(reader.readexactly(4), 2), b"ping")
                self.assertEqual(await received, b"ping")
            finally:
                writer.close()
                await writer.wait_closed()

    async def test_async_ws_uses_guarded_dial_and_ipv6_host_header(self) -> None:
        sdk = AsyncCoreSDK(allow_loopback=True)
        sdk._sync_delegate.hub_endpoint = "http://[::1]:1234"
        sdk._sync_delegate.session_id = "session"
        reader = Mock(readuntil=AsyncMock(return_value=b"HTTP/1.1 403 Forbidden\r\n\r\n"))
        writer = Mock(drain=AsyncMock(), wait_closed=AsyncMock())
        with patch("g2a_core.async_sdk.open_outbound_stream", new_callable=AsyncMock, return_value=(reader, writer)) as dial:
            await sdk._ws_stream_loop()
        dial.assert_awaited_once_with("http://[::1]:1234", allow_loopback=True, timeout=10.0, ssl_context=None)
        self.assertIn(b"Host: [::1]:1234\r\n", writer.write.call_args.args[0])
        writer.close.assert_called_once()
        writer.wait_closed.assert_awaited_once()


if __name__ == "__main__":
    unittest.main()
