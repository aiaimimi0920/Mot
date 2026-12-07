"""Bounded RFC 6455 server-frame decoding shared by sync and async clients."""

from __future__ import annotations

from typing import Optional

MAX_MESSAGE_BYTES = 4 << 20


def validate_server_frame_header(first: int, second: int, length: int) -> None:
    opcode = first & 0x0F
    if first & 0x70 or second & 0x80:
        raise ConnectionError("Unexpected WebSocket reserved bits or masked server frame")
    if opcode not in (0, 1, 2, 8, 9, 10):
        raise ConnectionError("Invalid WebSocket opcode")
    encoded_length = second & 0x7F
    if length > MAX_MESSAGE_BYTES:
        raise ConnectionError("WebSocket frame exceeds 4 MiB limit")
    if (encoded_length == 126 and length < 126) or (encoded_length == 127 and length < 65536):
        raise ConnectionError("Non-minimal WebSocket payload length")
    if opcode >= 8 and (not first & 0x80 or length > 125):
        raise ConnectionError("Invalid fragmented or oversized WebSocket control frame")


class WebSocketMessages:
    """Preserve fragments across intervening ping/pong frames."""

    def __init__(self) -> None:
        self._opcode: Optional[int] = None
        self._payload = bytearray()

    def accept(self, first: int, payload: bytes) -> Optional[tuple[int, bytes]]:
        opcode = first & 0x0F
        final = bool(first & 0x80)
        if opcode >= 8:
            if opcode == 8:
                if len(payload) == 1:
                    raise ConnectionError("Invalid WebSocket close payload")
                if len(payload) >= 2:
                    code = int.from_bytes(payload[:2], "big")
                    if code < 1000 or code >= 5000 or code in (1004, 1005, 1006, 1015) or 1016 <= code < 3000:
                        raise ConnectionError("Invalid WebSocket close status")
                    payload[2:].decode("utf-8")
            return opcode, payload
        if opcode == 0:
            if self._opcode is None:
                raise ConnectionError("Unexpected WebSocket continuation")
        elif self._opcode is not None:
            raise ConnectionError("WebSocket data frame interrupted a fragmented message")
        else:
            self._opcode = opcode
        if len(self._payload) + len(payload) > MAX_MESSAGE_BYTES:
            raise ConnectionError("WebSocket message exceeds 4 MiB limit")
        self._payload.extend(payload)
        if not final:
            return None
        message_opcode, data = self._opcode, bytes(self._payload)
        self._opcode = None
        self._payload.clear()
        if message_opcode == 1:
            data.decode("utf-8")
        return message_opcode, data
