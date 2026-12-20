// Offline tests for the two browser entry points. No Hub, model, or microphone needed.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

for (const path of ["../web_demo/g2a_web_origin.js", "../../../games/sokoban_web/g2a_web_origin.js"]) {
  const source = await readFile(new URL(path, import.meta.url));
  const { WebOriginSDK, MAX_EXECUTION_LEDGER_ENTRIES } =
    await import("data:text/javascript;base64," + source.toString("base64"));
  const chat = (overrides = {}) => ({
    kind: "deliver_chat", slot_id: "workshop", epoch: 1, execution_id: "chat-1",
    args: { audience: "player_only", text: "下一步向右。", ai_provenance: true }, ...overrides
  });
  const create = (onChatDelivered) => new WebOriginSDK({ slotId: "workshop", onChatDelivered });

  test(path + " | one delivery per execution; identical new utterance is not suppressed", async () => {
    const lines = [];
    const sdk = create((aud, text) => lines.push([aud, text]));
    const req = chat();
    const [first, replay] = await Promise.all([sdk.handleOriginExecute(req), sdk.handleOriginExecute(structuredClone(req))]);
    assert.deepEqual(first, {execution_id: "chat-1", state: "succeeded"});
    assert.deepEqual(replay, first);
    assert.deepEqual(lines, [["player_only", "下一步向右。"]]);
    await sdk.handleOriginExecute(chat({execution_id: "chat-2"}));
    assert.deepEqual(lines, [["player_only", "下一步向右。"], ["player_only", "下一步向右。"]]);
  });

  test(path + " | old-scene and wrong-game chat never appears, even on a known receipt", async () => {
    const lines = [];
    const sdk = create((_aud, text) => lines.push(text));
    const req = chat();
    await sdk.handleOriginExecute(req);
    sdk.postToHub = async () => {};
    await sdk.advanceEpoch();
    for (const bad of [req, chat({execution_id:"late"}), chat({epoch:2, slot_id:"different"})]) {
      assert.equal((await sdk.handleOriginExecute(bad)).state, "failed");
    }
    const current = chat({epoch:2, execution_id:"current"});
    assert.equal((await sdk.handleOriginExecute(current)).state, "succeeded");
    assert.equal(lines.length, 2);
  });

  test(path + " | a changed payload never borrows an earlier receipt", async () => {
    let calls = 0;
    const sdk = create(() => calls++);
    const req = chat();
    await sdk.handleOriginExecute(req);
    for (const args of [{...req.args, text:"先别动。"}, {...req.args, audience:"party"}]) {
      assert.equal((await sdk.handleOriginExecute(chat({args}))).state, "failed");
    }
    const conflict = await sdk.handleOriginExecute({...req, kind:"invoke", actor:"player", method_id:"#20"});
    assert.equal(conflict.state, "failed");
    assert.equal((await sdk.handleOriginExecute(req)).state, "succeeded");
    assert.equal(calls, 1);
    let reverseCalls = 0;
    const reverse = create(() => reverseCalls++);
    reverse.storeLedgerReply({execution_id:req.execution_id, state:"succeeded"});
    assert.equal((await reverse.handleOriginExecute(req)).state, "failed");
    assert.equal(reverseCalls, 0);
  });

  test(path + " | missing or failed UI cannot acknowledge delivery; errors are not redelivered", async () => {
    assert.equal((await create().handleOriginExecute(chat())).state, "failed");
    let calls = 0;
    const sdk = create(() => { calls++; throw Error("display unavailable"); });
    const first = await sdk.handleOriginExecute(chat());
    assert.equal(first.state, "failed");
    assert.deepEqual(await sdk.handleOriginExecute(chat()), first);
    assert.equal(calls, 1);
  });

  test(path + " | bounded history and missing execution IDs", async () => {
    let calls = 0;
    const sdk = create(() => calls++);
    assert.equal((await sdk.handleOriginExecute(chat({execution_id:""}))).state, "failed");
    for (let i=0; i<=MAX_EXECUTION_LEDGER_ENTRIES; i++)
      assert.equal((await sdk.handleOriginExecute(chat({execution_id:"c"+i}))).state, "succeeded");
    assert.equal(sdk.ledger.size, MAX_EXECUTION_LEDGER_ENTRIES);
    assert.ok(!sdk.ledger.has("c0"));
    assert.deepEqual(await sdk.handleOriginExecute(chat({execution_id:"c5"})), {execution_id:"c5",state:"succeeded"});
    assert.equal(calls,MAX_EXECUTION_LEDGER_ENTRIES+1);
  });
}