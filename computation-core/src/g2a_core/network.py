from __future__ import annotations

import asyncio
import http.client
import socket
import ssl
from contextlib import contextmanager
from typing import Iterator, Mapping

from .schemas import G2AError
from .ssrf import parse_outbound_url, resolve_outbound_addresses


def _outbound_tls_context(
    scheme: str, ssl_context: ssl.SSLContext | None,
) -> ssl.SSLContext | None:
    if scheme != "https":
        return None
    context = ssl_context or ssl.create_default_context()
    if 0 <= context.maximum_version < ssl.TLSVersion.TLSv1_3:
        raise G2AError("invalid_arguments", 400, "Endpoint TLS context must support TLS 1.3")
    if context.minimum_version < ssl.TLSVersion.TLSv1_3:
        context.minimum_version = ssl.TLSVersion.TLSv1_3
    if ssl_context is None:
        context.set_alpn_protocols(["http/1.1"])
    return context


def connect_outbound_socket(
    url: str,
    *,
    allow_loopback: bool = False,
    timeout: float = 8.0,
    ssl_context: ssl.SSLContext | None = None,
) -> socket.socket:
    parsed, addresses = resolve_outbound_addresses(url, allow_loopback)
    context = _outbound_tls_context(parsed.scheme, ssl_context)

    last_error: OSError | None = None
    for family, socktype, protocol, _, address in addresses:
        sock = socket.socket(family, socktype, protocol)
        try:
            sock.settimeout(timeout)
            # address is numeric and every DNS result was validated above.
            # Never pass the hostname to create_connection (which would re-resolve).
            sock.connect(address)
            if context is not None:
                sock = context.wrap_socket(sock, server_hostname=parsed.hostname)
            return sock
        except OSError as exc:
            last_error = exc
            sock.close()
        except BaseException:
            sock.close()
            raise
    assert last_error is not None
    raise last_error


async def open_outbound_stream(
    url: str,
    *,
    allow_loopback: bool = False,
    timeout: float = 8.0,
    ssl_context: ssl.SSLContext | None = None,
) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
    """Resolve off-loop, then connect only validated numeric addresses; cancel safely."""
    async def dial() -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
        parsed, addresses = await asyncio.to_thread(resolve_outbound_addresses, url, allow_loopback)
        context = _outbound_tls_context(parsed.scheme, ssl_context)
        loop = asyncio.get_running_loop()
        last_error: OSError | None = None
        for family, socktype, protocol, _, address in addresses:
            sock = socket.socket(family, socktype, protocol)
            try:
                sock.setblocking(False)
                await loop.sock_connect(sock, address)
                # StreamWriter owns the socket only after a successful handoff.
                return await asyncio.open_connection(
                    sock=sock, ssl=context,
                    server_hostname=parsed.hostname if context is not None else None,
                )
            except OSError as exc:
                last_error = exc
                sock.close()
            except BaseException:
                sock.close()
                raise
        assert last_error is not None
        raise last_error

    return await asyncio.wait_for(dial(), timeout=timeout)


class OutboundHTTPConnection(http.client.HTTPConnection):
    """Direct HTTP/1.1 connection: no environment proxies or redirect handling."""

    def __init__(
        self,
        url: str,
        *,
        allow_loopback: bool = False,
        timeout: float = 8.0,
        ssl_context: ssl.SSLContext | None = None,
    ) -> None:
        parsed = parse_outbound_url(url, allow_loopback)
        self.default_port = 443 if parsed.scheme == "https" else 80
        super().__init__(parsed.hostname, parsed.port or self.default_port, timeout=timeout)
        self._endpoint = url
        self._allow_loopback = allow_loopback
        self._ssl_context = ssl_context

    def connect(self) -> None:
        if self._tunnel_host:
            raise G2AError("permission_denied", 403, "Endpoint proxy tunnels are not permitted")
        self.sock = connect_outbound_socket(
            self._endpoint,
            allow_loopback=self._allow_loopback,
            timeout=self.timeout,
            ssl_context=self._ssl_context,
        )


@contextmanager
def open_http_response(
    url: str,
    *,
    headers: Mapping[str, str] | None = None,
    allow_loopback: bool = False,
    timeout: float = 8.0,
    ssl_context: ssl.SSLContext | None = None,
) -> Iterator[http.client.HTTPResponse]:
    conn = OutboundHTTPConnection(
        url, allow_loopback=allow_loopback, timeout=timeout, ssl_context=ssl_context,
    )
    parsed = parse_outbound_url(url, allow_loopback)
    path = parsed.path or "/"
    if parsed.query:
        path += "?" + parsed.query
    try:
        conn.request("GET", path, headers=dict(headers or {}))
        with conn.getresponse() as response:
            yield response
    finally:
        conn.close()
