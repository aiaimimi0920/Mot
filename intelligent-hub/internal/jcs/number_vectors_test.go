package jcs_test

import (
	"math"
	"strconv"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
)

func TestAppendixBFiniteVectors(t *testing.T) {
	vectors := [][2]string{
		{"0000000000000000", "0"}, {"8000000000000000", "0"},
		{"0000000000000001", "5e-324"}, {"8000000000000001", "-5e-324"},
		{"7fefffffffffffff", "1.7976931348623157e+308"},
		{"ffefffffffffffff", "-1.7976931348623157e+308"},
		{"4340000000000000", "9007199254740992"},
		{"c340000000000000", "-9007199254740992"},
		{"4430000000000000", "295147905179352830000"},
		{"44b52d02c7e14af5", "9.999999999999997e+22"},
		{"44b52d02c7e14af6", "1e+23"},
		{"44b52d02c7e14af7", "1.0000000000000001e+23"},
		{"444b1ae4d6e2ef4e", "999999999999999700000"},
		{"444b1ae4d6e2ef4f", "999999999999999900000"},
		{"444b1ae4d6e2ef50", "1e+21"},
		{"3eb0c6f7a0b5ed8c", "9.999999999999997e-7"},
		{"3eb0c6f7a0b5ed8d", "0.000001"},
		{"41b3de4355555553", "333333333.3333332"},
		{"41b3de4355555554", "333333333.33333325"},
		{"41b3de4355555555", "333333333.3333333"},
		{"41b3de4355555556", "333333333.3333334"},
		{"41b3de4355555557", "333333333.33333343"},
		{"becbf647612f3696", "-0.0000033333333333333333"},
		{"43143ff3c1cb0959", "1424953923781206.2"},
	}
	for _, vector := range vectors {
		t.Run(vector[0], func(t *testing.T) {
			bits, err := strconv.ParseUint(vector[0], 16, 64)
			if err != nil {
				t.Fatal(err)
			}
			value := math.Float64frombits(bits)
			got, err := jcs.CanonicalizeUTF8(value)
			if err != nil || string(got) != vector[1] {
				t.Fatalf("canonicalize: got %q (%v), want %q", got, err, vector[1])
			}
			parsed, err := jcs.ParseStrictJSON([]byte(vector[1]))
			if err != nil {
				t.Fatal(err)
			}
			roundTrip, err := jcs.CanonicalizeUTF8(parsed)
			if err != nil || string(roundTrip) != vector[1] {
				t.Fatalf("strict parse/canonicalize changed value: %q (%v)", roundTrip, err)
			}
		})
	}
}
