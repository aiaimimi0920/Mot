using System.Text.Json;

namespace G2A.InteractionOrigin;

public sealed partial class OriginSdk
{
    public bool FlushDirtySync(bool significantEvent = false)
    {
        using var lease = EnterSync();
        return FlushDirtySyncInternal(significantEvent);
    }

    private bool FlushDirtySyncInternal(bool significantEvent)
    {
        if (!_dispatcher.RunOnGameThread(() => _syncEnabled || _pendingSettled.Count > 0)) return false;
        if (CurrentRev == 0) { FlushFullSyncInternal(); return true; }

        var (brief, grants, settled, extSnapshot, visSnapshot, audSnapshot, tagsSnapshot) = _dispatcher.RunOnGameThread(() =>
        {
            var (b, g) = CollectCurrentView();
            var s = _pendingSettled.ToList();
            var ext = _extensionsData.ToDictionary(
                kv => kv.Key,
                kv => new Dictionary<string, object?>(kv.Value));
            var vis = _visualRef != null ? new Dictionary<string, object?>(_visualRef) : null;
            var aud = _audioRef != null ? new Dictionary<string, object?>(_audioRef) : null;
            var tags = _allowedTimelineTags?.ToList();
            return (b, g, s, ext, vis, aud, tags);
        });

        object digestTarget = (extSnapshot.Count > 0 || visSnapshot != null || audSnapshot != null || tagsSnapshot != null)
            ? new Dictionary<string, object?>
            {
                ["brief"] = brief,
                ["ext"] = extSnapshot.Count > 0 ? extSnapshot : null,
                ["visual"] = visSnapshot,
                ["audio"] = audSnapshot,
                ["timelines"] = tagsSnapshot
            }
            : brief;
        string briefDigest = JcsDigest.ComputeSha256("g2a.brief.v1", digestTarget);
        var currentSerialized = grants.ToDictionary(kv => kv.Key, kv => JsonSerializer.Serialize(kv.Value));

        var upserted = new List<ActiveMethodGrant>();
        var removed = new List<MethodActorKey>();

        foreach (var (key, json) in currentSerialized)
        {
            if (!_lastSentMethodJson.TryGetValue(key, out string? prevJson) || prevJson != json)
                upserted.Add(grants[key]);
        }
        foreach (var key in _lastSentMethodJson.Keys)
        {
            if (!currentSerialized.ContainsKey(key))
                removed.Add(new MethodActorKey(key.MethodId, key.Actor));
        }

        if (briefDigest == _lastSentBriefDigest && upserted.Count == 0 && removed.Count == 0 && settled.Count == 0)
        {
            ZeroChangeSkips++;
            return false;
        }

        long prevRev = CurrentRev;

        var frame = new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["epoch"] = CurrentEpoch,
            ["rev"] = prevRev + 1,
            ["base_rev"] = prevRev,
            ["mode"] = "delta",
            ["significant_event"] = significantEvent,
            ["state_brief"] = brief,
            ["upserted_methods"] = upserted,
            ["removed_methods"] = removed,
            ["settled_executions"] = settled
        };
        if (visSnapshot != null) frame["visual_ref"] = visSnapshot;
        if (audSnapshot != null) frame["audio_ref"] = audSnapshot;
        if (tagsSnapshot != null) frame["allowed_timeline_tags"] = tagsSnapshot;
        if (extSnapshot.Count > 0) frame["extensions_data"] = extSnapshot;
        try
        {
            _transport.PostToHub("origin.sync", frame);
        }
        catch (Exception ex)
        {
            if (ex is G2AOriginException gex && gex.Code is "stale_context" or "not_found")
            {
                if (_lastCapPayload != null)
                    _transport.PostToHub("origin.capabilities", _lastCapPayload);
                FlushFullSyncInternal();
                return true;
            }
            throw;
        }
        CurrentRev = prevRev + 1;
        _lastSentBriefDigest = briefDigest;
        _lastSentMethodJson = currentSerialized;
        _dispatcher.RunOnGameThread(() => _pendingSettled.RemoveAll(settled.Contains));
        FramesSynced++;
        return true;
    }

    public void FlushFullSync()
    {
        using var lease = EnterSync();
        FlushFullSyncInternal();
    }

    private void FlushFullSyncInternal()
    {
        var (brief, grants, settled, extSnapshot, visSnapshot, audSnapshot, tagsSnapshot) = _dispatcher.RunOnGameThread(() =>
        {
            var (b, g) = CollectCurrentView();
            var s = _pendingSettled.ToList();
            var ext = _extensionsData.ToDictionary(
                kv => kv.Key,
                kv => new Dictionary<string, object?>(kv.Value));
            var vis = _visualRef != null ? new Dictionary<string, object?>(_visualRef) : null;
            var aud = _audioRef != null ? new Dictionary<string, object?>(_audioRef) : null;
            var tags = _allowedTimelineTags?.ToList();
            return (b, g, s, ext, vis, aud, tags);
        });

        var prevRev = CurrentRev;
        object digestTarget = (extSnapshot.Count > 0 || visSnapshot != null || audSnapshot != null || tagsSnapshot != null)
            ? new Dictionary<string, object?>
            {
                ["brief"] = brief,
                ["ext"] = extSnapshot.Count > 0 ? extSnapshot : null,
                ["visual"] = visSnapshot,
                ["audio"] = audSnapshot,
                ["timelines"] = tagsSnapshot
            }
            : brief;
        string briefDigest = JcsDigest.ComputeSha256("g2a.brief.v1", digestTarget);
        var serializedMethods = grants.ToDictionary(kv => kv.Key, kv => JsonSerializer.Serialize(kv.Value));

        var frame = new Dictionary<string, object?>
        {
            ["slot_id"] = _slotId,
            ["epoch"] = CurrentEpoch,
            ["rev"] = prevRev + 1,
            ["mode"] = "full",
            ["significant_event"] = true,
            ["state_brief"] = brief,
            ["upserted_methods"] = grants.Values.ToList(),
            ["removed_methods"] = new List<MethodActorKey>(),
            ["settled_executions"] = settled
        };
        if (visSnapshot != null) frame["visual_ref"] = visSnapshot;
        if (audSnapshot != null) frame["audio_ref"] = audSnapshot;
        if (tagsSnapshot != null) frame["allowed_timeline_tags"] = tagsSnapshot;
        if (extSnapshot.Count > 0) frame["extensions_data"] = extSnapshot;
        _transport.PostToHub("origin.sync", frame);
        CurrentRev = prevRev + 1;
        _lastSentBriefDigest = briefDigest;
        _lastSentMethodJson = serializedMethods;
        _dispatcher.RunOnGameThread(() => _pendingSettled.RemoveAll(settled.Contains));
        FramesSynced++;
    }
}
