import assert from "node:assert/strict";
import { OriginSDK } from "../esm/index.mjs";

export async function testFullSyncRecovery() {
  const sdk = new OriginSDK("slot-sync", "http://127.0.0.1:19210");
  let fail = false;
  let addedDuringSend = false;
  const frames = [];
  sdk.postToHub = async (op, frame) => {
    if (op !== "origin.sync") return;
    frames.push(structuredClone(frame));
    if (fail) {
      if (frame.mode === "delta") throw new Error("stale_context (409)");
      if (!addedDuringSend) {
        // Simulate another settlement queued while the full send is in flight.
        sdk.pendingSettled.push({ execution_id: "exec-late", state: "succeeded" });
        addedDuringSend = true;
      }
      throw new Error("unavailable (503)");
    }
  };
  await sdk.flushFullSync();
  const rev = sdk.currentRev;
  sdk.pendingSettled.push({ execution_id: "exec-first", state: "succeeded" });
  fail = true;
  await assert.rejects(sdk.flushDirtySync(true), /unavailable/);
  assert.equal(sdk.currentRev, rev, "failed full sync must roll back revision");
  assert.deepEqual(sdk.pendingSettled.map(s => s.execution_id), ["exec-first", "exec-late"]);
  await assert.rejects(sdk.flushFullSync(), /unavailable/);
  fail = false;
  await sdk.flushFullSync();
  assert.equal(frames.at(-1).rev, rev + 1);
  assert.deepEqual(frames.at(-1).settled_executions.map(s => s.execution_id), ["exec-first", "exec-late"]);
  assert.equal(sdk.pendingSettled.length, 0);
  assert.equal(await sdk.flushDirtySync(), false, "successful baseline should preserve zero-change suppression");

  let failOlder;
  let started;
  const inFlight = new Promise(resolve => { started = resolve; });
  let calls = 0;
  sdk.postToHub = async () => {
    if (++calls === 1) {
      started();
      await new Promise((_, reject) => { failOlder = reject; });
    }
  };
  const older = sdk.flushFullSync();
  const rejected = assert.rejects(older, /older failure/);
  await inFlight;
  const next = sdk.flushFullSync();
  assert.equal(calls, 1, "new sync must wait for the older in-flight sync");
  failOlder(new Error("older failure"));
  await rejected;
  await next;
  const newerRev = sdk.currentRev;
  assert.equal(calls, 2);
  assert.equal(sdk.currentRev, newerRev, "older failure must not roll back a newer successful snapshot");
}
