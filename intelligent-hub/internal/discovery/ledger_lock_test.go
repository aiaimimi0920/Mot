package discovery

import (
	"os"
	"path/filepath"
	"testing"
)

func TestDifferentRuntimesCannotShareALedger(t *testing.T) {
	for _, ledgerName := range []string{"hub.ledger.json", "explicit-shared-ledger.json"} {
		t.Run(ledgerName, func(t *testing.T) {
			firstPath := runtimeTestPath(t)
			secondPath := filepath.Join(filepath.Dir(firstPath), "other.runtime.json")
			first, err := AcquireDesktopRuntime(firstPath)
			if err != nil {
				t.Fatal(err)
			}
			defer first.Close()
			second, err := AcquireDesktopRuntime(secondPath)
			if err != nil {
				t.Fatal(err)
			}
			defer second.Close()
			ledgerPath := filepath.Join(filepath.Dir(firstPath), ledgerName)
			original := []byte("existing ledger content")
			if err := os.WriteFile(ledgerPath, original, 0o600); err != nil {
				t.Fatal(err)
			}
			actual, err := first.LockLedger(ledgerPath)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := second.LockLedger(ledgerPath); err == nil {
				t.Fatal("different runtime names allowed concurrent ledger ownership")
			}
			if data, err := os.ReadFile(ledgerPath); err != nil || string(data) != string(original) {
				t.Fatal("ledger lock modified existing persistence data")
			}
			first.Close()
			if recovered, err := second.LockLedger(ledgerPath); err != nil || recovered != actual {
				t.Fatalf("ledger ownership was not released: %v", err)
			}
		})
	}
}

func TestLedgerDirectoryAliasesUseTheSameLock(t *testing.T) {
	firstPath := runtimeTestPath(t)
	root := filepath.Dir(firstPath)
	alias := filepath.Join(root, "directory-alias")
	if err := os.Symlink(root, alias); err != nil {
		t.Skipf("directory symlink is unavailable: %v", err)
	}
	first, err := AcquireDesktopRuntime(firstPath)
	if err != nil {
		t.Fatal(err)
	}
	defer first.Close()
	second, err := AcquireDesktopRuntime(filepath.Join(root, "second.runtime.json"))
	if err != nil {
		t.Fatal(err)
	}
	defer second.Close()
	actual := filepath.Join(root, "shared.json")
	if _, err := first.LockLedger(actual); err != nil {
		t.Fatal(err)
	}
	if _, err := second.LockLedger(filepath.Join(alias, "shared.json")); err == nil {
		t.Fatal("a directory alias bypassed the actual ledger path lock")
	}
}

func TestLedgerLockRequiresActiveRuntimeAndRegularPath(t *testing.T) {
	path := runtimeTestPath(t)
	lease, err := AcquireDesktopRuntime(path)
	if err != nil {
		t.Fatal(err)
	}
	defer lease.Close()
	if _, err := lease.LockLedger(filepath.Dir(path)); err == nil {
		t.Fatal("ledger directory was accepted as a data file")
	}
	lease.Close()
	if _, err := lease.LockLedger(filepath.Join(filepath.Dir(path), "ledger.json")); err == nil {
		t.Fatal("released runtime acquired a new ledger lock")
	}
}
