from __future__ import annotations

import ipaddress
import os
import socket
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

from g2a_core.schemas import G2AError
from g2a_core.ssrf import resolve_outbound_addresses, validate_outbound_url_against_ssrf


def answers(*values: str, port: int = 443) -> list[tuple]:
    result = []
    for value in values:
        ip = ipaddress.ip_address(value)
        family = socket.AF_INET if ip.version == 4 else socket.AF_INET6
        address = (value, port) if ip.version == 4 else (value, port, 0, 0)
        result.append((family, socket.SOCK_STREAM, socket.IPPROTO_TCP, "", address))
    return result


def endpoint(ip: str, scheme: str = "https") -> str:
    return f"{scheme}://[{ip}]" if ":" in ip else f"{scheme}://{ip}"


class SSRFPolicyTests(unittest.TestCase):
    def assert_blocked(self, url: str, *, allow_loopback: bool = True) -> None:
        with self.assertRaises(G2AError) as caught:
            validate_outbound_url_against_ssrf(url, allow_loopback=allow_loopback)
        self.assertEqual((caught.exception.code, caught.exception.http_status), ("permission_denied", 403))

    def test_remote_dns_names_cannot_claim_loopback_exemption(self) -> None:
        for name in ("hub.example.test", "localhost.example.test", "notlocalhost"):
            for ip in ("127.0.0.1", "::1", "::ffff:127.0.0.1"):
                for scheme in ("http", "https"):
                    with self.subTest(name=name, ip=ip, scheme=scheme):
                        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers(ip)):
                            self.assert_blocked(f"{scheme}://{name}")

    def test_mixed_remote_dns_answers_reject_every_order(self) -> None:
        for blocked in ("127.0.0.1", "::1", "::ffff:127.0.0.1", "10.0.0.1"):
            for values in (("8.8.8.8", blocked), (blocked, "8.8.8.8")):
                with self.subTest(values=values):
                    with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers(*values)):
                        self.assert_blocked("https://hub.example.test")

    def test_localhost_names_allow_only_explicit_loopback_policy(self) -> None:
        for name in ("localhost", "LOCALHOST", "hub.localhost"):
            with self.subTest(name=name):
                with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers("127.0.0.1", "::1", "::ffff:127.0.0.1")):
                    validate_outbound_url_against_ssrf(f"http://{name}", allow_loopback=True)
                    self.assert_blocked(f"https://{name}", allow_loopback=False)

    def test_localhost_dns_name_does_not_exempt_private_or_transition_answers(self) -> None:
        for blocked in ("10.0.0.1", "169.254.169.254", "2002:7f00:1::1", "64:ff9b::7f00:1"):
            with self.subTest(blocked=blocked):
                with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers("127.0.0.1", blocked)):
                    self.assert_blocked("https://hub.localhost")

    def test_loopback_literals_and_ipv4_mapped_literals_remain_supported(self) -> None:
        for ip in ("127.0.0.1", "127.1.2.3", "::1", "::ffff:127.0.0.1"):
            with self.subTest(ip=ip), patch("g2a_core.ssrf.socket.getaddrinfo") as resolve:
                for scheme in ("http", "https"):
                    validate_outbound_url_against_ssrf(endpoint(ip, scheme), allow_loopback=True)
                self.assert_blocked(endpoint(ip), allow_loopback=False)
                resolve.assert_not_called()

    def test_transition_ranges_do_not_inherit_embedded_loopback_or_global_policy(self) -> None:
        transition_ips = (
            "2002:7f00:1::1", "2002:0808:0808::1",
            "64:ff9b::7f00:1", "64:ff9b::808:808",
            "64:ff9b:1::7f00:1", "64:ff9b:1::808:808",
            "2001:0:4136:e378:8000:63bf:80ff:fffe",
        )
        for ip in transition_ips:
            for allow_loopback in (False, True):
                with self.subTest(ip=ip, allow_loopback=allow_loopback):
                    self.assert_blocked(endpoint(ip), allow_loopback=allow_loopback)
                    with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers(ip)):
                        self.assert_blocked("https://hub.example.test", allow_loopback=allow_loopback)

    def test_normal_global_ipv4_ipv6_and_mapped_addresses_remain_supported(self) -> None:
        global_ips = ("8.8.8.8", "1.1.1.1", "2606:4700:4700::1111", "::ffff:8.8.8.8")
        for ip in global_ips:
            for allow_loopback in (False, True):
                with self.subTest(ip=ip, allow_loopback=allow_loopback):
                    validate_outbound_url_against_ssrf(endpoint(ip), allow_loopback=allow_loopback)
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers(*global_ips)) as resolve:
            _, resolved = resolve_outbound_addresses("https://hub.example.test", allow_loopback=True)
        self.assertEqual(resolved, answers(*global_ips))
        resolve.assert_called_once()

    def test_loopback_opt_in_does_not_allow_plaintext_global_connections(self) -> None:
        with patch("g2a_core.ssrf.socket.getaddrinfo", return_value=answers("8.8.8.8")):
            for host in ("hub.example.test", "localhost"):
                with self.subTest(host=host), self.assertRaises(G2AError) as caught:
                    validate_outbound_url_against_ssrf(f"http://{host}", allow_loopback=True)
                self.assertEqual(caught.exception.code, "invalid_arguments")


if __name__ == "__main__":
    unittest.main()
