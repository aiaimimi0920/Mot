package store

import (
	"strings"
	"unicode"
	"unicode/utf8"
)

var quoteBracketPairs = [][2]rune{
	{'【', '】'},
	{'「', '」'},
	{'『', '』'},
	{'《', '》'},
	{'"', '"'},
	{'\'', '\''},
	{'“', '”'},
}

func extractQuotedSegments(s string) []string {
	var out []string
	seen := make(map[string]bool)
	for _, pair := range quoteBracketPairs {
		openR, closeR := pair[0], pair[1]
		rem := s
		for {
			start := strings.IndexRune(rem, openR)
			if start < 0 {
				break
			}
			afterOpen := rem[start+utf8.RuneLen(openR):]
			end := strings.IndexRune(afterOpen, closeR)
			if end < 0 {
				break
			}
			seg := strings.TrimSpace(afterOpen[:end])
			if utf8.RuneCountInString(seg) >= 2 && !seen[seg] {
				seen[seg] = true
				out = append(out, seg)
			}
			rem = afterOpen[end+utf8.RuneLen(closeR):]
		}
	}
	return out
}

func extractASCIITokens(s string, minLen int) []string {
	var out []string
	seen := make(map[string]bool)
	start := 0
	for i := 0; i <= len(s); i++ {
		if i < len(s) {
			c := s[i]
			if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
				continue
			}
		}
		if i-start >= minLen {
			tok := s[start:i]
			if !coldIgnoredTermValues[tok] && !seen[tok] {
				seen[tok] = true
				out = append(out, tok)
			}
		}
		start = i + 1
	}
	return out
}

// Keep source byte offsets for the last two Han runes instead of rebuilding
// []rune and copying two or three runes back into a string at every position.
func extractCJKNGrams(s string, filterStops bool) ([]string, []string) {
	var bigrams, trigrams []string
	biSeen := make(map[string]bool)
	triSeen := make(map[string]bool)
	prev, prev2 := -1, -1
	for i, r := range s {
		if !unicode.Is(unicode.Han, r) {
			prev, prev2 = -1, -1
			continue
		}
		end := i + utf8.RuneLen(r)
		if prev >= 0 {
			bi := s[prev:end]
			if (!filterStops || !conversationalStopBigrams[bi]) && !biSeen[bi] {
				biSeen[bi] = true
				bigrams = append(bigrams, bi)
			}
		}
		if prev2 >= 0 {
			tri := s[prev2:end]
			if !triSeen[tri] {
				triSeen[tri] = true
				trigrams = append(trigrams, tri)
			}
		}
		prev, prev2 = i, prev
	}
	return bigrams, trigrams
}
