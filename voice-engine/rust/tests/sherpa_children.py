"""Handle-based Windows observations and fault injection for private test workers."""

import ctypes as ct
from ctypes import wintypes as w
from contextlib import contextmanager
from pathlib import Path
import time


class Entry(ct.Structure):
    _fields_ = [
        ("size", w.DWORD), ("usage", w.DWORD), ("pid", w.DWORD), ("heap", ct.c_size_t),
        ("module", w.DWORD), ("threads", w.DWORD), ("parent", w.DWORD), ("priority", w.LONG),
        ("flags", w.DWORD), ("name", w.WCHAR * 260),
    ]


def api(name, result, *args):
    fn = getattr(kernel, name)
    fn.restype, fn.argtypes = result, args
    return fn


kernel = ct.WinDLL("kernel32", use_last_error=True)
snapshot = api("CreateToolhelp32Snapshot", w.HANDLE, w.DWORD, w.DWORD)
first = api("Process32FirstW", w.BOOL, w.HANDLE, ct.POINTER(Entry))
next_entry = api("Process32NextW", w.BOOL, w.HANDLE, ct.POINTER(Entry))
close = api("CloseHandle", w.BOOL, w.HANDLE)
open_process = api("OpenProcess", w.HANDLE, w.DWORD, w.BOOL, w.DWORD)
image = api("QueryFullProcessImageNameW", w.BOOL, w.HANDLE, w.DWORD, w.LPWSTR, ct.POINTER(w.DWORD))
terminate = api("TerminateProcess", w.BOOL, w.HANDLE, w.UINT)
wait = api("WaitForSingleObject", w.DWORD, w.HANDLE, w.DWORD)
times = api("GetProcessTimes", w.BOOL, w.HANDLE, *([ct.POINTER(w.FILETIME)] * 4))
new_job = api("CreateJobObjectW", w.HANDLE, ct.c_void_p, w.LPCWSTR)
assign = api("AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
end_job = api("TerminateJobObject", w.BOOL, w.HANDLE, w.UINT)


@contextmanager
def probe_job(proc):
    """Raw Rust test binaries lack the standalone daemon's private worker Job."""
    handle = new_job(None, None)
    if not handle:
        error = ct.get_last_error()
        proc.kill()
        raise ct.WinError(error)
    try:
        if not assign(handle, int(proc._handle)):
            error = ct.get_last_error()
            if proc.poll() is None:
                proc.kill()
                raise ct.WinError(error)
        try:
            yield
        except BaseException:
            if not end_job(handle, 1):
                raise ct.WinError(ct.get_last_error())
            proc.wait(timeout=8)
            wait_for_exit(proc)
            raise
    finally:
        close(handle)


def child_snapshot(parent):
    handle = snapshot(2, 0)  # TH32CS_SNAPPROCESS
    if handle == w.HANDLE(-1).value:
        raise ct.WinError(ct.get_last_error())
    try:
        row = Entry(size=ct.sizeof(Entry))
        children = {}
        ok = first(handle, ct.byref(row))
        while ok:
            if parent is None or row.parent == parent:
                children[row.pid] = row.name
            ok = next_entry(handle, ct.byref(row))
        if ct.get_last_error() != 18:  # ERROR_NO_MORE_FILES
            raise ct.WinError(ct.get_last_error())
        return children
    finally:
        close(handle)


def probe_load():
    """Only outside timed legs. Record counts, never unrelated process details."""
    class MemoryStatus(ct.Structure):
        _fields_ = [("size", w.DWORD), ("load", w.DWORD),
                    ("total", ct.c_uint64), ("available", ct.c_uint64),
                    ("remaining", ct.c_uint64 * 5)]

    status = MemoryStatus(size=ct.sizeof(MemoryStatus))
    memory = api("GlobalMemoryStatusEx", w.BOOL, ct.POINTER(MemoryStatus))
    if not memory(ct.byref(status)):
        raise ct.WinError(ct.get_last_error())
    names = child_snapshot(None).values()
    return {"available_mib": status.available // (1 << 20),
            "compilers": sum(name.lower() in ("rustc.exe", "lld-link.exe") for name in names)}


def lifetime(handle):
    fields = [w.FILETIME() for _ in range(4)]
    if not times(handle, *(ct.byref(f) for f in fields)):
        raise ct.WinError(ct.get_last_error())
    return tuple((f.dwHighDateTime << 32) | f.dwLowDateTime for f in fields[:2])


def owned_pids(proc):
    # Toolhelp's parent ID is historical: a long-running process can have the
    # same parent PID as a newly created daemon. Keep the Popen handle alive
    # across exit, and compare FILETIMEs instead of trusting the numeric PID.
    finished = proc.poll() is not None
    start, end = lifetime(int(proc._handle))
    children = {}
    for pid, name in child_snapshot(proc.pid).items():
        handle = open_process(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            error = ct.get_last_error()
            if error == 87:  # ERROR_INVALID_PARAMETER: exited after the snapshot
                continue
            raise ct.WinError(error)
        try:
            created, _ = lifetime(handle)
            if created >= start and (not finished or created <= end):
                children[pid] = name
        finally:
            close(handle)
    return children


def worker(proc, root, *, stop=False):
    # No WMI or taskkill /T: check a fresh snapshot and the image path on the
    # same process handle that is used for the intentional worker failure.
    expected = root / "talk-local-asr-sherpa.exe"
    ids = [pid for pid, name in owned_pids(proc).items() if name.lower() == expected.name]
    if len(ids) != 1 or proc.poll() is not None:
        raise RuntimeError("expected exactly one private worker")
    handle = open_process(0x1000 | 0x100000 | int(stop), False, ids[0])
    if not handle:
        raise ct.WinError(ct.get_last_error())
    try:
        size = w.DWORD(32768)
        name = ct.create_unicode_buffer(size.value)
        if not image(handle, 0, name, ct.byref(size)):
            raise ct.WinError(ct.get_last_error())
        if (Path(name.value) != expected or ids[0] not in owned_pids(proc)
                or lifetime(handle)[0] < lifetime(int(proc._handle))[0] or proc.poll() is not None):
            raise RuntimeError("private worker ownership changed")
        if stop and (not terminate(handle, 1) or wait(handle, 5000) != 0):
            raise RuntimeError("private worker did not exit")
        return ids[0]
    finally:
        close(handle)


def wait_for_exit(proc):
    if proc.poll() is None:
        raise RuntimeError("daemon still running")
    deadline = time.monotonic() + 8
    while children := owned_pids(proc):
        if time.monotonic() >= deadline:
            raise RuntimeError(f"daemon {proc.pid} left orphan workers: {children}")
        time.sleep(0.03)


@contextmanager
def private_daemon(exe, **kwargs):
    from probe_voice_latency import launch_sidecar
    with launch_sidecar(exe, **kwargs) as (client, proc):
        try:
            yield client, proc
        finally:
            if proc.poll() is None:
                proc.kill()  # only this parent, never a peer or a shared installation
            proc.wait(timeout=5)
            wait_for_exit(proc)
