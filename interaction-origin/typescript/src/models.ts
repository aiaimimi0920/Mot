import type { OriginSDK } from "./index.js";

export const G2A_WIRE_VERSION = "0.0.1";
export const MAX_CANDIDATE_TARGETS_PER_METHOD = 24;
export const MAX_EXECUTION_LEDGER_ENTRIES = 512;
export type PolicyMode = "allow" | "confirm" | "prohibit";
export type Readiness = "ready" | "staged";

export interface Pose3D { x: number; y: number; z: number; yaw_deg?: number }

export function formatPlayerDeicticAnchor(player: Pose3D, target: Pose3D, isPointed = false): string {
  const dx = target.x - player.x, dy = target.y - player.y, dz = target.z - player.z;
  const distStr = `${Math.sqrt(dx * dx + dy * dy + dz * dz).toFixed(1)}m`;
  if (isPointed) return `pointed_ray ${distStr}`;
  if (dx * dx + dz * dz < 1e-6) return `here ${distStr}`;
  let rel = (Math.atan2(dx, dz) * (180 / Math.PI) - (player.yaw_deg ?? 0)) % 360;
  if (rel > 180) rel -= 360;
  else if (rel <= -180) rel += 360;
  let sector = "behind";
  if (rel >= -22.5 && rel <= 22.5) sector = "ahead";
  else if (rel > 22.5 && rel <= 67.5) sector = "front-right";
  else if (rel > 67.5 && rel <= 112.5) sector = "right";
  else if (rel > 112.5 && rel <= 157.5) sector = "back-right";
  else if (rel >= -67.5 && rel < -22.5) sector = "front-left";
  else if (rel >= -112.5 && rel < -67.5) sector = "left";
  else if (rel >= -157.5 && rel < -112.5) sector = "back-left";
  return `${sector} ${distStr}`;
}

export interface CapabilityEntry {
  method_id: string;
  name: string;
  description: string;
  permitted_actors: string[];
  params_schema: Record<string, unknown>;
  sustained?: boolean;
  risk_flags?: string[];
  default_policy?: PolicyMode;
}
export interface TargetCandidate {
  target_id: string;
  label: string;
  readiness: Readiness;
  prerequisite_hint?: string;
  actor_anchor?: string;
  player_anchor?: string;
  alert_tag?: string;
}
export interface ActiveMethodGrant {
  method_id: string;
  actor: string;
  readiness: Readiness;
  targets: TargetCandidate[];
}
export interface OriginExecuteRequest {
  slot_id: string;
  epoch: number;
  kind: "invoke" | "cancel" | "deliver_chat";
  execution_id: string;
  method_id?: string;
  actor?: string;
  args: Record<string, unknown>;
}
export interface OriginExecuteReply {
  execution_id: string;
  state: "executing" | "succeeded" | "failed" | "cancelled";
  effect_summary?: Record<string, unknown>;
  failure_reason?: string;
}
export type EffectInvocationResult =
  | { kind: "succeeded"; effect_summary?: Record<string, unknown> }
  | { kind: "failed"; reason: string }
  | { kind: "executing"; cancel_fn?: () => void };
export function immediateSucceeded(effect_summary?: Record<string, unknown>): EffectInvocationResult {
  return { kind: "succeeded", effect_summary };
}
export function immediateFailed(reason: string): EffectInvocationResult { return { kind: "failed", reason }; }
export function startedExecuting(cancel_fn?: () => void): EffectInvocationResult { return { kind: "executing", cancel_fn }; }
export interface StepExecutionToken {
  readonly executionId: string;
  readonly isInFlight: boolean;
  completeSucceeded(summary?: Record<string, unknown>): Promise<void>;
  completeFailed(reason: string): Promise<void>;
}
export type DomainEffectHandler = (
  actor: string, subject: unknown, args: Record<string, unknown>, executionId: string, token: StepExecutionToken
) => EffectInvocationResult;
export interface SlotPublishOptions {
  disabled?: boolean;
  max_sessions?: number;
  shared_cooldown_ms?: number;
  allowlisted_cores?: string[];
  allowlist_criteria_url?: string;
}
export interface QuickOriginConfig {
  slotId: string;
  hubOriginUrl?: string;
  fallbackUrl?: string;
  roleKind?: "companion" | "independent_npc";
  billingMode?: "player_metered" | "developer_sponsored";
  originToken?: string;
  roomId?: string;
  factionId?: string;
  actors?: string[];
  onChatDelivered?: (audience: string, text: string) => void;
  setup?: (sdk: OriginSDK) => void | Promise<void>;
  publishOptions?: SlotPublishOptions;
}
