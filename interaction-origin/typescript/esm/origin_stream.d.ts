import type { OriginExecuteReply, OriginExecuteRequest } from "./models.js";
/** Header-authenticated SSE in browsers and Node; credentials never enter a URL. */
export declare function startExecuteStream(baseUrl: string, slotId: string, token: string, version: string, stop: AbortSignal, execute: (request: OriginExecuteRequest) => Promise<OriginExecuteReply>, reportError: (error: unknown) => void): Promise<void>;
