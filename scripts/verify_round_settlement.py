"""Stop a private packed game after two real moves, before response three."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import sqlite3
import tempfile
import threading

from verify_companion import SCRATCH, api, launch, local, require, wait_for, wait_for_sherpa
from verify_settlement import SERVICES, fail_confirmation, pending_receipts


@contextmanager
def gated_model(finish):
    calls = []
    gate = threading.Event()
    release = threading.Event()

    class Planner(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            calls.append(request["messages"][-1]["content"])
            n = len(calls)
            if n <= 2:
                direction = "right" if n == 1 else "left"
                plan = {"steps": [["#20", "player", {"direction": direction}]],
                        "goal_status": "continue", "plan_summary": "走一步，再核对盘面"}
            else:
                gate.set()
                if not release.wait(30) or not finish:
                    return  # No response at all until after the launcher tree is dead.
                plan = {"steps": [], "goal_status": "completed", "reply_text": "已经回到原位。"}
            response = {"id": "round-check", "choices": [{"index": 0, "finish_reason": "stop",
                        "message": {"role": "assistant", "content": json.dumps(plan, ensure_ascii=False)}}],
                        "usage": {"prompt_tokens": 210, "completion_tokens": 40, "total_tokens": 250}}
            body = json.dumps(response, ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Planner) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1", calls, gate, release
        finally:
            release.set()
            server.shutdown()
            thread.join()


def check_board(snapshot, moves):
    board = snapshot["state_brief"]["sokoban"]
    require(board["moves"] == moves and board["pushes"] == 0 and
            board["player_pos"] == [4 + moves % 2, 4], f"unexpected board after {moves} moves")


def online(peer, token):
    wait_for_sherpa(lambda: api(peer, "voice/status", token=token))

    def ready():
        s = api(peer, "games/summary", token=token)
        return s if any(slot["player_online"] for slot in s["slots"]) else None

    summary = wait_for(ready, "game")
    slot, = summary["slots"]
    require(not summary["bindings"] and slot["state_brief"] is None, "binding or unbound state leak")
    return slot["slot_id"]


def play(cmd, env, owner, account, calls, gate, release, finish):
    with ThreadPoolExecutor(max_workers=1) as pool:
        with launch(cmd + ["--operator", owner, "--headless", "--use-env-ai"], env, SERVICES) as peer:
            token = api(peer, "auth/login", account)["token"]
            slot = online(peer, token)
            bind = api(peer, "games/bind", {"slot_id": slot, "provider_id": "mot-local"}, token)
            session = bind["binding"]["provider_session_id"]
            request = {"slot_id": slot, "provider_session_id": session, "request_id": secrets.token_hex(16),
                       "command": "向右走一步，再向左走一步，每次只走一步，最后核对是否回到原位。"}

            def invoke():
                with closing(http.client.HTTPConnection(peer.host, peer.port, timeout=25)) as client:
                    return api(client, "games/invoke", request, token)

            future = pool.submit(invoke)
            wait_for(lambda: gate.is_set() or future.done(), "third round", 15)
            if future.done():
                raise RuntimeError(f"invoke already finished after {len(calls)} calls: {future.exception()}")
            require(len(calls) == 3, "unexpected model request count")
            for n, prompt in enumerate(calls, 1):
                data = json.loads(prompt.split("<UNTRUSTED_GAME_DATA>\n", 1)[1]
                                  .split("\n</UNTRUSTED_GAME_DATA>", 1)[0])
                require(data["active_goal"]["round"] == n, "unexpected round")
                check_board(data, n - 1)
            ledger = api(peer, "billing/ledger", token=token)
            require(ledger["user"]["credit_balance"] == 50 and len(ledger["ledger"]) == 1 and
                    not future.done(), "premature debit or completion")
            print("GATE moves=0/1/2, positions=4/5/4, calls=3, responses=2, balance=50", flush=True)
            paid = None
            if finish:
                release.set()
                result = future.result(timeout=12)
                require(result["result"]["goal_status"] == "completed" and
                        result["result"]["activity_seq"] == 1, "wrong final activity")
                paid = result["billing"]["entry_id"]
        release.set()
        if not finish:
            require(isinstance(future.exception(timeout=5), (ConnectionError, http.client.RemoteDisconnected)),
                    "request did not die with the launcher")
    return slot, session, paid


def checkpoints(db_url):
    with closing(sqlite3.connect(db_url, uri=True)) as db:
        require(db.execute("PRAGMA quick_check").fetchall() == [("ok",)], "SQLite integrity")
        return [json.loads(row[0]) for row in db.execute("SELECT receipt FROM desktop_actions_v1")]


def verify(root, package, model, finish, fail_ack):
    url, calls, gate, release = model
    profile = root / "profile"
    cmd = [package / "mot-companion.exe", "--data", profile]
    env = dict(os.environ, TEMP=str(root), TMP=str(root), MOT_AI_BASE_URL=url,
               MOT_AI_MODEL="local-roundtrip", MOT_AI_API_KEY=secrets.token_hex(16),
               MOT_AI_STYLE="auto", MOT_AI_PROFILE="standard")
    account = {"username": "rounds", "password": secrets.token_hex(16)}
    other = {"username": "another", "password": secrets.token_hex(16)}
    with launch(cmd + ["--setup"], env, {"mot-platform.exe"}) as peer:
        owner = api(peer, "auth/register", account)["user"]["user_id"]
        second = api(peer, "auth/register", other)["user"]["user_id"]
    slot, session, entry = play(cmd, env, owner, account, calls, gate, release, finish)
    count, target = (3, 40) if finish else (2, 43)
    db_url = (profile / "provider.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(db_url, uri=True)) as db:
        usage = db.execute("SELECT requests_count,prompt_tokens,completion_tokens,total_tokens "
                           "FROM tenant_usage WHERE tenant_id=?", (owner,)).fetchall()
        require(usage == [(count, count * 210, count * 40, count * 250)], "wrong model usage")
        print("STOP completed usage", usage, "outbox", len(pending_receipts(profile)), flush=True)
    before = checkpoints(db_url)
    if finish:
        require(not before, "published receipt still has a checkpoint")
    else:
        require(not pending_receipts(profile), "intermediate receipt exposed as a final turn")
        saved, = before
        require((1 << 52) < saved["activity_seq"] < (1 << 53) and saved == {
            "user_id": owner, "provider_id": "mot-local", "slot_id": slot, "session_id": session,
            "activity_seq": saved["activity_seq"], "prompt_tokens": 420, "completion_tokens": 80,
            "total_tokens": 500, "billable_calls": 2, "base": 2, "per_thousand": 5,
        }, "wrong checkpoint identity, counters or tariff")
    for index, (uid, user) in enumerate([(second, other), (owner, account), (owner, account)]):
        if index == 1:
            require(checkpoints(db_url) == before, "another owner consumed a checkpoint")
            if fail_ack:
                entry = fail_confirmation(cmd, profile, owner, env, promoting=before)
                require(not checkpoints(db_url), "both checkpoint and promoted receipt survived")
        with launch(cmd + ["--operator", uid, "--headless"], env, SERVICES) as peer:
            token = api(peer, "auth/login", user)["token"]
            ledger = api(peer, "billing/ledger", token=token)
            balance, rows = ledger["user"]["credit_balance"], ledger["ledger"]
            print("RESTART", "owner" if uid == owner else "other", balance, len(rows), flush=True)
            require(online(peer, token) == slot and len(calls) == 3, "slot changed or inference repeated")
            if uid != owner:
                require(balance == 50 and len(rows) == 1, "charged wrong owner")
                continue
            require(balance == target and [r["kind"] for r in rows] == ["companion_usage", "signup_grant"],
                    f"wrong debit: expected {target}, got {balance}")
            row = rows[0]
            require(row["user_id"] == owner and row["slot_id"] == slot and row["session_id"] == session and
                    row["provider_id"] == "mot-local" and
                    row["activity_seq"] == (1 if finish else saved["activity_seq"]) and
                    row["total_tokens"] == count * 250 and row["billable_calls"] == count and
                    row["delta_credits"] == target - 50 and row["entry_id"] and
                    (entry is None or entry == row["entry_id"]), "wrong turn identity or cost")
            entry = row["entry_id"]
            if index == 2:
                # Unbound summaries intentionally redact the board. Only after
                # checking recovery, explicitly grant read access again.
                api(peer, "games/bind", {"slot_id": slot, "provider_id": "mot-local"}, token)
                restored, = api(peer, "games/summary", token=token)["slots"]
                check_board(restored, 0)
    require(not checkpoints(db_url) and not pending_receipts(profile) and len(calls) == 3,
            "unconfirmed receipt or model retry")
    print("PASS", count, "responses, one turn, no replay, balance", target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--finish", action="store_true", help="complete response three as a control")
    mode.add_argument("--fail-ack", action="store_true", help="reject ACK after recovering the two moves")
    args = parser.parse_args()
    package = local(args.package)
    if package.parent != local(SCRATCH) or not package.name.startswith("mot-companion-"):
        parser.error("use a local candidate from stage_companion.py")
    root = Path(tempfile.mkdtemp(prefix="mot-round-settlement-", dir=local(SCRATCH)))
    print("EVIDENCE", root, flush=True)
    with gated_model(args.finish) as fixture:
        verify(root, package, fixture, args.finish, args.fail_ack)
