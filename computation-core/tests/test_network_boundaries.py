from __future__ import annotations

import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import socket
import ssl
import sys
import threading
import unittest
from unittest.mock import MagicMock, Mock, patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.core_sdk import CoreSDK
from g2a_core.llm_planner import OpenAICompatibleLLMPlanner
from g2a_core.memory_server import MemoryHTTPClient
from g2a_core.network import OutboundHTTPConnection, connect_outbound_socket
from g2a_core.schemas import G2AError, ProjectedContext


def addresses(ip: str, port: int = 443) -> list[tuple]:
    return [(socket.AF_INET, socket.SOCK_STREAM, socket.IPPROTO_TCP, "", (ip, port))]


def tls_context() -> Mock:
    return Mock(
        minimum_version=ssl.TLSVersion.TLSv1_2,
        maximum_version=ssl.TLSVersion.MAXIMUM_SUPPORTED,
    )


def response(body: bytes = b"{}", status: int = 200) -> MagicMock:
    result = MagicMock(status=status)
    result.read.return_value = body
    result.__enter__.return_value = result
    return result


class NetworkBoundaryTests(unittest.TestCase):
    def test_dial_resolves_once_connects_numeric_and_keeps_hostname_tls13(self) -> None:
        raw, context = Mock(), tls_context()
        with patch("g2a_core.ssrf.socket.getaddrinfo", side_effect=[
            addresses("8.8.8.8"), addresses("127.0.0.1"),
        ]) as resolve, patch("g2a_core.network.socket.socket", return_value=raw):
            result = connect_outbound_socket("https://hub.example.test", ssl_context=context)
        resolve.assert_called_once_with("hub.example.test", 443, type=socket.SOCK_STREAM)
        raw.connect.assert_called_once_with(("8.8.8.8", 443))
        context.wrap_socket.assert_called_once_with(raw, server_hostname="hub.example.test")
        self.assertIs(result, context.wrap_socket.return_value)
        self.assertEqual(context.minimum_version, ssl.TLSVersion.TLSv1_3)

    def test_all_dns_results_are_validated_before_first_connection(self) -> None:
        for blocked in ("127.0.0.1", "10.0.0.1", "169.254.169.254"):
            with self.subTest(blocked=blocked):
                with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=addresses("8.8.8.8") + addresses(blocked)):
                    with patch("g2a_core.network.socket.socket") as dial, self.assertRaises(G2AError) as caught:
                        connect_outbound_socket("https://hub.example.test")
                self.assertEqual(caught.exception.code, "permission_denied")
                dial.assert_not_called()

    def test_new_connection_revalidates_dns_instead_of_reusing_old_approval(self) -> None:
        connection = OutboundHTTPConnection("https://hub.example.test", ssl_context=tls_context())
        with patch("g2a_core.ssrf.socket.getaddrinfo", side_effect=[
            addresses("8.8.8.8"), addresses("127.0.0.1"),
        ]) as resolve, patch("g2a_core.network.socket.socket") as dial:
            connection.connect()
            connection.close()
            with self.assertRaises(G2AError) as caught:
                connection.connect()
        self.assertEqual(caught.exception.code, "permission_denied")
        self.assertEqual(resolve.call_count, 2)
        self.assertEqual(dial.call_count, 1)

    def test_dns_candidate_failover_does_not_resolve_again(self) -> None:
        first, second, context = Mock(), Mock(), tls_context()
        first.connect.side_effect = ConnectionRefusedError("first address unavailable")
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=addresses("8.8.8.8") + addresses("1.1.1.1")) as resolve:
            with patch("g2a_core.network.socket.socket", side_effect=[first, second]):
                connect_outbound_socket("https://hub.example.test", ssl_context=context)
        resolve.assert_called_once()
        first.close.assert_called_once()
        second.connect.assert_called_once_with(("1.1.1.1", 443))

    def test_tls12_only_context_is_rejected_without_dial(self) -> None:
        context = tls_context()
        context.maximum_version = ssl.TLSVersion.TLSv1_2
        with patch("g2a_core.network.socket.socket") as dial, self.assertRaises(G2AError):
            connect_outbound_socket("https://8.8.8.8", ssl_context=context)
        dial.assert_not_called()

    def test_http_host_is_not_replaced_with_numeric_dial_target(self) -> None:
        raw, context = Mock(), tls_context()
        context.wrap_socket.return_value = raw
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=addresses("8.8.8.8")):
            with patch("g2a_core.network.socket.socket", return_value=raw):
                connection = OutboundHTTPConnection("https://hub.example.test", ssl_context=context)
                connection.request("GET", "/events")
                connection.close()
        sent = b"".join(call.args[0] for call in raw.sendall.call_args_list)
        self.assertIn(b"Host: hub.example.test\r\n", sent)
        self.assertNotIn(b"Host: 8.8.8.8", sent)

    def test_sse_rejects_redirect_without_proxy_lookup_or_credential_forwarding(self) -> None:
        sdk = CoreSDK()
        sdk.hub_endpoint, sdk.session_id, sdk.auth_token = "https://hub.example.test", "session", "secret"
        conn, redirect = Mock(), response(status=302)
        redirect.headers = {"Location": "http://169.254.169.254/steal"}
        conn.getresponse.return_value = redirect
        sdk._stop_event.wait = Mock(side_effect=lambda _: sdk._stop_event.set())
        with patch.dict(os.environ, {"HTTPS_PROXY": "http://proxy.invalid:8080"}):
            with patch("urllib.request.getproxies", side_effect=AssertionError("proxy lookup forbidden")):
                with patch("g2a_core.network.OutboundHTTPConnection", return_value=conn) as factory:
                    with patch("g2a_core.core_sdk.threading.Thread") as thread:
                        sdk._start_event_stream_async()
                        thread.call_args.kwargs["target"]()
        factory.assert_called_once()
        self.assertEqual(factory.call_args.args[0], "https://hub.example.test/g2a/v1/core/events?session_id=session")
        conn.request.assert_called_once()
        self.assertEqual(conn.request.call_args.kwargs["headers"]["Authorization"], "Bearer secret")
        redirect.readline.assert_not_called()
        conn.close.assert_called_once()
        self.assertFalse(sdk.is_stream_ready)

    def test_core_mutation_disconnect_is_unknown_and_never_replayed(self) -> None:
        for operation in ("queue.submit", "queue.cancel", "session.authorize"):
            for failure in (http.client.RemoteDisconnected("lost"), TimeoutError("late"), http.client.IncompleteRead(b"")):
                with self.subTest(operation=operation, failure=type(failure).__name__):
                    sdk, conn = CoreSDK(), Mock()
                    sdk.hub_endpoint = "https://hub.example.test"
                    conn.getresponse.side_effect = failure
                    sdk._get_keepalive_conn = Mock(return_value=conn)
                    sdk._reset_keepalive_conn = Mock()
                    with self.assertRaises(G2AError) as caught:
                        sdk._post_envelope(operation, {}, "session")
                    self.assertEqual((caught.exception.code, caught.exception.http_status), ("outcome_unknown", 504))
                    conn.request.assert_called_once()
                    sdk._get_keepalive_conn.assert_called_once()
                    sdk._reset_keepalive_conn.assert_called_once()

    def test_core_safe_query_has_one_bounded_retry(self) -> None:
        for operation in ("queue.query", "context.pull"):
            with self.subTest(operation=operation):
                sdk, first, second = CoreSDK(), Mock(), Mock()
                sdk.hub_endpoint = "https://hub.example.test"
                first.getresponse.side_effect = http.client.RemoteDisconnected("lost")
                second.getresponse.return_value = response(b'{"acceptance":"accepted","result":{"found":true}}')
                sdk._get_keepalive_conn = Mock(side_effect=[first, second])
                sdk._reset_keepalive_conn = Mock()
                self.assertEqual(sdk._post_envelope(operation, {}, "session"), {"found": True})
                self.assertEqual(sdk._get_keepalive_conn.call_count, 2)
                first.request.assert_called_once()
                second.request.assert_called_once()
                second.getresponse.side_effect = http.client.RemoteDisconnected("still lost")
                sdk._get_keepalive_conn = Mock(return_value=second)
                with self.assertRaises(G2AError) as caught:
                    sdk._post_envelope(operation, {}, "session")
                self.assertEqual(caught.exception.code, "unavailable")
                self.assertEqual(sdk._get_keepalive_conn.call_count, 2)

    def test_core_connect_failure_is_not_reported_as_an_executed_mutation(self) -> None:
        sdk, conn = CoreSDK(), Mock(sock=None)
        sdk.hub_endpoint = "https://hub.example.test"
        conn.connect.side_effect = ConnectionRefusedError("offline")
        sdk._get_keepalive_conn = Mock(return_value=conn)
        sdk._reset_keepalive_conn = Mock()
        with self.assertRaises(G2AError) as caught:
            sdk._post_envelope("queue.submit", {}, "session")
        self.assertEqual(caught.exception.code, "unavailable")
        conn.request.assert_not_called()

    def test_core_idle_socket_is_retired_before_mutation_without_replay(self) -> None:
        operations = []

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_args):
                pass

            def do_POST(self):
                request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                operations.append(request["operation"])
                body = b'{"acceptance":"accepted","result":{"ok":true}}'
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                # Simulate an idle server FIN without advertising Connection: close.
                self.close_connection = True

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        sdk = CoreSDK(allow_loopback=True)
        sdk.hub_endpoint = f"http://127.0.0.1:{server.server_port}"
        try:
            with patch("g2a_core.core_sdk.time.monotonic", return_value=100) as clock:
                sdk._post_envelope("context.pull", {}, "session")
                prior = sdk._http_tls.entry[1]
                self.assertIsNotNone(prior.sock)
                clock.return_value = 207  # Real failure was a 107-second model round.
                self.assertEqual(sdk._post_envelope("queue.submit", {}, "session"), {"ok": True})
                self.assertIsNot(sdk._http_tls.entry[1], prior)
                self.assertIsNone(prior.sock)
                self.assertEqual(len(sdk._pooled_conns), 1)
                self.assertEqual(sdk._http_tls.last_used_at, 207)
            self.assertEqual(operations, ["context.pull", "queue.submit"])
        finally:
            sdk._close_all_keepalive_conns()
            server.shutdown()
            thread.join(timeout=3)
            server.server_close()

    def test_core_recent_socket_is_reused_until_idle_boundary(self) -> None:
        sdk = CoreSDK(allow_loopback=True)
        sdk.hub_endpoint = "http://127.0.0.1:1"
        self.addCleanup(sdk._close_all_keepalive_conns)
        with patch("g2a_core.core_sdk.time.monotonic", return_value=100) as clock:
            first = sdk._get_keepalive_conn("127.0.0.1", 1, False)
            clock.return_value = 159
            self.assertIs(sdk._get_keepalive_conn("127.0.0.1", 1, False), first)
            clock.return_value = 160
            self.assertIsNot(sdk._get_keepalive_conn("127.0.0.1", 1, False), first)
        self.assertEqual(len(sdk._pooled_conns), 1)

    def test_memory_mutations_are_never_replayed_after_lost_response(self) -> None:
        for method in ("POST", "PATCH", "DELETE"):
            with self.subTest(method=method):
                client = MemoryHTTPClient("http://127.0.0.1:1", "token", allow_loopback=True)
                conn = Mock()
                conn.getresponse.side_effect = http.client.RemoteDisconnected("lost")
                client._conn = conn
                with self.assertRaises(G2AError) as caught:
                    client._request_json(method, "/g2a/v1/memory/records", {"content": "one"})
                self.assertEqual((caught.exception.code, caught.exception.http_status), ("outcome_unknown", 504))
                conn.request.assert_called_once()
                conn.close.assert_called_once()
                self.assertIsNone(client._conn)

    def test_memory_get_can_retry_once(self) -> None:
        client = MemoryHTTPClient("http://127.0.0.1:1", "token", allow_loopback=True)
        first, second = Mock(), Mock()
        first.getresponse.side_effect = http.client.RemoteDisconnected("lost")
        second.getresponse.return_value = response(b'{"records":[]}')
        client._conn = first
        with patch("g2a_core.memory_server.OutboundHTTPConnection", return_value=second) as factory:
            self.assertEqual(client._request_json("GET", "/g2a/v1/memory/records"), {"records": []})
        factory.assert_called_once()
        first.request.assert_called_once()
        second.request.assert_called_once()
        client.close()

    def test_llm_post_is_not_replayed_after_lost_response(self) -> None:
        planner = OpenAICompatibleLLMPlanner()
        conn = Mock()
        conn.getresponse.side_effect = http.client.RemoteDisconnected("lost")
        planner._get_conn = Mock(return_value=conn)
        planner._reset_conn = Mock()
        result = planner.plan([], ProjectedContext("slot", 1, 1, "digest", {}, []), [])
        self.assertEqual(result.planned_steps, [])
        conn.request.assert_called_once()
        planner._get_conn.assert_called_once()
        planner.close()


if __name__ == "__main__":
    unittest.main()
