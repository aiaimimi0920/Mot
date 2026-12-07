import { canonicalizeJcs, jcsSha256, parseStrictJson } from "./jcs.js";
import { MAX_CANDIDATE_TARGETS_PER_METHOD, type ActiveMethodGrant, type OriginExecuteReply, type TargetCandidate } from "./models.js";

export function prioritizeTargets(targets: TargetCandidate[]): TargetCandidate[] {
  const distance = (anchor?: string) => {
    if (!anchor?.trim().endsWith("m")) return 1e9;
    const value = Number(anchor.trim().slice(0, -1).split(" ").pop());
    return Number.isFinite(value) ? value : 1e9;
  };
  const dedup = new Map<string, TargetCandidate>();
  for (const target of targets)
    if (!dedup.has(target.target_id) || target.readiness === "ready") dedup.set(target.target_id, target);
  return [...dedup.values()].sort((a, b) => {
    const alert = Number(!a.alert_tag) - Number(!b.alert_tag);
    if (alert) return alert;
    const pointed = Number(!a.player_anchor?.toLowerCase().includes("pointed")) - Number(!b.player_anchor?.toLowerCase().includes("pointed"));
    if (pointed) return pointed;
    const ready = Number(a.readiness !== "ready") - Number(b.readiness !== "ready");
    if (ready) return ready;
    const delta = distance(a.actor_anchor) - distance(b.actor_anchor);
    if (Math.abs(delta) > 1e-6) return delta;
    return a.target_id < b.target_id ? -1 : a.target_id > b.target_id ? 1 : 0;
  }).slice(0, MAX_CANDIDATE_TARGETS_PER_METHOD);
}

export function cloneWire<T>(value: T): T {
  // A JSON snapshot validates finite numbers/surrogates and breaks every caller-owned alias.
  return parseStrictJson<T>(canonicalizeJcs(value));
}

export interface SyncView {
  brief: Record<string, unknown>;
  grants: Map<string, ActiveMethodGrant>;
  extras: Record<string, unknown>;
}

/** Owns one serialized, commit-on-ack revision chain; not a background task. */
export class OriginSync {
  currentEpoch = 1;
  currentRev = 0;
  syncEnabled = true;
  framesSynced = 0;
  zeroChangeSkips = 0;
  readonly pendingSettled: OriginExecuteReply[] = [];
  private lastSentMethods = new Map<string, string>();
  private lastBriefDigest = "";
  private tail: Promise<unknown> = Promise.resolve();

  constructor(
    private readonly slotId: string,
    private readonly collect: () => SyncView,
    private readonly post: (operation: string, payload: unknown) => Promise<void>,
    private readonly republish: () => Promise<void>,
  ) {}

  serialize<T>(action: () => Promise<T>): Promise<T> {
    const next = this.tail.then(action);
    this.tail = next.catch(() => {});
    return next;
  }

  flushDirty(significant = false): Promise<boolean> {
    return this.serialize(() => this.flushDirtyInternal(significant));
  }
  flushFull(): Promise<void> { return this.serialize(() => this.flushFullInternal()); }

  resetEpoch(): void {
    this.currentEpoch++;
    this.currentRev = 0;
    this.lastBriefDigest = "";
    this.lastSentMethods.clear();
  }

  private snapshot() {
    const view = this.collect();
    const brief = cloneWire(view.brief);
    const grants = new Map([...view.grants].map(([key, grant]) => [key, cloneWire(grant)]));
    const extras = cloneWire(view.extras);
    const settled = [...this.pendingSettled];
    return { brief, grants, extras, settled, wireSettled: cloneWire(settled), epoch: this.currentEpoch, rev: this.currentRev + 1 };
  }

  private async prepare() {
    const snapshot = this.snapshot();
    const { brief, extras, grants } = snapshot;
    const digest = await jcsSha256("g2a.brief.v1", Object.keys(extras).length ? {
      brief, ext: extras.extensions_data ?? null, visual: extras.visual_ref ?? null,
      audio: extras.audio_ref ?? null, timelines: extras.allowed_timeline_tags ?? null,
    } : brief);
    const methods = new Map([...grants].map(([key, grant]) => [key, canonicalizeJcs(grant)]));
    return { ...snapshot, digest, methods };
  }

  private commit(snapshot: Awaited<ReturnType<OriginSync["prepare"]>>): void {
    this.currentRev = snapshot.rev;
    this.lastBriefDigest = snapshot.digest;
    this.lastSentMethods = snapshot.methods;
    // Concurrent completions are not lost, including a new receipt for the same execution ID.
    const delivered = new Set(snapshot.settled);
    for (let i = this.pendingSettled.length - 1; i >= 0; i--)
      if (delivered.has(this.pendingSettled[i])) this.pendingSettled.splice(i, 1);
    this.framesSynced++;
  }

  private async flushDirtyInternal(significant: boolean): Promise<boolean> {
    if (!this.syncEnabled && this.pendingSettled.length === 0) return false;
    if (this.currentRev === 0) { await this.flushFullInternal(); return true; }
    const snapshot = await this.prepare();
    const upserted = [...snapshot.grants].filter(([key]) => this.lastSentMethods.get(key) !== snapshot.methods.get(key)).map(([, grant]) => grant);
    const removed = [...this.lastSentMethods.keys()].filter(key => !snapshot.methods.has(key)).map(key => {
      const [method_id, actor] = key.split("|");
      return { method_id, actor };
    });
    if (snapshot.digest === this.lastBriefDigest && !upserted.length && !removed.length && !snapshot.settled.length) {
      this.zeroChangeSkips++;
      return false;
    }
    try {
      await this.post("origin.sync", {
        slot_id: this.slotId, epoch: snapshot.epoch, rev: snapshot.rev, base_rev: snapshot.rev - 1,
        mode: "delta", significant_event: significant, state_brief: snapshot.brief,
        upserted_methods: upserted, removed_methods: removed, settled_executions: snapshot.wireSettled,
        ...snapshot.extras,
      });
    } catch (error) {
      const message = String((error as Error)?.message ?? error);
      if (message.includes("stale_context") || message.includes("(409)") || message.includes("not_found")) {
        await this.republish();
        await this.flushFullInternal();
        return true;
      }
      throw error;
    }
    this.commit(snapshot);
    return true;
  }

  async flushFullInternal(): Promise<void> {
    const snapshot = await this.prepare();
    await this.post("origin.sync", {
      slot_id: this.slotId, epoch: snapshot.epoch, rev: snapshot.rev, mode: "full", significant_event: true,
      state_brief: snapshot.brief, upserted_methods: [...snapshot.grants.values()], removed_methods: [],
      settled_executions: snapshot.wireSettled, ...snapshot.extras,
    });
    this.commit(snapshot);
  }
}
