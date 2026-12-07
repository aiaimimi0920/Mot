import assert from "node:assert/strict";
import { OriginSDK } from "../esm/index.mjs";
import { startExecuteStream } from "../esm/origin_stream.js";

export async function testTransportBoundaries() {
  const originalFetch = globalThis.fetch;
  try {
    let observed;
    globalThis.fetch = async (url, options) => {
      observed = { url, options };
      return new Response("{}", { status: 200 });
    };
    const sdk = new OriginSDK("slot", "http://127.0.0.1", "companion", "player_metered", undefined, "token");
    await sdk.reportPresenceChanged(true);
    assert.equal(observed.options.redirect, "error");
    assert.equal(observed.options.headers.Authorization, "Bearer token");
    assert.ok(observed.options.signal instanceof AbortSignal);
    assert.equal(observed.options.signal.aborted, false);

    // Abort in the handshake/reader ownership gap: no loop iteration should leak the first reader.
    const stop = new AbortController();
    let cancelled = false;
    const stream = new ReadableStream({ cancel() { cancelled = true; } });
    globalThis.fetch = async () => {
      stop.abort();
      return new Response(stream, { headers: { "Content-Type": "text/event-stream" } });
    };
    await startExecuteStream("http://127.0.0.1", "slot", "token", "0.0.1", stop.signal,
      async () => { throw new Error("must not execute after stop"); }, error => { throw error; });
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.equal(cancelled, true);
    assert.equal(stream.locked, false);
  } finally {
    globalThis.fetch = originalFetch;
  }
}
