"""Local-only helpers for testing the packaged first-delivery processes."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import time
from urllib.parse import urlsplit
import urllib.request
import zipfile


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def wait_for(predicate, description: str, processes=(), timeout: float = 20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for process in processes:
            if process.poll() is not None:
                raise RuntimeError(f"{description}: owned process {process.pid} exited {process.returncode}")
        result = predicate()
        if result:
            return result
        time.sleep(0.05)
    raise TimeoutError(description)


def records(path: Path, prefix: str = "") -> list[dict]:
    if not path.exists():
        return []
    result = []
    for line in path.read_text(encoding="utf-8", errors="strict").splitlines():
        if prefix and not line.startswith(prefix):
            continue
        try:
            result.append(json.loads(line[len(prefix):]))
        except json.JSONDecodeError:
            continue  # The writer may still be finishing its last line.
    return result


def extract_verified(archive: Path, target: Path) -> None:
    with zipfile.ZipFile(archive) as source:
        for entry in source.infolist():
            resolved = (target / entry.filename).resolve()
            if not resolved.is_relative_to(target.resolve()):
                raise ValueError("Archive entry escapes delivery workspace")
        source.extractall(target)


def check_hashes(release: Path) -> str:
    manifest = release / "release-manifest.json"
    data = read_json(manifest)
    for relative, expected in data["artifact_sha256"].items():
        path = (release / relative).resolve()
        if not path.is_relative_to(release.resolve()):
            raise ValueError("Manifest path escapes release")
        if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
            raise ValueError(f"Artifact changed: {relative}")
    return hashlib.sha256(manifest.read_bytes()).hexdigest()


def assert_private_acl(path: Path) -> None:
    if os.name != "nt":
        return
    command = (
        "$acl=Get-Acl -LiteralPath $env:G2A_VERIFY_ACL_FILE;"
        "$sid=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value;"
        "$rules=@($acl.Access | ForEach-Object {"
        "@{sid=$_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value;"
        "type=$_.AccessControlType.ToString();inherited=$_.IsInherited}});"
        "@{protected=$acl.AreAccessRulesProtected;owner=$sid;rules=$rules}|ConvertTo-Json -Depth 4 -Compress"
    )
    result = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", command],
        capture_output=True, text=True, check=True, timeout=15,
        env={**os.environ, "G2A_VERIFY_ACL_FILE": str(path)},
    )
    acl = json.loads(result.stdout)
    assert acl["protected"], "Pairing file inherits parent permissions"
    assert {entry["sid"] for entry in acl["rules"]} == {acl["owner"], "S-1-5-18"}
    assert all(entry["type"] == "Allow" and not entry["inherited"] for entry in acl["rules"])


class PlayerHarness:
    """Only the test driver approves; the Agent never receives this authority."""
    def __init__(self, dashboard: str):
        self.base = dashboard.rstrip("/")
        host = urlsplit(self.base).hostname
        if host not in ("127.0.0.1", "::1"):
            raise ValueError("Test harness only connects to its own loopback Hub")
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with self.opener.open(self.base + "/", timeout=3) as response:
            html = response.read().decode("utf-8")
        match = re.search(r'\bconst CSRF = "([0-9a-f]{32})";', html)
        if not match:
            raise RuntimeError("Player dashboard provided no CSRF token")
        self.csrf = match.group(1)

    def request(self, path: str, body: dict | None = None):
        request = urllib.request.Request(
            self.base + path,
            data=json.dumps(body).encode("utf-8") if body is not None else None,
            headers={"Content-Type": "application/json", "X-G2A-CSRF": self.csrf},
        )
        with self.opener.open(request, timeout=3) as response:
            return json.load(response)

    def pending(self, kind: str):
        return self.request("/trusted/pending").get(kind) or []

    def event_stream(self):
        request = urllib.request.Request(
            self.base + "/trusted/events", headers={"X-G2A-CSRF": self.csrf},
        )
        return self.opener.open(request, timeout=5)

    def decide_scope(self, prompt: dict, approved: bool):
        return self.request("/trusted/decide-scope", {
            "prompt_id": prompt["prompt_id"], "approved": approved, "remember_auto_join": False,
        })

    def decide_queue(self, prompt: dict, approved: bool):
        return self.request("/trusted/decide-queue", {
            **{key: prompt[key] for key in ("session_id", "queue_id", "queue_digest", "fingerprint")},
            "approved": approved,
        })


class OwnedProcesses:
    def __init__(self):
        self.items = []
        self.files = []
        self.forced = []

    def start(self, args: list[str], output: Path, env: dict, cwd: Path):
        log = output.open("w", encoding="utf-8")
        self.files.append(log)
        process = subprocess.Popen(
            args, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
        self.items.append(process)
        return process

    def cleanup(self):
        for process in reversed(self.items):
            if process.poll() is None:
                self.forced.append(process.pid)
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            if process.stdin:
                process.stdin.close()
        for file in self.files:
            file.close()


def assert_ports_closed(urls: list[str]) -> None:
    for url in urls:
        parts = urlsplit(url)
        try:
            connection = socket.create_connection((parts.hostname, parts.port), timeout=0.5)
        except OSError:
            continue
        connection.close()
        raise AssertionError(f"Owned listener still open: {parts.port}")
