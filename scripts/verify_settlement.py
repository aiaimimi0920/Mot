"""Kill a private desktop session between model delivery and account settlement."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import secrets
import sqlite3
import tempfile

from verify_companion import (COMMAND, SCRATCH, api, launch, local, local_planner,
                              rejected, require, wait_for, wait_for_sherpa)

SERVICES = {"mot-platform.exe", "mot-voiced.exe", "mot-providerd.exe",
            "mot-game.exe", "talk-local-asr-sherpa.exe"}


def interrupted_turn(cmd, profile, owner, account, env, calls):
    # Block the real account rename path for the whole lifetime of the tree.
    # Neither a later metering wake nor a successful write during teardown
    # may turn the recovery assertion into a normal, already-paid restart.
    blocker = profile / "accounts.json.tmp"
    with launch(cmd + ["--operator", owner, "--headless", "--use-env-ai"], env, SERVICES) as peer:
        token = api(peer, "auth/login", account)["token"]
        post = lambda path, body=None: api(peer, path, body, token)
        wait_for_sherpa(lambda: post("voice/status"))
        wait_for(lambda: any(s["player_online"] for s in post("games/summary")["slots"]), "game startup")
        slot, = post("games/summary")["slots"]
        binding = post("games/bind", {"slot_id": slot["slot_id"], "provider_id": "mot-local"})["binding"]
        blocker.mkdir()
        result = post("games/invoke", {
            "request_id": secrets.token_hex(16), "command": COMMAND, "slot_id": slot["slot_id"],
            "provider_session_id": binding["provider_session_id"],
        })
        activity = result["result"]
        require(result.get("billing_pending") is True and result["billing"] is None and
                activity["provider_session_id"] == binding["provider_session_id"] and
                activity["activity_seq"] > 0 and activity["usage"]["total_tokens"] == 250,
                "failed write was not reported as pending")
        wait_for(lambda: post("voice/status")["total_tts_spoken"] == 1, "game delivery")
        ledger = post("billing/ledger")
        require(len(calls) == 1 and ledger["user"]["credit_balance"] == 50 and
                [row["kind"] for row in ledger["ledger"]] == ["signup_grant"], "premature charge")
        print("INJECT 1 model response / 250 tokens, 1 game TTS, billing_pending, balance=50", flush=True)
    # The only removed directory is the empty blocker we just created under linshi.
    blocker.rmdir()
    return slot["slot_id"], activity["provider_session_id"], activity["activity_seq"]


def pending_receipts(profile):
    # Only inspect this probe's own database after the Job has exited.
    with closing(sqlite3.connect((profile / "provider.sqlite").as_uri() + "?mode=ro", uri=True)) as db:
        return [json.loads(row[0]) for row in db.execute("SELECT receipt FROM desktop_usage_v1 ORDER BY id")]


def fail_confirmation(cmd, profile, owner, env, *, promoting=None):
    # Abort only the acknowledgement transaction, after the platform has
    # durably replaced accounts.json. No production fault hook or time race.
    db_path = profile / "provider.sqlite"
    before = pending_receipts(profile)
    target = 46
    if promoting is not None:
        require(not before, "interrupted actions already published")
        before, target = promoting, 43
    require(len(before) == 1 and before[0]["user_id"] == owner, "receipt lost before confirmation")
    with closing(sqlite3.connect(db_path, isolation_level=None)) as db:
        db.execute("""CREATE TRIGGER probe_stop_ack BEFORE DELETE ON desktop_usage_v1
                      BEGIN SELECT RAISE(ABORT, 'simulated lost acknowledgement'); END""")
    try:
        rejected(cmd + ["--operator", owner, "--headless"], env, b"mot-platform.exe")
        account = json.loads((profile / "accounts.json").read_bytes())
        paid, = [row for row in account["ledger"] if row["kind"] == "companion_usage"]
        require(account["users"][owner]["credit_balance"] == target and pending_receipts(profile) == before,
                "missing paid-but-unconfirmed window")
        print(f"INJECT durable debit, ack rejected, launcher stopped before UI, balance={target}", flush=True)
        return paid["entry_id"]
    finally:
        with closing(sqlite3.connect(db_path, isolation_level=None)) as db:
            db.execute("DROP TRIGGER probe_stop_ack")


def reject_inconsistent_copy(cmd, profile, owner, env):
    # Use a separate profile. A paid-but-unconfirmed receipt must not be
    # consumed on the strength of a dedup bit when account totals disagree.
    broken = profile.parent / "inconsistent"
    broken.mkdir()
    (broken / "companion.lock").touch()
    with closing(sqlite3.connect((profile / "provider.sqlite").as_uri() + "?mode=ro", uri=True)) as src:
        with closing(sqlite3.connect(broken / "provider.sqlite")) as dst:
            src.backup(dst)
    account = json.loads((profile / "accounts.json").read_bytes())
    account["users"][owner]["credit_balance"] += 1
    path = broken / "accounts.json"
    raw = json.dumps(account, ensure_ascii=False).encode()
    path.write_bytes(raw)
    rejected([cmd[0], "--data", broken, "--operator", owner, "--headless"], env, b"mot-platform.exe")
    require(path.read_bytes() == raw and pending_receipts(broken) == pending_receipts(profile),
            "inconsistent profile was charged or confirmed")
    print("INJECT inconsistent balance, launcher stopped, receipt retained", flush=True)


def verify(root, package, url, calls, fail_ack):
    profile = root / "profile"
    cmd = [package / "mot-companion.exe", "--data", profile]
    env = dict(os.environ, TEMP=str(root), TMP=str(root), MOT_AI_BASE_URL=url,
               MOT_AI_MODEL="local-roundtrip", MOT_AI_API_KEY=secrets.token_hex(16),
               MOT_AI_STYLE="auto", MOT_AI_PROFILE="standard")
    account = {"username": "settlement", "password": secrets.token_hex(16)}
    other = {"username": "different", "password": secrets.token_hex(16)}
    with launch(cmd + ["--setup"], env, {"mot-platform.exe"}) as peer:
        owner = api(peer, "auth/register", account)["user"]["user_id"]
        second = api(peer, "auth/register", other)["user"]["user_id"]
    identity = interrupted_turn(cmd, profile, owner, account, env, calls)
    entry = None
    for uid, user in [(second, other), (owner, account), (owner, account)]:
        if uid == owner and fail_ack and entry is None:
            entry = fail_confirmation(cmd, profile, owner, env)
            reject_inconsistent_copy(cmd, profile, owner, env)
        with launch(cmd + ["--operator", uid, "--headless"], env, SERVICES) as peer:
            tok = api(peer, "auth/login", user)["token"]
            data = api(peer, "billing/ledger", token=tok)
            rows, balance = data["ledger"], data["user"]["credit_balance"]
            print("RESTART", "owner" if uid == owner else "other", "balance", balance, "rows", len(rows), flush=True)
            wait_for_sherpa(lambda: api(peer, "voice/status", token=tok))
            require(not api(peer, "games/summary", token=tok)["bindings"] and len(calls) == 1,
                    "recovery rebound the game or repeated the model call")
            if uid != owner:
                require(balance == 50 and [r["kind"] for r in rows] == ["signup_grant"],
                        "another operator paid for this turn")
                continue
            require(balance == 46 and [r["kind"] for r in rows] == ["companion_usage", "signup_grant"],
                    f"missing or duplicate settlement after restart: balance={balance}, rows={len(rows)}")
            row = rows[0]
            require((row["slot_id"], row["session_id"], row["activity_seq"]) == identity and
                    row["user_id"] == owner and row["provider_id"] == "mot-local" and
                    row["total_tokens"] == 250 and row["delta_credits"] == -4 and
                    row["entry_id"] and (entry is None or entry == row["entry_id"]), "wrong recovered receipt")
            entry = row["entry_id"]
    require(len(calls) == 1, "repeated inference")
    require(not pending_receipts(profile), "confirmed charges not reclaimed")
    print("PASS foreign account 50, original account 50 -> 46 -> 46, same receipt, no model retry")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--fail-ack", action="store_true", help="also block Provider acknowledgement after debit")
    args = parser.parse_args()
    package = local(args.package)
    if package.parent != local(SCRATCH) or not package.name.startswith("mot-companion-"):
        parser.error("use a local candidate from stage_companion.py")
    root = Path(tempfile.mkdtemp(prefix="mot-settlement-", dir=local(SCRATCH)))
    print("EVIDENCE", root, flush=True)
    with local_planner() as (url, calls):
        verify(root, package, url, calls, args.fail_ack)
