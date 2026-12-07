/**
 * RFC 8785 (JCS) Canonical JSON, Strict RFC 8259 Duplicate-Key & Lone-Surrogate Validator,
 * & Domain-Separated WebCrypto SHA-256 for Browser / WebGL / Node 20+ (G2A V0.0.1).
 */
export declare function parseStrictJson<T = unknown>(raw: string): T;
export declare function canonicalizeJcs(val: unknown): string;
export declare function jcsSha256(domainTag: string, val: unknown): Promise<string>;
