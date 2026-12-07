"""Tk UI: no trusted-player approval API is exposed here."""
from __future__ import annotations

import json
import queue
import tkinter as tk
import webbrowser
from dataclasses import replace
from tkinter import messagebox, scrolledtext, ttk

from .desktop_agent_config import AgentSettings, discover_hub
from .desktop_agent_controller import AgentController


def stopped_status_message(record: dict) -> str:
    prefix = "运行出现错误；" if record.get("failed") else "已停止；"
    state = record.get("session_close_state", "unknown")
    if state == "no_session":
        return prefix + "未建立会话，无需关闭 Hub 会话。"
    if state == "confirmed":
        return prefix + "Hub 会话已确认关闭。"
    return prefix + "Hub 会话关闭未确认，请在 Dashboard 核对。"


class AgentWindow:
    def __init__(self, root: tk.Tk, settings: AgentSettings) -> None:
        self.root = root
        self.settings = settings
        self.controller: AgentController | None = None
        self.closing = False
        self.root.title("Mot 智能体 · G2A 0.0.1")
        self.root.geometry("860x650")
        self.root.minsize(720, 540)
        self.root.protocol("WM_DELETE_WINDOW", self.close)
        panel = ttk.Frame(root, padding=16)
        panel.pack(fill="both", expand=True)
        ttk.Label(panel, text="独立智能体", font=("Microsoft YaHei UI", 18, "bold")).pack(anchor="w")
        ttk.Label(
            panel, text="仅连接已启动的 Hub；连接和高风险动作由玩家在 Dashboard 批准。",
        ).pack(anchor="w", pady=(4, 14))
        form = ttk.Frame(panel)
        form.pack(fill="x")
        form.columnconfigure(1, weight=1)
        self.fields = {}
        labels = (
            ("runtime_file", "Hub 配置", settings.runtime_file),
            ("slot", "Slot", settings.slot),
            ("planner", "规划器", settings.planner),
            ("llm_url", "LLM URL", settings.llm_url),
            ("llm_model", "LLM 模型", settings.llm_model),
            ("llm_request_profile", "请求配置", settings.llm_request_profile),
            ("llm_key", "LLM 密钥", settings.llm_key),
        )
        self.inputs = []
        for row, (name, label, value) in enumerate(labels):
            ttk.Label(form, text=label).grid(row=row, column=0, sticky="w", padx=(0, 12), pady=4)
            variable = self.fields[name] = tk.StringVar(value=value)
            if name == "planner":
                entry = ttk.Combobox(form, textvariable=variable, values=("heuristic", "llm"), state="readonly")
            elif name == "llm_request_profile":
                entry = ttk.Combobox(form, textvariable=variable, values=("standard", "minimal"), state="readonly")
            elif name == "slot":
                entry = ttk.Combobox(form, textvariable=variable, values=("slot-godot-demo",))
            else:
                entry = ttk.Entry(form, textvariable=variable, show="●" if name == "llm_key" else "")
            entry.grid(row=row, column=1, sticky="ew", pady=4)
            self.inputs.append((name, entry))
        ttk.Label(
            panel,
            text="heuristic = 参考规则；minimal = 省略可选模型参数，仍严格校验动作；密钥不保存到文件。",
        ).pack(anchor="w", pady=(8, 12))
        buttons = ttk.Frame(panel)
        buttons.pack(fill="x")
        self.discover_button = ttk.Button(buttons, text="发现 Hub", command=self.discover)
        self.discover_button.pack(side="left")
        self.connect_button = ttk.Button(buttons, text="连接", command=self.connect)
        self.connect_button.pack(side="left", padx=8)
        self.stop_button = ttk.Button(buttons, text="停止", command=self.stop, state="disabled")
        self.stop_button.pack(side="left")
        ttk.Button(buttons, text="打开玩家 Dashboard", command=self.open_dashboard).pack(side="right")
        self.status = tk.StringVar(value="未连接")
        ttk.Label(panel, textvariable=self.status, wraplength=790).pack(anchor="w", pady=12)
        self.log = scrolledtext.ScrolledText(panel, height=13, state="disabled", wrap="word")
        self.log.pack(fill="both", expand=True)
        self.root.after(100, self.poll)

    def _append(self, text: str) -> None:
        self.log.configure(state="normal")
        self.log.insert("end", text + "\n")
        lines = int(self.log.index("end-1c").split(".")[0])
        if lines > 300:
            self.log.delete("1.0", f"{lines - 300}.0")
        self.log.see("end")
        self.log.configure(state="disabled")

    def discover(self) -> None:
        try:
            # No health/network wait on the Tk event loop; connection verifies it.
            pairing = discover_hub(self.fields["runtime_file"].get(), verify_health=False)
            self.status.set(f"发现 Hub：{pairing.core_url}；连接时将验证健康状态。")
        except Exception:
            self.status.set("未发现有效的本机 Hub 配置，请检查路径并先启动独立 Hub。")

    def open_dashboard(self) -> None:
        try:
            pairing = discover_hub(self.fields["runtime_file"].get(), verify_health=False)
            webbrowser.open(pairing.dashboard_url)
        except Exception:
            messagebox.showerror("Dashboard 不可用", "未找到有效的本机 Hub 配置。", parent=self.root)

    def connect(self) -> None:
        if self.controller is not None and self.controller.running:
            return
        try:
            settings = replace(self.settings, **{key: value.get().strip() for key, value in self.fields.items()})
            self.controller = AgentController(settings)
            self.controller.start()
            self._set_running(True)
        except Exception:
            self.status.set("配置无效，请检查本机路径、slot 和 LLM 设置。")

    def _set_running(self, running: bool) -> None:
        for name, widget in self.inputs:
            widget.configure(state="disabled" if running else (
                "readonly" if name in ("planner", "llm_request_profile") else "normal"
            ))
        self.connect_button.configure(state="disabled" if running else "normal")
        self.discover_button.configure(state="disabled" if running else "normal")
        self.stop_button.configure(state="normal" if running else "disabled")

    def stop(self) -> None:
        if self.controller is not None:
            self.controller.stop()
            self.status.set("正在停止；等待当前请求结束并确认 Hub 会话关闭。")
            self.stop_button.configure(state="disabled")

    def close(self) -> None:
        self.closing = True
        if self.controller is not None and self.controller.running:
            self.stop()
        else:
            self.root.destroy()

    def poll(self) -> None:
        if self.controller is not None:
            while True:
                try:
                    record = self.controller.events.get_nowait()
                except queue.Empty:
                    break
                event = record["event"]
                self._append(json.dumps(record, ensure_ascii=False))
                if event == "stopped":
                    self.status.set(stopped_status_message(record))
                elif event == "connected":
                    self.status.set(f"已连接：{record['session_id']} · {record['planner']}")
                elif event == "goal_started":
                    self.status.set("目标已启动：将分批行动，并按实际结果持续检查。")
                elif event == "planning":
                    self.status.set(f"正在规划第 {record.get('round', 0)} 轮。")
                elif event == "goal_finished":
                    status = record["status"]
                    label = (
                        "模型已根据新观察确认完成，请以游戏实际结果为准。"
                        if status == "completion_claimed"
                        else f"目标已停止：{status} / {record['reason']}。"
                    )
                    self.status.set(label)
                elif "message" in record:
                    self.status.set(record["message"])
            if self.controller.done.is_set() and not self.controller.running:
                self._set_running(False)
                if self.closing:
                    self.root.destroy()
                    return
        self.root.after(100, self.poll)


def run_gui(settings: AgentSettings) -> int:
    root = tk.Tk()
    AgentWindow(root, settings)
    root.mainloop()
    return 0
