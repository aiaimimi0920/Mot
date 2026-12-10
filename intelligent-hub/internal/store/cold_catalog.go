package store

import (
	"fmt"
	"slices"
	"sort"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

type indexedColdEntry struct {
	raw            map[string]any
	idSet          map[string]bool
	primaryTerms   []coldTerm
	secondaryTerms []coldTerm
	flatLower      string
}

type IndexedColdSlice struct {
	SliceKey    string
	Title       string
	Description string
	Tags        []string
	tagsLower   []string
	titleLower  string
	matchTitle  bool
	keyLower    string
	entries     []indexedColdEntry
	flatIndex   coldPostings
	termIndex   coldPostings
}

var coldIDFields = map[string]bool{
	"id":         true,
	"item_id":    true,
	"monster_id": true,
	"boss_id":    true,
	"recipe_id":  true,
	"shelf_id":   true,
	"target_id":  true,
	"code":       true,
	"key":        true,
	"sku":        true,
}

var coldPrimaryFields = map[string]bool{
	"id":         true,
	"item_id":    true,
	"monster_id": true,
	"boss_id":    true,
	"recipe_id":  true,
	"shelf_id":   true,
	"target_id":  true,
	"code":       true,
	"key":        true,
	"name":       true,
	"title":      true,
	"label":      true,
	"alias":      true,
	"aliases":    true,
}

var coldIgnoredTermValues = map[string]bool{
	"true":     true,
	"false":    true,
	"null":     true,
	"none":     true,
	"ready":    true,
	"staged":   true,
	"allow":    true,
	"confirm":  true,
	"prohibit": true,
	"normal":   true,
	"common":   true,
}

var conversationalStopBigrams = map[string]bool{
	"帮我": true, "请帮": true, "一下": true, "什么": true, "怎么": true,
	"如何": true, "看看": true, "查一": true, "查下": true, "查询": true,
	"告诉": true, "诉我": true, "现在": true, "目前": true, "当前": true,
	"这个": true, "那个": true, "哪个": true, "哪些": true, "可以": true,
	"能否": true, "需要": true, "我要": true, "我想": true, "给我": true,
	"把这": true, "然后": true, "接着": true, "顺便": true, "并且": true,
	"以及": true, "或者": true, "如果": true, "里面": true, "外面": true,
	"前面": true, "后面": true, "去把": true, "找出": true, "出来": true,
	"进去": true, "进门": true, "喝下": true, "使用": true, "直接": true,
}

func BuildIndexedColdSlice(key string, src model.ColdCatalogSlice) *IndexedColdSlice {
	sliceKey := strings.TrimSpace(src.SliceKey)
	if sliceKey == "" {
		sliceKey = strings.TrimSpace(key)
	}
	title := strings.TrimSpace(src.Title)
	if title == "" {
		title = sliceKey
	}
	tags := make([]string, 0, len(src.Tags))
	tagsLower := make([]string, 0, len(src.Tags))
	for _, t := range src.Tags {
		trimmed := strings.TrimSpace(t)
		if trimmed != "" {
			tags = append(tags, trimmed)
			low := strings.ToLower(trimmed)
			if utf8.RuneCountInString(low) >= 2 {
				tagsLower = append(tagsLower, low)
			}
		}
	}
	indexed := make([]indexedColdEntry, 0, len(src.Entries))
	for _, entry := range src.Entries {
		if len(entry) == 0 {
			continue
		}
		indexed = append(indexed, indexSingleColdEntry(entry))
	}
	flatIndex, termIndex := buildColdPostings(indexed)
	titleLower := strings.ToLower(title)
	return &IndexedColdSlice{
		SliceKey:    sliceKey,
		Title:       title,
		Description: strings.TrimSpace(src.Description),
		Tags:        tags,
		tagsLower:   tagsLower,
		titleLower:  titleLower,
		matchTitle:  utf8.RuneCountInString(titleLower) >= 2,
		keyLower:    strings.ToLower(sliceKey),
		entries:     indexed,
		flatIndex:   flatIndex,
		termIndex:   termIndex,
	}
}

func indexSingleColdEntry(entry map[string]any) indexedColdEntry {
	cp := copyColdEntry(entry)
	idSet := make(map[string]bool)
	primarySeen := make(map[string]bool)
	secondarySeen := make(map[string]bool)
	var primary []coldTerm
	var secondary []coldTerm
	var flatParts []string

	keys := make([]string, 0, len(entry))
	for k := range entry {
		keys = append(keys, k)
	}
	sort.Strings(keys)

	addTerm := func(fieldLower, val string) {
		low := strings.ToLower(strings.TrimSpace(val))
		if low == "" || coldIgnoredTermValues[low] {
			return
		}
		flatParts = append(flatParts, low)
		if coldIDFields[fieldLower] {
			idSet[low] = true
		}
		rLen := utf8.RuneCountInString(low)
		hasHan := containsHan(low)
		if coldPrimaryFields[fieldLower] {
			if (hasHan && rLen >= 2) || (!hasHan && len(low) >= 2) {
				if !primarySeen[low] {
					primarySeen[low] = true
					primary = append(primary, coldTerm{low, 12 + min(rLen, 8)})
				}
			}
			return
		}
		if (hasHan && rLen >= 2 && rLen <= 24) || (!hasHan && len(low) >= 3 && len(low) <= 48) {
			if !secondarySeen[low] {
				secondarySeen[low] = true
				secondary = append(secondary, coldTerm{low, 6 + min(rLen, 6)})
			}
		}
	}

	for _, k := range keys {
		v := cp[k]
		fieldLower := strings.ToLower(strings.TrimSpace(k))
		extractColdValueStrings(fieldLower, v, addTerm, &flatParts)
	}

	return indexedColdEntry{
		raw:            cp,
		idSet:          idSet,
		primaryTerms:   primary,
		secondaryTerms: secondary,
		flatLower:      strings.Join(flatParts, " "),
	}
}

// Catalog snapshots share indexed slices. Own all JSON containers at ingress,
// and copy only returned entries at egress so a caller cannot mutate the index.
func copyColdEntry(entry map[string]any) map[string]any {
	out := make(map[string]any, len(entry))
	for key, value := range entry {
		out[key] = copyColdValue(value)
	}
	return out
}

func copyColdValue(value any) any {
	switch v := value.(type) {
	case map[string]any:
		return copyColdEntry(v)
	case []any:
		out := slices.Clone(v)
		for i, child := range out {
			out[i] = copyColdValue(child)
		}
		return out
	case []string:
		return slices.Clone(v)
	case []map[string]any:
		out := slices.Clone(v)
		for i, child := range out {
			out[i] = copyColdEntry(child)
		}
		return out
	default:
		return v
	}
}

func extractColdValueStrings(fieldLower string, v any, addTerm func(string, string), flatParts *[]string) {
	switch tv := v.(type) {
	case string:
		addTerm(fieldLower, tv)
	case []string:
		for _, item := range tv {
			addTerm(fieldLower, item)
		}
	case []any:
		for _, item := range tv {
			extractColdValueStrings(fieldLower, item, addTerm, flatParts)
		}
	case map[string]any:
		subKeys := make([]string, 0, len(tv))
		for sk := range tv {
			subKeys = append(subKeys, sk)
		}
		sort.Strings(subKeys)
		for _, sk := range subKeys {
			extractColdValueStrings(strings.ToLower(sk), tv[sk], addTerm, flatParts)
		}
	case float64, int, int64, bool:
		s := strings.ToLower(fmt.Sprintf("%v", tv))
		if coldIDFields[fieldLower] {
			addTerm(fieldLower, s)
		} else {
			*flatParts = append(*flatParts, s)
		}
	}
}

func containsHan(s string) bool {
	for _, r := range s {
		if unicode.Is(unicode.Han, r) {
			return true
		}
	}
	return false
}

func (d *HubStoreData) UpsertColdCatalog(slotID, mode string, slicesMap map[string]model.ColdCatalogSlice) int {
	if d.coldCatalogs == nil {
		d.coldCatalogs = make(map[string]*coldBucket)
	}
	previous := d.coldCatalogs[slotID]
	size := len(slicesMap)
	if previous != nil && mode != "full" {
		size += len(previous.byKey)
	}
	byKey := make(map[string]*IndexedColdSlice, size)
	if previous != nil && mode != "full" {
		for k, sl := range previous.byKey {
			byKey[k] = sl
		}
	}
	for k, sl := range slicesMap {
		idx := BuildIndexedColdSlice(k, sl)
		if idx.SliceKey == "" {
			continue
		}
		if len(idx.entries) == 0 && mode == "upsert" && len(sl.Entries) == 0 {
			delete(byKey, idx.SliceKey)
			continue
		}
		byKey[idx.SliceKey] = idx
	}
	if len(byKey) == 0 {
		delete(d.coldCatalogs, slotID)
		return 0
	}
	bucket := newColdBucket(byKey)
	d.coldCatalogs[slotID] = bucket
	return bucket.entryCount
}

func (d *HubStoreData) ColdCatalogIndexForSlot(slotID string) []model.ColdSliceDescriptor {
	bucket := d.coldCatalogs[slotID]
	if bucket == nil {
		return nil
	}
	out := slices.Clone(bucket.descriptors)
	for i := range out {
		out[i].Tags = slices.Clone(out[i].Tags)
	}
	return out
}

func (d *HubStoreData) ColdCatalogStatsForSlot(slotID string) (int, int) {
	bucket := d.coldCatalogs[slotID]
	if bucket == nil {
		return 0, 0
	}
	return len(bucket.ordered), bucket.entryCount
}

type scoredColdHit struct {
	index int
	score int
	raw   map[string]any
}

// Keep only the best hits for common page sizes. Candidates arrive in
// ascending entry order, so equal scores already have the required order.
func keepColdHit(hits []scoredColdHit, hit scoredColdHit, limit int) []scoredColdHit {
	if limit > 50 {
		return append(hits, hit)
	}
	if len(hits) == limit && hits[limit-1].score >= hit.score {
		return hits
	}
	i := len(hits)
	if i < limit {
		hits = append(hits, hit)
	} else {
		i--
	}
	for i > 0 && hits[i-1].score < hit.score {
		hits[i] = hits[i-1]
		i--
	}
	hits[i] = hit
	return hits
}

func orderColdHits(hits []scoredColdHit, limit int) []scoredColdHit {
	if limit > 50 {
		slices.SortFunc(hits, func(a, b scoredColdHit) int {
			if a.score != b.score {
				return b.score - a.score
			}
			return a.index - b.index
		})
	}
	return hits[:min(limit, len(hits))]
}

// PreFilterColdCatalog executes an in-memory entity & token match against the slot's local cold catalog
// when a player_command arrives, surfacing high-confidence entries directly in ProjectedContext with zero extra RTT.
func (d *HubStoreData) PreFilterColdCatalog(slotID, commandText string, maxPerSlice, maxTotal int) map[string]model.ContextQuerySliceHit {
	return d.PreFilterColdCatalogWithBrief(slotID, commandText, nil, maxPerSlice, maxTotal)
}

// PreFilterColdCatalogWithBrief adds exact ID/name matches from the active
// brief without treating those values as command keywords or n-grams.
func (d *HubStoreData) PreFilterColdCatalogWithBrief(slotID, commandText string, stateBrief map[string]any, maxPerSlice, maxTotal int) map[string]model.ContextQuerySliceHit {
	bucket := d.coldCatalogs[slotID]
	if bucket == nil {
		return nil
	}
	cmdLower := strings.ToLower(strings.TrimSpace(commandText))
	if cmdLower == "" {
		return nil
	}
	if maxPerSlice <= 0 {
		maxPerSlice = 5
	}
	if maxTotal <= 0 {
		maxTotal = 12
	}

	quoted := extractQuotedSegments(cmdLower)
	asciiTokens := extractASCIITokens(cmdLower, 3)
	cjkBigrams, cjkTrigrams := extractCJKNGrams(cmdLower, true)
	briefSeeds := coldBriefSeeds(stateBrief)

	type sliceCandidate struct {
		key      string
		topScore int
		hit      model.ContextQuerySliceHit
	}
	var candidates []sliceCandidate

	for _, sl := range bucket.ordered {
		sliceMentioned := strings.Contains(cmdLower, sl.keyLower) ||
			(sl.matchTitle && strings.Contains(cmdLower, sl.titleLower))
		if !sliceMentioned {
			for _, tg := range sl.tagsLower {
				if strings.Contains(cmdLower, tg) {
					sliceMentioned = true
					break
				}
			}
		}

		var scratch [64]uint64
		matches := newColdCandidates(len(sl.entries), scratch[:], sl.flatIndex == nil)
		if !matches.all {
			for i := 0; !matches.all && i+2 <= len(cmdLower); i++ {
				matches.add(sl.termIndex[coldPrefix(cmdLower[i:i+2])])
				if i+3 <= len(cmdLower) {
					matches.add(sl.termIndex[coldGram(cmdLower[i:])])
				}
			}
			for _, terms := range [][]string{quoted, asciiTokens, cjkTrigrams, cjkBigrams} {
				for _, term := range terms {
					matches.addSubstring(sl.flatIndex, term)
				}
			}
			for seed := range briefSeeds {
				// The posting is only a candidate accelerator. The scorer
				// still requires exact equality with an ID or primary term.
				matches.addSubstring(sl.flatIndex, seed)
			}
		}
		var smallHits [12]scoredColdHit
		hits := smallHits[:0]
		count := 0
		matches.each(len(sl.entries), func(idx int) {
			entry := &sl.entries[idx]
			score := 0
			for _, pt := range entry.primaryTerms {
				if strings.Contains(cmdLower, pt.text) {
					score += pt.weight
				}
			}
			for _, st := range entry.secondaryTerms {
				if strings.Contains(cmdLower, st.text) {
					score += st.weight
				}
			}
			for _, q := range quoted {
				if strings.Contains(entry.flatLower, q) {
					score += 14
				}
			}
			for _, tok := range asciiTokens {
				if strings.Contains(entry.flatLower, tok) {
					score += 6
				}
			}
			for _, tri := range cjkTrigrams {
				if strings.Contains(entry.flatLower, tri) {
					score += 5
				}
			}
			bigramHits := 0
			for _, bi := range cjkBigrams {
				if strings.Contains(entry.flatLower, bi) {
					bigramHits++
				}
			}
			if bigramHits >= 2 {
				score += bigramHits * 2
			} else if bigramHits == 1 && sliceMentioned {
				score += 3
			}
			if len(briefSeeds) != 0 && matchesColdBrief(entry, briefSeeds) {
				score += 12 // once per entry: duplicate IDs and aliases don't outweigh the command
			}

			if score >= 5 {
				count++
				hits = keepColdHit(hits, scoredColdHit{
					index: idx,
					score: score,
					raw:   entry.raw,
				}, maxPerSlice)
			}
		})
		if len(hits) == 0 {
			continue
		}
		hits = orderColdHits(hits, maxPerSlice)
		entriesOut := make([]map[string]any, len(hits))
		for i, h := range hits {
			entriesOut[i] = h.raw
		}
		candidates = append(candidates, sliceCandidate{
			key:      sl.SliceKey,
			topScore: hits[0].score,
			hit: model.ContextQuerySliceHit{
				SliceKey:     sl.SliceKey,
				Title:        sl.Title,
				TotalEntries: len(sl.entries),
				Truncated:    count > maxPerSlice,
				Entries:      entriesOut,
			},
		})
	}

	if len(candidates) == 0 {
		return nil
	}
	slices.SortFunc(candidates, func(a, b sliceCandidate) int {
		if a.topScore != b.topScore {
			return b.topScore - a.topScore
		}
		return strings.Compare(a.key, b.key)
	})

	out := make(map[string]model.ContextQuerySliceHit, len(candidates))
	remaining := maxTotal
	for _, cand := range candidates {
		if remaining <= 0 {
			break
		}
		h := cand.hit
		if len(h.Entries) > remaining {
			h.Entries = h.Entries[:remaining]
			h.Truncated = true
		}
		for i, entry := range h.Entries {
			h.Entries[i] = copyColdEntry(entry)
		}
		remaining -= len(h.Entries)
		out[cand.key] = h
	}
	return out
}

// QueryColdCatalog executes a batched <1ms local lookup across requested cold slices, entry IDs, and keywords.
func (d *HubStoreData) QueryColdCatalog(slotID string, req model.ContextQueryRequest) (map[string]model.ContextQuerySliceHit, int) {
	out := make(map[string]model.ContextQuerySliceHit)
	bucket := d.coldCatalogs[slotID]
	if bucket == nil {
		return out, 0
	}
	limit := req.LimitPerSlice
	if limit <= 0 {
		limit = 12
	}
	if limit > 50 {
		limit = 50
	}

	targetSlices := bucket.ordered
	if len(req.SliceKeys) != 0 {
		targetSlices = nil
		seenSlices := make(map[string]bool)
		for _, rawReqKey := range req.SliceKeys {
			rk := strings.TrimSpace(rawReqKey)
			if rk == "" {
				continue
			}
			if exact, ok := bucket.byKey[rk]; ok {
				if !seenSlices[exact.SliceKey] {
					seenSlices[exact.SliceKey] = true
					targetSlices = append(targetSlices, exact)
				}
				continue
			}
			rkLow := strings.ToLower(rk)
			for _, sl := range bucket.ordered {
				if seenSlices[sl.SliceKey] {
					continue
				}
				if sl.keyLower == rkLow || sl.titleLower == rkLow ||
					strings.Contains(sl.keyLower, rkLow) || strings.Contains(sl.titleLower, rkLow) {
					seenSlices[sl.SliceKey] = true
					targetSlices = append(targetSlices, sl)
				}
			}
		}
	}

	var normIDs []string
	for _, id := range req.EntryIDs {
		low := strings.ToLower(strings.TrimSpace(id))
		if low != "" {
			normIDs = append(normIDs, low)
		}
	}

	var normKeywords []string
	kwSeen := make(map[string]bool)
	addKW := func(s string) {
		low := strings.ToLower(strings.TrimSpace(s))
		if low != "" && !kwSeen[low] {
			kwSeen[low] = true
			normKeywords = append(normKeywords, low)
		}
	}
	for _, kw := range req.Keywords {
		addKW(kw)
		for _, part := range strings.FieldsFunc(kw, func(r rune) bool {
			return unicode.IsSpace(r) || r == ',' || r == '，' || r == '、' || r == ';' || r == '；' || r == '/' || r == '|'
		}) {
			if utf8.RuneCountInString(part) >= 2 {
				addKW(part)
			}
		}
	}
	fallbackBigrams := make([][]string, len(normKeywords))
	for i, keyword := range normKeywords {
		if containsHan(keyword) && utf8.RuneCountInString(keyword) >= 3 {
			fallbackBigrams[i], _ = extractCJKNGrams(keyword, false)
		}
	}

	totalMatched := 0
	noFilters := len(normIDs) == 0 && len(normKeywords) == 0
	var primaryScratch [16]coldEntryRef
	primaryRefs := primaryScratch[:0]

	for _, sl := range targetSlices {
		if noFilters {
			take := len(sl.entries)
			truncated := false
			if take > limit {
				take = limit
				truncated = true
			}
			entriesOut := make([]map[string]any, take)
			for i := 0; i < take; i++ {
				entriesOut[i] = copyColdEntry(sl.entries[i].raw)
			}
			out[sl.SliceKey] = model.ContextQuerySliceHit{
				SliceKey:     sl.SliceKey,
				Title:        sl.Title,
				TotalEntries: len(sl.entries),
				Truncated:    truncated,
				Entries:      entriesOut,
			}
			totalMatched += take
			continue
		}

		var scratch [64]uint64
		matches := newColdCandidates(len(sl.entries), scratch[:], sl.flatIndex == nil)
		for _, id := range normIDs {
			matches.addSubstring(sl.flatIndex, id)
		}
		for i, kw := range normKeywords {
			matches.addSubstring(sl.flatIndex, kw)
			matches.addQueryFallback(sl.flatIndex, fallbackBigrams[i])
		}
		var smallHits [12]scoredColdHit
		hits := smallHits[:0]
		count := 0
		matches.each(len(sl.entries), func(idx int) {
			entry := &sl.entries[idx]
			score := 0
			for _, id := range normIDs {
				if entry.idSet[id] {
					score += 100
				} else if strings.Contains(entry.flatLower, id) {
					score += 40
				}
			}
			for i, kw := range normKeywords {
				if strings.Contains(entry.flatLower, kw) {
					score += 20
					for _, pt := range entry.primaryTerms {
						if strings.Contains(pt.text, kw) {
							score += 12
							break
						}
					}
					for _, st := range entry.secondaryTerms {
						if strings.Contains(st.text, kw) {
							score += 8
							break
						}
					}
				} else if len(fallbackBigrams[i]) > 0 {
					biMatched := 0
					for _, bi := range fallbackBigrams[i] {
						if strings.Contains(entry.flatLower, bi) {
							biMatched++
						}
					}
					if biMatched >= 2 {
						score += biMatched * 3
					}
				}
			}
			if score > 0 {
				count++
				hits = keepColdHit(hits, scoredColdHit{
					index: idx,
					score: score,
					raw:   entry.raw,
				}, limit)
			}
		})
		hits = orderColdHits(hits, limit)
		entriesOut := make([]map[string]any, len(hits))
		if len(hits) != 0 && len(bucket.idIndex) != 0 {
			sliceIdx, _ := slices.BinarySearchFunc(bucket.ordered, sl.SliceKey, func(s *IndexedColdSlice, key string) int {
				return strings.Compare(s.SliceKey, key)
			})
			for i, h := range hits {
				entriesOut[i] = copyColdEntry(h.raw)
				primaryRefs = append(primaryRefs, coldEntryRef{sliceIdx: sliceIdx, entryIdx: h.index})
			}
		} else {
			for i, h := range hits {
				entriesOut[i] = copyColdEntry(h.raw)
			}
		}
		out[sl.SliceKey] = model.ContextQuerySliceHit{
			SliceKey:     sl.SliceKey,
			Title:        sl.Title,
			TotalEntries: len(sl.entries),
			Truncated:    count > limit,
			Entries:      entriesOut,
		}
		totalMatched += len(entriesOut)
	}
	if len(primaryRefs) != 0 {
		totalMatched += bucket.appendColdReferences(out, primaryRefs, min(limit, 8))
	}
	return out, totalMatched
}
