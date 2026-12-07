from __future__ import annotations

import ipaddress
import socket
from typing import Any
from urllib.parse import ParseResult, urlparse

from .schemas import G2AError


_TRANSITION_PREFIXES = (
    ipaddress.IPv6Network("2002::/16"),
    ipaddress.IPv6Network("64:ff9b::/96"),
    ipaddress.IPv6Network("64:ff9b:1::/48"),
    ipaddress.IPv6Network("2001::/32"),
)


def _unmap_ip(
    raw_ip: ipaddress.IPv4Address | ipaddress.IPv6Address,
) -> ipaddress.IPv4Address | ipaddress.IPv6Address:
    if isinstance(raw_ip, ipaddress.IPv6Address):
        if raw_ip.ipv4_mapped is not None:
            return raw_ip.ipv4_mapped
    return raw_ip


def parse_outbound_url(url: str, allow_loopback: bool = False) -> ParseResult:
    """Validate URL syntax without resolving it before the actual dial."""
    if any(ord(char) <= 32 or ord(char) == 127 for char in url):
        raise G2AError("invalid_arguments", 400, "Endpoint URL contains whitespace or control characters")
    try:
        parsed = urlparse(url)
        host, port = parsed.hostname, parsed.port
    except ValueError as exc:
        raise G2AError("invalid_arguments", 400, f"Invalid endpoint URL: {exc}") from exc
    if parsed.username is not None or parsed.password is not None:
        raise G2AError("invalid_arguments", 400, "Credentials MUST NOT be embedded in endpoint URLs")

    scheme = (parsed.scheme or "").lower()
    if allow_loopback:
        if scheme not in ("https", "http"):
            raise G2AError("invalid_arguments", 400, f"Unsupported URL scheme {scheme!r}")
    else:
        if scheme != "https":
            raise G2AError("invalid_arguments", 400, "Remote Hub endpoints MUST use https:// (TLS 1.3)")

    if not host or "%" in host:
        raise G2AError("invalid_arguments", 400, "Endpoint URL is missing a valid hostname")
    if port is not None and not 1 <= port <= 65535:
        raise G2AError("invalid_arguments", 400, "Invalid endpoint TCP port")
    return parsed


def resolve_outbound_addresses(
    url: str, allow_loopback: bool = False,
) -> tuple[ParseResult, list[tuple[Any, ...]]]:
    """Resolve once and validate every candidate before any socket is opened."""
    parsed = parse_outbound_url(url, allow_loopback)
    host = parsed.hostname
    assert host is not None
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    local_name = host.lower() == "localhost" or host.lower().endswith(".localhost")
    loopback_exempt = allow_loopback and local_name
    try:
        literal = ipaddress.ip_address(host)
    except ValueError:
        try:
            infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
        except socket.gaierror as exc:
            raise G2AError("unavailable", 503, f"Unable to resolve Hub host {host!r}: {exc}") from exc
    else:
        loopback_exempt = allow_loopback and _unmap_ip(literal).is_loopback
        family = socket.AF_INET6 if literal.version == 6 else socket.AF_INET
        address = (str(literal), port, 0, 0) if literal.version == 6 else (str(literal), port)
        infos = [(family, socket.SOCK_STREAM, socket.IPPROTO_TCP, "", address)]

    if not infos:
        raise G2AError("unavailable", 503, f"No addresses resolved for Hub host {host!r}")
    for family, socktype, _, _, address in infos:
        if family not in (socket.AF_INET, socket.AF_INET6) or socktype != socket.SOCK_STREAM:
            raise G2AError("permission_denied", 403, "Unsupported endpoint address family or socket type")
        raw_ip = ipaddress.ip_address(address[0])
        if isinstance(raw_ip, ipaddress.IPv6Address) and any(raw_ip in prefix for prefix in _TRANSITION_PREFIXES):
            raise G2AError("permission_denied", 403, f"IPv6 transition address {raw_ip} blocked by SSRF guard")
        ip = _unmap_ip(raw_ip)
        if ip.is_loopback:
            if not loopback_exempt:
                raise G2AError("permission_denied", 403, "Loopback Hub address blocked by remote SSRF policy")
            continue
        if (
            not ip.is_global
            or ip.is_private
            or ip.is_link_local
            or ip.is_multicast
            or ip.is_unspecified
            or ip.is_reserved
        ):
            raise G2AError("permission_denied", 403, f"Non-global, private, CGNAT, or link-local IP {ip} blocked by SSRF guard")
        if parsed.scheme != "https":
            raise G2AError("invalid_arguments", 400, "Non-loopback Hub connections MUST use https://")
    return parsed, infos


def validate_outbound_url_against_ssrf(url: str, allow_loopback: bool = False) -> None:
    """Validate endpoint policy; transports MUST resolve and validate again at dial time."""
    resolve_outbound_addresses(url, allow_loopback)
