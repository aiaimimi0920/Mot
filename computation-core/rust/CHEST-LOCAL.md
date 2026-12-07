# 本地队友开箱（隔离候选）

## 在游戏窗口试玩

在本 crate 运行 `.\play-chest.ps1`。它创建全新的本地合成试玩目录，启动原样例的
**游戏窗口**、专用回环 Hub 与 `target/chest-panel/mot-companiond.exe start`。
若尚未构建新 EXE，先执行 `cargo build --locked --offline --profile chest-panel --bin mot-companiond`。
配套 Hub 与 Godot 路径和下方联调相同，不需要登录、模型、联网或已有存档。

1. 保持 PowerShell 窗口可见。在独立的 Hub 玩家提示输入 `YES`，只授予本次合作；
   其他输入表示拒绝。游戏没有 Dashboard 凭据，不能替你批准。
2. 在游戏中选「邀请队友靠近」，看清“只走到箱旁，不开箱”后选「同意本步」或
   「这次不用」。同意后，到 PowerShell 单独决定 Hub 的 `approach` 请求，然后回游戏点
   「查看批准结果并继续本步」。这个按钮会继续**已批准的这一步**，不是只读查询。
3. 看到队友的到达消息后可以停下；只有再次邀请、同意、批准 `open the chest`
   并查看结果，才会开箱。「撤回合作」停止后续步骤，不会倒退已经发生的移动。
   邀请约 30 秒过期；连接中断后不重试。超时或撤回后要重新试玩，请退出并重新运行。
4. 用「退出示例」退出；若终端正等待决定，请回车拒绝旧提示，让启动器完成清理。

面板代码在 `godot/chest_panel/`，安装到临时样例副本，不覆盖原场景或旧包。
仅在明确启动合作时挂载；默认服务仍为 `read_only`。游戏只持有独立的短期面板
口令，只能请求合作的四个操作，不能管理服务、读写记忆或批准 Hub 请求。
无头回归：`foreach ($c in 'success','decline','revoke','cancel','disconnect','expired') { .\tests\live_chest_preflight.ps1 -PanelCase $c }`。

本轮回执（目录相对 `target/`，打开其中 `receipt.json`）：

| 场景 | 目录 | 队友靠近 / 开箱 |
|---|---|---|
| 分步批准，两次均双击同意 | `chest-cb091d61a09c4d638e6d9379fa4dd451` | 1 / 1 |
| 到达后在游戏界面拒绝开箱 | `chest-f49ac9dfd5c14555a46be7d6b909d30f` | 1 / 0 |
| 第一份队列等待时 Hub 撤权 | `chest-5d51a5326211415a8424a7811d7e1fb1` | 0 / 0 |
| 第一份队列等待时在游戏中撤回 | `chest-685f278a45274c838b6f0d2d5b0e23dc` | 0 / 0 |
| 邀请后停掉专用 daemon，再点同意 | `chest-c262518d9ef649d4aef17beb3d520bbc` | 0 / 0 |
| 邀请超时，不确认 | `chest-c83f4e66525746bf9807bcb800bd5959` | 0 / 0 |
| 同一 EXE 的原 Field Trials 提示 | `live-bc8e2c20e77d4a3981ac451d3669ff3f` | 0 代操作 |

这是 headless 按钮处理路径、聊天框和状态栏文本验收，不是桌面像素、键盘焦点或人工试玩验收。

## 既有控制口与无面板回归

服务入口为 `mot-companiond start`。默认 `read_only`；只有显式选择
`MOT_ASSIST_MODE=chest_partner`、`MOT_SLOT=slot-godot-demo`、关闭长期记忆且没有
ranker 时才使用此路径。限合成 `fixture-core` 身份。服务不接收玩家 Dashboard
凭据；测试玩家独立批准两项 companion 方法及玩家私聊，不授予 player 方法。

通过原鉴权控制口请求 `chest_offer`，向玩家呈现方法、角色及目标；仅在玩家确认
后把返回的完整对象原样作为 `binding` 传给 `chest_confirm`。启用 Hub `confirm`
策略时，玩家还需在 Hub 决定该队列；`chest_result(binding)` 只在确证批准并
重验当拍后才继续同一队列。不能把它当作无副作用的查询。`cancel` 结束合作；
后台 tick 不继续队列。未知执行或反馈不自动重发。第二步要重新请求及确认；
玩家聊天、点击样例的宝箱提示按钮都不构成授权。演示样例默认策略并非 `confirm`，
夹具由测试玩家显式设置；不能把本地确认等同于 Hub 已提示。

从本 crate 复跑（无需复制到发行目录）：

```powershell
cargo build --locked --offline --profile chest-service --bin mot-companiond
foreach ($c in 'success','decline_open','revoke','expired','changed','cancel') {
    .\tests\live_chest_preflight.ps1 -DaemonCase $c
}
.\tests\live.ps1 -ExplicitLoopback -HealthyPair -Teammate -ChestHintRegression `
  -Release 'C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4' `
  -Godot 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
```

每次生成独立的 `target/chest-*/receipt.json` 或 `target/live-*/receipt.json`。
`surfaces` 来自原游戏可见的 `RichTextLabel` 与 `Label`，不是服务回显。
这是 headless 控件树验收，不是人工视觉验收。确认由独立合成玩家驱动，不是
新增的 Godot 确认按钮。
