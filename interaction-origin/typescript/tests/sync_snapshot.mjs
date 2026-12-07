import assert from "node:assert/strict";
import { OriginSDK } from "../esm/index.mjs";

export async function testSyncSnapshots() {
  const sdk = new OriginSDK("snapshot");
  const state = { nested: { value: 1 } };
  const targets = [{ target_id: "target", label: "before", readiness: "ready" }];
  const extension = { nested: { value: 1 } };
  sdk.bindStateModule("state", () => state, () => [{ method_id: "m", actor: "companion", readiness: "ready", targets }]);
  sdk.attachExtensionData("ext", extension);
  const frames = [];
  sdk.postToHub = async (_, frame) => { frames.push(structuredClone(frame)); };
  await sdk.flushDirtySync();
  assert.equal(frames[0].mode, "full", "rev 0 must establish a full baseline");
  assert.equal(frames[0].rev, 1);

  state.nested.value = 2;
  let intercepted = false;
  const original = crypto.subtle.digest;
  crypto.subtle.digest = function (...args) {
    if (!intercepted) {
      intercepted = true;
      state.nested.value = 3;
      targets[0].label = "after";
      extension.nested.value = 3;
    }
    return original.apply(this, args);
  };
  try { await sdk.flushDirtySync(); }
  finally { crypto.subtle.digest = original; }
  assert.equal(frames.at(-1).state_brief.state.nested.value, 2, "hash await cannot mutate outgoing snapshot");
  assert.equal(frames.at(-1).extensions_data.ext.nested.value, 1);
  await sdk.flushDirtySync();
  assert.equal(frames.at(-1).state_brief.state.nested.value, 3);
  assert.equal(frames.at(-1).upserted_methods[0].targets[0].label, "after");

  const first = { execution_id: "same-id", state: "succeeded", effect_summary: { value: 1 } };
  const later = { execution_id: "same-id", state: "succeeded", effect_summary: { value: 2 } };
  sdk.pendingSettled.push(first);
  const before = sdk.currentRev;
  sdk.postToHub = async (_, frame) => {
    assert.equal(sdk.currentRev, before, "unacknowledged rev is not committed");
    assert.equal(sdk.pendingSettled.includes(first), true, "in-flight batch remains pending until ack");
    first.effect_summary.value = 99;
    sdk.pendingSettled.push(later);
    assert.equal(frame.settled_executions[0].effect_summary.value, 1);
  };
  await sdk.flushDirtySync();
  assert.deepEqual(sdk.pendingSettled, [later], "commit removes only snapshot object identities");

  sdk.postToHub = async () => { throw new Error("offline"); };
  await assert.rejects(sdk.advanceEpoch(), /offline/);
  assert.equal(sdk.currentEpoch, 2);
  assert.equal(sdk.currentRev, 0);
  sdk.postToHub = async (_, frame) => { frames.push(structuredClone(frame)); };
  await sdk.flushDirtySync();
  assert.equal(frames.at(-1).epoch, 2);
  assert.equal(frames.at(-1).mode, "full", "failed epoch publication must retry full");
  assert.equal(frames.at(-1).rev, 1);
}
