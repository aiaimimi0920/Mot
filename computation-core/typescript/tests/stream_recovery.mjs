import assert from "node:assert/strict";
import http from "node:http";
import { pathToFileURL } from "node:url";
import { CoreSDK, G2ACoreError, jcsSha256 } from "../esm/index.mjs";

export async function testSseRecovery() {
  let streams = 0;
  let resumes = 0;
  let failedResume = false;
  let crossedFailedResume = false;
  const cursors = [];
  const seen = [];
  const digest = await jcsSha256("g2a.cap.v1", []);
  const sdk = new CoreSDK(() => ({ intent_summary: "" }), true, "sse", undefined, 150);
  sdk.onContext = ctx => seen.push(ctx.rev);
  const event = rev => `data: ${JSON.stringify({
    event_id: `event-${rev}`, event: "context.push", session_id: "session-recovery",
    payload: {
      slot_id: "slot-recovery", epoch: 1, rev, capability_table_digest: digest,
      state_brief: {}, active_methods: [],
    },
  })}\n\n`;
  const server = http.createServer(async (req, res) => {
    if (req.method === "POST") {
      let raw = "";
      for await (const chunk of req) raw += chunk;
      const env = JSON.parse(raw);
      let result = {};
      if (env.operation === "session.authorize") {
        result = { session_id: "session-recovery", capability_table_digest: digest, capability_table: [], frozen_scope: {} };
      } else if (env.operation === "session.resume") {
        resumes++;
        if (resumes === 1) {
          failedResume = true;
          res.writeHead(503, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ acceptance: "not_accepted", error: { code: "unavailable", message: "retry resume" } }));
          return;
        }
        failedResume = false;
        result = { actions_paused: false };
      }
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ g2a_version: "0.0.1", request_id: env.request_id, acceptance: "accepted", result }));
      return;
    }
    streams++;
    if (failedResume) crossedFailedResume = true;
    cursors.push([req.headers["last-event-id"], new URL(req.url, "http://localhost").searchParams.get("last_event_id")]);
    if (streams === 2) {
      return; // No response headers: the handshake deadline must abort this GET.
    }
    if (streams === 3) {
      req.socket.destroy(); // A failed fetch must also enter recovery.
      return;
    }
    if (streams === 4) {
      res.writeHead(503);
      res.end("temporary stream failure");
      return;
    }
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    res.write(event(1));
    if (streams === 1) res.end();
    else res.write(event(2));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  try {
    await sdk.connect(`http://127.0.0.1:${server.address().port}`, "token", "slot-recovery");
    const deadline = Date.now() + 4000;
    while (!seen.includes(2) && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 20));
    assert.deepEqual(seen, [1, 2], "SSE must reconnect and deduplicate replay");
    assert.equal(crossedFailedResume, false, "failed resume must not authorize a replay connection");
    assert.ok(resumes >= 5);
    for (const cursor of cursors.slice(1)) assert.deepEqual(cursor, ["event-1", "event-1"]);
    sdk.shutdown();
    const stopped = [streams, resumes];
    await new Promise(resolve => setTimeout(resolve, 350));
    assert.deepEqual([streams, resumes], stopped, "shutdown must cancel reconnects");
  } finally {
    sdk.shutdown();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
  await testLateResumeAfterShutdown();
}

async function testLateResumeAfterShutdown() {
  for (const failure of [false, true]) {
    const sdk = new CoreSDK();
    sdk.sessionId = "old-session";
    let finish;
    sdk.postEnvelope = () => new Promise((resolve, reject) => {
      finish = () => failure
        ? reject(new G2ACoreError("revoked", 403, "old session revoked"))
        : resolve({ actions_paused: true, latest_context: { rev: 99 } });
    });
    const pending = sdk.resumeBeforeReconnect("http://old", "old-token");
    sdk.shutdown();
    sdk.sessionId = "new-session";
    sdk.closed = false;
    sdk.actionsPaused = false;
    sdk.latestContext = { rev: 1 };
    finish();
    assert.equal(await pending, false);
    assert.equal(sdk.closed, false, "old revocation must not close a new session");
    assert.equal(sdk.actionsPaused, false);
    assert.equal(sdk.latestContext.rev, 1);
    sdk.shutdown();
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await testSseRecovery();
  console.log("TypeScript SSE recovery regression PASSED");
}
