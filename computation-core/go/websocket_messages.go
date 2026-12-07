package g2acore

import (
	"encoding/binary"
	"errors"
	"unicode/utf8"
)

// wsMessages keeps message fragments across interleaved control frames.
type wsMessages struct {
	opcode  byte
	payload []byte
}

func (m *wsMessages) accept(first byte, payload []byte) (byte, []byte, bool, error) {
	opcode := first & 0x0F
	if opcode >= 8 {
		if opcode == 8 {
			if len(payload) == 1 {
				return 0, nil, false, errors.New("invalid WebSocket close payload")
			}
			if len(payload) >= 2 {
				code := binary.BigEndian.Uint16(payload[:2])
				if code < 1000 || code >= 5000 || code == 1004 || code == 1005 || code == 1006 || code == 1015 || (code >= 1016 && code < 3000) || !utf8.Valid(payload[2:]) {
					return 0, nil, false, errors.New("invalid WebSocket close status or reason")
				}
			}
		}
		return opcode, payload, true, nil
	}
	if opcode == 0 {
		if m.opcode == 0 {
			return 0, nil, false, errors.New("unexpected WebSocket continuation")
		}
	} else if m.opcode != 0 {
		return 0, nil, false, errors.New("WebSocket data interrupted fragmented message")
	} else {
		m.opcode = opcode
	}
	if len(m.payload)+len(payload) > 2<<20 {
		return 0, nil, false, errors.New("WebSocket message exceeds 2 MiB")
	}
	m.payload = append(m.payload, payload...)
	if first&0x80 == 0 {
		return 0, nil, false, nil
	}
	opcode, data := m.opcode, m.payload
	m.opcode, m.payload = 0, nil
	if opcode == 1 && !utf8.Valid(data) {
		return 0, nil, false, errors.New("invalid UTF-8 WebSocket text")
	}
	return opcode, data, true, nil
}
