# 本机候选：问伴玩

这是三个已验二进制的独立副本，不是发行安装包。已配对的玩家从本目录打开 `问伴玩.cmd`；按回车问一次，或输入 `Q` 再回车退出。窗口只显示建议、依据和简短回应，不替你确认。断线时请等连接恢复后再主动询问。

**配套条件。** 使用本目录 `target/grant-check/intelligent-hub.exe`，不可用旧发行 Hub 替代；伴玩是 `target/next-step/mot-companiond.exe`。启动者须将伴玩绑定在本机回环、选择当前游戏并由玩家在受信面板明确授权。玩家入口只需继承该伴玩的实际 `MOT_LISTEN` 地址和独立 `MOT_COMPANION_TOKEN`；不传 Core 或管理凭据，不要求玩家粘贴令牌。普通未配对桌面不会自动配置。退出问答不等于停止伴玩或撤销授权。

**在本机复跑合成玩家验收**（从当前源码的 `computation-core/rust` 执行；需要现有 Node、Godot、Field Trials 夹具，无需模型或账号）：

```powershell
.\pack-player.ps1 -Name local-player-kit  # 只创建新目录；已有则跳过此步
.\tests\live.ps1 -ExplicitLoopback -HealthyPair -NextStep -PlayerKit .\target\local-player-kit `
  -Release 'C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4' `
  -Godot 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
```

第二条命令直接启动目录里的 Hub、伴玩与玩家入口。夹具负责合成授权、一次独立玩家点击和正常退出；只切换玩家入口到伴玩的测试回环链路，再保持游戏不动 180 秒。检查输出给出的 `target/live-*/receipt.json` 中的 SHA、公开修订号、观察次数、聊天和远程动作计数。每次运行使用独立状态目录；交付目录本身不附带数据库、配对文件、令牌、游戏或测试工具。
