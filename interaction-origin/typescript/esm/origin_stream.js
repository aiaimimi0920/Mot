import { parseStrictJson } from "./jcs.js";
import { G2AOriginError } from "./protocol.js";
/** Header-authenticated SSE in browsers and Node; credentials never enter a URL. */
export async function startExecuteStream(baseUrl, slotId, token, version, stop, execute, reportError) {
    const base = baseUrl.replace(/\/$/, "");
    const auth = token ? { Authorization: `Bearer ${token}` } : {};
    async function open() {
        const controller = new AbortController();
        const cancel = () => controller.abort();
        stop.addEventListener("abort", cancel, { once: true });
        if (stop.aborted)
            cancel();
        const timer = setTimeout(cancel, 5000);
        const close = () => {
            clearTimeout(timer);
            stop.removeEventListener("abort", cancel);
            cancel();
        };
        try {
            const response = await fetch(`${base}/g2a/v1/origin/execute-stream?slot_id=${encodeURIComponent(slotId)}`, {
                headers: { Accept: "text/event-stream", ...auth },
                signal: controller.signal, redirect: "error",
            });
            if (!response.ok || !response.body ||
                !response.headers.get("content-type")?.includes("text/event-stream")) {
                await response.body?.cancel();
                throw new Error(`Origin stream rejected (${response.status})`);
            }
            clearTimeout(timer);
            return { reader: response.body.getReader(), close };
        }
        catch (error) {
            close();
            throw error;
        }
    }
    async function dispatch(raw) {
        let requestId = "";
        let result = null;
        let error = null;
        try {
            let env;
            try {
                env = parseStrictJson(raw);
            }
            catch {
                throw new G2AOriginError("invalid_request", 400, "Invalid JSON envelope");
            }
            if (env && typeof env.request_id === "string")
                requestId = env.request_id;
            if (!env || !requestId || env.g2a_version !== version || env.operation !== "origin.execute") {
                throw new G2AOriginError("invalid_request", 400, "Invalid execute envelope");
            }
            result = await execute(env.payload);
        }
        catch (cause) {
            const failure = cause instanceof G2AOriginError ? cause
                : new G2AOriginError("outcome_unknown", 504, "Execution outcome must be reconciled");
            error = { code: failure.code, http_status: failure.httpStatus, message: failure.message };
        }
        const response = await fetch(`${base}/g2a/v1/origin/execute-reply`, {
            method: "POST", headers: { "Content-Type": "application/json", ...auth },
            signal: AbortSignal.any([stop, AbortSignal.timeout(10000)]), redirect: "error",
            body: JSON.stringify({
                g2a_version: version, request_id: requestId, timestamp_ms: Date.now(),
                acceptance: !error ? "accepted" : error.code === "outcome_unknown" ? "unknown" : "not_accepted",
                result, error,
            }),
        });
        await response.body?.cancel();
        if (!response.ok)
            throw new Error(`Origin execute reply rejected (${response.status})`);
    }
    const first = await open();
    void (async () => {
        let connection = first;
        while (!stop.aborted) {
            try {
                connection ??= await open();
                const decoder = new TextDecoder("utf-8", { fatal: true });
                let pending = "";
                let data = [];
                let size = 0;
                while (!stop.aborted) {
                    const { value, done } = await connection.reader.read();
                    if (done)
                        break;
                    pending += decoder.decode(value, { stream: true });
                    if (pending.length + size > (4 << 20))
                        throw new Error("Origin stream frame too large");
                    let newline;
                    while ((newline = pending.indexOf("\n")) >= 0) {
                        const line = pending.slice(0, newline).replace(/\r$/, "");
                        pending = pending.slice(newline + 1);
                        if (!line) {
                            if (data.length)
                                await dispatch(data.join("\n"));
                            data = [];
                            size = 0;
                        }
                        else if (line.startsWith("data:")) {
                            data.push(line.slice(5).replace(/^ /, ""));
                            size += line.length;
                        }
                    }
                }
            }
            catch (error) {
                if (!stop.aborted)
                    reportError(error);
            }
            finally {
                connection?.close();
                try {
                    await connection?.reader.cancel();
                }
                catch { }
                connection?.reader.releaseLock();
                connection = null;
            }
            if (!stop.aborted)
                await new Promise(resolve => {
                    const finish = () => { clearTimeout(timer); stop.removeEventListener("abort", finish); resolve(); };
                    const timer = setTimeout(finish, 200);
                    stop.addEventListener("abort", finish, { once: true });
                });
        }
        // Stop may already be aborted before the first loop iteration.
        connection?.close();
        try {
            await connection?.reader.cancel();
        }
        catch { }
        connection?.reader.releaseLock();
    })();
}
