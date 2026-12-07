import assert from "node:assert/strict";
import { testFullSyncRecovery } from "./sync_recovery.mjs";
import { testSyncSnapshots } from "./sync_snapshot.mjs";
import { testExecutionBoundaries } from "./execution_boundaries.mjs";
import { testOriginStreamLoopback } from "./stream_loopback.mjs";
import { testJcsNumberVectors } from "./jcs_vectors.mjs";
import { testTransportBoundaries } from "./transport_boundaries.mjs";
import {
  OriginSDK,
  G2AOriginError,
  SchemaBuilder,
  canonicalizeJcs,
  formatPlayerDeicticAnchor,
  jcsSha256,
  parseStrictJson,
  startedExecuting,
  validateArgsAgainstSchema,
} from "../esm/index.mjs";

const golden = "sha256:8d8634fd72ae48e655a9151e50b06a3e1095e753cacb2c293706e59af1b9ccd8";
const got = await jcsSha256("g2a.confirm.v1", {
  steps: [{ args: { qty: 20.0, item: "timber" }, step_index: 0 }],
  queue_id: "Q-205",
  session_id: "sess-1",
});
assert.equal(got, golden);
testJcsNumberVectors();

assert.throws(() => parseStrictJson('{"a":1,"a":2}'));
assert.throws(() => parseStrictJson('{"bad":"\\uD83D"}'));
assert.equal(
  canonicalizeJcs({ "\uE000": "bmp", "😀": "astral" }),
  '{"😀":"astral","\uE000":"bmp"}'
);

assert.equal(
  formatPlayerDeicticAnchor({ x: 0, y: 0, z: 0, yaw_deg: 0 }, { x: 3, y: 0, z: 0 }, false),
  "right 3.0m"
);
assert.equal(
  validateArgsAgainstSchema(
    { qty: 999 },
    { type: "object", required: ["qty"], properties: { qty: { type: "integer", minimum: 1, maximum: 50 } } }
  ),
  "above_maximum:qty"
);

// Verify independent_npc strips "player" actor & enforces required schema in handleOriginExecute
const npc = new OriginSDK("slot-ts-npc", "http://127.0.0.1:19210", "independent_npc", "player_metered");
npc.bindActorSubject("boss", {});
npc.registerCapability(
  {
    method_id: "#07",
    name: "roar",
    description: "Roar",
    permitted_actors: ["boss", "player"],
    params_schema: { type: "object", required: ["volume"] },
  },
  () => ({ kind: "succeeded", effect_summary: { ok: true } })
);
await assert.rejects(npc.handleOriginExecute({
  slot_id: "slot-ts-npc",
  epoch: 1,
  kind: "invoke",
  execution_id: "ex-ts-1",
  method_id: "#07",
  actor: "boss",
  args: {},
}), error => error instanceof G2AOriginError && error.code === "invalid_arguments" && error.message === "missing_required_arg:volume");

// Verify fluent SchemaBuilder DSL, 0-arg startedExecuting(), and 5th-arg StepExecutionToken
let capturedToken = null;
const builtSchema = SchemaBuilder.object()
  .stringEnum("stance", ["guard", "sprint"])
  .integer("power", true, { minimum: 1, maximum: 100 })
  .boolean("silent", false)
  .build();
npc.postToHub = async () => {};
npc.registerCapability(
  {
    method_id: "#08",
    name: "channel_shield",
    description: "Channel shield",
    permitted_actors: ["boss"],
    params_schema: builtSchema,
    sustained: true,
  },
  (_actor, _subj, _args, _eid, token) => {
    capturedToken = token;
    return startedExecuting();
  }
);
await assert.rejects(npc.handleOriginExecute({
  slot_id: "slot-ts-npc",
  epoch: 1,
  kind: "invoke",
  execution_id: "ex-ts-enum",
  method_id: "#08",
  actor: "boss",
  args: { stance: "fly", power: 10 },
}), error => error instanceof G2AOriginError && error.code === "invalid_arguments" && error.message === "invalid_enum:stance");
const execOk = await npc.handleOriginExecute({
  slot_id: "slot-ts-npc",
  epoch: 1,
  kind: "invoke",
  execution_id: "ex-ts-tok",
  method_id: "#08",
  actor: "boss",
  args: { stance: "guard", power: 40 },
});
assert.equal(execOk.state, "executing");
assert.equal(capturedToken.isInFlight, true);
await capturedToken.completeSucceeded({ shielded: true });
assert.equal(capturedToken.isInFlight, false);

await testFullSyncRecovery();
await testSyncSnapshots();
await testExecutionBoundaries();
await testTransportBoundaries();
await testOriginStreamLoopback();
console.log(`TypeScript @g2a/interaction-origin SelfTest PASSED | JCS=${got}`);
