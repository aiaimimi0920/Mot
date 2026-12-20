"""Windows process checks for verify_companion.py's private, headless candidate."""

import ctypes as ct
from ctypes import wintypes as w
from pathlib import Path
import time

import sherpa_children as win


def image_path(handle):
    size = w.DWORD(32768)
    name = ct.create_unicode_buffer(size.value)
    if not win.image(handle, 0, name, ct.byref(size)):
        raise ct.WinError(ct.get_last_error())
    return Path(name.value)


def inspect_tree(proc, package, expected, handles, fail_provider):
    """Retain the handles across shutdown. A PID alone can be historical."""
    parents = [(proc.pid, int(proc._handle))]
    names = set()
    provider = None
    while parents:
        parent, owner = parents.pop()
        for pid, name in win.child_snapshot(parent).items():
            selected = fail_provider and parent == proc.pid and name == "mot-providerd.exe"
            handle = win.open_process(0x1000 | 0x100000 | int(selected), False, pid)
            if not handle:
                error = ct.get_last_error()
                if error == 87:  # exited during the snapshot
                    continue
                raise ct.WinError(error)
            started, ended = win.lifetime(owner)
            created, _ = win.lifetime(handle)
            if created < started or (ended and created > ended):
                win.close(handle)
                continue
            handles.append((name, handle))
            names.add(name)
            parents.append((pid, handle))
            if name in expected:
                folder = package / "sherpa" if name == "talk-local-asr-sherpa.exe" else package
                if image_path(handle) != folder / name:
                    raise RuntimeError("unexpected candidate image: " + name)
            if selected:
                provider = (pid, handle)
    if expected - names:
        raise RuntimeError("missing live descendants: " + str(expected - names))
    # A hidden Windows console may still have a console host. It is also
    # retained in handles and must exit, but is not a Mot service.
    if expected == {"mot-platform.exe"} and names - expected - {"conhost.exe"}:
        raise RuntimeError("unexpected service in setup mode")
    if fail_provider:
        if not provider or provider[0] not in win.owned_pids(proc) or proc.poll() is not None:
            raise RuntimeError("private Provider ownership changed")
        if image_path(provider[1]) != package / "mot-providerd.exe" or not win.terminate(provider[1], 1):
            raise RuntimeError("private Provider fault injection failed")
        if proc.wait(timeout=8) != 1:
            raise RuntimeError("launcher did not fail closed after Provider exit")


def verify_exit(handles):
    deadline = time.monotonic() + 8
    try:
        for name, handle in handles:
            if win.wait(handle, max(0, int((deadline - time.monotonic()) * 1000))) != 0:
                raise RuntimeError("orphan: " + name)
    finally:
        for _, handle in handles:
            win.close(handle)
