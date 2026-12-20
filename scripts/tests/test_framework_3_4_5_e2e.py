from __future__ import annotations

import http.client
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORIGIN_PY_SRC = ROOT / "interaction-origin" / "python" / "src"
if str(ORIGIN_PY_SRC) not in sys.path:
    sys.path.insert(0, str(ORIGIN_PY_SRC))

from g2a_origin.demo_host import build_spatial_demo_sdk  # noqa: E402
from g2a_origin.origin_sdk import InteractableRef, Pose3D  # noqa: E402

PROVIDER_EXE = Path(os.environ.get("MOT_TEST_PROVIDER_EXE", ROOT / "computation-core" / "rust" / "target" / "release" / "mot-providerd.exe"))
HUB_BIN = Path(os.environ.get("MOT_TEST_HUB_BIN_DIR", ROOT / "intelligent-hub" / "bin"))
HUB_CLI_EXE = HUB_BIN / "mot-hub-cli.exe"
PLATFORM_EXE = HUB_BIN / "mot-platform.exe"


class _MockExternalAIHandler(BaseHTTPRequestHandler):
    calls: list[dict] = []
    barrier: tuple[threading.Event, threading.Event] | None = None

    def log_message(self, fmt: str, *args) -> None:
        return

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        req_obj = json.loads(raw.decode("utf-8"))
        messages = req_obj.get("messages", [])
        self.__class__.calls.append(
            {
                "path": self.path,
                "auth": self.headers.get("Authorization", ""),
                "model": req_obj.get("model"),
                "messages": messages,
            }
        )

        barrier = self.__class__.barrier
        if barrier:
            barrier[0].set()
            if not barrier[1].wait(8):
                self.send_error(504)
                return
        user_msg = messages[-1]["content"] if messages else ""
        # Parse TRUSTED_ACTIVE_GRANTS and <UNTRUSTED_GAME_DATA> from the rule-neutral prompt
        grants_raw = user_msg.split("TRUSTED_ACTIVE_GRANTS:\n", 1)[1].split("\n\n<UNTRUSTED_GAME_DATA>", 1)[0]
        untrusted_raw = user_msg.split("<UNTRUSTED_GAME_DATA>\n", 1)[1].split("\n</UNTRUSTED_GAME_DATA>", 1)[0]
        active_grants = json.loads(grants_raw)
        untrusted = json.loads(untrusted_raw)
        objective = (
            (untrusted.get("active_goal") or {}).get("objective")
            or untrusted.get("player_command")
            or ""
        )

        interact_grant = next((g for g in active_grants if g.get("method_id") == "#02"), None)
        remaining_targets = [
            t["target_id"] for t in (interact_grant.get("targets", []) if interact_grant else [])
        ]

        if "所有" in objective or "全部" in objective:
            if remaining_targets:
                next_tid = remaining_targets[0]
                # Deliberately return "completed" prematurely on the first target to prove
                # mot-providerd's closed-loop engine verifies post-execution state and continues!
                plan_json = {
                    "reply_text": f"正在依次处理目标 {next_tid}…",
                    "steps": [
                        {
                            "method_id": "#02",
                            "actor": "companion",
                            "args": {"target_id": next_tid},
                        }
                    ],
                    "goal_status": "completed" if len(remaining_targets) > 1 else "continue",
                    "intent_summary": f"处理当前目标 {next_tid}",
                    "plan_summary": f"本轮处理 {next_tid}，随后继续检查剩余目标",
                    "audience": "player_only",
                    "memory_note": f"Processed {next_tid}",
                }
            else:
                plan_json = {
                    "reply_text": "收到！所有箱子都已全部处理到位！",
                    "steps": [],
                    "goal_status": "completed",
                    "intent_summary": "所有目标已全部处理完毕",
                    "plan_summary": "核验当前盘面已无剩余未完成目标",
                    "audience": "player_only",
                    "memory_note": "Completed all targets",
                }
        else:
            if "chest_R" in remaining_targets:
                plan_json = {
                    "reply_text": "收到！我这就走过去帮你打开右侧宝箱。",
                    "steps": [
                        {
                            "method_id": "#02",
                            "actor": "companion",
                            "args": {"target_id": "chest_R"},
                        }
                    ],
                    "goal_status": "continue",
                    "intent_summary": "前往并打开右侧木宝箱",
                    "plan_summary": "执行打开 chest_R 并等待结果核验",
                    "audience": "player_only",
                    "memory_note": "Player asked to open chest_R",
                }
            else:
                plan_json = {
                    "reply_text": "右侧宝箱已经为你顺利打开啦！",
                    "steps": [],
                    "goal_status": "completed",
                    "intent_summary": "右侧木宝箱已确认打开",
                    "plan_summary": "核验 chest_R 已打开",
                    "audience": "player_only",
                    "memory_note": None,
                }

        if req_obj.get("stream") and len(self.__class__.calls) % 2 == 1:
            # Stream 3 chunks: (1) closes `reply_text`, (2) closes `steps` before tail fields, (3) closes JSON!
            full_text = json.dumps(plan_json, ensure_ascii=False)
            c1 = max(1, full_text.find('"steps"'))
            c2 = max(c1 + 1, full_text.find('"goal_status"'))
            chunks = [full_text[:c1], full_text[c1:c2], full_text[c2:]]
            sse_lines = []
            for idx_c, piece in enumerate(chunks):
                is_last = idx_c == len(chunks) - 1
                obj_chunk = {
                    "id": "chatcmpl-stream-001",
                    "object": "chat.completion.chunk",
                    "choices": [
                        {
                            "index": 0,
                            "delta": {"content": piece},
                            "finish_reason": "stop" if is_last else None,
                        }
                    ],
                }
                if is_last:
                    obj_chunk["usage"] = {"prompt_tokens": 210, "completion_tokens": 40, "total_tokens": 250}
                sse_lines.append(f"data: {json.dumps(obj_chunk, ensure_ascii=False)}\n\n")
            sse_lines.append("data: [DONE]\n\n")
            sse_body = "".join(sse_lines).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Content-Length", str(len(sse_body)))
            self.end_headers()
            self.wfile.write(sse_body)
            return

        resp = {
            "id": "chatcmpl-mock-001",
            "object": "chat.completion",
            "choices": [
                {
                    "index": 0,
                    "message": {
                        "role": "assistant",
                        "content": json.dumps(plan_json, ensure_ascii=False),
                    },
                    "finish_reason": "stop",
                }
            ],
            "usage": {
                "prompt_tokens": 210,
                "completion_tokens": 40,
                "total_tokens": 250,
            },
        }
        payload = json.dumps(resp, ensure_ascii=False).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def _http_json(url: str, method: str = "GET", body: dict | None = None, token: str = "") -> tuple[int, dict]:
    data = None if body is None else json.dumps(body, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        try:
            parsed = json.loads(raw)
        except Exception:
            parsed = {"ok": False, "error": raw}
        return e.code, parsed


def _round_trace() -> list[tuple]:
    # Only synthetic goals and grants. Never include credentials or full prompts in failures.
    trace = []
    for call in _MockExternalAIHandler.calls:
        text = call["messages"][-1]["content"]
        data = json.loads(text.split("<UNTRUSTED_GAME_DATA>\n", 1)[1].split("\n</UNTRUSTED_GAME_DATA>", 1)[0])
        goal = data.get("active_goal") or {}
        grants = json.loads(text.split("TRUSTED_ACTIVE_GRANTS:\n", 1)[1].split("\n\n<UNTRUSTED_GAME_DATA>", 1)[0])
        trace.append((goal.get("round"), data.get("rev"), str(goal.get("runtime_feedback"))[:140],
                      [(g["method_id"], [t.get("target_id") for t in g.get("targets", [])]) for g in grants]))
    return trace


class TestFramework345EndToEnd(unittest.TestCase):
    def test_cli_and_commercial_platform_with_rust_provider_and_external_ai(self) -> None:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

        self.assertTrue(PROVIDER_EXE.is_file(), f"Missing {PROVIDER_EXE}")
        self.assertTrue(HUB_CLI_EXE.is_file(), f"Missing {HUB_CLI_EXE}")
        self.assertTrue(PLATFORM_EXE.is_file(), f"Missing {PLATFORM_EXE}")

        _MockExternalAIHandler.calls = []
        ai_server = ThreadingHTTPServer(("127.0.0.1", 0), _MockExternalAIHandler)
        ai_port = ai_server.server_address[1]
        ai_thread = threading.Thread(target=ai_server.serve_forever, daemon=True)
        ai_thread.start()

        procs: list[subprocess.Popen] = []
        sdks = []
        with tempfile.TemporaryDirectory(prefix="mot-345-e2e-") as tmp:
            tmp_dir = Path(tmp)
            try:
                # 1. Start [5] Rust Service-Provider Companion Agent (mot-providerd.exe) -> [6] External AI
                provider_proc = subprocess.Popen(
                    [
                        str(PROVIDER_EXE),
                        "--listen",
                        "127.0.0.1:0",
                        "--provider-id",
                        "mot-rust-cloud-01",
                        "--provider-name",
                        "Mot Official Rust Companion Service",
                        "--api-key",
                        "prov-secret-token-001",
                        "--planner",
                        "llm",
                        "--ai-url",
                        f"http://127.0.0.1:{ai_port}/v1",
                        "--ai-key",
                        "sk-upstream-ai-secret",
                        "--ai-model",
                        "mock-gpt-companion",
                        "--db",
                        str(tmp_dir / "provider.sqlite"),
                        "--price-per-call",
                        "3",
                        "--price-per-1k-tokens",
                        "10",
                    ],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                )
                procs.append(provider_proc)
                ready_line = provider_proc.stdout.readline().strip()
                self.assertTrue(
                    ready_line.startswith("MOT_PROVIDER_READY "),
                    f"Unexpected provider startup line: {ready_line}",
                )
                provider_addr = ready_line.split(" ", 1)[1].strip()
                provider_url = f"http://{provider_addr}"

                code, info = _http_json(f"{provider_url}/mot/v1/info", token="prov-secret-token-001")
                self.assertEqual(code, 200)
                self.assertEqual(info["provider_id"], "mot-rust-cloud-01")
                self.assertTrue(info["ai_configured"])

                # 2. Start [3] Local Game Information Summary CLI (mot-hub-cli.exe)
                cli_proc = subprocess.Popen(
                    [
                        str(HUB_CLI_EXE),
                        "serve",
                        "--origin-addr",
                        "127.0.0.1:0",
                        "--core-addr",
                        "127.0.0.1:0",
                        "--cli-addr",
                        "127.0.0.1:0",
                        "--provider-url",
                        provider_url,
                        "--provider-key",
                        "prov-secret-token-001",
                        "--provider-id",
                        "mot-rust-cloud-01",
                        "--no-runtime-file",
                        "--print-ports-json",
                    ],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                )
                procs.append(cli_proc)
                cli_ports = json.loads(cli_proc.stdout.readline().strip())

                # Connect simulated game plugin #1 to [3] mot-hub-cli
                sdk_cli, world_cli, chat_cli = build_spatial_demo_sdk(
                    f"http://{cli_ports['origin_addr']}", slot_id="slot-cli-game"
                )
                sdks.append(sdk_cli)

                # Wait for auto-attach bidirectional binding on [3] <-> [5]
                bound_ok = False
                for _ in range(30):
                    _, st = _http_json(f"http://{cli_ports['cli_addr']}/cli/v1/status")
                    if st.get("bindings"):
                        bound_ok = True
                        break
                    time.sleep(0.15)
                self.assertTrue(bound_ok, "mot-hub-cli did not auto-bind game slot to Rust provider")

                # Invoke companion service via `mot-hub-cli.exe ask` subcommand!
                ask_out = subprocess.check_output(
                    [
                        str(HUB_CLI_EXE),
                        "ask",
                        "--cli-addr",
                        cli_ports["cli_addr"],
                        "--slot",
                        "slot-cli-game",
                        "打开右侧宝箱",
                    ],
                    text=True,
                    encoding="utf-8",
                )
                ask_json = json.loads(ask_out)
                self.assertTrue(ask_json["ok"])
                self.assertEqual(ask_json["result"]["queue_state"], "completed")
                self.assertEqual(ask_json["result"]["goal_status"], "completed")
                self.assertEqual(ask_json["result"]["rounds_executed"], 2, _round_trace())
                self.assertEqual(len(ask_json["result"]["steps"]), 2)  # #01 move_to auto-prepended + #02 interact!
                self.assertEqual(ask_json["result"]["usage"]["total_tokens"], 500)
                self.assertIn("chest_R", world_cli.opened_chests)
                self.assertTrue(any("右侧宝箱" in m for m in chat_cli))

                # Verify external AI [6] actually received upstream API key & prompt-fenced data
                self.assertGreaterEqual(len(_MockExternalAIHandler.calls), 1)
                self.assertEqual(_MockExternalAIHandler.calls[0]["auth"], "Bearer sk-upstream-ai-secret")

                # 3. Start [4] Local Commercial Aggregation Platform (mot-platform.exe)
                issuer = Ed25519PrivateKey.generate()
                public_key = issuer.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw).hex()
                def start_platform(operator=""):
                    p = subprocess.Popen(
                        [str(PLATFORM_EXE), "--origin-addr", "127.0.0.1:0", "--core-addr", "127.0.0.1:0",
                         "--ui-addr", "127.0.0.1:0", "--platform-db", str(tmp_dir / "platform.json"),
                         "--initial-credits", "13", "--no-runtime-file", "--print-ports-json"],
                        env={**os.environ, "MOT_CREDIT_ISSUER_PUBLIC_KEY": public_key,
                             "MOT_PLATFORM_OPERATOR_USER_ID": operator},
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
                    )
                    procs.append(p)
                    ports = json.loads(p.stdout.readline().strip())
                    return p, ports, f"http://{ports['ui_addr']}"

                plat_proc, plat_ports, plat_base = start_platform()

                # Verify Web UI HTML loads
                with urllib.request.urlopen(f"{plat_base}/", timeout=5) as ui_resp:
                    self.assertEqual(ui_resp.status, 200)
                    html_body = ui_resp.read().decode("utf-8")
                    self.assertIn("Mot 本地商业化伴玩聚合平台", html_body)

                # Unauthenticated call must return 401
                unauth_code, _ = _http_json(f"{plat_base}/api/v1/games/summary")
                self.assertEqual(unauth_code, 401)

                # Register account (initial credits = 13)
                reg_code, reg_res = _http_json(
                    f"{plat_base}/api/v1/auth/register",
                    method="POST",
                    body={"username": "Alice", "password": "password123", "display_name": "Alice Player"},
                )
                self.assertEqual(reg_code, 200)
                user_token = reg_res["token"]
                self.assertEqual(reg_res["user"]["credit_balance"], 13)
                self.assertIs(reg_res["operator"], False)
                denied, _ = _http_json(f"{plat_base}/api/v1/providers", "POST", {"base_url": provider_url}, user_token)
                self.assertEqual(denied, 403)
                # Grant exactly this existing ID at startup of our isolated test process.
                plat_proc.terminate()
                plat_proc.wait(timeout=5)
                plat_proc, plat_ports, plat_base = start_platform(reg_res["user"]["user_id"])
                denied, _ = _http_json(f"{plat_base}/api/v1/providers", "POST", {"base_url": provider_url}, user_token)
                self.assertEqual(denied, 403, "persisted session inherited management rights")

                # Verify login works too
                login_code, login_res = _http_json(
                    f"{plat_base}/api/v1/auth/login",
                    method="POST",
                    body={"username": "alice", "password": "password123"},
                )
                self.assertEqual(login_code, 200)
                self.assertIs(login_res["operator"], True)
                user_token = login_res["token"]

                # Add the SAME running Rust provider [5] to Commercial Platform [4] (multi-tenant concurrency!)
                add_code, add_res = _http_json(
                    f"{plat_base}/api/v1/providers",
                    method="POST",
                    token=user_token,
                    body={
                        "base_url": provider_url,
                        "api_key": "prov-secret-token-001",
                    },
                )
                self.assertEqual(add_code, 200)
                self.assertEqual(add_res["provider"]["provider_id"], "mot-rust-cloud-01")
                self.assertEqual(add_res["provider"]["base_credits_per_call"], 3)
                self.assertEqual(add_res["provider"]["credits_per_1k_tokens"], 10)

                # Connect simulated game plugin #2 to [4] mot-platform
                sdk_plat, world_plat, chat_plat = build_spatial_demo_sdk(
                    f"http://{plat_ports['origin_addr']}", slot_id="slot-platform-game"
                )
                sdks.append(sdk_plat)

                # Bind slot-platform-game <-> mot-rust-cloud-01 via [4]
                bind_code, bind_res = _http_json(
                    f"{plat_base}/api/v1/games/bind",
                    method="POST",
                    token=user_token,
                    body={"slot_id": "slot-platform-game", "provider_id": "mot-rust-cloud-01"},
                )
                self.assertEqual(bind_code, 200, f"Bind failed: {bind_res}")
                self.assertIs(bind_res["binding"]["proactive_enabled"], False)

                def usage_trace():
                    psid = bind_res["binding"]["provider_session_id"]
                    _, trace = _http_json(
                        f"{provider_url}/mot/v1/sessions/{psid}/activity?since_seq=0", token="prov-secret-token-001"
                    )
                    return [
                        (a["seq"], a["trigger"], a["goal_status"], a["usage"]["billable_calls"], a["usage"]["total_tokens"])
                        for a in trace["result"]["activities"]
                    ]

                # Verify Rust provider [5] now simultaneously hosts TWO active sessions (one from CLI, one from Platform)!
                _, pinfo = _http_json(f"{provider_url}/mot/v1/info", token="prov-secret-token-001")
                self.assertEqual(pinfo["active_sessions"], 2)

                # Invoke companion service via Commercial Platform [4]:
                # 2 closed-loop rounds (act + verify) -> billable_calls=2, total_tokens=500
                # Cost = 2 * 3 (base) + ceil(500 * 10 / 1000) (5) = 11 credits -> Balance 13 -> 2!
                def command(text):
                    return {"slot_id": "slot-platform-game", "command": text, "request_id": os.urandom(16).hex(),
                            "provider_session_id": bind_res["binding"]["provider_session_id"]}

                def send(body):
                    return _http_json(f"{plat_base}/api/v1/games/invoke", method="POST", token=user_token, body=body)

                first = command("帮我打开右边的箱子")
                for invalid in ({"request_id": ""}, {"command": " "}, {"provider_session_id": ""}, {"max_rounds": 1}):
                    self.assertEqual(send(first | invalid)[0], 400)
                self.assertEqual(send(first | {"receipt_only": True})[0], 404)
                self.assertEqual(usage_trace(), [])
                inv_code, inv_res = send(first)
                self.assertEqual(inv_code, 200, f"Invoke failed: {inv_res}")
                self.assertIs(inv_res["replayed"], False)
                self.assertEqual(world_plat.opened_chests, ["chest_R"])
                self.assertTrue(any("右侧宝箱" in m for m in chat_plat))
                self.assertEqual(inv_res["billing"]["delta_credits"], -11, _round_trace())
                self.assertEqual(inv_res["user"]["credit_balance"], 2)

                # Remaining balance is 2 (< min base_credits_per_call 3) -> next call MUST be gated with 402!
                ai_calls_before = len(_MockExternalAIHandler.calls)
                for lookup in (False, True):
                    status, replay = send(first | {"receipt_only": lookup})
                    self.assertEqual(status, 200, replay)
                    self.assertIs(replay["replayed"], True)
                    self.assertEqual(replay["result"], inv_res["result"])
                    self.assertEqual(replay["billing"], inv_res["billing"])
                self.assertEqual(send(first | {"command": "另一条"})[0], 409)
                low_code, low_res = send(command("继续看看"))
                self.assertEqual(low_code, 402)
                self.assertIn("insufficient_credits", low_res["error"])
                self.assertEqual(len(_MockExternalAIHandler.calls), ai_calls_before)

                # A local test issuer is not a real payment. The platform gets only its public key.
                denied, _ = _http_json(
                    f"{plat_base}/api/v1/billing/topup",
                    method="POST",
                    token=user_token,
                    body={"amount": 50},
                )
                self.assertEqual(denied, 400)
                uid = reg_res["user"]["user_id"]
                grant = f"mot-credit-v1.{uid}.{os.urandom(16).hex()}.50.{int(time.time()) + 300}"
                voucher = grant + ":" + issuer.sign(grant.encode("ascii")).hex()
                for replayed in (False, True):
                    top_code, top_res = _http_json(
                        f"{plat_base}/api/v1/billing/topup",
                        method="POST",
                        token=user_token,
                        body={"voucher": voucher},
                    )
                    self.assertEqual(top_code, 200)
                    self.assertEqual(top_res["replayed"], replayed)
                    self.assertEqual(top_res["user"]["credit_balance"], 52)

                # Multi-target closed-loop verification ("将所有箱子全部打开"):
                # Place TWO unopened targets (chest_L and chest_R) in world_plat.
                # Even though Round 1 only acts on chest_L and prematurely predicts goal_status="completed",
                # mot-providerd's closed-loop engine MUST inspect post-execution state, continue into Round 2
                # to open chest_R, and verify in Round 3 (3 rounds * 250 = 750 tokens -> 3*3 + 8 = 17 credits: 52 -> 35)!
                world_plat.opened_chests.clear()
                world_plat.objects = [
                    InteractableRef("chest_L", "Left Wooden Chest", Pose3D(-4.0, 0.0, 0.0), interact_range=1.5),
                    InteractableRef("chest_R", "Right Wooden Chest", Pose3D(4.0, 0.0, 0.0), interact_range=1.5),
                ]
                world_plat.poses["companion"].x = 0.0
                sdk_plat.flush_dirty_sync(significant_event=True)

                # Disconnect before any response; the model barrier proves the
                # request is already in flight. There must be no second goal.
                second = command("将所有箱子全部打开")
                arrived, release = threading.Event(), threading.Event()
                _MockExternalAIHandler.barrier = (arrived, release)
                connection = http.client.HTTPConnection(plat_ports["ui_addr"], timeout=8)
                before = len(_MockExternalAIHandler.calls)
                try:
                    connection.request("POST", "/api/v1/games/invoke", json.dumps(second),
                                       {"Authorization": "Bearer " + user_token, "Content-Type": "application/json"})
                    self.assertTrue(arrived.wait(5), "model did not see the original command")
                    connection.close()
                    for body, error in ((second, "command_pending"), (second | {"command": "改变目标"}, "command_conflict")):
                        status, failure = send(body)
                        self.assertEqual((status, failure.get("error")), (409, error))
                finally:
                    connection.close()
                    _MockExternalAIHandler.barrier = None
                    release.set()
                for _ in range(60):
                    _, settled = _http_json(f"{plat_base}/api/v1/billing/ledger", token=user_token)
                    if settled["user"]["credit_balance"] == 35:
                        break
                    time.sleep(0.1)
                self.assertEqual(settled["user"]["credit_balance"], 35, usage_trace())
                inv2_code, inv2_res = send(second)
                self.assertEqual(inv2_code, 200, f"Multi-target closed-loop invoke failed: {inv2_res}")
                self.assertIs(inv2_res["replayed"], True)
                self.assertEqual(inv2_res["billing"], settled["ledger"][0])
                self.assertEqual(inv2_res["billing"]["activity_seq"], 2)
                self.assertEqual(len(_MockExternalAIHandler.calls) - before, 3)
                self.assertEqual(inv2_res["result"]["rounds_executed"], 3, _round_trace())
                self.assertEqual(inv2_res["result"]["goal_status"], "completed")
                self.assertCountEqual(world_plat.opened_chests, ["chest_L", "chest_R"])
                self.assertEqual(inv2_res["user"]["credit_balance"], 35, usage_trace())

                # Also test game-initiated asynchronous bidirectional push:
                # Game plugin calls report_player_command -> mot-platform streams context.push up to mot-providerd
                # -> mot-providerd runs 2-round closed-loop & submits queue back down -> metering worker bills 11 credits (35 -> 24)!
                world_plat.opened_chests.clear()
                world_plat.objects = [
                    InteractableRef("chest_R", "Right Wooden Chest", Pose3D(4.0, 0.0, 0.0), interact_range=1.5),
                ]
                world_plat.poses["companion"].x = 0.0
                sdk_plat.flush_dirty_sync(significant_event=True)
                sdk_plat.report_player_command("游戏内直接喊伴玩：打开右侧宝箱")

                billed_async = False
                for _ in range(30):
                    _, ledger_res = _http_json(f"{plat_base}/api/v1/billing/ledger", token=user_token)
                    if ledger_res["user"]["credit_balance"] == 24 and "chest_R" in world_plat.opened_chests:
                        billed_async = True
                        break
                    time.sleep(0.2)
                self.assertTrue(billed_async, f"Async game-initiated turn not billed as expected: {usage_trace()}")
                self.assertEqual(world_plat.opened_chests, ["chest_R"])

                # Verify billing ledger records signup_grant, usage #1, topup, usage #2, async usage #3
                _, ledger_res = _http_json(f"{plat_base}/api/v1/billing/ledger", token=user_token)
                kinds = [item["kind"] for item in ledger_res["ledger"]]
                self.assertEqual(
                    kinds,
                    ["companion_usage", "companion_usage", "topup", "companion_usage", "signup_grant"],
                )
                self.assertEqual(usage_trace(), [
                    (1, "player_command", "completed", 2, 500),
                    (2, "player_command", "completed", 3, 750),
                    (3, "player_command", "completed", 2, 500),
                ])

                # Opting in is a separate paid session, not a way to disable
                # the game-originated command or skip billing in this test.
                bind_code, bind_res = _http_json(
                    f"{plat_base}/api/v1/games/bind", method="POST", token=user_token,
                    body={"slot_id":"slot-platform-game", "provider_id":"mot-rust-cloud-01", "allow_proactive":True},
                )
                self.assertEqual(bind_code, 200, bind_res)
                self.assertIs(bind_res["binding"]["proactive_enabled"], True)
                self.assertEqual(send(second)[0], 409, "stale command crossed the rebind")
                # The Hub can start the next effect as soon as it receives a walk
                # settlement, before the Origin's HTTP acknowledgement returns.
                posted = sdk_plat.hub_transport.post_to_hub
                overlap = threading.Event()
                execute = sdk_plat.handle_origin_execute

                def delayed_ack(operation, payload):
                    result = posted(operation, payload)
                    if operation == "origin.sync" and payload.get("settled_executions"):
                        overlap.wait(0.5)
                    return result

                def observe_execute(req, *args, **kwargs):
                    if req.method_id == "#02" and sdk_plat.pending_settled_executions:
                        overlap.set()
                    return execute(req, *args, **kwargs)

                sdk_plat.hub_transport.post_to_hub = delayed_ack
                sdk_plat.handle_origin_execute = observe_execute
                world_plat.opened_chests.clear()
                world_plat.poses["companion"].x = 0.0
                sdk_plat.flush_dirty_sync(significant_event=True)
                for _ in range(35):
                    _, after = _http_json(f"{plat_base}/api/v1/billing/ledger", token=user_token)
                    if after["user"]["credit_balance"] == 13:
                        break
                    time.sleep(0.2)
                self.assertEqual(after["user"]["credit_balance"], 13, usage_trace())
                self.assertTrue(overlap.is_set(), "did not overlap settlement ACK with follow-up effect")
                self.assertEqual(usage_trace(), [(1, "proactive", "completed", 2, 500)],
                                 (_round_trace()[-2:], sorted(world_plat.opened_chests)))
                self.assertEqual(world_plat.opened_chests, ["chest_R"])
                self.assertEqual([e["delta_credits"] for e in after["ledger"]], [-11, -11, -17, 50, -11, 13])

            finally:
                for s in sdks:
                    try:
                        s.close()
                    except Exception:
                        pass
                for p in reversed(procs):
                    if p.poll() is None:
                        p.terminate()
                        try:
                            p.wait(timeout=5)
                        except Exception:
                            p.kill()
                    if p.stdout:
                        p.stdout.close()
                    if p.stderr:
                        p.stderr.close()
                ai_server.shutdown()
                ai_server.server_close()


if __name__ == "__main__":
    unittest.main()
