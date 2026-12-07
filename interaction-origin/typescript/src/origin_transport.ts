import { parseStrictJson } from "./jcs.js";
import { G2A_WIRE_VERSION } from "./models.js";

export async function discoverLocalHubOriginUrl(explicitPath?: string): Promise<string> {
  const fs = await import("node:fs/promises");
  const path = await import("node:path");
  const os = await import("node:os");
  const manifest = explicitPath || process.env.G2A_HUB_RUNTIME_FILE ||
    (process.platform === "win32" && process.env.LOCALAPPDATA
      ? path.join(process.env.LOCALAPPDATA, "G2A", "hub.runtime.json")
      : path.join(os.homedir(), ".g2a", "hub.runtime.json"));
  const document = parseStrictJson<Record<string, unknown>>(await fs.readFile(manifest, "utf8"));
  if (typeof document.origin_url !== "string" || !document.origin_url)
    throw new Error("Missing origin_url in Hub runtime manifest");
  return document.origin_url.replace(/\/$/, "");
}

export async function postOriginEnvelope(base: string, token: string, operation: string, payload: unknown): Promise<void> {
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (token) headers.Authorization = `Bearer ${token}`;
  const response = await fetch(`${base.replace(/\/$/, "")}/g2a/v1/origin`, {
    method: "POST", headers, redirect: "error", signal: AbortSignal.timeout(10000),
    body: JSON.stringify({
      g2a_version: G2A_WIRE_VERSION, request_id: `ts-${crypto.randomUUID()}`,
      timestamp_ms: Date.now(), operation, payload, extensions: {},
    }),
  });
  if (!response.ok)
    throw new Error(`Hub rejected ${operation} (${response.status}): ${await response.text()}`);
  await response.body?.cancel();
}
