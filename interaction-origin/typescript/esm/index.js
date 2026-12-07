import { canonicalizeJcs, jcsSha256, parseStrictJson } from "./jcs.js";
import { G2AOriginError, validateExecuteRequest } from "./protocol.js";
import { startExecuteStream } from "./origin_stream.js";
import { OriginSync, cloneWire, prioritizeTargets } from "./origin_sync.js";
import { validateArgsAgainstSchema } from "./schema.js";
import { discoverLocalHubOriginUrl, postOriginEnvelope } from "./origin_transport.js";
import { G2A_WIRE_VERSION, MAX_EXECUTION_LEDGER_ENTRIES, } from "./models.js";
export { G2AOriginError } from "./protocol.js";
export * from "./models.js";
export * from "./schema.js";
export { discoverLocalHubOriginUrl } from "./origin_transport.js";
/**
 * Tier 1 Interaction Origin SDK for Browser / HTML5 / Three.js / Tauri / Node 20+ games (G2A V0.0.1).
 * Uses zero-inbound-port streaming ("pull://origin.execute") over EventSource or universal fetch ReadableStream.
 */
export class OriginSDK {
    slotId;
    hubOriginBaseUrl;
    roleKind;
    billingMode;
    onChatDelivered;
    originToken;
    roomId;
    factionId;
    capabilities = new Map();
    actors = new Map();
    modules = new Map();
    inFlight = new Map();
    ledger = new Map();
    get pendingSettled() { return this.sync.pendingSettled; }
    executionFingerprints = new Map();
    cancelFailures = new Set();
    extensionsData = {};
    streamAbort = null;
    lastTransportError = null;
    sync;
    get currentEpoch() { return this.sync.currentEpoch; }
    set currentEpoch(value) { this.sync.currentEpoch = value; }
    get currentRev() { return this.sync.currentRev; }
    set currentRev(value) { this.sync.currentRev = value; }
    get syncEnabled() { return this.sync.syncEnabled; }
    set syncEnabled(value) { this.sync.syncEnabled = value; }
    constructor(slotId, hubOriginBaseUrl = "http://127.0.0.1:19210", roleKind = "companion", billingMode = "player_metered", onChatDelivered, originToken = "", roomId = "", factionId = "") {
        this.slotId = slotId;
        this.hubOriginBaseUrl = hubOriginBaseUrl;
        this.roleKind = roleKind;
        this.billingMode = billingMode;
        this.onChatDelivered = onChatDelivered;
        this.originToken = originToken;
        this.roomId = roomId;
        this.factionId = factionId;
        this.sync = new OriginSync(this.slotId, () => ({
            ...this.collectView(),
            extras: {
                ...(this.visualRef ? { visual_ref: this.visualRef } : {}),
                ...(this.audioRef ? { audio_ref: this.audioRef } : {}),
                ...(this.allowedTimelineTags ? { allowed_timeline_tags: this.allowedTimelineTags } : {}),
                ...(Object.keys(this.extensionsData).length ? { extensions_data: this.extensionsData } : {}),
            },
        }), (operation, payload) => this.postToHub(operation, payload), async () => {
            if (this.lastCapPayload)
                await this.postToHub("origin.capabilities", this.lastCapPayload);
        });
    }
    visualRef = null;
    audioRef = null;
    allowedTimelineTags = null;
    lastCapPayload = null;
    get framesSynced() { return this.sync.framesSynced; }
    get zeroChangeSkips() { return this.sync.zeroChangeSkips; }
    static async connectQuick(config) {
        let resolvedUrl = config.hubOriginUrl ?? "auto";
        if (resolvedUrl === "auto") {
            try {
                resolvedUrl = await discoverLocalHubOriginUrl();
            }
            catch {
                resolvedUrl = config.fallbackUrl ?? "http://127.0.0.1:19210";
            }
        }
        const sdk = new OriginSDK(config.slotId, resolvedUrl, config.roleKind ?? "companion", config.billingMode ?? "player_metered", config.onChatDelivered, config.originToken ?? "", config.roomId ?? "", config.factionId ?? "");
        const defaultActors = config.actors ?? (sdk.roleKind === "independent_npc" ? [] : ["companion", "player"]);
        for (const act of defaultActors)
            sdk.bindActorSubject(act, {});
        if (config.setup)
            await config.setup(sdk);
        await sdk.publishCapabilitiesAndStartOutboundStream(config.publishOptions);
        return sdk;
    }
    async close(notifyOffline = true) {
        let firstFailure;
        try {
            for (const execId of [...this.inFlight.keys()]) {
                try {
                    await this.cancelInFlightStep(execId);
                }
                catch (error) {
                    firstFailure ??= error;
                }
            }
            if (notifyOffline) {
                try {
                    await this.reportPresenceChanged(false, 0);
                }
                catch (error) {
                    firstFailure ??= error;
                }
            }
        }
        finally {
            this.stopOutboundExecuteStream();
        }
        if (firstFailure)
            throw firstFailure;
    }
    async [Symbol.asyncDispose]() {
        await this.close(true);
    }
    registerCapability(def, handler) {
        const actors = this.roleKind === "independent_npc"
            ? def.permitted_actors.filter((a) => a !== "player")
            : [...def.permitted_actors];
        this.capabilities.set(def.method_id, {
            def: {
                ...def,
                permitted_actors: actors,
                sustained: def.sustained ?? false,
                risk_flags: def.risk_flags ?? [],
                default_policy: def.default_policy ?? "allow",
            },
            handler,
        });
    }
    bindActorSubject(actor, instance) {
        this.actors.set(actor, instance);
    }
    bindStateModule(name, snapshotFn, grantsFn) {
        this.modules.set(name, { snapshotFn, grantsFn });
    }
    attachExtensionData(extName, data) {
        this.extensionsData[extName] = { ...data };
    }
    attachVisualFrame(visualRef) {
        this.visualRef = { ...visualRef };
    }
    attachAudioSegment(audioRef) {
        this.audioRef = { ...audioRef };
    }
    setAllowedTimelineTags(tags) {
        this.allowedTimelineTags = [...tags];
    }
    async publishCapabilitiesAndStartOutboundStream(options) {
        await this.startOutboundExecuteStream();
        const sortedDefs = [...this.capabilities.values()]
            .sort((a, b) => (a.def.method_id < b.def.method_id ? -1 : 1))
            .map((c) => cloneWire(c.def));
        const capDigest = await jcsSha256("g2a.cap.v1", sortedDefs);
        const capPayload = {
            slot_id: this.slotId,
            role_kind: this.roleKind,
            billing_mode: this.billingMode,
            origin_execute_url: "pull://origin.execute",
            capability_table_digest: capDigest,
            capabilities: sortedDefs,
        };
        if (options?.disabled)
            capPayload.disabled = true;
        if (options?.max_sessions && options.max_sessions > 0)
            capPayload.max_sessions = options.max_sessions;
        if (options?.shared_cooldown_ms && options.shared_cooldown_ms > 0)
            capPayload.shared_cooldown_ms = options.shared_cooldown_ms;
        if (options?.allowlisted_cores?.length)
            capPayload.allowlisted_cores = [...options.allowlisted_cores];
        if (options?.allowlist_criteria_url)
            capPayload.allowlist_criteria_url = options.allowlist_criteria_url;
        if (this.roomId)
            capPayload.room_id = this.roomId;
        if (this.factionId)
            capPayload.faction_id = this.factionId;
        this.lastCapPayload = capPayload;
        await this.postToHub("origin.capabilities", capPayload);
        await this.flushFullSync();
    }
    async startOutboundExecuteStream() {
        if (this.streamAbort)
            return;
        const abort = new AbortController();
        this.streamAbort = abort;
        try {
            await startExecuteStream(this.hubOriginBaseUrl, this.slotId, this.originToken, G2A_WIRE_VERSION, abort.signal, request => this.handleOriginExecute(request), error => { this.lastTransportError = error; });
        }
        catch (error) {
            abort.abort();
            if (this.streamAbort === abort)
                this.streamAbort = null;
            throw error;
        }
    }
    stopOutboundExecuteStream() {
        this.streamAbort?.abort();
        this.streamAbort = null;
    }
    async flushDirtySync(significantEvent = false) {
        return this.sync.flushDirty(significantEvent);
    }
    async flushFullSync() {
        return this.sync.flushFull();
    }
    async handleOriginExecute(req) {
        validateExecuteRequest(req, this.slotId, this.currentEpoch);
        if (req.kind === "cancel")
            return this.cancelInFlightStep(req.execution_id);
        const fingerprint = canonicalizeJcs(req);
        const previous = this.executionFingerprints.get(req.execution_id);
        if (previous !== undefined && previous !== fingerprint)
            throw new G2AOriginError("conflict", 409, "execution_id reused with different request");
        if (this.cancelFailures.has(req.execution_id))
            throw new G2AOriginError("outcome_unknown", 504, "Cancellation outcome must be reconciled");
        const cached = this.ledger.get(req.execution_id);
        if (cached)
            return cached;
        if (req.kind === "deliver_chat") {
            this.executionFingerprints.set(req.execution_id, fingerprint);
            let rep;
            try {
                if (!this.onChatDelivered)
                    throw new Error("chat_handler_missing");
                this.onChatDelivered(String(req.args.audience ?? "player_only"), String(req.args.text ?? ""));
                rep = { execution_id: req.execution_id, state: "succeeded" };
            }
            catch {
                rep = { execution_id: req.execution_id, state: "failed", failure_reason: "chat_handler_error" };
            }
            this.storeLedgerReply(rep);
            return rep;
        }
        const reg = req.method_id ? this.capabilities.get(req.method_id) : undefined;
        if (!reg)
            throw new G2AOriginError("invalid_arguments", 400, "Unknown method_id");
        if (!req.actor || !reg.def.permitted_actors.includes(req.actor)) {
            throw new G2AOriginError("permission_denied", 403, "Actor not permitted");
        }
        if (!this.actors.has(req.actor))
            throw new G2AOriginError("not_found", 404, "Actor subject not present");
        const schemaErr = validateArgsAgainstSchema(req.args ?? {}, reg.def.params_schema);
        if (schemaErr)
            throw new G2AOriginError("invalid_arguments", 400, schemaErr);
        this.executionFingerprints.set(req.execution_id, fingerprint);
        const token = this.createStepToken(req.execution_id);
        let out;
        try {
            out = reg.handler(req.actor, this.actors.get(req.actor), req.args, req.execution_id, token);
            if (!out || typeof out !== "object" ||
                !["succeeded", "failed", "executing"].includes(out.kind) ||
                (out.kind === "failed" && typeof out.reason !== "string") ||
                (out.kind === "executing" && out.cancel_fn !== undefined && typeof out.cancel_fn !== "function")) {
                out = { kind: "failed", reason: "invalid_handler_result" };
            }
            else if (out.kind === "succeeded") {
                if (out.effect_summary !== undefined && (!out.effect_summary || typeof out.effect_summary !== "object" || Array.isArray(out.effect_summary)))
                    out = { kind: "failed", reason: "invalid_handler_result" };
                else
                    out = { kind: "succeeded", effect_summary: out.effect_summary === undefined ? undefined : cloneWire(out.effect_summary) };
            }
        }
        catch {
            out = { kind: "failed", reason: "handler_error" };
        }
        if (out.kind === "executing") {
            this.inFlight.set(req.execution_id, out.cancel_fn ?? (() => { }));
            const rep = { execution_id: req.execution_id, state: "executing" };
            this.storeLedgerReply(rep);
            return rep;
        }
        const rep = out.kind === "succeeded"
            ? { execution_id: req.execution_id, state: "succeeded", effect_summary: out.effect_summary }
            : { execution_id: req.execution_id, state: "failed", failure_reason: out.reason };
        this.storeLedgerReply(rep);
        try {
            await this.flushDirtySync(false);
        }
        catch {
            throw new G2AOriginError("outcome_unknown", 504, "Effect completed but sync failed; reconcile execution_id");
        }
        return rep;
    }
    storeLedgerReply(rep) {
        this.ledger.delete(rep.execution_id);
        this.ledger.set(rep.execution_id, rep);
        if (this.ledger.size > MAX_EXECUTION_LEDGER_ENTRIES) {
            for (const oldId of this.ledger.keys()) {
                if (this.ledger.size <= MAX_EXECUTION_LEDGER_ENTRIES)
                    break;
                if (!this.inFlight.has(oldId)) {
                    this.ledger.delete(oldId);
                    this.executionFingerprints.delete(oldId);
                    this.cancelFailures.delete(oldId);
                }
            }
        }
    }
    isStepInFlight(executionId) {
        return this.inFlight.has(executionId);
    }
    createStepToken(executionId) {
        const sdk = this;
        return {
            executionId,
            get isInFlight() {
                return sdk.isStepInFlight(executionId);
            },
            completeSucceeded(summary) {
                return sdk.completeStep(executionId, true, summary);
            },
            completeFailed(reason) {
                return sdk.completeStep(executionId, false, undefined, reason);
            },
        };
    }
    async completeStep(executionId, succeeded, summary, reason) {
        await this.completeStepsBatch([{ executionId, succeeded, summary, reason }]);
    }
    async completeStepsBatch(settlements) {
        let count = 0;
        for (const s of settlements) {
            if (!this.inFlight.delete(s.executionId))
                continue;
            const rep = {
                execution_id: s.executionId,
                state: s.succeeded ? "succeeded" : "failed",
                effect_summary: s.summary,
                failure_reason: s.reason,
            };
            this.storeLedgerReply(rep);
            this.pendingSettled.push(rep);
            count++;
        }
        if (count > 0)
            await this.flushDirtySync(false);
        return count;
    }
    async cancelInFlightStep(executionId) {
        if (this.cancelFailures.has(executionId))
            throw new G2AOriginError("outcome_unknown", 504, "Cancellation outcome must be reconciled");
        const cancelFn = this.inFlight.get(executionId);
        if (cancelFn) {
            this.inFlight.delete(executionId);
            try {
                cancelFn();
            }
            catch {
                this.cancelFailures.add(executionId);
                throw new G2AOriginError("outcome_unknown", 504, "Cancellation callback failed; reconcile execution_id");
            }
            const rep = { execution_id: executionId, state: "cancelled", failure_reason: "cancelled_by_hub" };
            this.storeLedgerReply(rep);
            this.pendingSettled.push(rep);
            try {
                await this.flushDirtySync(false);
            }
            catch {
                throw new G2AOriginError("outcome_unknown", 504, "Cancellation completed but sync failed; reconcile execution_id");
            }
            return rep;
        }
        const cached = this.ledger.get(executionId);
        if (cached)
            return cached;
        const tombstone = { execution_id: executionId, state: "cancelled" };
        this.storeLedgerReply(tombstone);
        return tombstone;
    }
    async reportPlayerCommand(text) {
        await this.flushDirtySync(true);
        await this.postToHub("origin.player_event", {
            slot_id: this.slotId,
            kind: "player_command",
            text,
        });
    }
    async reportPresenceChanged(online, remainingOnlineHumans = 0) {
        this.syncEnabled = online || remainingOnlineHumans > 0;
        await this.postToHub("origin.player_event", {
            slot_id: this.slotId,
            kind: "presence_changed",
            online,
            remaining_online_humans: remainingOnlineHumans,
        });
    }
    async reportEmergencyStop() {
        for (const execId of [...this.inFlight.keys()]) {
            await this.cancelInFlightStep(execId);
        }
        await this.postToHub("origin.player_event", {
            slot_id: this.slotId,
            kind: "emergency_stop",
        });
    }
    async advanceEpoch() {
        return this.sync.serialize(async () => {
            this.sync.resetEpoch();
            let cancellationFailed = false;
            for (const [execId, cancel] of this.inFlight) {
                this.inFlight.delete(execId);
                try {
                    cancel();
                }
                catch {
                    this.cancelFailures.add(execId);
                    cancellationFailed = true;
                    continue;
                }
                const rep = { execution_id: execId, state: "cancelled" };
                this.storeLedgerReply(rep);
                this.pendingSettled.push(rep);
            }
            await this.sync.flushFullInternal();
            if (cancellationFailed)
                throw new G2AOriginError("outcome_unknown", 504, "Epoch advanced but a cancellation outcome is unknown");
        });
    }
    async reportQueueApproval(sessionId, queueId, queueDigest, fingerprint, approved) {
        await this.postToHub("origin.player_event", {
            slot_id: this.slotId,
            kind: "queue_approval",
            session_id: sessionId,
            queue_id: queueId,
            queue_digest: queueDigest,
            fingerprint,
            approved,
        });
    }
    async reportNpcHostHandoff(newPlayerId) {
        if (this.roleKind !== "independent_npc" || this.billingMode !== "player_metered") {
            throw new Error("host_handoff requires player_metered independent_npc slot");
        }
        const cleaned = newPlayerId.trim();
        if (!cleaned)
            throw new Error("new_player_id is required");
        for (const execId of [...this.inFlight.keys()]) {
            await this.cancelInFlightStep(execId);
        }
        this.syncEnabled = true;
        await this.postToHub("origin.player_event", {
            slot_id: this.slotId,
            kind: "host_handoff",
            new_player_id: cleaned,
        });
    }
    collectView() {
        const brief = {};
        const grants = new Map();
        for (const [name, mod] of this.modules.entries()) {
            brief[name] = mod.snapshotFn();
            for (const g of mod.grantsFn()) {
                const key = `${g.method_id}|${g.actor}`;
                const prev = grants.get(key);
                const mergedTargets = prioritizeTargets(prev ? [...prev.targets, ...g.targets] : g.targets);
                const overall = prev?.readiness === "ready" || g.readiness === "ready" || mergedTargets.some((t) => t.readiness === "ready")
                    ? "ready"
                    : "staged";
                grants.set(key, {
                    method_id: g.method_id,
                    actor: g.actor,
                    readiness: overall,
                    targets: mergedTargets,
                });
            }
        }
        return { brief, grants };
    }
    async postToHub(operation, payload) {
        return postOriginEnvelope(this.hubOriginBaseUrl, this.originToken, operation, payload);
    }
}
export { canonicalizeJcs, jcsSha256, parseStrictJson };
