import { type ActiveMethodGrant, type OriginExecuteReply, type TargetCandidate } from "./models.js";
export declare function prioritizeTargets(targets: TargetCandidate[]): TargetCandidate[];
export declare function cloneWire<T>(value: T): T;
export interface SyncView {
    brief: Record<string, unknown>;
    grants: Map<string, ActiveMethodGrant>;
    extras: Record<string, unknown>;
}
/** Owns one serialized, commit-on-ack revision chain; not a background task. */
export declare class OriginSync {
    private readonly slotId;
    private readonly collect;
    private readonly post;
    private readonly republish;
    currentEpoch: number;
    currentRev: number;
    syncEnabled: boolean;
    framesSynced: number;
    zeroChangeSkips: number;
    readonly pendingSettled: OriginExecuteReply[];
    private lastSentMethods;
    private lastBriefDigest;
    private tail;
    constructor(slotId: string, collect: () => SyncView, post: (operation: string, payload: unknown) => Promise<void>, republish: () => Promise<void>);
    serialize<T>(action: () => Promise<T>): Promise<T>;
    flushDirty(significant?: boolean): Promise<boolean>;
    flushFull(): Promise<void>;
    resetEpoch(): void;
    private snapshot;
    private prepare;
    private commit;
    private flushDirtyInternal;
    flushFullInternal(): Promise<void>;
}
