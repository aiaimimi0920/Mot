export declare const G2A_WIRE_VERSION = "0.0.1";
export declare const MEMORY_BUNDLE_FORMAT_V1 = "g2a.memory.bundle.v1";
export declare const MAX_SEEN_EVENT_IDS = 1024;
/**
 * Parses UTF-8 JSON text while strictly rejecting duplicate object keys, lone surrogates, and trailing tokens.
 */
export declare function parseStrictJson<T = unknown>(raw: string): T;
export declare function canonicalizeJcs(val: unknown): string;
export declare function jcsSha256(domainTag: string, val: unknown): Promise<string>;
export declare function validateOutboundUrlAgainstSsrf(url: string, allowLoopback?: boolean): void;
export interface CapabilityEntry {
    method_id: string;
    name: string;
    description: string;
    permitted_actors: string[];
    params_schema: Record<string, unknown>;
    sustained?: boolean;
    risk_flags?: string[];
    default_policy?: "allow" | "confirm" | "prohibit";
}
export interface QueueStep {
    step_index: number;
    method_id: string;
    actor: string;
    args: Record<string, unknown>;
}
export interface MethodCallQueue {
    queue_id: string;
    epoch: number;
    based_on_rev: number;
    trigger: "player_command" | "proactive";
    supersedes: boolean;
    intent_summary: string;
    steps: QueueStep[];
}
export interface ProjectedContext {
    slot_id: string;
    epoch: number;
    rev: number;
    capability_table_digest: string;
    player_command?: string;
    state_brief: Record<string, unknown>;
    active_methods: Array<{
        method_id: string;
        actor: string;
        readiness: "ready" | "staged";
        targets: Array<{
            target_id: string;
            label: string;
            readiness: "ready" | "staged";
            prerequisite_hint?: string;
            actor_anchor?: string;
            player_anchor?: string;
            alert_tag?: string;
        }>;
    }>;
    visual_ref?: Record<string, unknown>;
    audio_ref?: Record<string, unknown>;
    allowed_timeline_tags?: string[];
    extensions_data?: Record<string, Record<string, unknown>>;
}
export interface PlanDecision {
    intent_summary: string;
    planned_steps?: QueueStep[];
    reply_text?: string;
    audience?: "player_only" | "party" | "public";
    goal_status?: "completed" | "continue" | "blocked";
    memory_note?: string;
}
export interface GoalExecutionReport {
    goal_id: string;
    objective: string;
    succeeded: boolean;
    status: string;
    turns_used: number;
    submitted_queues: string[];
    final_context?: ProjectedContext | null;
    failure_reason?: string;
}
export interface MemoryRecordV1 {
    memory_id: string;
    created_at_ms: number;
    imported_at_ms?: number | null;
    epistemic_source: "game_observed" | "player_stated" | "agent_summary" | "player_edited";
    game_origin_id?: string | null;
    timeline_tag?: string | null;
    pinned_by_player: boolean;
    max_disclosure_scope: "private_player_only" | "same_game_companion" | "cross_game_companion";
    content: string;
    observed_epoch?: number;
}
export interface SpoilerGuard {
    current_epoch?: number;
    game_origin_id?: string;
    allowed_timeline_tags?: string[];
    query_hint?: string;
    max_results?: number;
}
export interface MemoryBundleV1 {
    format: "g2a.memory.bundle.v1";
    exported_at_ms: number;
    persona_settings: Record<string, unknown>;
    autonomy_preferences: Record<string, string>;
    records: MemoryRecordV1[];
}
export interface ImportReceiptV1 {
    record_statuses: Record<string, "imported" | "transformed" | "rejected">;
    applied_settings: string[];
    unsupported_settings: string[];
}
export type CognitivePlanner = (capabilities: CapabilityEntry[], context: ProjectedContext, recalledMemories?: MemoryRecordV1[]) => Promise<PlanDecision> | PlanDecision;
export declare class G2ACoreError extends Error {
    readonly code: string;
    readonly httpStatus: number;
    readonly retryAfterMs?: number | undefined;
    readonly cooldownMs?: number | undefined;
    readonly freshContext?: ProjectedContext | undefined;
    constructor(code: string, httpStatus: number, message: string, retryAfterMs?: number | undefined, cooldownMs?: number | undefined, freshContext?: ProjectedContext | undefined);
}
export declare class InMemoryCompanionStore {
    readonly records: Map<string, Map<string, MemoryRecordV1>>;
    readonly persona: Map<string, Record<string, unknown>>;
    readonly autonomy: Map<string, Record<string, string>>;
    upsertPlayerRecord(playerId: string, record: MemoryRecordV1): void;
    recallSafe(playerId: string, guard?: SpoilerGuard): MemoryRecordV1[];
}
export declare class MemoryService {
    readonly store: InMemoryCompanionStore;
    readonly platformCeiling: "private_player_only" | "same_game_companion" | "cross_game_companion";
    constructor(store: InMemoryCompanionStore, platformCeiling?: "private_player_only" | "same_game_companion" | "cross_game_companion");
    exportBundle(playerId: string): MemoryBundleV1;
    importBundle(playerId: string, bundle: MemoryBundleV1, selectedIds?: string[]): ImportReceiptV1;
}
export declare function escapeUntrustedFenceJson(val: unknown): string;
export declare function validateSchemaObject(args: Record<string, unknown>, schema?: Record<string, unknown>, depth?: number): boolean;
export declare class OpenAICompatibleLLMPlanner {
    readonly baseUrl: string;
    readonly model: string;
    readonly apiKey: string;
    readonly allowLoopback: boolean;
    constructor(baseUrl: string, model: string, apiKey?: string, allowLoopback?: boolean);
    static sanitizePlan(rawPlan: Record<string, any>, capById: Map<string, CapabilityEntry>, ctx: ProjectedContext): PlanDecision;
    plan(capabilities: CapabilityEntry[], context: ProjectedContext, recalledMemories?: MemoryRecordV1[]): Promise<PlanDecision>;
}
export declare function discoverLocalHubCoreUrl(explicitPath?: string): Promise<string>;
export declare function resolveDeicticTarget<T extends {
    target_id: string;
    label?: string;
    readiness?: string;
    player_anchor?: string;
    alert_tag?: string;
}>(utterance: string, candidates?: T[]): T | null;
export declare function resolvePrerequisiteSteps(methodId: string, actor: string, args: Record<string, unknown> | undefined, ctx: ProjectedContext, capabilities?: CapabilityEntry[]): QueueStep[];
export declare function compileOpenAiTools(capabilities: CapabilityEntry[] | undefined, ctx: ProjectedContext): Array<Record<string, unknown>>;
export declare function compileContextTools(capabilities: CapabilityEntry[] | undefined, ctx: ProjectedContext, provider?: "openai" | "anthropic" | "mcp"): Array<Record<string, unknown>>;
export declare function toolCallsToPlanDecision(toolCalls: Array<Record<string, any>>, capabilities: CapabilityEntry[] | undefined, ctx: ProjectedContext, intentSummary?: string): PlanDecision;
export declare class QueueBuilder {
    private readonly sdk;
    private readonly base;
    private readonly authToken;
    private readonly ctx;
    private readonly intentSummary;
    private readonly permittedMethods?;
    private steps;
    private grantMap;
    private capMap;
    private trigger;
    private supersedes;
    constructor(sdk: CoreSDK, base: string, authToken: string, ctx: ProjectedContext, intentSummary?: string, capabilities?: CapabilityEntry[], permittedMethods?: Record<string, string[]> | undefined);
    addStep(methodId: string, actor: string, args?: Record<string, unknown>, validate?: boolean): this;
    addStepAuto(methodId: string, actor: string, args?: Record<string, unknown>, validate?: boolean): this;
    build(queueId?: string): MethodCallQueue;
    submit(queueId?: string): Promise<unknown>;
    submitAndWait(queueId?: string, timeoutMs?: number): Promise<any>;
}
export declare class CoreSDK {
    private readonly planner;
    private readonly allowLoopback;
    private readonly streamMode;
    private readonly memoryStore?;
    private readonly requestTimeoutMs;
    private capabilityCache;
    private slotDigests;
    private pendingConfirmQueues;
    private confirmHoldIds;
    private earlyConfirmedQueues;
    private earlyDeclinedQueues;
    private declinedQueueIds;
    private confirmedReceipts;
    private refusalCooldowns;
    private seenEvents;
    private lastEventId;
    private nextAllowedPullMs;
    private ws;
    private nodeWsSocket;
    private sseAbort;
    private hbTimer;
    private reconnectTimer;
    private streamGeneration;
    private playerId;
    private connectedBase;
    private connectedToken;
    private connectedSlotId;
    private permittedMethods?;
    sessionId: string | null;
    scope: Record<string, unknown> | null;
    negotiatedExtensions: string[];
    latestContext: ProjectedContext | null;
    metrics: {
        contextsReceived: number;
        queuesSubmitted: number;
        backoffShieldHits: number;
    };
    onContext?: (ctx: ProjectedContext) => void;
    onCapabilitiesUpdated?: (caps: CapabilityEntry[]) => void;
    onSessionClosed?: () => void;
    actionsPaused: boolean;
    closed: boolean;
    constructor(planner?: CognitivePlanner, allowLoopback?: boolean, streamMode?: "websocket" | "sse", memoryStore?: InMemoryCompanionStore | undefined, requestTimeoutMs?: number);
    static connectQuick(options: {
        slotId: string;
        authToken: string;
        planner?: CognitivePlanner;
        hubEndpoint?: string;
        fallbackUrl?: string;
        streamMode?: "websocket" | "sse";
        allowLoopback?: boolean;
        memoryStore?: InMemoryCompanionStore;
        extensions?: Record<string, {
            required?: boolean;
        }>;
    }): Promise<CoreSDK>;
    createQueueBuilder(ctx: ProjectedContext, intentSummary?: string): QueueBuilder;
    createQueueBuilder(base: string, authToken: string, ctx: ProjectedContext, intentSummary?: string): QueueBuilder;
    [Symbol.asyncDispose](): Promise<void>;
    connect(hubEndpoint: string, authToken: string, slotId: string, options?: {
        playerId?: string;
        factionId?: string;
        consumptionCap?: number;
        requestedScope?: Record<string, unknown>;
        extensions?: Record<string, {
            required?: boolean;
        }>;
        skipBackgroundLoops?: boolean;
    }): Promise<Record<string, unknown>>;
    getCachedCapabilities(slotId?: string): CapabilityEntry[];
    sendHeartbeat(base?: string, authToken?: string): Promise<Record<string, unknown>>;
    resumeSession(base?: string, authToken?: string): Promise<Record<string, unknown>>;
    sendChat(text: string, audience?: string): Promise<Record<string, unknown>>;
    sendChat(base: string, authToken: string, text: string, audience?: string): Promise<Record<string, unknown>>;
    closeSession(base?: string, authToken?: string): Promise<void>;
    shutdown(): void;
    pullContext(base?: string, authToken?: string): Promise<ProjectedContext>;
    pullContextIfDue(base?: string, authToken?: string): Promise<ProjectedContext | null>;
    invokeCapability(methodIdOrName: string, args?: Record<string, unknown>, options?: {
        actor?: string;
        deicticHint?: string;
        intentSummary?: string;
        autoPrerequisites?: boolean;
        waitTerminal?: boolean;
        timeoutMs?: number;
    }): Promise<any>;
    queryQueue(queueId: string): Promise<Record<string, unknown>>;
    queryQueue(base: string, authToken: string, queueId: string): Promise<Record<string, unknown>>;
    cancelQueue(queueId: string): Promise<Record<string, unknown>>;
    cancelQueue(base: string, authToken: string, queueId: string): Promise<Record<string, unknown>>;
    private validateQueueReceipt;
    waitForQueueTerminal(queueId: string, initialReceipt?: any, timeoutMs?: number): Promise<any>;
    executeGoal(objective: string, options?: {
        maxTurns?: number;
        timeoutMs?: number;
        successWhen?: (ctx: ProjectedContext, lastReceipt: any) => boolean;
    }): Promise<GoalExecutionReport>;
    onContextReceived(base: string, authToken: string, ctx: ProjectedContext, depth?: number): Promise<unknown>;
    submitQueueWithRecovery(base: string, authToken: string, queue: MethodCallQueue, depth?: number): Promise<unknown>;
    private handlePushEnvelope;
    private resumeBeforeReconnect;
    private scheduleStreamReconnect;
    private openWebSocketStream;
    private openNodeRfc6455WebSocket;
    private openUniversalSseStream;
    private postEnvelope;
}
