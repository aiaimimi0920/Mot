"""One acknowledged Origin snapshot at a time; failed sends leave the baseline intact."""

from copy import deepcopy

from .execution_protocol import G2AOriginError
from .jcs import jcs_sha256


def flush_sync(sdk, full: bool, significant_event: bool = False) -> bool:
    if not full and not sdk.sync_enabled and not sdk.pending_settled_executions:
        return False

    def snapshot():
        # A handler that finishes during projection collection belongs to a
        # later snapshot, even if its ledger entry is ready by the time we send.
        effects = sdk._unsynced_effects.copy()
        brief, grants = sdk.collect_current_view()
        return deepcopy((
            brief, {key: value.to_dict() for key, value in grants.items()},
            sdk.latest_visual_ref, sdk.latest_audio_ref,
            sdk.allowed_timeline_tags, sdk.extensions_data,
        )), list(sdk.pending_settled_executions), effects

    (brief, grants, visual, audio, tags, extensions), settled, effects = sdk.engine_dispatcher.run_on_game_thread(snapshot)
    digest = jcs_sha256("g2a.brief.v1", {
        "brief": brief, "visual": visual, "audio": audio,
        "timelines": tags, "extensions": extensions or None,
    })
    full = full or sdk.current_rev == 0
    upserted = [value for key, value in grants.items()
                if full or sdk.last_sent_methods.get(key) != value]
    removed = [] if full else [
        {"method_id": method, "actor": actor}
        for method, actor in sdk.last_sent_methods if (method, actor) not in grants
    ]
    if not full and digest == sdk.last_sent_brief_digest and not upserted and not removed and not settled:
        # The acknowledged baseline already represents the effect.
        if effects:
            sdk.engine_dispatcher.run_on_game_thread(lambda: sdk._unsynced_effects.difference_update(effects))
        sdk.metrics.zero_change_skips += 1
        return False
    frame = {
        "slot_id": sdk.slot_id, "epoch": sdk.current_epoch,
        "rev": sdk.current_rev + 1, "mode": "full" if full else "delta",
        "significant_event": full or significant_event, "state_brief": brief,
        "upserted_methods": upserted, "removed_methods": removed,
        "settled_executions": [value.to_dict() for value in settled],
    }
    if not full:
        frame["base_rev"] = sdk.current_rev
    for key, value in (("visual_ref", visual), ("audio_ref", audio), ("allowed_timeline_tags", tags)):
        if value is not None:
            frame[key] = value
    if extensions:
        frame["extensions_data"] = extensions
    try:
        sdk.hub_transport.post_to_hub("origin.sync", frame)
    except G2AOriginError as exc:
        if not full and exc.code in ("stale_context", "not_found"):
            if sdk._last_cap_payload is not None:
                sdk.hub_transport.post_to_hub("origin.capabilities", sdk._last_cap_payload)
            return flush_sync(sdk, True)
        raise

    def commit():
        sdk.current_rev = frame["rev"]
        sdk.last_sent_brief_digest = digest
        sdk.last_sent_methods = grants
        sdk._unsynced_effects.difference_update(effects)
        # Completion may append new items during network I/O. Remove only this batch.
        delivered = {id(value) for value in settled}
        sdk.pending_settled_executions[:] = [
            value for value in sdk.pending_settled_executions if id(value) not in delivered
        ]
        sdk.metrics.frames_synced += 1

    sdk.engine_dispatcher.run_on_game_thread(commit)
    return True
