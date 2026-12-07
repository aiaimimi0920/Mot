//go:build !windows

package discovery

import (
	"os"
	"syscall"
)

func secureRuntimeFile(path string) error {
	return os.Chmod(path, 0o600)
}

func lockRuntimeFile(path string) (*os.File, error) {
	file, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		_ = file.Close()
		return nil, err
	}
	return file, nil
}
