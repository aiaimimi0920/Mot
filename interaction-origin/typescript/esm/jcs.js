/**
 * RFC 8785 (JCS) Canonical JSON, Strict RFC 8259 Duplicate-Key & Lone-Surrogate Validator,
 * & Domain-Separated WebCrypto SHA-256 for Browser / WebGL / Node 20+ (G2A V0.0.1).
 */
function assertNoLoneSurrogates(s) {
    for (let i = 0; i < s.length; i++) {
        const c = s.charCodeAt(i);
        if (c >= 0xd800 && c <= 0xdbff) {
            if (i + 1 >= s.length)
                throw new Error("Lone high UTF-16 surrogate in strict JSON");
            const low = s.charCodeAt(i + 1);
            if (low < 0xdc00 || low > 0xdfff)
                throw new Error("Unpaired high UTF-16 surrogate in strict JSON");
            i++;
        }
        else if (c >= 0xdc00 && c <= 0xdfff) {
            throw new Error("Lone low UTF-16 surrogate in strict JSON");
        }
    }
}
export function parseStrictJson(raw) {
    let pos = 0;
    const n = raw.length;
    const skipWs = () => {
        while (pos < n && (raw[pos] === " " || raw[pos] === "\t" || raw[pos] === "\r" || raw[pos] === "\n"))
            pos++;
    };
    const scanString = () => {
        const start = pos;
        pos++;
        while (pos < n) {
            const ch = raw[pos++];
            if (ch === "\\") {
                pos += raw[pos] === "u" ? 5 : 1;
            }
            else if (ch === '"') {
                const decoded = JSON.parse(raw.slice(start, pos));
                assertNoLoneSurrogates(decoded);
                return decoded;
            }
        }
        throw new Error("Unterminated JSON string");
    };
    const scanValue = (depth) => {
        if (depth > 64)
            throw new Error("JSON nesting depth exceeds 64");
        skipWs();
        if (pos >= n)
            throw new Error("Unexpected end of JSON");
        const c = raw[pos];
        if (c === '"') {
            scanString();
        }
        else if (c === "{") {
            pos++;
            skipWs();
            if (raw[pos] === "}") {
                pos++;
                return;
            }
            const seen = new Set();
            while (pos < n) {
                skipWs();
                if (raw[pos] !== '"')
                    throw new Error("Expected string key in JSON object");
                const key = scanString();
                if (seen.has(key))
                    throw new Error(`Duplicate JSON object key: ${key}`);
                seen.add(key);
                skipWs();
                if (raw[pos++] !== ":")
                    throw new Error("Expected ':' after JSON key");
                scanValue(depth + 1);
                skipWs();
                const sep = raw[pos++];
                if (sep === "}")
                    break;
                if (sep !== ",")
                    throw new Error("Expected ',' or '}' in JSON object");
            }
        }
        else if (c === "[") {
            pos++;
            skipWs();
            if (raw[pos] === "]") {
                pos++;
                return;
            }
            while (pos < n) {
                scanValue(depth + 1);
                skipWs();
                const sep = raw[pos++];
                if (sep === "]")
                    break;
                if (sep !== ",")
                    throw new Error("Expected ',' or ']' in JSON array");
            }
        }
        else {
            while (pos < n && !",]} \t\r\n".includes(raw[pos]))
                pos++;
        }
    };
    scanValue(0);
    skipWs();
    if (pos !== n)
        throw new Error("Trailing characters in strict JSON");
    return JSON.parse(raw, (_key, value) => {
        if (typeof value === "number" && !Number.isFinite(value)) {
            throw new Error("Non-finite JSON number");
        }
        return value;
    });
}
export function canonicalizeJcs(val) {
    if (val === null || val === undefined)
        return "null";
    if (typeof val === "boolean")
        return val ? "true" : "false";
    if (typeof val === "number") {
        if (!Number.isFinite(val)) {
            throw new Error("G2A strict JSON forbids NaN or Infinity");
        }
        return Object.is(val, -0) ? "0" : JSON.stringify(val);
    }
    if (typeof val === "string") {
        assertNoLoneSurrogates(val);
        return JSON.stringify(val);
    }
    if (Array.isArray(val)) {
        return "[" + val.map((item) => canonicalizeJcs(item)).join(",") + "]";
    }
    if (typeof val === "object") {
        const obj = val;
        const keys = Object.keys(obj)
            .filter((k) => obj[k] !== undefined)
            .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
        return ("{" +
            keys
                .map((k) => {
                assertNoLoneSurrogates(k);
                return `${JSON.stringify(k)}:${canonicalizeJcs(obj[k])}`;
            })
                .join(",") +
            "}");
    }
    throw new Error(`Unsupported JCS value type: ${typeof val}`);
}
export async function jcsSha256(domainTag, val) {
    const enc = new TextEncoder();
    const prefix = enc.encode(domainTag + "\0");
    const body = enc.encode(canonicalizeJcs(val));
    const merged = new Uint8Array(prefix.length + body.length);
    merged.set(prefix, 0);
    merged.set(body, prefix.length);
    const hashBuf = await globalThis.crypto.subtle.digest("SHA-256", merged);
    const hex = Array.from(new Uint8Array(hashBuf))
        .map((b) => b.toString(16).padStart(2, "0"))
        .join("");
    return `sha256:${hex}`;
}
