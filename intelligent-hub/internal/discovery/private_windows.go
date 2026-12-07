//go:build windows

package discovery

import (
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"syscall"
)

func secureRuntimeFile(path string) error {
	current, err := user.Current()
	if err != nil {
		return fmt.Errorf("identify desktop credential owner: %w", err)
	}
	// Reset first to remove any explicit default ACL, then drop all inheritance.
	// This operates on a newly created empty file, never its parent directory.
	executable := filepath.Join(os.Getenv("SystemRoot"), "System32", "icacls.exe")
	for _, args := range [][]string{
		{path, "/reset"},
		{path, "/inheritance:r", "/grant:r", "*" + current.Uid + ":(F)", "*S-1-5-18:(F)"},
	} {
		command := exec.Command(executable, args...)
		command.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		if output, err := command.CombinedOutput(); err != nil {
			return fmt.Errorf("restrict desktop credential ACL: %w: %s", err, output)
		}
	}
	return nil
}

func lockRuntimeFile(path string) (*os.File, error) {
	name, err := syscall.UTF16PtrFromString(path)
	if err != nil {
		return nil, err
	}
	handle, err := syscall.CreateFile(name, syscall.GENERIC_READ|syscall.GENERIC_WRITE,
		0, nil, syscall.OPEN_ALWAYS, syscall.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		return nil, err
	}
	return os.NewFile(uintptr(handle), path), nil
}
