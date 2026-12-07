# Mot 本地候选（Windows，未发布）

目录中的 `mot-companiond.exe` 是本机构建，不需安装 Rust、Python 或模型。它连接已经运行的本机 Hub 和游戏，不负责启动、停止或发现其他服务。

**前提：**使用自己的本地测试配置。启动终端需有 `MOT_CORE_ADDR`（数字回环 IP:端口）、`MOT_CORE_TOKEN`（Core 凭据，不能用玩家管理或 Origin 凭据）。两个终端共享 `MOT_COMPANION_TOKEN`（独立随机控制令牌，至少 32 个非空白 ASCII 字符），以及 `MOT_LISTEN`（默认 `127.0.0.1:37640`）。控制终端不需要 Core 凭据。不要把令牌写入此目录、命令行或日志。`MOT_SLOT` 默认 `slot-field-trials`，推箱子设为 `slot-sokoban`。若设置了 `MOT_RANKER_ADDR`，取消该变量即可完全离线运行。

在候选目录执行：

```powershell
.\mot-companiond.exe start   # 前台启动，在本机玩家面板批准 scope 后显示 READY
```

在配置好控制令牌和地址的另一终端：

```powershell
.\control.ps1 status        # 不拉取棋盘、不发言、不写文件；显示本地会话、模式及记忆策略
.\control.ps1 health        # 检查进程和当前授权；不是游戏通关或答题证明
.\control.ps1 observe       # 从 Hub 读当前公开回合、状态和修订号
.\control.ps1 stop          # 经鉴权关闭当前会话并退出进程；不关闭 Hub 或游戏
```

主动问答：在已明确授权的 Field Trials `confirm_only` 会话中运行 `.\control.ps1 ask_next`。它只返回当前建议与依据，不确认动作、不发游戏聊天。默认只读档不会给出建议。

复跑独立目录验收（Windows，在源码的 `computation-core/rust` 中）：`cargo nextest run --locked --offline --cargo-profile catalog -E 'test(packaged_service_lifecycle)' --success-output immediate`。测试构建当前 EXE，调用 `pack-local.ps1 -Executable` 将其与脚本和本文档复制到新的目录，再用包内入口连接合成回环 Hub；不覆盖已有包。

`start` 默认 `MOT_ASSIST_MODE=read_only`：不请求动作或聊天权限，不出票据。`status.connected` 是本进程持有会话的状态，不是 Hub 在线探测。若需要陪伴建议，停止进程，设置 `$env:MOT_ASSIST_MODE='confirm_only'` 后重新 `start` 并重新授权；这时可收取玩家专属陪伴消息，动作仍须选中建议并确认。切回只读同理。不要省略 `start`：无参数入口保留原开发服务的默认配置。

**关闭和清除记忆是两件事：**

- 候选默认 `MOT_LONG_TERM_MEMORY=off`：不读、不写长期偏好，也不删除原数据库。要关闭已启用的记忆，先 `stop`，设 `$env:MOT_LONG_TERM_MEMORY='off'` 后重新 `start`。退出即清空本进程的短期记忆。
- 需要保留或管理长期记忆时，使用相同的玩家、游戏实例和 slot，指定原 `MOT_MEMORY_DB` 绝对路径（默认启动工作目录的 `companion.sqlite`），设置 `MOT_LONG_TERM_MEMORY=explicit_consent`。新增或改动事实仍需 `remember ... -Consent`，不会自动保存聊天。
- 要清除**当前身份**的记录，在上述配置和 `confirm_only` 模式下重新授权，只执行以下命令即可，不必确认任何游戏动作：

```powershell
.\control.ps1 forget -Key style
.\control.ps1 forget -Key milestone
.\control.ps1 memory        # 两项均应为空
.\control.ps1 stop
```

这些命令不删其他玩家记录、不移除 SQLite 文件或外部备份。清除后按需用 `off` 和 `read_only` 重新启动。不使用或修改真实账号、生产存档或系统服务。
