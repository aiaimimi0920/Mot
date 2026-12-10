package store

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

func TestLedgerReusePreservesMarshalBytes(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ledger.json")
	p, err := NewPersistencePort(path)
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	for i, value := range []string{"<跨语言>", "short"} {
		var want []byte
		_, err := Atomic(p, func(d *HubStoreData) (bool, *model.G2AError) {
			d.SlotViews["slot"] = &SlotView{SlotID: "slot", Epoch: 1, Rev: int64(i),
				StateBrief: map[string]any{"stage": value}}
			raw, marshalErr := json.Marshal(d)
			if marshalErr != nil {
				t.Fatal(marshalErr)
			}
			want = raw
			return true, nil
		})
		if err != nil {
			t.Fatal(err)
		}
		got, readErr := os.ReadFile(path)
		if readErr != nil || !bytes.Equal(got, want) {
			t.Fatalf("persisted encoding differs from Marshal: %v", readErr)
		}
	}
}

func TestLedgerRecreatesCachedParentAndRetainsEncodingBuffer(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "ledger-dir")
	path := filepath.Join(dir, "ledger.json")
	p, err := NewPersistencePort(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := p.Close(); err != nil {
			t.Error(err)
		}
	})
	_, ge := Atomic(p, func(d *HubStoreData) (bool, *model.G2AError) {
		d.SlotViews["slot"] = &SlotView{SlotID: "slot", StateBrief: map[string]any{
			"payload": strings.Repeat("x", 384<<10),
		}}
		return true, nil
	})
	if ge != nil {
		t.Fatal(ge)
	}
	p.mu.RLock()
	dirReady, capacity := p.dirReady, p.encodeBuf.Cap()
	p.mu.RUnlock()
	if !dirReady || capacity <= 256<<10 || capacity > 1<<20 {
		t.Fatalf("expected a cached directory and reusable medium buffer: ready=%v cap=%d", dirReady, capacity)
	}
	if err := os.Rename(dir, dir+".moved"); err != nil {
		t.Fatal(err)
	}
	var want []byte
	_, ge = MutateVolatile(p, func(d *HubStoreData) (bool, *model.G2AError) {
		d.SlotViews["slot"].Rev++
		var err error
		want, err = json.Marshal(d)
		if err != nil {
			t.Fatal(err)
		}
		return true, nil
	})
	if ge != nil {
		t.Fatal(ge)
	}
	if err := p.Flush(); err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(got, want) {
		t.Fatalf("cached-parent recovery did not persist exact snapshot: %v", err)
	}
}
