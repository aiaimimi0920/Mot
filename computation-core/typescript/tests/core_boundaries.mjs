import assert from "node:assert/strict";
import { pathToFileURL } from "node:url";
import { CoreSDK, G2ACoreError, InMemoryCompanionStore, MemoryService, canonicalizeJcs, parseStrictJson, validateOutboundUrlAgainstSsrf } from "../esm/index.mjs";

export async function testCoreBoundaries() {
  const numberVectors = [
    ["0000000000000000", "0"], ["8000000000000000", "0"],
    ["0000000000000001", "5e-324"], ["8000000000000001", "-5e-324"],
    ["7fefffffffffffff", "1.7976931348623157e+308"], ["ffefffffffffffff", "-1.7976931348623157e+308"],
    ["4340000000000000", "9007199254740992"], ["c340000000000000", "-9007199254740992"],
    ["4430000000000000", "295147905179352830000"],
    ["44b52d02c7e14af5", "9.999999999999997e+22"], ["44b52d02c7e14af6", "1e+23"],
    ["44b52d02c7e14af7", "1.0000000000000001e+23"],
    ["444b1ae4d6e2ef4e", "999999999999999700000"], ["444b1ae4d6e2ef4f", "999999999999999900000"],
    ["444b1ae4d6e2ef50", "1e+21"], ["3eb0c6f7a0b5ed8c", "9.999999999999997e-7"],
    ["3eb0c6f7a0b5ed8d", "0.000001"], ["41b3de4355555553", "333333333.3333332"],
    ["41b3de4355555554", "333333333.33333325"], ["41b3de4355555555", "333333333.3333333"],
    ["41b3de4355555556", "333333333.3333334"], ["41b3de4355555557", "333333333.33333343"],
    ["becbf647612f3696", "-0.0000033333333333333333"], ["43143ff3c1cb0959", "1424953923781206.2"],
  ];
  for (const [bits, expected] of numberVectors) {
    const value = Buffer.from(bits, "hex").readDoubleBE(0);
    assert.equal(canonicalizeJcs(value), expected, bits);
    assert.equal(parseStrictJson(expected), value === 0 ? 0 : value, `parse round-trip ${bits}`);
  }
  for (const raw of ["1e999", "-1e999", '{"value":[1e999]}']) {
    assert.throws(() => parseStrictJson(raw), /Non-finite/);
  }
  assert.deepEqual(parseStrictJson('{"value":0.1}'), { value: 0.1 });
  for (const url of ["https://224.0.0.1", "https://192.0.2.1", "https://198.51.100.1", "https://203.0.113.1",
    "https://[2002:7f00:1::]", "https://[64:ff9b::7f00:1]"]) {
    assert.throws(() => validateOutboundUrlAgainstSsrf(url, true), G2ACoreError);
  }

  const store = new InMemoryCompanionStore();
  const record = {
    memory_id: "game-bound", created_at_ms: 1, epistemic_source: "game_observed",
    pinned_by_player: false, max_disclosure_scope: "same_game_companion", content: "secret", game_origin_id: "game-a",
  };
  store.upsertPlayerRecord("player", record);
  store.upsertPlayerRecord("player", { ...record, memory_id: "unknown-origin", game_origin_id: undefined });
  assert.deepEqual(store.recallSafe("player"), []);
  assert.deepEqual(store.recallSafe("player", { game_origin_id: "game-b" }), []);
  assert.deepEqual(store.recallSafe("player", { game_origin_id: "game-a" }).map(r => r.memory_id), ["game-bound"]);
  const memory = new MemoryService(store);
  const imported = memory.importBundle("other-player", memory.exportBundle("player"), []);
  assert.deepEqual(imported.record_statuses, {});
  assert.equal(store.records.get("other-player").size, 0);

  let plans = 0;
  const sdk = new CoreSDK(() => { plans++; return { intent_summary: "unexpected replan", planned_steps: [] }; });
  sdk.sessionId = "session-1";
  const queue = { queue_id: "Q1", epoch: 1, based_on_rev: 1, trigger: "player_command", supersedes: true, intent_summary: "original", steps: [] };
  let requests = 0;
  sdk.postEnvelope = async () => { requests++; return { queue_id: "Q1", queue_state: "completed", step_receipts: [] }; };
  sdk.actionsPaused = true;
  await assert.rejects(sdk.submitQueueWithRecovery("", "", queue), e => e.code === "conflict");
  assert.equal(requests, 0, "paused sessions must not submit");

  sdk.actionsPaused = false;
  const fresh = { slot_id: "slot", epoch: 1, rev: 2, capability_table_digest: "", active_methods: [], state_brief: {} };
  const stale = new G2ACoreError("stale_context", 409, "stale Q1", undefined, undefined, fresh);
  sdk.postEnvelope = async () => { throw stale; };
  await assert.rejects(sdk.submitQueueWithRecovery("", "", queue), e => e === stale);
  assert.equal(sdk.latestContext, fresh);
  assert.equal(plans, 0, "Q1 must not be replaced by a hidden Q2");

  const wrongReceipt = { queue_id: "Q2", queue_state: "completed", step_receipts: [] };
  sdk.postEnvelope = async () => wrongReceipt;
  for (const operation of [
    () => sdk.submitQueueWithRecovery("", "", queue),
    () => sdk.queryQueue("Q1"),
    () => sdk.cancelQueue("Q1"),
    () => sdk.waitForQueueTerminal("Q1", wrongReceipt),
  ]) await assert.rejects(operation(), e => e.code === "invalid_response");
  sdk.confirmHoldIds.add("Q1");
  sdk.confirmedReceipts.set("Q1", wrongReceipt);
  await assert.rejects(sdk.waitForQueueTerminal("Q1"), e => e.code === "invalid_response");
  sdk.confirmedReceipts.clear();

  sdk.postEnvelope = async () => { throw new G2ACoreError("confirmation_required", 409, "confirm"); };
  assert.equal(await sdk.submitQueueWithRecovery("", "", queue), null);
  sdk.postEnvelope = async () => wrongReceipt;
  await assert.rejects(
    sdk.handlePushEnvelope("", "", { event: "queue.confirmed", payload: { queue_id: "Q1" } }),
    e => e.code === "invalid_response",
  );
  assert.equal(sdk.confirmedReceipts.has("Q1"), false);

  sdk.postEnvelope = async () => ({ actions_paused: true, latest_context: fresh });
  await sdk.resumeSession();
  assert.equal(sdk.latestContext, fresh);
  assert.equal(sdk.actionsPaused, true);
  sdk.shutdown();

  // An in-flight planner cannot cross a pause introduced while it was awaiting.
  const racing = new CoreSDK(async () => {
    racing.actionsPaused = true;
    return { intent_summary: "paused meanwhile", planned_steps: [{ step_index: 0, method_id: "m", actor: "companion", args: {} }] };
  });
  racing.sessionId = "session-race";
  let raceSubmits = 0;
  racing.postEnvelope = async () => { raceSubmits++; return {}; };
  await assert.rejects(racing.onContextReceived("", "", fresh), e => e.code === "conflict");
  assert.equal(raceSubmits, 0);
  racing.shutdown();
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await testCoreBoundaries();
  console.log("TypeScript Core boundary regression PASSED");
}
