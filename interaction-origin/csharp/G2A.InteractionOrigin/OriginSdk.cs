using System.Text.Json;
using System.Text;

namespace G2A.InteractionOrigin;

public delegate EffectInvocationResult DomainEffectHandler(
    string actor,
    object subjectInstance,
    Dictionary<string, object?> args,
    string executionId
);

/// <summary>
/// Tier 1 Interaction Origin SDK for C# / Unity / .NET Game Hosts (G2A V0.0.1).
/// </summary>
public sealed partial class OriginSdk
{
    public const string WireVersion = "0.0.1";
    public const int MaxCandidateTargetsPerMethod = 24;
    public const int MaxExecutionLedgerEntries = 512;

    private readonly string _slotId;
    private readonly string _roleKind;
    private readonly string _billingMode;
    private readonly string _roomId;
    private readonly string _factionId;
    private readonly IHubTransportClientPort _transport;
    private readonly IEngineDispatcherPort _dispatcher;
    private readonly Action<string, string, bool>? _chatUiHandler;

    private readonly Dictionary<string, (CapabilityEntry Def, DomainEffectHandler Handler)> _capabilities = new();
    private readonly Dictionary<string, object> _actors = new();
    private readonly Dictionary<string, (Func<Dictionary<string, object?>> SnapshotFn, Func<List<ActiveMethodGrant>> GrantsFn)> _modules = new();
    private readonly Dictionary<string, Action> _inFlightSteps = new();
    private readonly Dictionary<string, OriginExecuteReply> _executionLedger = new();
    private readonly Dictionary<string, string> _executionFingerprints = new();
    private readonly HashSet<string> _unknownOutcomes = new();
    private readonly Queue<string> _ledgerOrder = new();
    private readonly List<OriginExecuteReply> _pendingSettled = new();

    private Dictionary<(string MethodId, string Actor), string> _lastSentMethodJson = new();
    private readonly Dictionary<string, Dictionary<string, object?>> _extensionsData = new();
    private Dictionary<string, object?>? _visualRef;
    private Dictionary<string, object?>? _audioRef;
    private List<string>? _allowedTimelineTags;
    private Dictionary<string, object?>? _lastCapPayload;
    private string _lastSentBriefDigest = "";
    private bool _syncEnabled = true;

    public long CurrentEpoch { get; private set; } = 1;
    public long CurrentRev { get; private set; } = 0;
    public long FramesSynced { get; private set; }
    public long ZeroChangeSkips { get; private set; }

    public OriginSdk(
        string slotId,
        IHubTransportClientPort transport,
        string roleKind = "companion",
        string billingMode = "player_metered",
        IEngineDispatcherPort? dispatcher = null,
        Action<string, string, bool>? chatUiHandler = null,
        string roomId = "",
        string factionId = "")
    {
        _slotId = slotId;
        _roleKind = roleKind;
        _billingMode = billingMode;
        _roomId = roomId;
        _factionId = factionId;
        _transport = transport;
        _dispatcher = dispatcher ?? new LockingDispatcher();
        _chatUiHandler = chatUiHandler;
    }

    public void RegisterCapability(CapabilityEntry def, DomainEffectHandler effectHandler)
    {
        var actors = _roleKind == "independent_npc"
            ? def.PermittedActors.Where(a => a != "player").ToList()
            : def.PermittedActors.ToList();
        var sanitized = def with { PermittedActors = actors, RiskFlags = def.RiskFlags ?? new List<string>() };
        _capabilities[sanitized.MethodId] = (sanitized, effectHandler);
    }

    public void BindActorSubject(string actor, object instance) => _actors[actor] = instance;

    public void BindStateModule(
        string moduleName,
        Func<Dictionary<string, object?>> snapshotFn,
        Func<List<ActiveMethodGrant>> activeMethodsFn)
    {
        _modules[moduleName] = (snapshotFn, activeMethodsFn);
    }

    public void NotifyModuleChanged(string moduleName, bool significantEvent = false)
    {
        if (_modules.ContainsKey(moduleName))
            FlushDirtySync(significantEvent);
    }

    public void AttachExtensionData(string extensionName, Dictionary<string, object?> data, bool flush = false)
    {
        _dispatcher.RunOnGameThread(() =>
        {
            _extensionsData[extensionName] = new Dictionary<string, object?>(data);
            return true;
        });
        if (flush) FlushDirtySync(false);
    }

    public void AttachVisualFrame(Dictionary<string, object?> visualRef, bool flush = false)
    {
        _dispatcher.RunOnGameThread(() =>
        {
            _visualRef = new Dictionary<string, object?>(visualRef);
            return true;
        });
        if (flush) FlushDirtySync(false);
    }

    public void AttachAudioSegment(Dictionary<string, object?> audioRef, bool flush = false)
    {
        _dispatcher.RunOnGameThread(() =>
        {
            _audioRef = new Dictionary<string, object?>(audioRef);
            return true;
        });
        if (flush) FlushDirtySync(false);
    }

    public void SetAllowedTimelineTags(IEnumerable<string> tags, bool flush = false)
    {
        _dispatcher.RunOnGameThread(() =>
        {
            _allowedTimelineTags = tags.ToList();
            return true;
        });
        if (flush) FlushDirtySync(true);
    }

    public void PublishCapabilitiesAndBaseline(
        string originExecuteUrl = "",
        bool disabled = false,
        int maxSessions = 0,
        long sharedCooldownMs = 0,
        List<string>? allowlistedCores = null,
        string allowlistCriteriaUrl = "")
    {
        var sortedDefs = _capabilities.Values
            .OrderBy(c => c.Def.MethodId, StringComparer.Ordinal)
            .Select(c => c.Def)
            .ToList();
        string capDigest = JcsDigest.ComputeSha256("g2a.cap.v1", sortedDefs);
        var capPayload = new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["role_kind"] = _roleKind,
            ["billing_mode"] = _billingMode,
            ["origin_execute_url"] = originExecuteUrl,
            ["capability_table_digest"] = capDigest,
            ["capabilities"] = sortedDefs
        };
        if (disabled) capPayload["disabled"] = true;
        if (maxSessions > 0) capPayload["max_sessions"] = maxSessions;
        if (sharedCooldownMs > 0) capPayload["shared_cooldown_ms"] = sharedCooldownMs;
        if (allowlistedCores is { Count: > 0 }) capPayload["allowlisted_cores"] = allowlistedCores;
        if (!string.IsNullOrEmpty(allowlistCriteriaUrl)) capPayload["allowlist_criteria_url"] = allowlistCriteriaUrl;
        if (!string.IsNullOrEmpty(_roomId)) capPayload["room_id"] = _roomId;
        if (!string.IsNullOrEmpty(_factionId)) capPayload["faction_id"] = _factionId;
        _lastCapPayload = new Dictionary<string, object?>(capPayload);
        _transport.PostToHub("origin.capabilities", capPayload);
        FlushFullSync();
    }

    public OriginExecuteReply HandleOriginExecute(OriginExecuteRequest req)
    {
        if (req.SlotId != _slotId)
            throw new G2AOriginException("permission_denied", 403, "Slot mismatch");
        if (req.Epoch != CurrentEpoch)
            throw new G2AOriginException("stale_context", 409, "Epoch mismatch");
        if (string.IsNullOrEmpty(req.ExecutionId) || req.Args is null ||
            req.Kind is not ("invoke" or "cancel" or "deliver_chat"))
            throw new G2AOriginException("invalid_request", 400, "Invalid execute request");
        if (req.Kind == "cancel")
        {
            return CancelInFlightStep(req.ExecutionId);
        }

        string fingerprint;
        try { fingerprint = JcsDigest.ComputeSha256("g2a.execute.local.v1", req); }
        catch (Exception ex) when (ex is JsonException or InvalidOperationException or ArgumentException or NotSupportedException)
        {
            throw new G2AOriginException("invalid_arguments", 400, "Execute arguments must be strict JSON");
        }
        if (req.Kind == "deliver_chat")
        {
            return _dispatcher.RunOnGameThread(() =>
            {
                if (req.Epoch != CurrentEpoch) throw new G2AOriginException("stale_context", 409, "Epoch mismatch");
                if (ExistingReply(req.ExecutionId, fingerprint) is { } existing) return existing;
                if (_chatUiHandler is null) throw new G2AOriginException("unavailable", 503, "No chat handler registered");
                if (!req.Args.TryGetValue("audience", out var a) || a is not string aud ||
                    !req.Args.TryGetValue("text", out var t) || t is not string txt ||
                    !req.Args.TryGetValue("ai_provenance", out var provenance) || provenance is not true)
                    throw new G2AOriginException("invalid_arguments", 400, "Chat requires audience, text and ai_provenance=true");
                AdmitExecution(req.ExecutionId, fingerprint);
                try
                {
                    _chatUiHandler.Invoke(aud, txt, true);
                }
                catch (Exception ex) { throw MarkOutcomeUnknown(req.ExecutionId, ex); }
                var chatReply = new OriginExecuteReply(req.ExecutionId, "succeeded");
                StoreLedgerReply(chatReply);
                return chatReply;
            });
        }

        bool shouldSync = false;
        var reply = _dispatcher.RunOnGameThread(() =>
        {
            if (ExistingReply(req.ExecutionId, fingerprint) is { } existing) return existing;
            if (req.Epoch != CurrentEpoch)
                throw new G2AOriginException("stale_context", 409, "Epoch mismatch");
            if (req.MethodId is null || !_capabilities.TryGetValue(req.MethodId, out var reg))
                throw new G2AOriginException("invalid_arguments", 400, "Unknown method_id");
            if (req.Actor is null || !reg.Def.PermittedActors.Contains(req.Actor))
                throw new G2AOriginException("permission_denied", 403, "Actor not permitted");
            if (!_actors.TryGetValue(req.Actor, out var subject))
                throw new G2AOriginException("not_found", 404, "Actor subject not present");

            if (reg.Def.ParamsSchema is not null)
                ValidateArgsAgainstSchema(req.Args, reg.Def.ParamsSchema, "", 0);

            EffectInvocationResult outcome;
            AdmitExecution(req.ExecutionId, fingerprint);
            try
            {
                outcome = reg.Handler(req.Actor, subject, req.Args, req.ExecutionId);
                if (outcome is not (EffectInvocationResult.ImmediateSucceeded or EffectInvocationResult.ImmediateFailed or EffectInvocationResult.StartedExecuting))
                    throw new InvalidOperationException("Invalid effect result");
                if (outcome is EffectInvocationResult.ImmediateSucceeded result) JcsDigest.CanonicalizeUtf8(result.EffectSummary);
                if (outcome is EffectInvocationResult.ImmediateFailed failure) JcsDigest.CanonicalizeUtf8(failure.Reason);
            }
            catch (Exception ex) { throw MarkOutcomeUnknown(req.ExecutionId, ex); }
            switch (outcome)
            {
                case EffectInvocationResult.ImmediateSucceeded ok:
                    var okRep = new OriginExecuteReply(req.ExecutionId, "succeeded", ok.EffectSummary);
                    StoreLedgerReply(okRep);
                    shouldSync = true;
                    return okRep;
                case EffectInvocationResult.ImmediateFailed fail:
                    var failRep = new OriginExecuteReply(req.ExecutionId, "failed", null, fail.Reason);
                    StoreLedgerReply(failRep);
                    shouldSync = true;
                    return failRep;
                case EffectInvocationResult.StartedExecuting exec:
                    _inFlightSteps[req.ExecutionId] = exec.CancelFn ?? (() => { });
                    var execRep = new OriginExecuteReply(req.ExecutionId, "executing");
                    StoreLedgerReply(execRep);
                    return execRep;
                default:
                    throw new InvalidOperationException("Unreachable validated effect result");
            }
        });

        if (shouldSync)
        {
            try { FlushDirtySync(false); }
            catch (Exception ex) { throw new G2AOriginException("outcome_unknown", 504, $"Effect completed but state sync failed: {ex.Message}"); }
        }
        return reply;
    }

    private void StoreLedgerReply(OriginExecuteReply rep)
    {
        if (!_executionLedger.ContainsKey(rep.ExecutionId))
            _ledgerOrder.Enqueue(rep.ExecutionId);
        _executionLedger[rep.ExecutionId] = rep;
        int guard = _ledgerOrder.Count;
        while (_executionLedger.Count > MaxExecutionLedgerEntries && guard-- > 0)
        {
            string oldest = _ledgerOrder.Dequeue();
            if (_inFlightSteps.ContainsKey(oldest) || _unknownOutcomes.Contains(oldest))
                _ledgerOrder.Enqueue(oldest);
            else
            {
                _executionLedger.Remove(oldest);
                _executionFingerprints.Remove(oldest);
            }
        }
    }

    private OriginExecuteReply? ExistingReply(string executionId, string fingerprint)
    {
        if (!_executionLedger.TryGetValue(executionId, out var reply)) return null;
        if (_executionFingerprints[executionId] != fingerprint)
            throw new G2AOriginException("conflict", 409, "execution_id reused with different content");
        if (_unknownOutcomes.Contains(executionId))
            throw new G2AOriginException("outcome_unknown", 504, "Effect outcome must be reconciled");
        return reply;
    }

    private void AdmitExecution(string executionId, string fingerprint)
    {
        if (_inFlightSteps.Keys.Union(_unknownOutcomes).Count() >= MaxExecutionLedgerEntries)
            throw new G2AOriginException("resource_limit", 429, "Execution ledger is full");
        _executionFingerprints[executionId] = fingerprint;
        StoreLedgerReply(new OriginExecuteReply(executionId, "executing"));
    }

    private G2AOriginException MarkOutcomeUnknown(string executionId, Exception error)
    {
        _unknownOutcomes.Add(executionId);
        return new G2AOriginException("outcome_unknown", 504, $"Effect outcome must be reconciled: {error.GetType().Name}");
    }

    public void CompleteStep(string executionId, bool succeeded, Dictionary<string, object?>? summary = null, string? reason = null)
    {
        CompleteStepsBatch(new[] { (executionId, succeeded, summary, reason) });
    }

    public bool IsStepInFlight(string executionId) =>
        _dispatcher.RunOnGameThread(() => _inFlightSteps.ContainsKey(executionId));

    public StepExecutionToken CreateStepToken(string executionId) => new(this, executionId);

    public int CompleteStepsBatch(
        IEnumerable<(string ExecutionId, bool Succeeded, Dictionary<string, object?>? Summary, string? Reason)> settlements)
    {
        int count = _dispatcher.RunOnGameThread(() =>
        {
            int n = 0;
            foreach (var (executionId, succeeded, summary, reason) in settlements)
            {
                if (!_inFlightSteps.ContainsKey(executionId) && !_unknownOutcomes.Contains(executionId)) continue;
                JcsDigest.CanonicalizeUtf8(summary);
                JcsDigest.CanonicalizeUtf8(reason);
                _inFlightSteps.Remove(executionId);
                _unknownOutcomes.Remove(executionId);
                var rep = new OriginExecuteReply(executionId, succeeded ? "succeeded" : "failed",
                    succeeded ? summary : null, succeeded ? null : reason);
                StoreLedgerReply(rep);
                _pendingSettled.Add(rep);
                n++;
            }
            return n;
        });
        if (count > 0) FlushDirtySync(false);
        return count;
    }

    public OriginExecuteReply CancelInFlightStep(string executionId)
        => CancelInFlightStepInternal(executionId, true);

    private OriginExecuteReply CancelInFlightStepInternal(string executionId, bool flush)
    {
        bool queued = false;
        var rep = _dispatcher.RunOnGameThread(() =>
        {
            if (_unknownOutcomes.Contains(executionId))
                throw new G2AOriginException("outcome_unknown", 504, "Cancellation outcome must be reconciled");
            if (_inFlightSteps.TryGetValue(executionId, out var cancelFn))
            {
                try { cancelFn(); }
                catch (Exception ex) { throw MarkOutcomeUnknown(executionId, ex); }
                _inFlightSteps.Remove(executionId);
                var cancelled = new OriginExecuteReply(executionId, "cancelled", null, "cancelled_by_hub");
                StoreLedgerReply(cancelled);
                _pendingSettled.Add(cancelled);
                queued = true;
                return cancelled;
            }
            return _executionLedger.TryGetValue(executionId, out var prev)
                ? prev
                : throw new G2AOriginException("not_found", 404, "Unknown execution");
        });
        if (queued && flush)
        {
            try { FlushDirtySync(false); }
            catch (Exception ex) { throw new G2AOriginException("outcome_unknown", 504, $"Cancellation completed but state sync failed: {ex.GetType().Name}"); }
        }
        return rep;
    }

    public void ReportPlayerPresence(bool online, int remainingOnlineHumans = 0)
    {
        _syncEnabled = online || remainingOnlineHumans > 0;
        _transport.PostToHub("origin.player_event", new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["kind"] = "presence_changed",
            ["online"] = online,
            ["remaining_online_humans"] = remainingOnlineHumans
        });
    }

    public void ReportPlayerCommand(string commandText)
    {
        FlushDirtySync(true);
        _transport.PostToHub("origin.player_event", new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["kind"] = "player_command",
            ["text"] = commandText
        });
    }

    public void ReportEmergencyStop()
    {
        var activeIds = _dispatcher.RunOnGameThread(() => _inFlightSteps.Keys.ToList());
        List<Exception> errors = new();
        foreach (var execId in activeIds)
        {
            try { CancelInFlightStepInternal(execId, false); }
            catch (Exception ex) { errors.Add(ex); }
        }
        try { FlushDirtySync(); } catch (Exception ex) { errors.Add(ex); }
        _transport.PostToHub("origin.player_event", new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["kind"] = "emergency_stop"
        });
        if (errors.Count > 0)
            throw new G2AOriginException("outcome_unknown", 504, "Emergency stop attempted all active steps; some results require reconciliation");
    }

    public void AdvanceEpoch()
    {
        using var lease = EnterSync();
        var activeIds = _dispatcher.RunOnGameThread(() =>
        {
            CurrentEpoch++;
            CurrentRev = 0;
            _lastSentMethodJson.Clear();
            _lastSentBriefDigest = "";
            return _inFlightSteps.Keys.ToList();
        });
        foreach (var execId in activeIds)
            CancelInFlightStepInternal(execId, false);
        FlushFullSyncInternal();
    }

    public void ReportQueueApproval(string sessionId, string queueId, string queueDigest, string fingerprint, bool approved)
    {
        _transport.PostToHub("origin.player_event", new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["kind"] = "queue_approval",
            ["session_id"] = sessionId,
            ["queue_id"] = queueId,
            ["queue_digest"] = queueDigest,
            ["fingerprint"] = fingerprint,
            ["approved"] = approved
        });
    }

    public void ReportNpcHostHandoff(string newPlayerId)
    {
        string cleaned = newPlayerId.Trim();
        if (string.IsNullOrEmpty(cleaned))
            throw new G2AOriginException("invalid_arguments", 400, "new_player_id is required");
        if (_roleKind != "independent_npc" || _billingMode != "player_metered")
            throw new G2AOriginException("permission_denied", 403, "host_handoff requires player_metered independent_npc slot");

        var activeIds = _dispatcher.RunOnGameThread(() => _inFlightSteps.Keys.ToList());
        foreach (var execId in activeIds)
            CancelInFlightStep(execId);
        _syncEnabled = true;
        _transport.PostToHub("origin.player_event", new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["kind"] = "host_handoff",
            ["new_player_id"] = cleaned
        });
    }

    private (Dictionary<string, object?> Brief, Dictionary<(string MethodId, string Actor), ActiveMethodGrant> Grants) CollectCurrentView()
    {
        var brief = new Dictionary<string, object?>();
        var grants = new Dictionary<(string MethodId, string Actor), ActiveMethodGrant>();

        foreach (var (modName, mod) in _modules)
        {
            brief[modName] = mod.SnapshotFn();
            foreach (var g in mod.GrantsFn())
                MergeGrant(grants, g);
        }
        return (brief, grants);
    }

    private static double ParseAnchorMeters(string? anchor)
    {
        if (string.IsNullOrWhiteSpace(anchor)) return 1e9;
        string s = anchor.Trim();
        if (!s.EndsWith('m')) return 1e9;
        string core = s[..^1];
        int sp = core.LastIndexOf(' ');
        if (sp >= 0) core = core[(sp + 1)..];
        return double.TryParse(core, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out double d) ? d : 1e9;
    }

    private static List<TargetCandidate> PrioritizeTargets(IEnumerable<TargetCandidate> items) =>
        items
            .GroupBy(t => t.TargetId)
            .Select(grp => grp.FirstOrDefault(x => x.Readiness == "ready") ?? grp.First())
            .OrderBy(t => string.IsNullOrEmpty(t.AlertTag) ? 1 : 0)
            .ThenBy(t => t.PlayerAnchor != null && t.PlayerAnchor.Contains("pointed", StringComparison.OrdinalIgnoreCase) ? 0 : 1)
            .ThenBy(t => t.Readiness == "ready" ? 0 : 1)
            .ThenBy(t => ParseAnchorMeters(t.ActorAnchor))
            .ThenBy(t => t.TargetId, StringComparer.Ordinal)
            .Take(MaxCandidateTargetsPerMethod)
            .ToList();

    private static void MergeGrant(Dictionary<(string MethodId, string Actor), ActiveMethodGrant> grants, ActiveMethodGrant incoming)
    {
        var key = (incoming.MethodId, incoming.Actor);
        if (grants.TryGetValue(key, out var existing))
        {
            var mergedTargets = PrioritizeTargets(existing.Targets.Concat(incoming.Targets));
            string overall = (existing.Readiness == "ready" || incoming.Readiness == "ready" || mergedTargets.Any(t => t.Readiness == "ready"))
                ? "ready" : "staged";
            grants[key] = new ActiveMethodGrant(incoming.MethodId, incoming.Actor, overall, mergedTargets);
        }
        else
        {
            grants[key] = incoming with { Targets = PrioritizeTargets(incoming.Targets) };
        }
    }


}

public sealed class StepExecutionToken
{
    private readonly OriginSdk _sdk;
    public string ExecutionId { get; }

    internal StepExecutionToken(OriginSdk sdk, string executionId)
    {
        _sdk = sdk;
        ExecutionId = executionId;
    }

    public bool IsInFlight => _sdk.IsStepInFlight(ExecutionId);

    public void CompleteSucceeded(Dictionary<string, object?>? summary = null) =>
        _sdk.CompleteStep(ExecutionId, true, summary, null);

    public void CompleteFailed(string reason) =>
        _sdk.CompleteStep(ExecutionId, false, null, reason);
}
