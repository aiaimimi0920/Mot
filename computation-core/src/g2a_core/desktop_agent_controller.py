"""Shared lifecycle for the real GUI and headless standalone agent."""
from __future__ import annotations

import json
import queue
import threading
import time

from .cli import HeuristicReferencePlanner
from .core_sdk import CoreSDK
from .desktop_agent_config import AgentConfigurationError, AgentSettings, discover_hub, local_path
from .desktop_agent_planner import DesktopLLMPlanner, ObservedPlanner, PlannerUnavailable, RejectLLMFallback
from .schemas import G2AError
from .sqlite_memory import SQLiteCompanionStore


class DesktopCoreSDK(CoreSDK):
    def __init__(self, *, controller: "AgentController", **kwargs) -> None:
        super().__init__(**kwargs)
        self.controller = controller
        self.goal_loop = None
        if controller.settings.planner == "llm":
            from .desktop_goal_loop import DesktopGoalLoop

            self.goal_loop = DesktopGoalLoop(self, controller)

    def on_context_received(self, ctx, _replan_depth=0):
        if self.goal_loop is not None:
            self.metrics.contexts_received += 1
            self.goal_loop.accept_context(ctx)
            return None
        return super().on_context_received(ctx, _replan_depth)

    def on_event_queue_confirmed(self, queue_id):
        if self.goal_loop is not None:
            self.goal_loop.confirm(queue_id)
            return None
        return super().on_event_queue_confirmed(queue_id)

    def resume_confirmed_queue(self, queue_id):
        return super().on_event_queue_confirmed(queue_id)

    def _record_receipt(self, receipt):
        if self.goal_loop is not None and not self.goal_loop.validate_receipt(receipt):
            return
        super()._record_receipt(receipt)

    def on_event_session_resumed(self, fresh_ctx):
        if self.controller.stop_requested.is_set():
            return
        super().on_event_session_resumed(fresh_ctx)

    def _post_envelope(self, operation, payload, session_id, extensions=None):
        if operation == "queue.submit" and self.goal_loop is not None:
            if self.controller.stop_requested.is_set() or not self.goal_loop.may_submit(payload):
                raise G2AError("conflict", 409, "Desktop goal no longer permits this queue")
        return super()._post_envelope(operation, payload, session_id, extensions)

    def handle_event_envelope(self, env) -> None:
        try:
            super().handle_event_envelope(env)
        except G2AError as error:
            if error.code == "resource_limit" and error.http_status == 429:
                self.controller.emit(
                    "request_rejected", code=error.code, http_status=error.http_status,
                    retry_after_ms=error.retry_after_ms, cooldown_ms=error.cooldown_ms,
                    message="Hub 拒绝本次请求（resource_limit，HTTP 429）；请等待冷却或限额恢复后重新发出命令。未自动重发。",
                )
                return
            self.controller.report_error(error)
            self.controller.stop()
        except Exception as error:
            self.controller.report_error(error)
            self.controller.stop()


class AgentController:
    def __init__(self, settings: AgentSettings, event_log: str | None = None) -> None:
        settings.validate()
        self.settings = settings
        self.events: queue.Queue[dict] = queue.Queue(maxsize=512)
        self.stop_requested = threading.Event()
        self.done = threading.Event()
        self.worker: threading.Thread | None = None
        self.sdk: CoreSDK | None = None
        self.pairing = None
        self.failed = False
        self.close_confirmed = False
        self.session_close_state = "no_session"
        self._remote_closed = threading.Event()
        self._event_lock = threading.Lock()
        self._event_file = None
        self._secrets = [settings.llm_key] if settings.llm_key else []
        if event_log:
            path = local_path(event_log)
            path.parent.mkdir(parents=True, exist_ok=True)
            self._event_file = path.open("a", encoding="utf-8", newline="\n")

    def _sanitize(self, value):
        if isinstance(value, str):
            for secret in self._secrets:
                value = value.replace(secret, "[REDACTED]")
            return value[:2000]
        if isinstance(value, dict):
            return {
                str(key): self._sanitize(item) for key, item in value.items()
                if not any(part in str(key).lower() for part in ("token", "secret", "password", "api_key"))
            }
        if isinstance(value, list):
            return [self._sanitize(item) for item in value[:32]]
        return value

    def emit(self, event: str, **payload) -> None:
        with self._event_lock:
            record = self._sanitize({"event": event, "timestamp_ms": int(time.time() * 1000), **payload})
            if self._event_file is not None:
                try:
                    self._event_file.write(json.dumps(record, ensure_ascii=False, allow_nan=False) + "\n")
                    self._event_file.flush()
                except OSError:
                    self.failed = True
                    self.stop_requested.set()
                    record = {"event": "error", "message": "事件日志写入失败；已请求停止。"}
            try:
                self.events.put_nowait(record)
            except queue.Full:
                try:
                    self.events.get_nowait()
                except queue.Empty:
                    pass  # The UI may have drained the queue after put_nowait.
                self.events.put_nowait(record)

    def report_error(self, error: Exception) -> None:
        self.failed = True
        if isinstance(error, (AgentConfigurationError, PlannerUnavailable)):
            message = str(error)
        elif isinstance(error, G2AError):
            message = f"G2A 协议/请求错误：{error.code}（状态码 {error.http_status}）。"
            if error.code == "outcome_unknown":
                message += "结果未知，未重发；请在玩家 Dashboard 核对。"
        else:
            message = f"操作失败（{type(error).__name__}）；请检查 Hub 和模型配置。"
        self.emit("error", message=message)

    @property
    def running(self) -> bool:
        return self.worker is not None and self.worker.is_alive()

    def start(self) -> None:
        if self.worker is not None:
            raise RuntimeError("Controller instances are single-use")
        self.worker = threading.Thread(target=self._run, name="g2a-desktop-agent", daemon=False)
        self.worker.start()

    def stop(self) -> None:
        self.stop_requested.set()
        if self.sdk is not None:
            self.sdk.actions_paused = True
            goal_loop = getattr(self.sdk, "goal_loop", None)
            if goal_loop is not None:
                goal_loop.stop("stopped")

    def _on_context(self, context) -> None:
        self.emit("context", rev=context.rev, epoch=context.epoch, brief=context.state_brief)

    def _on_receipt(self, receipt) -> None:
        self.emit("receipt", queue_id=receipt.queue_id, state=receipt.queue_state)
        if receipt.latest_context is not None:
            self._on_context(receipt.latest_context)

    def _run(self) -> None:
        store = planner = None
        authorize_started = False
        try:
            self.emit("discovering", message="正在发现独立 Hub。")
            self.pairing = discover_hub(self.settings.runtime_file)
            self._secrets.append(self.pairing.core_token)
            self.emit("discovered", dashboard_url=self.pairing.dashboard_url, core_url=self.pairing.core_url)
            if self.stop_requested.is_set():
                return
            store = SQLiteCompanionStore(str(self.pairing.memory_file))
            planner = (
                DesktopLLMPlanner(
                    base_url=self.settings.llm_url, model=self.settings.llm_model,
                    api_key=self.settings.llm_key, allow_loopback=True,
                    timeout_sec=self.settings.llm_timeout_sec,
                    request_profile=self.settings.llm_request_profile,
                    fallback_planner=RejectLLMFallback(), strict_response=True,
                )
                if self.settings.planner == "llm" else HeuristicReferencePlanner()
            )
            sdk = self.sdk = DesktopCoreSDK(
                controller=self, planner=ObservedPlanner(planner, self), memory_store=store,
                allow_loopback=True, request_timeout_sec=40.0,
            )
            sdk.on_context_callback = self._on_context
            sdk.on_receipt_callback = self._on_receipt
            sdk.on_session_closed_callback = self._remote_closed.set
            self.emit("connecting", message="等待玩家在 Dashboard 同意连接（最多约 30 秒）；不会自动批准。")
            authorize_started = True
            scope = sdk.connect(self.pairing.core_url, self.pairing.core_token, self.settings.slot)
            self.emit("connected", session_id=sdk.session_id, slot=scope.slot_id, planner=self.settings.planner)
            if self.stop_requested.is_set():
                sdk.actions_paused = True
            while not self.stop_requested.wait(0.5) and not sdk.closed:
                if sdk.goal_loop is not None:
                    sdk.goal_loop.tick()
                else:
                    self._poll_receipts()
        except Exception as error:
            self.report_error(error)
            # Local decoding/digest errors can follow an accepted authorization;
            # only explicit authorization refusal is known to create no session.
            if isinstance(error, G2AError) and error.code in (
                "permission_denied", "unauthenticated", "not_found",
                "unsupported_version", "conflict", "resource_limit",
            ):
                authorize_started = False
        finally:
            self.stop()
            self.emit("stopping", message="已暂停新动作，正在确认会话关闭并释放资源。")
            self.close_confirmed = self._close_session(authorize_started)
            try:
                if planner is not None and hasattr(planner, "close"):
                    planner.close()
                if store is not None:
                    store.close()
            except Exception as error:
                self.report_error(error)
            self.emit(
                "stopped", close_confirmed=self.close_confirmed,
                session_close_state=self.session_close_state, failed=self.failed,
            )
            try:
                with self._event_lock:
                    if self._event_file is not None:
                        self._event_file.close()
                        self._event_file = None
            except OSError:
                self.failed = True
            finally:
                self.done.set()

    def _poll_receipts(self) -> None:
        sdk = self.sdk
        with sdk._state_lock:
            states = {item.queue_id: item.queue_state for item in sdk.completed_receipts}
            for queue_id in sdk.pending_confirm_queues:
                states.setdefault(queue_id, "awaiting_confirmation")
            for queue_id in sdk._declined_queue_ids:
                states.setdefault(queue_id, "awaiting_confirmation")
        for queue_id, state in states.items():
            if self.stop_requested.is_set():
                return
            if state in ("running", "executing", "awaiting_confirmation"):
                # Query known identities only: never mint/resend action queues.
                sdk.query_queue(queue_id)

    def _close_session(self, authorize_started: bool) -> bool:
        sdk = self.sdk
        confirmed = not authorize_started
        self.session_close_state = "no_session" if confirmed else "unknown"
        if sdk is None:
            return confirmed
        sdk.actions_paused = True
        if sdk.session_id:
            confirmed = self._remote_closed.is_set()
            if not confirmed:
                try:
                    reply = sdk._post_envelope("session.close", {}, session_id=sdk.session_id)
                    confirmed = reply.get("closed") is True
                    if not confirmed:
                        self.emit("error", message="Hub 未确认会话关闭。")
                except Exception as error:
                    self.report_error(error)
            confirmed = confirmed or self._remote_closed.is_set()
            self.session_close_state = "confirmed" if confirmed else "unknown"
        sdk.shutdown_session_cleanly(notify_hub=False)
        # SDK SSE/HTTP reads have finite timeouts. Await these before closing
        # SQLite, rather than letting daemon workers outlive their resources.
        deadline = time.monotonic() + max(70.0, self.settings.llm_timeout_sec + 10.0)
        for thread in (sdk._hb_thread, sdk._sse_thread):
            if thread is not None and thread is not threading.current_thread():
                thread.join(max(0.0, deadline - time.monotonic()))
                if thread.is_alive():
                    self.failed = True
                    self.emit("error", message="SDK 工作线程未按时退出；停止未完整确认。")
                    confirmed = False
        sdk._close_all_keepalive_conns()
        if not confirmed:
            self.failed = True
        return confirmed
