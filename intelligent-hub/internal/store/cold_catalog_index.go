package store

import (
	"math/bits"
	"sort"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

// A slot snapshot is immutable once published. Updating one slice replaces
// the bucket so an Atomic rollback can share the previous snapshot.
type coldBucket struct {
	byKey       map[string]*IndexedColdSlice
	ordered     []*IndexedColdSlice
	descriptors []model.ColdSliceDescriptor
	idIndex     map[string][]coldEntryRef
	entryCount  int
}

type coldEntryRef struct {
	sliceIdx int
	entryIdx int
}

func newColdBucket(byKey map[string]*IndexedColdSlice) *coldBucket {
	keys := make([]string, 0, len(byKey))
	for key := range byKey {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	b := &coldBucket{byKey: byKey, ordered: make([]*IndexedColdSlice, len(keys)),
		descriptors: make([]model.ColdSliceDescriptor, len(keys)),
		idIndex:     make(map[string][]coldEntryRef)}
	for i, key := range keys {
		sl := byKey[key]
		b.ordered[i] = sl
		b.descriptors[i] = model.ColdSliceDescriptor{
			SliceKey: sl.SliceKey, Title: sl.Title, Description: sl.Description,
			Tags: sl.Tags, EntryCount: len(sl.entries),
		}
		b.entryCount += len(sl.entries)
		for j := range sl.entries {
			for id := range sl.entries[j].idSet {
				b.idIndex[id] = append(b.idIndex[id], coldEntryRef{sliceIdx: i, entryIdx: j})
			}
		}
	}
	return b
}

type coldTerm struct {
	text   string
	weight int
}

// Use byte windows, not word boundaries: legacy scoring matches substrings
// anywhere in the flattened text, including across joined fields.
type coldPostings map[uint32][]int

func coldGram(s string) uint32 {
	return uint32(s[0])<<16 | uint32(s[1])<<8 | uint32(s[2])
}

func coldPrefix(s string) uint32 {
	if len(s) == 2 {
		return 1<<24 | uint32(s[0])<<8 | uint32(s[1])
	}
	return coldGram(s)
}

func buildColdPostings(entries []indexedColdEntry) (flat, terms coldPostings) {
	flat, terms = make(coldPostings), make(coldPostings)
	// Bound both indexing work and retained postings. Large slices still have
	// the exact scan path, rather than silently dropping matches.
	budget := 1 << 19
	add := func(p coldPostings, gram uint32, i int) {
		list := p[gram]
		if len(list) == 0 || list[len(list)-1] != i {
			p[gram] = append(list, i)
		}
	}
	for i, entry := range entries {
		budget -= len(entry.flatLower) + len(entry.primaryTerms) + len(entry.secondaryTerms)
		if budget < 0 {
			return nil, nil
		}
		for p := 0; p+3 <= len(entry.flatLower); p++ {
			add(flat, coldGram(entry.flatLower[p:]), i)
		}
		for _, t := range entry.primaryTerms {
			add(terms, coldPrefix(t.text), i)
		}
		for _, t := range entry.secondaryTerms {
			add(terms, coldPrefix(t.text), i)
		}
	}
	return flat, terms
}

type coldCandidates struct {
	words []uint64
	count int
	all   bool
}

func newColdCandidates(n int, scratch []uint64, fullScan bool) coldCandidates {
	if fullScan {
		return coldCandidates{all: true}
	}
	size := (n + 63) / 64
	if size > len(scratch) {
		return coldCandidates{words: make([]uint64, size), count: n}
	}
	return coldCandidates{words: scratch[:size], count: n}
}

func (c *coldCandidates) add(posting []int) {
	if c.all || len(posting) == 0 {
		return
	}
	if len(posting) == c.count {
		c.all = true
		return
	}
	for _, i := range posting {
		c.words[i/64] |= uint64(1) << (i % 64)
	}
}

func (c *coldCandidates) addSubstring(p coldPostings, term string) {
	if c.all {
		return
	}
	if len(term) < 3 {
		c.all = true
		return
	}
	c.add(rarestColdPosting(p, term))
}

// Any match must contain every window. Select the least frequent one,
// then recheck the complete substring in the original scorer.
func rarestColdPosting(p coldPostings, term string) []int {
	best := p[coldGram(term)]
	for i := 1; len(best) != 0 && i+3 <= len(term); i++ {
		if list := p[coldGram(term[i:])]; len(list) < len(best) {
			best = list
		}
	}
	return best
}

// Query's fallback can score only if at least two distinct Han bigrams
// match the same entry. A lone common bigram must not trigger a broad scan.
func (c coldCandidates) addQueryFallback(p coldPostings, bigrams []string) {
	if c.all || len(bigrams) < 2 {
		return
	}
	var first []int
	var seen []uint64
	var scratch [64]uint64
	for _, bi := range bigrams {
		posting := rarestColdPosting(p, bi) // two Han runes are at least six bytes
		if len(posting) == 0 {
			continue
		}
		if first == nil {
			first = posting
			continue
		}
		if seen == nil {
			if len(c.words) <= len(scratch) {
				seen = scratch[:len(c.words)]
			} else {
				seen = make([]uint64, len(c.words))
			}
			for _, i := range first {
				seen[i/64] |= uint64(1) << (i % 64)
			}
		}
		for _, i := range posting {
			w, mask := i/64, uint64(1)<<(i%64)
			c.words[w] |= seen[w] & mask
			seen[w] |= mask
		}
	}
}

func (c coldCandidates) each(n int, visit func(int)) {
	if c.all {
		for i := 0; i < n; i++ {
			visit(i)
		}
		return
	}
	for w, word := range c.words {
		for word != 0 {
			visit(w*64 + bits.TrailingZeros64(word))
			word &= word - 1
		}
	}
}
