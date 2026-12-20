"""A separate authenticated game-status socket for non-game audio fixtures."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from http.client import HTTPConnection
import json
import threading


def poll(peer, client, seq=None):
    query = "" if seq is None else f"?since_seq={seq}&wait_ms=420"
    peer.request("GET", "/voice/v1/controller" + query,
                 headers={"Authorization": "Bearer " + client.voice_game_token})
    reply = peer.getresponse()
    data = json.loads(reply.read())
    if reply.status != 200 or type(data.get("controller_epoch")) is not int or "config" in data:
        raise RuntimeError(f"controller: {reply.status} {data.get('error', '')}")
    return data


@contextmanager
def controller(client):
    done = threading.Event()
    with closing(HTTPConnection("127.0.0.1", client.port, timeout=4)) as peer:
        first = poll(peer, client)
        epoch = first["controller_epoch"]

        def watch():
            seq = first["latest_seq"]
            while not done.is_set():
                status = poll(peer, client, seq)
                if status["controller_epoch"] != epoch:
                    raise RuntimeError("controller socket was replaced")
                seq = status["latest_seq"]

        with ThreadPoolExecutor(max_workers=1) as pool:
            worker = pool.submit(watch)
            try:
                yield epoch
            finally:
                done.set()
                worker.result(timeout=5)
