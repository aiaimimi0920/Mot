"""Loopback-only, byte-preserving model recorder for real delivery tests.

No solver, response substitution, code execution, or model fallback exists here.
Only the Agent's original JSON body is forwarded to the configured local gateway.
"""
from __future__ import annotations

import hashlib
import hmac
import http.client
import copy
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
from pathlib import Path
import re
import secrets
import threading
import time
from urllib.parse import urlsplit
import uuid


class ModelAudit:
    def __init__(self, base_url: str, model: str, api_key: str, log: Path, *,
                 request_prefix="g2a-sokoban-", max_calls=8, upstream_timeout=90):
        self.upstream = urlsplit(base_url)
        if (self.upstream.scheme != "http" or self.upstream.hostname != "127.0.0.1"
                or self.upstream.username or self.upstream.password
                or self.upstream.query or self.upstream.fragment):
            raise ValueError("Delivery recorder requires an explicit trusted loopback HTTP gateway")
        self.model, self.api_key, self.log = model, api_key, log
        if not re.fullmatch(r"[a-z0-9-]{1,32}", request_prefix):
            raise ValueError("Invalid request prefix")
        self.request_prefix = request_prefix
        if type(max_calls) is not int or not 1 <= max_calls <= 100:
            raise ValueError("Invalid inference request budget")
        self.max_calls = max_calls
        if (isinstance(upstream_timeout, bool) or not isinstance(upstream_timeout, (int, float))
                or not math.isfinite(upstream_timeout) or not 1 <= upstream_timeout <= 130):
            raise ValueError("Invalid recorder upstream timeout")
        self.upstream_timeout = upstream_timeout
        self.token = secrets.token_hex(24)
        self.calls = []
        self.lock = threading.Lock()
        self.completed = threading.Condition(self.lock)
        owner = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_POST(self):
                owner.forward(self)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = False
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=False)
        self.url = f"http://127.0.0.1:{self.server.server_port}/v1"

    def start(self):
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.thread.join(timeout=5)
        self.server.server_close()

    def completed_calls(self, start: int, *, timeout: float | None = None) -> list[dict]:
        """Do not snapshot a still-running upstream request after the Agent timed out."""
        with self.completed:
            if not 0 <= start <= len(self.calls):
                raise ValueError("Invalid model call offset")
            if not self.completed.wait_for(
                lambda: all("finished_at_ms" in row for row in self.calls[start:]),
                self.upstream_timeout + 5 if timeout is None else timeout,
            ):
                raise TimeoutError("Model recorder has not settled")
            return copy.deepcopy(self.calls[start:])

    def forward(self, handler):
        if handler.path != "/v1/chat/completions" or not hmac.compare_digest(
            handler.headers.get("Authorization", ""), "Bearer " + self.token,
        ):
            handler.send_error(403)
            return
        try:
            length = int(handler.headers.get("Content-Length", "0"))
            if not 0 < length <= 1024 * 1024:
                raise ValueError("Invalid request size")
            raw = handler.rfile.read(length)
            request = json.loads(raw)
            if request.get("model") != self.model or request.get("stream") or request.get("tools"):
                raise ValueError("Unexpected model or tool surface")
            with self.lock:
                if len(self.calls) >= self.max_calls:
                    with self.log.open("a", encoding="utf-8") as output:
                        output.write(json.dumps({
                            "event": "audit_budget_rejected", "status": 429,
                            "max_calls": self.max_calls, "timestamp_ms": int(time.time() * 1000),
                        }) + "\n")
                    handler.send_error(429, "Live inference request budget exhausted")
                    return
                record = {
                    "request_id": self.request_prefix + uuid.uuid4().hex,
                    "request_sha256": hashlib.sha256(raw).hexdigest(),
                    "request": request, "started_at_ms": int(time.time() * 1000),
                }
                self.calls.append(record)
            conn = http.client.HTTPConnection(
                self.upstream.hostname, self.upstream.port, timeout=self.upstream_timeout,
            )
            try:
                headers = {
                    "Content-Type": "application/json",
                    "X-Request-Id": record["request_id"],
                    "X-Neuro-Gateway-Route-Proof-Request": "v1",
                }
                if self.api_key:
                    headers["Authorization"] = "Bearer " + self.api_key
                conn.request("POST", self.upstream.path.rstrip("/") + "/chat/completions", raw, headers)
                response = conn.getresponse()
                body = response.read(4 * 1024 * 1024 + 1)
                if len(body) > 4 * 1024 * 1024:
                    raise ValueError("Model response too large")
                record.update(status=response.status, response_sha256=hashlib.sha256(body).hexdigest())
                if response.status == 200:
                    try:
                        payload = json.loads(body)
                        # Record final answers only, never private reasoning fields or credentials.
                        record.update(
                            response_id=payload.get("id"), returned_model=payload.get("model"),
                            content=payload["choices"][0]["message"].get("content"),
                            finish_reason=payload["choices"][0].get("finish_reason"),
                        )
                    except (ValueError, KeyError, TypeError, IndexError, AttributeError) as error:
                        # A recorder must not turn an upstream malformed 200 into its own 502.
                        record["response_parse_error"] = type(error).__name__
                handler.send_response(response.status)
                handler.send_header("Content-Type", "application/json")
                handler.send_header("Content-Length", str(len(body)))
                handler.end_headers()
                try:
                    handler.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                    record["agent_disconnected_before_response"] = True
            except Exception as error:
                record["error_type"] = type(error).__name__
                handler.send_error(502, "Model request failed")
            finally:
                conn.close()
                record["finished_at_ms"] = int(time.time() * 1000)
                with self.lock:
                    with self.log.open("a", encoding="utf-8") as output:
                        output.write(json.dumps(record, ensure_ascii=False) + "\n")
                    self.completed.notify_all()
        except (ValueError, KeyError, TypeError):
            handler.send_error(400, "Invalid model request")

    def check_plan(self, command: str, directions: list[str], initial: dict) -> dict:
        candidates = []
        for record in self.calls:
            messages = record["request"]["messages"]
            text = messages[1]["content"]
            data = json.loads(text.split("<UNTRUSTED_GAME_DATA>\n", 1)[1].split("\n</UNTRUSTED_GAME_DATA>", 1)[0])
            if data.get("player_command") == command and data["state_brief"]["sokoban"] == initial:
                candidates.append(record)
        assert len(candidates) == 1, "Expected exactly one real model request for the initial command"
        record = candidates[0]
        assert record["status"] == 200 and not record.get("agent_disconnected_before_response")
        content = record["content"].strip()
        if content.startswith("```"):
            content = "\n".join(content.splitlines()[1:-1])
        plan = json.loads(content)
        assert plan["goal_status"] == "completed"
        assert [step["args"]["direction"] for step in plan["steps"]] == directions
        assert all(step["method_id"] == "#20" and step["actor"] == "player"
                   and set(step["args"]) == {"direction"} for step in plan["steps"])
        return {key: record[key] for key in (
            "request_id", "response_id", "returned_model", "request_sha256", "response_sha256",
        )}
