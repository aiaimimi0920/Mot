from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional

G2A_WIRE_VERSION = "0.0.1"

VALID_ERROR_CODES = frozenset({
    "invalid_request",
    "invalid_arguments",
    "unsupported_version",
    "unsupported_capability",
    "unauthenticated",
    "permission_denied",
    "revoked",
    "not_found",
    "stale_context",
    "conflict",
    "confirmation_required",
    "resource_limit",
    "unavailable",
    "outcome_unknown",
})

_MISSING = object()


def _object(value: Any) -> Dict[str, Any]:
    if type(value) is not dict or any(type(key) is not str for key in value):
        raise G2AError("invalid_request", 400, "Expected JSON object with string keys")
    return value


def _field(data: Dict[str, Any], name: str, kind: type, default: Any = _MISSING, *, nullable: bool = False) -> Any:
    value = data.get(name, default)
    if nullable and value is None:
        return None
    if type(value) is not kind:
        raise G2AError("invalid_request", 400, f"Invalid {name}: expected {kind.__name__}")
    if kind is dict:
        return _object(value)
    return value


def _uint(data: Dict[str, Any], name: str, default: Any = _MISSING, *, nullable: bool = False) -> Optional[int]:
    value = _field(data, name, int, default, nullable=nullable)
    if value is not None and value < 0:
        raise G2AError("invalid_request", 400, f"Invalid {name}: expected nonnegative integer")
    return value


def _strings(value: Any, name: str) -> List[str]:
    if type(value) is not list or any(type(item) is not str for item in value):
        raise G2AError("invalid_request", 400, f"Invalid {name}: expected string array")
    return list(value)


class G2AError(Exception):
    def __init__(
        self,
        code: str,
        http_status: int,
        message: str,
        retry_after_ms: Optional[int] = None,
        cooldown_ms: Optional[int] = None,
        fresh_context: Optional["ProjectedContext"] = None,
    ) -> None:
        super().__init__(f"{code} ({http_status}): {message}")
        self.code = code
        self.http_status = http_status
        self.message = message
        self.retry_after_ms = retry_after_ms
        self.cooldown_ms = cooldown_ms
        self.fresh_context = fresh_context

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "G2AError":
        data = _object(data)
        fresh_raw = _field(data, "fresh_context", dict, None, nullable=True)
        return cls(
            code=_field(data, "code", str),
            http_status=_uint(data, "http_status", 400),
            message=_field(data, "message", str, ""),
            retry_after_ms=_uint(data, "retry_after_ms", None, nullable=True),
            cooldown_ms=_uint(data, "cooldown_ms", None, nullable=True),
            fresh_context=ProjectedContext.from_dict(fresh_raw) if fresh_raw is not None else None,
        )


@dataclass
class CapabilityEntry:
    method_id: str
    name: str
    description: str
    permitted_actors: List[str]
    params_schema: Dict[str, Any]
    sustained: bool = False
    risk_flags: List[str] = field(default_factory=list)
    default_policy: str = "allow"

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "CapabilityEntry":
        d = _object(d)
        return cls(
            method_id=_field(d, "method_id", str),
            name=_field(d, "name", str),
            description=_field(d, "description", str, ""),
            permitted_actors=_strings(d.get("permitted_actors", []), "permitted_actors"),
            params_schema=_field(d, "params_schema", dict, {}),
            sustained=_field(d, "sustained", bool, False),
            risk_flags=_strings(d.get("risk_flags", []), "risk_flags"),
            default_policy=_field(d, "default_policy", str, "allow"),
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "method_id": self.method_id,
            "name": self.name,
            "description": self.description,
            "permitted_actors": list(self.permitted_actors),
            "params_schema": self.params_schema,
            "sustained": self.sustained,
            "risk_flags": list(self.risk_flags),
            "default_policy": self.default_policy,
        }


@dataclass
class TargetCandidate:
    target_id: str
    label: str
    readiness: str
    prerequisite_hint: Optional[str] = None
    actor_anchor: Optional[str] = None
    player_anchor: Optional[str] = None
    alert_tag: Optional[str] = None

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "TargetCandidate":
        d = _object(d)
        return cls(
            target_id=_field(d, "target_id", str),
            label=_field(d, "label", str, ""),
            readiness=_field(d, "readiness", str),
            prerequisite_hint=_field(d, "prerequisite_hint", str, None, nullable=True),
            actor_anchor=_field(d, "actor_anchor", str, None, nullable=True),
            player_anchor=_field(d, "player_anchor", str, None, nullable=True),
            alert_tag=_field(d, "alert_tag", str, None, nullable=True),
        )


@dataclass
class ActiveMethodGrant:
    method_id: str
    actor: str
    readiness: str
    targets: List[TargetCandidate] = field(default_factory=list)

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "ActiveMethodGrant":
        d = _object(d)
        return cls(
            method_id=_field(d, "method_id", str),
            actor=_field(d, "actor", str),
            readiness=_field(d, "readiness", str),
            targets=[TargetCandidate.from_dict(t) for t in _field(d, "targets", list, [])],
        )


@dataclass
class ProjectedContext:
    slot_id: str
    epoch: int
    rev: int
    capability_table_digest: str
    state_brief: Dict[str, Any]
    active_methods: List[ActiveMethodGrant]
    player_command: Optional[str] = None
    visual_ref: Optional[Dict[str, Any]] = None
    audio_ref: Optional[Dict[str, Any]] = None
    allowed_timeline_tags: Optional[List[str]] = None
    extensions_data: Optional[Dict[str, Dict[str, Any]]] = None

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "ProjectedContext":
        d = _object(d)
        raw_tags = _field(d, "allowed_timeline_tags", list, None, nullable=True)
        raw_ext = _field(d, "extensions_data", dict, None, nullable=True)
        ext_map = (
            {k: _object(v) for k, v in raw_ext.items()}
            if raw_ext is not None
            else None
        )
        return cls(
            slot_id=_field(d, "slot_id", str),
            epoch=_uint(d, "epoch"),
            rev=_uint(d, "rev"),
            capability_table_digest=_field(d, "capability_table_digest", str),
            state_brief=_field(d, "state_brief", dict, {}),
            active_methods=[ActiveMethodGrant.from_dict(m) for m in _field(d, "active_methods", list, [])],
            player_command=_field(d, "player_command", str, None, nullable=True),
            visual_ref=_field(d, "visual_ref", dict, None, nullable=True),
            audio_ref=_field(d, "audio_ref", dict, None, nullable=True),
            allowed_timeline_tags=_strings(raw_tags, "allowed_timeline_tags") if raw_tags is not None else None,
            extensions_data=ext_map,
        )


@dataclass
class QueueStep:
    step_index: int
    method_id: str
    actor: str
    args: Dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "step_index": self.step_index,
            "method_id": self.method_id,
            "actor": self.actor,
            "args": dict(self.args),
        }


@dataclass
class MethodCallQueue:
    queue_id: str
    epoch: int
    based_on_rev: int
    trigger: str  # "player_command" | "proactive"
    supersedes: bool
    intent_summary: str
    steps: List[QueueStep]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "queue_id": self.queue_id,
            "epoch": self.epoch,
            "based_on_rev": self.based_on_rev,
            "trigger": self.trigger,
            "supersedes": self.supersedes,
            "intent_summary": self.intent_summary,
            "steps": [s.to_dict() for s in self.steps],
        }


@dataclass
class StepReceipt:
    step_index: int
    method_id: str
    actor: str
    state: str
    effect_summary: Optional[Dict[str, Any]] = None
    failure_reason: Optional[str] = None

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "StepReceipt":
        d = _object(d)
        return cls(
            step_index=_uint(d, "step_index"),
            method_id=_field(d, "method_id", str),
            actor=_field(d, "actor", str),
            state=_field(d, "state", str),
            effect_summary=_field(d, "effect_summary", dict, None, nullable=True),
            failure_reason=_field(d, "failure_reason", str, None, nullable=True),
        )


@dataclass
class QueueReceipt:
    queue_id: str
    queue_state: str
    step_receipts: List[StepReceipt]
    latest_context: Optional[ProjectedContext] = None

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "QueueReceipt":
        d = _object(d)
        latest_raw = _field(d, "latest_context", dict, None, nullable=True)
        return cls(
            queue_id=_field(d, "queue_id", str),
            queue_state=_field(d, "queue_state", str),
            step_receipts=[StepReceipt.from_dict(s) for s in _field(d, "step_receipts", list, [])],
            latest_context=ProjectedContext.from_dict(latest_raw) if latest_raw is not None else None,
        )


@dataclass
class FrozenScope:
    player_id: str
    core_id: str
    game_instance_id: str
    slot_id: str
    role_kind: str
    billing_mode: str
    permitted_methods: Dict[str, List[str]]
    capability_table_digest: str
    allow_visual: bool = False
    allow_audio: bool = False
    allow_chat: bool = True

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "FrozenScope":
        d = _object(d)
        return cls(
            player_id=_field(d, "player_id", str),
            core_id=_field(d, "core_id", str),
            game_instance_id=_field(d, "game_instance_id", str),
            slot_id=_field(d, "slot_id", str),
            role_kind=_field(d, "role_kind", str),
            billing_mode=_field(d, "billing_mode", str),
            permitted_methods={k: _strings(v, "permitted_methods") for k, v in _field(d, "permitted_methods", dict, {}).items()},
            capability_table_digest=_field(d, "capability_table_digest", str),
            allow_visual=_field(d, "allow_visual", bool, False),
            allow_audio=_field(d, "allow_audio", bool, False),
            allow_chat=_field(d, "allow_chat", bool, False),
        )


@dataclass
class PlanDecision:
    intent_summary: str = ""
    planned_steps: List[QueueStep] = field(default_factory=list)
    reply_text: Optional[str] = None
    audience: str = "player_only"
    goal_status: str = "completed"  # "completed" | "continue" | "blocked"
    memory_note: Optional[str] = None
    plan_summary: str = ""  # Local planner progress; never part of a wire action queue.
