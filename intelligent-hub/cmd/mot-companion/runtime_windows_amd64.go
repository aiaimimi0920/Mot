package main

import (
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"unsafe"
)

// The launcher owns the only job handle, not inheritable. Enrol *before*
// CreateProcess so even a worker spawned immediately by a child is contained.
// Leave the handle open to process exit, including Ctrl+C and TerminateProcess.
func bindJob() error {
	dll := syscall.NewLazyDLL("kernel32.dll")
	job, _, err := dll.NewProc("CreateJobObjectW").Call(0, 0)
	if job == 0 {
		return err
	}
	// JOBOBJECT_EXTENDED_LIMIT_INFORMATION (Windows x64).
	var limits struct {
		processTime, jobTime int64
		flags                uint32
		reserved             [124]byte
	}
	limits.flags = 0x2000 // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	ok, _, err := dll.NewProc("SetInformationJobObject").Call(job, 9,
		uintptr(unsafe.Pointer(&limits)), unsafe.Sizeof(limits))
	if ok == 0 {
		return err
	}
	self, err := syscall.GetCurrentProcess()
	if err != nil {
		return err
	}
	ok, _, err = dll.NewProc("AssignProcessToJobObject").Call(job, uintptr(self))
	if ok == 0 {
		return err
	}
	return nil
}

// Pin every executable and the game archive at build time. These checks
// supplement, not replace, a signed installer and a protected program directory.
var payloadSHA256 string
var payload = [...]string{"mot-platform.exe", "mot-providerd.exe", "mot-voiced.exe", "mot-game.exe", "game.zip"}

func attributes(path string) (uint32, error) {
	p, err := syscall.UTF16PtrFromString(path)
	if err != nil {
		return 0, err
	}
	a, err := syscall.GetFileAttributes(p)
	if err != nil {
		return 0, err
	}
	if a&syscall.FILE_ATTRIBUTE_REPARSE_POINT != 0 {
		return 0, errors.New("reparse point not allowed")
	}
	return a, nil
}

func localDirectory(path string) error {
	if !filepath.IsAbs(path) || !strings.EqualFold(filepath.VolumeName(path), "C:") ||
		strings.Contains(path[2:], ":") || filepath.Dir(path) == path {
		return errors.New("absolute local C: directory required")
	}
	for p := path; p != filepath.Dir(p); p = filepath.Dir(p) {
		if a, err := attributes(p); err != nil || a&syscall.FILE_ATTRIBUTE_DIRECTORY == 0 {
			return errors.New("missing, redirected or invalid directory")
		}
	}
	return nil
}

func openHandle(path string, access, share, disposition uint32) (syscall.Handle, error) {
	p, err := syscall.UTF16PtrFromString(path)
	if err != nil {
		return 0, err
	}
	return syscall.CreateFile(p, access, share, nil, disposition, syscall.FILE_FLAG_OPEN_REPARSE_POINT, 0)
}

func verifyRuntime(root string) ([]*os.File, error) {
	if len(payloadSHA256) != 64*len(payload) {
		return nil, errors.New("missing build pins; use stage_companion.py")
	}
	if err := localDirectory(root); err != nil {
		return nil, err
	}
	items, err := os.ReadDir(root)
	if err != nil || len(items) != len(payload)+2 {
		return nil, errors.New("unexpected package contents")
	}
	if err := localDirectory(filepath.Join(root, "sherpa")); err != nil {
		return nil, err
	}
	var files []*os.File
	for i, name := range payload {
		path := filepath.Join(root, name)
		if _, err := attributes(path); err != nil {
			return nil, fmt.Errorf("invalid %s", name)
		}
		h, err := openHandle(path, syscall.GENERIC_READ, syscall.FILE_SHARE_READ, syscall.OPEN_EXISTING)
		if err != nil {
			return nil, fmt.Errorf("cannot lock %s: %w", name, err)
		}
		f := os.NewFile(uintptr(h), path)
		files = append(files, f)
		hash := sha256.New()
		if _, err := io.Copy(hash, f); err != nil || fmt.Sprintf("%x", hash.Sum(nil)) != payloadSHA256[i*64:(i+1)*64] {
			return nil, fmt.Errorf("payload digest mismatch: %s", name)
		}
	}
	return files, nil
}

func lockProfile(root, path string, setup bool) error {
	if err := localDirectory(filepath.Dir(path)); err != nil {
		return err
	}
	rel, err := filepath.Rel(root, path)
	if err != nil || rel == "." || filepath.IsLocal(rel) || strings.Contains(path[2:], ":") {
		return errors.New("invalid profile path")
	}
	if setup {
		if err := os.Mkdir(path, 0700); err != nil && !os.IsExist(err) {
			return err
		}
	}
	if err := localDirectory(path); err != nil {
		return err
	}
	const marker = "companion.lock"
	items, err := os.ReadDir(path)
	if err != nil {
		return err
	}
	create := uint32(syscall.OPEN_EXISTING)
	if setup && len(items) == 0 {
		create = syscall.CREATE_NEW
	}
	// A handle, not the existence of the file, owns this profile.
	lock, err := openHandle(filepath.Join(path, marker), syscall.GENERIC_WRITE, 0, create)
	if err != nil {
		return errors.New("profile in use or not initialized with --setup")
	}
	if !regularSingleLink(lock) {
		return errors.New("invalid profile lock")
	}
	for _, entry := range items {
		switch entry.Name() {
		case marker:
			continue
		case "accounts.json", "accounts.json.tmp", "provider.sqlite", "provider.sqlite-wal",
			"provider.sqlite-shm", "provider.sqlite-journal":
		default:
			return errors.New("unexpected file in dedicated profile")
		}
		h, err := openHandle(filepath.Join(path, entry.Name()), syscall.GENERIC_READ, 0, syscall.OPEN_EXISTING)
		if err != nil {
			return errors.New("profile entry in use or inaccessible")
		}
		valid := regularSingleLink(h)
		syscall.CloseHandle(h)
		if !valid {
			return errors.New("invalid profile entry")
		}
	}
	return nil
}

func regularSingleLink(h syscall.Handle) bool {
	var info syscall.ByHandleFileInformation
	return syscall.GetFileInformationByHandle(h, &info) == nil && info.NumberOfLinks == 1 &&
		info.FileAttributes&(syscall.FILE_ATTRIBUTE_DIRECTORY|syscall.FILE_ATTRIBUTE_REPARSE_POINT) == 0
}
