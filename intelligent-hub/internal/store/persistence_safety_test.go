package store_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestPersistenceRejectsExistingUnreadableOrEmptyLedger(t *testing.T) {
	for _, raw := range []string{
		"", " \n", "null", "[]", "broken",
		`{"slots":{"s":null}}`, `{"slot_views":{"s":null}}`,
		`{"sessions":{"s":null}}`, `{"queues":{"s|q":null}}`,
		`{"slots":{},"slots":{}}`,
	} {
		t.Run(raw, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "ledger.json")
			if err := os.WriteFile(path, []byte(raw), 0o600); err != nil {
				t.Fatal(err)
			}
			if p, err := store.NewPersistencePort(path); err == nil {
				_ = p.Close()
				t.Fatal("existing invalid ledger silently treated as a new database")
			}
		})
	}
	if p, err := store.NewPersistencePort(t.TempDir()); err == nil {
		_ = p.Close()
		t.Fatal("unreadable ledger directory accepted")
	}
}

func TestPersistenceRecoveryAndCloseReportWriteFailure(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ledger.json")
	p, err := store.NewPersistencePort(path)
	if err != nil {
		t.Fatal(err)
	}
	_, gErr := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.RegisterSession(&store.SessionRecord{SessionID: "s", State: "active"})
		return true, nil
	})
	if gErr != nil {
		t.Fatal(gErr)
	}
	if err := p.Close(); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path+".tmp", 0o700); err != nil {
		t.Fatal(err)
	}
	if reopened, err := store.NewPersistencePort(path); err == nil {
		_ = reopened.Close()
		t.Fatal("restart recovery persistence failure was swallowed")
	}

	path2 := filepath.Join(t.TempDir(), "ledger.json")
	p2, err := store.NewPersistencePort(path2)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path2+".tmp", 0o700); err != nil {
		t.Fatal(err)
	}
	_, _ = store.MutateVolatile(p2, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.ChatPending["s|m"] = "digest"
		return true, nil
	})
	if err := p2.Close(); err == nil {
		t.Fatal("Close swallowed final persistence failure")
	}
	if err := p2.Close(); err == nil {
		t.Fatal("idempotent Close lost previous failure")
	}
}

func TestAdditionalPropertiesFalseWithoutPropertiesRejectsAllKeys(t *testing.T) {
	schema := map[string]any{"type": "object", "additionalProperties": false}
	if err := store.ValidateArgsAgainstSchema(map[string]any{}, schema); err != nil {
		t.Fatal(err)
	}
	if err := store.ValidateArgsAgainstSchema(map[string]any{"undeclared": 1}, schema); err == nil {
		t.Fatal("undeclared argument accepted without a properties table")
	}
}
