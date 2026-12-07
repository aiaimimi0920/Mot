export const G2A_WIRE_VERSION = "0.0.1";
export const MAX_CANDIDATE_TARGETS_PER_METHOD = 24;
export const MAX_EXECUTION_LEDGER_ENTRIES = 512;
export function formatPlayerDeicticAnchor(player, target, isPointed = false) {
    const dx = target.x - player.x, dy = target.y - player.y, dz = target.z - player.z;
    const distStr = `${Math.sqrt(dx * dx + dy * dy + dz * dz).toFixed(1)}m`;
    if (isPointed)
        return `pointed_ray ${distStr}`;
    if (dx * dx + dz * dz < 1e-6)
        return `here ${distStr}`;
    let rel = (Math.atan2(dx, dz) * (180 / Math.PI) - (player.yaw_deg ?? 0)) % 360;
    if (rel > 180)
        rel -= 360;
    else if (rel <= -180)
        rel += 360;
    let sector = "behind";
    if (rel >= -22.5 && rel <= 22.5)
        sector = "ahead";
    else if (rel > 22.5 && rel <= 67.5)
        sector = "front-right";
    else if (rel > 67.5 && rel <= 112.5)
        sector = "right";
    else if (rel > 112.5 && rel <= 157.5)
        sector = "back-right";
    else if (rel >= -67.5 && rel < -22.5)
        sector = "front-left";
    else if (rel >= -112.5 && rel < -67.5)
        sector = "left";
    else if (rel >= -157.5 && rel < -112.5)
        sector = "back-left";
    return `${sector} ${distStr}`;
}
export function immediateSucceeded(effect_summary) {
    return { kind: "succeeded", effect_summary };
}
export function immediateFailed(reason) { return { kind: "failed", reason }; }
export function startedExecuting(cancel_fn) { return { kind: "executing", cancel_fn }; }
