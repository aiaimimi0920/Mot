package discovery

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// LockLedger protects the actual persistence path independently of runtime names.
// The caller must close persistence before releasing this runtime's lifetime lock.
func (r *DesktopRuntime) LockLedger(path string) (string, error) {
	if r.lock == nil || r.ledgerLock != nil {
		return "", fmt.Errorf("desktop ledger ownership cannot be acquired in this state")
	}
	path, err := canonicalLedgerPath(path)
	if err != nil {
		return "", err
	}
	lockPath := path + ".lock"
	if info, err := os.Lstat(lockPath); err == nil && !info.Mode().IsRegular() {
		return "", fmt.Errorf("desktop ledger lock must be a regular file")
	} else if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	lock, err := lockRuntimeFile(lockPath)
	if err != nil {
		return "", fmt.Errorf("desktop ledger already in use or unavailable: %w", err)
	}
	r.ledgerLock = lock
	return path, nil
}

func canonicalLedgerPath(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("desktop ledger path is empty")
	}
	absolute, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	if err := requireLocalVolume(absolute); err != nil {
		return "", err
	}
	// Resolve directory junctions/symlinks so aliases acquire the same lock file.
	parent, err := filepath.EvalSymlinks(filepath.Dir(absolute))
	if err != nil {
		return "", fmt.Errorf("resolve desktop ledger directory: %w", err)
	}
	if err := requireLocalVolume(parent); err != nil {
		return "", err
	}
	actual := filepath.Join(parent, filepath.Base(absolute))
	if info, err := os.Lstat(actual); err == nil && !info.Mode().IsRegular() {
		return "", fmt.Errorf("desktop ledger must be a regular file, not a link")
	} else if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	return actual, nil
}
