"""Local-only discovery and in-memory settings for the standalone agent."""
from __future__ import annotations

import ipaddress
import math
import os
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import urlsplit

from .core_sdk import default_hub_runtime_file
from .jcs import parse_strict_json
from .network import open_http_response
from .schemas import G2A_WIRE_VERSION


class AgentConfigurationError(ValueError):
    """Only constant, credential-free messages may be displayed to the user."""


def local_path(value: str | Path) -> Path:
    path = Path(value).expanduser().resolve()
    if os.name == "nt" and path.drive.upper() != "C:":
        raise AgentConfigurationError("运行配置、数据库和日志必须位于本机 C: 盘。")
    if str(path).startswith(("\\\\", "//")):
        raise AgentConfigurationError("不允许使用网络路径。")
    return path


def _loopback_url(value: object) -> str:
    if not isinstance(value, str):
        raise AgentConfigurationError("Hub 地址缺失。")
    try:
        parsed = urlsplit(value)
        address = ipaddress.ip_address(parsed.hostname or "")
        valid = (
            parsed.scheme == "http" and address.is_loopback and parsed.port is not None
            and parsed.username is None and parsed.password is None
            and not parsed.query and not parsed.fragment and parsed.path in ("", "/")
        )
    except ValueError:
        valid = False
    if not valid:
        raise AgentConfigurationError("Hub 地址必须是带端口的 literal loopback HTTP 地址。")
    return value


def _read_object(path: Path) -> dict:
    try:
        with path.open("rb") as stream:
            raw = stream.read(32769)
        if len(raw) > 32768:
            raise AgentConfigurationError("Hub 配置文件过大。")
        data = parse_strict_json(raw)
        if not isinstance(data, dict):
            raise AgentConfigurationError("Hub 配置必须为 JSON 对象。")
        return data
    except AgentConfigurationError:
        raise
    except FileNotFoundError:
        raise AgentConfigurationError("未找到 Hub 配置；请先启动独立 Hub。") from None
    except Exception:
        raise AgentConfigurationError("无法读取有效的 Hub 配置。") from None


@dataclass(frozen=True)
class HubPairing:
    runtime_file: Path
    pid: int
    origin_url: str
    core_url: str
    dashboard_url: str
    core_token: str = field(repr=False)

    @property
    def memory_file(self) -> Path:
        return local_path(self.runtime_file.parent / "agent-memory.db")


def discover_hub(runtime_file: str | Path | None = None, *, verify_health: bool = True) -> HubPairing:
    runtime = local_path(runtime_file or default_hub_runtime_file())
    public = _read_object(runtime)
    private = _read_object(local_path(str(runtime) + ".pairing.json"))
    if public.get("g2a_version") != G2A_WIRE_VERSION or private.get("g2a_version") != G2A_WIRE_VERSION:
        raise AgentConfigurationError("Hub 配置协议版本不匹配。")
    pid = public.get("pid")
    if type(pid) is not int or pid <= 0 or type(private.get("pid")) is not int or private["pid"] != pid:
        raise AgentConfigurationError("Hub 配置进程身份不匹配。")
    urls = {}
    for key in ("origin_url", "core_url", "dashboard_url"):
        urls[key] = _loopback_url(public.get(key))
        if private.get(key) != urls[key]:
            raise AgentConfigurationError("Hub 公开配置与私有配对地址不一致。")
    token = private.get("core_token")
    if not isinstance(token, str) or not token or any(ord(c) < 33 or ord(c) > 126 for c in token):
        raise AgentConfigurationError("Core 配对凭据缺失或无效。")
    # Origin/Consent credentials are deliberately never retained by this process.
    pairing = HubPairing(runtime, pid, core_token=token, **urls)
    if verify_health:
        for interface, url in (("origin", pairing.origin_url), ("core", pairing.core_url)):
            try:
                with open_http_response(
                    url.rstrip("/") + "/g2a/v1/health", allow_loopback=True, timeout=2.0,
                ) as response:
                    health = parse_strict_json(response.read(8193))
                    valid = (
                        response.status == 200 and isinstance(health, dict)
                        and health.get("status") == "ok" and health.get("interface") == interface
                        and health.get("g2a_version") == G2A_WIRE_VERSION
                        and response.headers.get("X-G2A-Hub-PID") == str(pid)
                    )
                if not valid:
                    raise AgentConfigurationError("Hub 健康检查身份不匹配。")
            except AgentConfigurationError:
                raise
            except Exception:
                raise AgentConfigurationError("Hub 未就绪或已退出，请先检查独立 Hub。") from None
    return pairing


@dataclass(frozen=True)
class AgentSettings:
    runtime_file: str = field(default_factory=default_hub_runtime_file)
    slot: str = "slot-godot-demo"
    planner: str = "heuristic"
    llm_url: str = "http://127.0.0.1:11434/v1"
    llm_model: str = "qwen2.5:7b"
    llm_key: str = field(default="", repr=False)
    llm_timeout_sec: float = 60.0
    llm_request_profile: str = "standard"

    def validate(self) -> None:
        local_path(self.runtime_file)
        if not self.slot.strip() or len(self.slot) > 200 or any(ord(c) < 32 for c in self.slot):
            raise AgentConfigurationError("请输入有效的 slot。")
        if self.planner not in ("heuristic", "llm"):
            raise AgentConfigurationError("请选择参考规则或 LLM 规划器。")
        if self.planner == "llm":
            if self.llm_request_profile not in ("standard", "minimal"):
                raise AgentConfigurationError("请选择 standard 或 minimal 模型请求配置。")
            if (
                isinstance(self.llm_timeout_sec, bool)
                or not isinstance(self.llm_timeout_sec, (int, float))
                or not math.isfinite(self.llm_timeout_sec)
                or not 1 <= self.llm_timeout_sec <= 120
            ):
                raise AgentConfigurationError("模型等待时间必须为 1–120 秒的有限数值。")
            parsed = urlsplit(self.llm_url)
            if (
                parsed.scheme not in ("http", "https") or not parsed.hostname
                or parsed.username is not None or parsed.password is not None
                or parsed.query or parsed.fragment or not self.llm_model.strip()
            ):
                raise AgentConfigurationError("请输入不含凭据或查询参数的 LLM URL 和模型名称。")
