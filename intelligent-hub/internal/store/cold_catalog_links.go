package store

import (
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

const coldBriefSeedLimit = 24

var coldBriefIgnoredKeys = map[string]struct{}{
	"format": {}, "stage_id": {}, "rules_note": {}, "coords_and_rules": {},
	"grid_layout": {}, "status_note": {}, "last_feedback": {},
}

func coldBriefSeeds(brief map[string]any) map[string]struct{} {
	if len(brief) == 0 {
		return nil
	}
	seeds := make(map[string]struct{})
	visitColdStrings(brief, 3, true, func(raw string) bool {
		value := strings.TrimSpace(raw)
		// Avoid scanning prose beyond the largest possible 24-rune value.
		if len(value) <= 24*utf8.UTFMax {
			if n := utf8.RuneCountInString(value); n >= 2 && n <= 24 {
				value = strings.ToLower(value)
				if !coldIgnoredTermValues[value] {
					seeds[value] = struct{}{}
				}
			}
		}
		return len(seeds) < coldBriefSeedLimit
	})
	return seeds
}

func matchesColdBrief(entry *indexedColdEntry, seeds map[string]struct{}) bool {
	for id := range entry.idSet {
		if _, ok := seeds[id]; ok {
			return true
		}
	}
	for _, term := range entry.primaryTerms {
		if _, ok := seeds[term.text]; ok {
			return true
		}
	}
	return false
}

// visitColdStrings visits values only, with a stable order for maps and
// arrays. remaining < 0 means no extra depth restriction on catalog JSON.
// The visitor can return false to stop at a bounded number of brief seeds.
func visitColdStrings(v any, remaining int, skipBriefMetadata bool, visit func(string) bool) bool {
	if text, ok := v.(string); ok {
		return visit(text)
	}
	if remaining == 0 {
		return true
	}
	remaining--
	switch v := v.(type) {
	case map[string]any:
		var scratch [12]string
		keys := scratch[:0]
		for k := range v {
			keys = append(keys, k)
		}
		slices.Sort(keys)
		for _, k := range keys {
			if skipBriefMetadata {
				if _, ignored := coldBriefIgnoredKeys[strings.ToLower(strings.TrimSpace(k))]; ignored {
					continue
				}
			}
			if !visitColdStrings(v[k], remaining, skipBriefMetadata, visit) {
				return false
			}
		}
	case []any:
		for _, elem := range v {
			if !visitColdStrings(elem, remaining, skipBriefMetadata, visit) {
				return false
			}
		}
	case []map[string]any:
		for _, elem := range v {
			if !visitColdStrings(elem, remaining, skipBriefMetadata, visit) {
				return false
			}
		}
	case []string:
		for _, elem := range v {
			if !visit(elem) {
				return false
			}
		}
	}
	return true
}

// Only direct, selected hits are sources. Appended entries never become
// sources, so cyclic records cannot turn this into a transitive lookup.
func (b *coldBucket) appendColdReferences(out map[string]model.ContextQuerySliceHit, primary []coldEntryRef, perSlice int) int {
	seen := make(map[coldEntryRef]struct{}, len(primary))
	for _, ref := range primary {
		seen[ref] = struct{}{}
	}
	var visitedIDs map[string]struct{}
	var relatedCount map[int]int
	total := 0
	for _, src := range primary {
		visitColdStrings(b.ordered[src.sliceIdx].entries[src.entryIdx].raw, -1, false, func(raw string) bool {
			id := strings.ToLower(strings.TrimSpace(raw))
			targets := b.idIndex[id]
			if len(targets) == 0 || (len(targets) == 1 && targets[0] == src) {
				return true
			}
			if _, visited := visitedIDs[id]; visited {
				return true
			}
			if visitedIDs == nil {
				visitedIDs = make(map[string]struct{})
			}
			visitedIDs[id] = struct{}{}
			for _, ref := range targets {
				if _, exists := seen[ref]; exists {
					continue
				}
				sl := b.ordered[ref.sliceIdx]
				hit, exists := out[sl.SliceKey]
				if relatedCount[ref.sliceIdx] == perSlice {
					if !hit.Truncated {
						hit.Truncated = true
						out[sl.SliceKey] = hit
					}
					continue
				}
				if !exists {
					hit = model.ContextQuerySliceHit{
						SliceKey: sl.SliceKey, Title: sl.Title, TotalEntries: len(sl.entries),
					}
				}
				hit.Entries = append(hit.Entries, copyColdEntry(sl.entries[ref.entryIdx].raw))
				out[sl.SliceKey] = hit
				if relatedCount == nil {
					relatedCount = make(map[int]int)
				}
				relatedCount[ref.sliceIdx]++
				seen[ref] = struct{}{}
				total++
			}
			return true
		})
	}
	return total
}
