"""Validation at the Hub -> Origin trust boundary."""

from typing import Any


class G2AOriginError(Exception):
    def __init__(self, code: str, http_status: int, message: str) -> None:
        super().__init__(f"{code} ({http_status}): {message}")
        self.code = code
        self.http_status = http_status
        self.message = message


def validate_execute_payload(value: Any) -> dict:
    if not isinstance(value, dict):
        raise G2AOriginError("invalid_request", 400, "Execute payload must be an object")
    for key in ("slot_id", "execution_id", "kind"):
        if not isinstance(value.get(key), str) or not value[key].strip():
            raise G2AOriginError("invalid_request", 400, f"{key} must be a nonempty string")
    if value["kind"] not in ("invoke", "cancel", "deliver_chat"):
        raise G2AOriginError("invalid_request", 400, "Unknown execute kind")
    if type(value.get("epoch")) is not int or value["epoch"] < 1:
        raise G2AOriginError("invalid_request", 400, "epoch must be a positive integer")
    if "args" in value and not isinstance(value["args"], dict):
        raise G2AOriginError("invalid_arguments", 400, "args must be an object")
    for key in ("method_id", "actor"):
        if value.get(key) is not None and not isinstance(value[key], str):
            raise G2AOriginError("invalid_arguments", 400, f"{key} must be a string")
    kind = value["kind"]
    args = value.get("args", {})
    if kind == "invoke" and any(not (value.get(key) or "").strip() for key in ("method_id", "actor")):
        raise G2AOriginError("invalid_arguments", 400, "invoke requires method_id and actor")
    if kind != "invoke" and any(value.get(key) is not None for key in ("method_id", "actor")):
        raise G2AOriginError("invalid_arguments", 400, f"{kind} does not accept method_id or actor")
    if kind == "cancel" and args:
        raise G2AOriginError("invalid_arguments", 400, "cancel requires empty args")
    if kind == "deliver_chat":
        if any(not isinstance(args.get(key), str) or not args[key].strip() for key in ("audience", "text")):
            raise G2AOriginError("invalid_arguments", 400, "deliver_chat requires audience and text")
        if args.get("ai_provenance") is not True:
            raise G2AOriginError("invalid_arguments", 400, "deliver_chat requires ai_provenance=true")
    return value


def validate_execute_envelope(value: Any, version: str) -> dict:
    if not isinstance(value, dict):
        raise G2AOriginError("invalid_request", 400, "Envelope must be an object")
    if value.get("g2a_version") != version:
        raise G2AOriginError("unsupported_version", 400, "Unsupported G2A version")
    if not isinstance(value.get("request_id"), str) or not value["request_id"].strip():
        raise G2AOriginError("invalid_request", 400, "request_id must be a nonempty string")
    if value.get("operation") != "origin.execute":
        raise G2AOriginError("invalid_request", 400, "Only origin.execute is accepted")
    validate_execute_payload(value.get("payload"))
    return value
