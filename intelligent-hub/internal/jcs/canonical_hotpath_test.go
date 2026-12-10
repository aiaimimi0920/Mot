package jcs

import (
	"crypto/sha256"
	"fmt"
	"math"
	"math/rand"
	"slices"
	"strconv"
	"strings"
	"testing"
	"unicode/utf16"
)

func TestCanonicalFloatMatchesPreviousEncoding(t *testing.T) {
	check := func(f float64) {
		t.Helper()
		if math.IsNaN(f) || math.IsInf(f, 0) {
			return
		}
		var want string
		switch a := math.Abs(f); {
		case f == 0:
			want = "0"
		case a >= 1e-6 && a < 1e21:
			if math.Trunc(f) == f && a <= 9007199254740991 {
				want = strconv.FormatInt(int64(f), 10)
			} else {
				want = strconv.FormatFloat(f, 'f', -1, 64)
				if strings.Contains(want, ".") {
					want = strings.TrimRight(strings.TrimRight(want, "0"), ".")
				}
			}
		default:
			mant, exp, _ := strings.Cut(strconv.FormatFloat(f, 'e', -1, 64), "e")
			if strings.Contains(mant, ".") {
				mant = strings.TrimRight(strings.TrimRight(mant, "0"), ".")
			}
			n, _ := strconv.Atoi(exp)
			want = fmt.Sprintf("%se%+d", mant, n)
		}
		got, err := CanonicalizeUTF8(f)
		if err != nil || string(got) != want {
			t.Fatalf("%016x got %q (%v), want %q", math.Float64bits(f), got, err, want)
		}
	}
	for _, v := range []float64{math.Copysign(0, -1), 1e-7, 1e-6, math.Nextafter(1e-6, 0),
		9007199254740991, 9007199254740992, math.Nextafter(1e21, 0), 1e21, math.MaxFloat64, math.SmallestNonzeroFloat64} {
		check(v)
	}
	rng := rand.New(rand.NewSource(8785))
	for i := 0; i < 20000; i++ {
		check(math.Float64frombits(rng.Uint64()))
	}
}

func TestCanonicalUTF16AndDigestOwnership(t *testing.T) {
	keys := []string{"", "a", "a🧭", "a\ue000", "aa", "🧭", "\U00010000", "\U0010ffff", "\ud7ff", "\ue000", "\uffff"}
	for _, a := range keys {
		for _, b := range keys {
			want := slices.Compare(utf16.Encode([]rune(a)), utf16.Encode([]rune(b)))
			got := compareUTF16(a, b)
			if (got < 0) != (want < 0) || (got > 0) != (want > 0) {
				t.Fatalf("UTF-16 order of %q vs %q: %d != %d", a, b, got, want)
			}
		}
	}
	for i := 0; i < 16; i++ {
		t.Run(strconv.Itoa(i), func(t *testing.T) {
			t.Parallel()
			v := map[string]any{"\ue000": "\t<>&\u0000", "🧭": []any{1e-8, "南", "\"\\"}}
			const want = `{"🧭":[1e-8,"南","\"\\"],"":"\t<>&\u0000"}`
			tag := t.Name()
			digest := fmt.Sprintf("sha256:%x", sha256.Sum256([]byte(tag+"\x00"+want)))
			for j := 0; j < 20; j++ {
				raw, err := CanonicalizeUTF8(v)
				if err != nil || string(raw) != want {
					t.Fatalf("canonical %q: %v", raw, err)
				}
				raw[0] = '!'
				got, err := DigestSHA256(tag, v)
				if err != nil || got != digest {
					t.Fatalf("digest %q: %v", got, err)
				}
			}
		})
	}
}
