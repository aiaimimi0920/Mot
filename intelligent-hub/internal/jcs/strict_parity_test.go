package jcs_test

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
)

func TestStrictParserMatchesScannerBoundary(t *testing.T) {
	for _, raw := range [][]byte{
		[]byte(`{"s":"\ud800"}`), []byte(`{"s":"\udc00"}`),
		[]byte{'"', 0xff, '"'}, []byte(strings.Repeat("[", 66) + "0" + strings.Repeat("]", 66)),
		[]byte(strings.Repeat("9", 400)),
	} {
		if _, err := jcs.ParseStrictJSON(raw); err == nil {
			t.Fatalf("strict parser accepted invalid bytes %q", raw)
		}
		if err := jcs.ValidateStrictJSONBytes(raw); err == nil {
			t.Fatalf("scanner accepted invalid bytes %q", raw)
		}
	}
}

func TestCanonicalIntegersUseBinary64AcrossInputRepresentations(t *testing.T) {
	for _, v := range []any{int64(9007199254740993), json.Number("9007199254740993"), float64(9007199254740993)} {
		got, err := jcs.CanonicalizeUTF8(v)
		if err != nil || string(got) != "9007199254740992" {
			t.Fatalf("binary64 canonicalization of %T: %q %v", v, got, err)
		}
	}
	for _, v := range []any{string([]byte{0xff}), map[string]any{string([]byte{0xff}): 1}} {
		if _, err := jcs.CanonicalizeUTF8(v); err == nil {
			t.Fatal("invalid UTF-8 silently replaced in canonical value")
		}
	}
}
