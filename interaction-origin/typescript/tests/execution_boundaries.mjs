import assert from "node:assert/strict";
import { OriginSDK, G2AOriginError } from "../esm/index.mjs";

export async function testExecutionBoundaries() {
  const sdk = new OriginSDK("slot");
  sdk.postToHub = async () => {};
  sdk.bindActorSubject("companion", {});
  const capability = { method_id: "m", name: "method", description: "", permitted_actors: ["companion"], params_schema: {} };
  const request = (id, kind = "invoke", args = {}) => ({
    slot_id: "slot", epoch: 1, execution_id: id, kind, method_id: "m", actor: "companion", args,
  });
  for (const [index, result] of [null, undefined, {}, { kind: "bogus" }, { kind: "executing", cancel_fn: 7 }, { kind: "succeeded", effect_summary: [] }].entries()) {
    sdk.registerCapability(capability, () => result);
    const reply = await sdk.handleOriginExecute(request(`invalid-${index}`));
    assert.equal(reply.state, "failed");
    assert.equal(reply.failure_reason, "invalid_handler_result");
  }

  const noChat = await sdk.handleOriginExecute(request("no-chat", "deliver_chat", { text: "hello" }));
  assert.equal(noChat.state, "failed", "missing chat handler is not successful delivery");
  let calls = 0;
  sdk.registerCapability(capability, () => { calls++; return { kind: "succeeded" }; });
  const first = await sdk.handleOriginExecute(request("once"));
  assert.deepEqual(await sdk.handleOriginExecute(request("once")), first);
  assert.equal(calls, 1);
  await assert.rejects(sdk.handleOriginExecute(request("once", "invoke", { changed: true })), e => e.code === "conflict");
  await assert.rejects(sdk.handleOriginExecute(request("once", "deliver_chat", { text: "changed" })), e => e.code === "conflict");

  const cancelled = await sdk.cancelInFlightStep("cancel-before-invoke");
  assert.equal(cancelled.state, "cancelled");
  assert.equal((await sdk.handleOriginExecute(request("cancel-before-invoke"))).state, "cancelled");
  assert.equal(calls, 1, "cancel tombstone must prevent late invocation");

  let cancels = 0;
  sdk.registerCapability(capability, () => ({ kind: "executing", cancel_fn: () => { cancels++; throw new Error("cancel broke"); } }));
  await sdk.handleOriginExecute(request("cancel-unknown"));
  await assert.rejects(sdk.cancelInFlightStep("cancel-unknown"), e => e instanceof G2AOriginError && e.code === "outcome_unknown");
  await assert.rejects(sdk.cancelInFlightStep("cancel-unknown"), e => e.code === "outcome_unknown");
  await assert.rejects(sdk.handleOriginExecute(request("cancel-unknown")), e => e.code === "outcome_unknown");
  assert.equal(cancels, 1, "unknown cancellation must not replay an effectful callback");

  await sdk.handleOriginExecute(request("close-unknown"));
  let stopped = false;
  sdk.stopOutboundExecuteStream = () => { stopped = true; };
  await assert.rejects(sdk.close(false), e => e.code === "outcome_unknown");
  assert.equal(stopped, true, "failed cancellation must still close the stream");

  let deliveries = 0;
  const chat = new OriginSDK("slot", undefined, undefined, undefined, () => { deliveries++; });
  const message = request("chat", "deliver_chat", { text: "hello", audience: "player_only" });
  assert.equal((await chat.handleOriginExecute(message)).state, "succeeded");
  await chat.handleOriginExecute(message);
  assert.equal(deliveries, 1);
  await assert.rejects(chat.handleOriginExecute({ ...message, args: { text: "different" } }), e => e.code === "conflict");
}
