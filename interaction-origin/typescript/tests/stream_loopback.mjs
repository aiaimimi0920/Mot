import assert from "node:assert/strict";
import http from "node:http";
import { OriginSDK } from "../esm/index.mjs";

export async function testOriginStreamLoopback() {
  let streams = 0, effects = 0;
  const requests = [], replies = [];
  let replyDone;
  const complete = new Promise(resolve => { replyDone = resolve; });
  const payload = (execution_id, method_id = "good", args = {}) => ({
    slot_id: "slot", epoch: 1, kind: "invoke", execution_id, method_id, actor: "companion", args,
  });
  const event = (request_id, body) => `data: ${JSON.stringify({
    g2a_version: "0.0.1", request_id, operation: "origin.execute", payload: body,
  })}\n\n`;
  const server = http.createServer(async (req, res) => {
    requests.push({ url: req.url, auth: req.headers.authorization });
    if (req.url.startsWith("/g2a/v1/origin/execute-stream")) {
      streams++;
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      if (streams === 1) {
        res.end(event("first", payload("once")));
      } else {
        const frame = event("duplicate", payload("once")) +
          event("invalid-args", payload("bad-schema", "schema")) +
          event("bad-result", payload("bad-result", "invalid")) +
          event("conflict", payload("once", "good", { different: true }));
        res.write(frame.slice(0, 20));
        res.write(frame.slice(20));
      }
      return;
    }
    let raw = "";
    for await (const part of req) raw += part;
    if (req.url === "/g2a/v1/origin/execute-reply") {
      replies.push(JSON.parse(raw));
      res.writeHead(replies.length === 1 ? 503 : 200, { "Content-Type": "application/json" });
      res.end("{}");
      if (replies.length === 5) replyDone();
      return;
    }
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end('{"acceptance":"accepted","result":{}}');
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const sdk = new OriginSDK("slot", `http://127.0.0.1:${server.address().port}`, "companion", "player_metered", undefined, "secret-token");
  sdk.bindActorSubject("companion", {});
  const cap = method_id => ({ method_id, name: method_id, description: "", permitted_actors: ["companion"], params_schema: {} });
  sdk.registerCapability(cap("good"), () => { effects++; return { kind: "succeeded" }; });
  sdk.registerCapability({ ...cap("schema"), params_schema: { required: ["missing"] } }, () => { throw new Error("must not execute"); });
  sdk.registerCapability(cap("invalid"), () => undefined);
  let deadline;
  try {
    await sdk.startOutboundExecuteStream();
    await Promise.race([complete, new Promise((_, reject) => { deadline = setTimeout(() => reject(new Error("Origin SSE timeout")), 6000); })]);
    assert.equal(effects, 1, "reply failure/reconnect cannot rerun an accepted execution");
    assert.equal(streams, 2);
    assert.deepEqual(replies.map(r => r.acceptance), ["accepted", "accepted", "not_accepted", "accepted", "not_accepted"]);
    assert.equal(replies[2].error.code, "invalid_arguments");
    assert.equal(replies[3].result.state, "failed");
    assert.equal(replies[4].error.code, "conflict");
    assert.ok(requests.every(r => r.auth === "Bearer secret-token" && !r.url.includes("secret-token")));
    assert.ok(sdk.lastTransportError, "reply rejection must be observable");
    sdk.stopOutboundExecuteStream();
    const stopped = streams;
    await new Promise(resolve => setTimeout(resolve, 350));
    assert.equal(streams, stopped, "stop must cancel reconnect and release the reader");
  } finally {
    clearTimeout(deadline);
    sdk.stopOutboundExecuteStream();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
}
