# Mot 独立伴玩：Field Trials 与推箱子

`g2a-companion-core` 是库，`mot-companiond` 是独立的 Rust 进程。它不是 Godot 插件，不读取关卡文件或答案。没有模型时可以完整运行。支持 Field Trials 的 `trial_action`（`#40/player`）和发布样例 GodotSokoban 的 `sokoban_move`（`#20/player`），不是通用游戏代理。

## 启动 / 操作

**百境试炼的伴玩决策回放**（本目录，不运行 Godot、Hub、模型或 Python）：

82/17/1 快照的逐项证据与未实现字段提案见 [公开观察契约缺口表](tests/replay/public-contract-gaps-82.md)。

```powershell
cargo test --locked --offline --profile catalog --test integration suites::replay::catalog_batch -- --exact --nocapture
Get-ChildItem target/scenario-replay-*.json | Sort-Object LastWriteTime -Descending | Select-Object -First 1
```

替代轨迹的策略预期见 `tests/replay/alternate-oracles.json`：只替换原先 `not_run` 的输入，按 `prefix` 选取已采样的公开帧，不把夹具玩家的按键传给 Agent。新增断言单独运行时的增量为 1 通过、6 失败、1 未验；之后笛声与预报的短时引用修正了原 92 项中的两项。三份本机回执按时间顺序是 `target/scenario-replay-2c85975624bbc577055a008e6d95ec7b.json`（49/43/8）、`target/scenario-replay-81d97c1fd33a80086c8f1335cc689711.json`（50/49/1）、`target/scenario-replay-e1b326ee46cc152c1a8b93135c84ce51.json`（52/47/1），顺序均为通过/失败/未跑。`suites::replay::signal_tests::transient_signal_requires_an_adjacent_authorized_observation` 单独检查来源、反事实读数、过期及授权边界；不需要真实模型或长期记忆。

入口按 `games/field_trials/levels/01.txt`–`10.txt` 的 ID、标题核对全部 100 项。`tests/replay/public-frames.json` 是 seed 42 的 100 条公开轨迹，不是 100 项通过：在本机临时工程复制 `project.godot`、`world.gd`、`levels/` 和 `tests/replay/capture.gd`，运行 `godot --headless --path <临时工程> --script res://capture.gd` 即可重新采样。夹具玩家每步只选第一个可见合法按钮，保存 `world.observe()`。规则文件只供游戏引擎使用；回放只把截至当前回合的公开帧交给 Rust Agent，不注入未来结果、规则或路线。

首批 7 项是程序化决策回归（含授权、撤回与互动），不代表相应关卡的全部机制已验。其余预期在 `tests/replay/mechanisms.json` 与 `remaining.json`，手工根据公开题面和仪表编写，不从 Agent 输出生成。格式为 `[回合, 必须匹配的公开仪表, 预期选择, 可选终局状态]`；选择可用数组表示多条可接受路线，`null` 表示弃答。例如检油和检食都可先做，但已检油、台面有油污时须先洗台。回放消耗中间公开帧，不执行建议，也不声称未采路线已实走。

检查主动问答和观察卡是否一致、是否合法以及有无意外动作或聊天。`target/scenario-replay-*.json` 记录逐项分类、检查点的预期、实际、依据及副作用数。决策不符继续检查后续帧，保留完整报告，最后以非零退出；不能把安全检查通过当作机制通过。固定轨迹未到关键窗口记 `not_run`；投影本身无法提供判据才用 `cannot_express`（例如联网队友真实意图）。回放不测最优解或通关率，不是逐关真实 Hub 联调。`catalog` profile 不覆盖已验 `presence` 包。

**新 `presence` 候选：默认只在你问时回答。** `quiet` 是说话风格，不是允许主动发言；旧版已保存的 `warm` / `quiet` 不会被当作新许可。用 `cargo build --locked --offline --profile presence --bin mot-companiond` 单独构建，使用配套授权证明 Hub。不要覆盖 `local-player-kit` 的旧版 EXE。在现有已认证的本机玩家控制环境、正常批准游戏聊天范围后，可用：

| 你的选择 | 本机操作 |
|---|---|
| 只问答 / 允许适时陪伴，仅本次授权会话 | `.\control.ps1 presence -Value on_request` / `.\control.ps1 presence -Value timely` |
| 记住允许适时陪伴 | `.\control.ps1 presence -Value timely -Consent` |
| 恢复只问答，并清除已保存的主动陪伴许可 | `.\control.ps1 presence -Value on_request -Consent`，或 `.\control.ps1 forget -Key presence` |

跨会话选择需要已启用 `explicit_consent`。仅会话选择不写盘、不会改写之前保存的选择。跨会话只保存“适时陪伴”一个结构化标记；只问答是默认值，无需保存拒绝记录。不影响「问伴玩」、本局静音、手动确认或其他已批准记忆。撤回 Hub 会话即停止使用偏好，不等同于删除；清除要在仍有授权时操作。不同玩家、游戏实例或槽位不继承此许可。

**玩家入口：「问伴玩」**。在已配对的本机玩家控制环境中打开本目录的 `问伴玩.cmd`。打开只显示说明；按回车才问一次，输入 `Q` 后回车可不问就退出。答复只显示在这个窗口：先看「建议」和「依据」，旁白随当前获准的陪伴偏好变化。没有合规建议时会说明原因；暂时断线会提示稍后再问，不自动重试。它不会替你确认、移动或发送游戏聊天。

**本机配置与手工验收：** 配置者在本目录运行 `cargo build --locked --offline --profile next-step --bin mot-ask`。使用支持当前授权证明的配套 Hub 与 `next-step` 伴玩，在玩家面板正常授权；由受信的本机启动环境向入口提供现有控制地址 `MOT_LISTEN`（明确的回环 IP 和实际端口）和玩家控制令牌 `MOT_COMPANION_TOKEN`，不要传 Hub 管理或 Core 凭据。玩家无需输入令牌或协议命令。普通桌面双击若没有配对环境，询问只会显示未连接，不会自行配对。手工检查：在公开局面上问一次，对照显示的依据，确认棋盘未动、游戏聊天没有新增；自行走一步，再打开询问。此入口独立于 Hub 网页面板，不向网页共享控制凭据。

**本地候选入口：** 在本目录 `cargo build --locked --offline` 后执行 `.\pack-local.ps1`，将现有二进制、控制脚本和 `LOCAL.md` 复制到新的 `target/local-candidate/`；不会打包凭据、存档或数据库。已有目录不会被覆盖，可用 `-Destination` 指定新目录。具备已有回环 Hub 配置后，在候选目录运行 `.\mot-companiond.exe start`；查看 `.\control.ps1 status`，退出 `.\control.ps1 stop`。候选默认只读且禁用长期记忆，详见 `LOCAL.md`。下文的无参数命令是原开发入口。

在本目录运行 `cargo build --locked --offline`（首次构建需要本机已有锁文件对应的 Cargo 包和 C 编译工具链；SQLite 使用 bundled 构建）。先启动自己的 Hub 和 Field Trials 游戏。在私有本地环境中设置：

| 变量 | 用途 |
|---|---|
| `MOT_CORE_ADDR` / `MOT_CORE_TOKEN` | 已验证 Hub 的数字回环地址 `IP:端口` 和 **Core** 凭据，不要给 Agent 传 Origin 或玩家管理权限。 |
| `MOT_COMPANION_TOKEN` | 另行生成的高熵控制令牌，至少 32 个 ASCII 非空白字符，例如 `[guid]::NewGuid().ToString('N')`。仅给受信任的本地玩家客户端。 |
| `MOT_LISTEN` | 默认 `127.0.0.1:37640`；拒绝非回环地址。自托管是运行在自己的机器，不是启动公网监听。 |
| `MOT_SLOT` | 默认 `slot-field-trials`；连接推箱子设为 `slot-sokoban`。 |
| `MOT_MEMORY_DB` | 可选，默认当前目录 `companion.sqlite`。持久使用请设置到本机用户专属、已有目录中的固定绝对路径。数据库未加密；目录 ACL、备份和磁盘加密由自托管者负责。 |
| `MOT_RANKER_ADDR` | 默认不设置。可选本机数字回环排序器；仅接受下述窄协议，不是云模型 URL。 |

运行 `.\target\debug\mot-companiond.exe`。在另一终端用相同控制令牌和地址（**不需要** Core 令牌）：

```powershell
.\control.ps1 open                       # 在独立玩家 Dashboard 同意 scope
$view = .\control.ps1 observe
$view.companion
$view.suggestion
# 如果不想采用当前建议，可选择以下命令（与 confirm 二选一）：
# .\control.ps1 decline -Ticket $view.suggestion.ticket
# 仅在玩家确实选中当前建议时执行下一行；若 Hub 提示，仍须独立批准
.\control.ps1 confirm -Ticket $view.suggestion.ticket
.\control.ps1 receipt                    # 仅在未决或未知时查询；不是重新提交
.\control.ps1 remember -Key style -Value quiet -Consent
.\control.ps1 memory
.\control.ps1 forget -Key style
.\control.ps1 close
```

单进程一次连接一局。连接后每 5 秒心跳并尝试拉取公开观察；也可主动 `observe`。自动观察只建议或发 `player_only` 陪伴消息，不执行游戏动作。不设置 LTM 也可玩；`close` 清空该局内存但不会删除玩家已同意保留的偏好。显式关闭会话后可停止进程。控制协议是单连接单行 UTF-8 JSON（≤4096 字节），返回 `ok/result` 或 `ok/error`；不提供 shell、网页、文件读取或现实工具。

## 两条互不授予权限的路径

- **游戏：** 从经玩家授权的 Core 会话获取能力表，按方法排序，用 path 依赖 `g2a-origin` 的 JCS / 域分隔 SHA-256 校验 `g2a.cap.v1`。这不是数字签名；传输身份来自已有 Bearer 鉴权。交集是冻结 scope、actor、ready grant、公开 `legal` 和 SDK 参数 schema。优先建议相邻回合中新出现的合法选择，否则选公开列表第一项，不保证最优解。玩家确认绑定一次性 ticket；提交前重新拉取并比较局面。Hub 要求确认时，仅匹配同一 session、queue 和 `g2a.confirm.v1` 摘要的真实事件才可原样续交。丢回执时只查询原队列，无自动重发、换 ID 或持久化重放。服务重启后不恢复未决动作；到玩家 Dashboard 核对。
- **陪伴：** STM 归当前 session/slot 所有，epoch 改变即换局，最多 16 个公开投影及互动提示类别。既不复制 `state` 字典，也不保留聊天原文。首次见面、相邻回合推进、公开 `lost/won` 对应不同提示及 `reason`；重复观察沉默，普通提示冷却 12 秒，关键结果可打断冷却。同一类连续提示换句式。`quiet` 压低普通提示，曾明确保存的共同胜利可在下局开场提起。消息注明模拟来源，不声称拥有真实感情。
- **LTM：** `namespace = digest(player_id, game_instance_id, slot_id)`，均取自 Hub 授权结果，不让客户端自报玩家身份。跨会话复用要求这三个标识保持稳定；更换游戏实例 ID 不会推断它们属于同一游戏。默认不创建 DB。每次新增或编辑均需明确的 `consent:true`；仅接受 `style=quiet/warm`、`milestone=shared_win/shared_retry`，共同经历还要求当前观察到对应结果。无后台自动抽取；每次读取 SQLite 的当前值，删除不从 STM 回填。未保存聊天、局面、动作文本或凭据。
- **可选模型：** 收到 `{"cue":"public_win","variants":2}` 这样的单行请求，只允许返回 `{"variant":0}` 或 `{"variant":1}`。不接受任意生成文本或动作。连接/读写受 180ms 总预算和回复长度上限约束；坏 JSON、超时、额外字段均使用本地句式。模型不接触身份、聊天、上下文原文或动作接口。

设计参考（未引入框架）：Letta *Memory blocks* 的容量边界；LangGraph *Memory overview* 的 thread / namespace 区分；Park 等 *Generative Agents*（2023）的近期性、相关性、重要性取舍。本实现把它们收窄为局内有界窗口、玩家/游戏隔离和按事件取用一条结构化事实，没有向量库、全量行为流或模型反思任务。

## 验证及边界

```powershell
cargo nextest run --offline --locked
.\tests\live.ps1 -ExplicitLoopback -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -SessionSwitch -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -Sokoban -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -Sokoban -CompleteLevel -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -Sokoban -PlayerDetour -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -Sokoban -AdviceLimits -Release $release -Godot $godot
.\tests\live.ps1 -ExplicitLoopback -Sokoban -LocalCandidate -Release $release -Godot $godot
```

`-Release` 指含 `Hub/intelligent-hub.exe` 与 `GodotDemo/{addons,scripts}` 的已构建包；`-Godot` 指本机编辑器 EXE。脚本只读这些文件，复制到本 crate 的 `target/live-*/`，使用新的临时身份、端口和用户目录；输出 `receipt.json`。显式模式以 Hub 支持的 CLI 传入一次性**测试**凭据（同机进程检查器在运行期间可能看见参数，勿使用真实凭据），使用真实 Godot SDK、局面、游戏效果和 Hub，测试宿主把游戏策略收紧为 `confirm`。玩家由**独立测试驱动**批准；Agent 拿不到该权限。去掉开关走原装桌面私有配对，绝不自动降级。

不加 `-SessionSwitch` 或 `-Sokoban` 时，原有 Field Trials 单步门槛不变：一个真实游戏效果、一个成功队列、游戏收到陪伴消息且从未创建记忆库。

**推箱子：** 玩家先在游戏中提交目标，让 `#20/player` 从 `staged` 变为 `ready`。每次观察和确认前，Agent 从 Hub 的 `state_brief.sokoban`（`sokoban/ascii-v1`）重新计算：只在当前授权允许的方向上，按公开墙、箱子和目标进行有界广度优先搜索。找到通往所有箱子就位的路径时，只建议第一步，不缓存或提交整条路线。Hub 限制读取频率时可按 `retry_after_ms` 重试一次只读 `context.pull`（最多等 10 秒），不因此重发动作。

无可证路线时，`suggestion` 为空，没有可确认的票据。`stop_reason` 区分非目标死角 `box_in_non_goal_corner`、公开棋盘搜索穷尽 `no_route_on_visible_board`、受许可方向限制 `no_route_with_permitted_directions` 和搜索预算不足 `search_budget_reached`（超过 8 箱或 8192 个状态）。预算不足不等于无解；游戏仍由玩家控制。

`(.\control.ps1 observe).advice_explanation` 用中文说明提示的依据或停止原因。棋盘不可读是 `public_board_unavailable`，不是无解；整份公开模块或回合信息缺失时直接报错，不填造步数。正常语音模式在一段持续无法建议的时期只向已授权玩家解释一次；重复观察不再说，安静模式也不插话。本地可用 `MOT_SOKOBAN_SEARCH_STATES` 收紧搜索上限（1–8192，默认 8192），不改变游戏规则或动作权限。

`-AdviceLimits` 在发布样例第二关把同一个 Agent 的预算固定为 32。玩家先主动问，再手动改变棋盘并再问，验证“预算不足 → 可给建议”；随后玩家用游戏自己的手动移动将箱子推入非目标死角，再问时得到不同解释。全程不确认任何动作；Godot 日志应有两次不同的解释、零远程移动。这个发布样例正常公开完整棋盘，实机未覆盖棋盘缺失；没有修改投影来冒充该情形。

`-CompleteLevel` 单独跑发布样例第一关。测试玩家不提供方向；每步独立确认当前票据和 Hub 队列。结束后才从 Godot 日志对账每个效果的方向、步数、唯一执行 ID 和终局；只允许一次玩家专属庆祝。每步的公开修订、建议原因和队列回执保存在 `target/live-*/receipt.json`。

`decline` 只丢弃当前未提交的建议，不是撤权，也不能取消已提交的队列。拒绝留在本会话内，不落盘；同一 epoch 和回合内即使修订变化也不会再给票据。玩家走下一步时不作普通进展评论。`-PlayerDetour` 在第一关先确认开局一步，然后拒绝下一条建议，经过自动观察后通过游戏原有的停止、手动移动和请求建议入口接回。仅在新棋盘且动作重新就绪时给出新建议，不自动执行。`receipt.json` 与 `game.log` 分别记录公开修订、失效票据检查以及实际的远程和手动步数。

`-Sokoban` 从 `$Release/GodotSokoban` 隔离启动两个内置关卡。它在第一局先验证手动模式无动作建议，再通过游戏的 `request_agent` 入口提交合成目标，由测试玩家分别批准 scope 和队列。Dashboard 撤销会话后，记忆读取、观察与确认均不能继续；撤销游戏授权**不是**删除记忆。独立重新授权后 `quiet` 跨 Agent 重启保留，`forget` 后重启读回 `null` 并恢复开场提示。第二局通过退出第一个 Godot、以 `G2A_SOKOBAN_LEVEL=2` 重启同一发布样例进入，不是原进程内换关。Hub 和末次 Agent 不重启，新 epoch 从零步开始，旧票据被拒。`game.log`、`level2.log` 的 `G2A_SOKOBAN_MOVE` 与玩家专属消息计数用于事后对账；两局分别只验一步，不是通关测试。

**2026-11-29，本机会话切换实测：** `-SessionSwitch` 保持同一个 Godot 和 Hub，在 `01-01` 的同一局内建立四个独立授权会话，不是四局游戏。A 移动一步，建议来自相邻公开观察；B 在同一 Agent、同一 epoch/rev 上接入，只能给出首帧建议，A 的票据不能触发动作。无同意写入被拒且无数据库，B 明确同意后保存 `quiet`。C 在新 Agent 进程中读回该偏好，开场沉默但仍给游戏建议；测试玩家再次确认后游戏以 `Lost` 结束，Godot 只收到一次简短安慰，没有复读。C 删除偏好，D 在第三个 Agent 进程中读回为空。删除的是记录，不承诺删除 SQLite 文件。每次运行的 `receipt.json` 包含进程、授权及跨会话证据；`game.stdout.log` 独立记录玩家专属消息标记与两次真实效果，不记录聊天原文。测试读取游戏结果仅用于事后对账，未作为选动作输入。

`quiet` 不说开场白或普通进展；只对亲眼观察到的胜负转换说一句简短的话，接入已结束的局不追发。不授予聊天权限时，无论游戏是否允许建议，均不生成、排序或发送陪伴措辞。模拟 Hub 的隔离回归与模拟排序器测试仍保留；本次实机使用无模型模式。

边界：Godot 在沙箱中报告 `Failed to read the root certificate store.`；验证的是已鉴权的本机回环 HTTP，不是 TLS。桌面自动配对曾因 `resolve desktop runtime directory: Access is denied.` 未通过；未改 ACL、真实存档或用户状态。未验证人工桌面体验、真人主观体验、真实模型、长期运行或公网部署。
# 第二段候选：Field Trials 的局内陪伴与待审学习

### 同一 EXE 的 Field Trials 验收索引（2026-11-29）

**下一步一起做什么：** 在 `next-step` 候选已明确授权的本地控制连接上发送 `{"op":"ask_next"}`（与其他控制请求相同的鉴权）。`choice` 是一条当前合法建议，`why` 说明公开依据，`reply` 是与已同意偏好相容的简短回应。没有合规建议时 `choice` 为 `null`，`why` 明确告知没有建议。局内静音不附陪伴语；退出会话后返回 `not_connected`。询问不生成可执行票据、不改变游戏状态，也不发送游戏聊天。`ask_retry` 仍只负责已审核经历的重试询问。

在本目录执行 `cargo nextest run --locked --offline --cargo-profile next-step`，使用下文相同的 `-Release`、`-Godot` 运行 `.\tests\live.ps1 -ExplicitLoopback -HealthyPair -NextStep`。该模式使用 `target/next-step/mot-companiond.exe` 和已通过正常授权验收的 `target/grant-check/intelligent-hub.exe`。`08-09` 两个公开阶段的问答及双 SHA 见 `target/live-d9a1d5c99dfc4154a61c3c98ee1a6e97/receipt.json`。

**新授权证明配套候选：正常路径实机通过。** 从仓库根目录构建，再用同一工作树的两份 `grant-check` EXE 运行；下列 `-Release` 仅提供既有 Godot SDK/样例资源，**不使用其中的 Hub**。旧 Hub 只返回租约，不能与新 Rust 候选配套。源码 Hub 使用回环 CLI，不支持发行包的 `-desktop`、`-stdin-control`。勿启用自动授权。

```powershell
Push-Location computation-core/rust
cargo build --locked --offline --profile grant-check --bin mot-companiond
Pop-Location
Push-Location intelligent-hub
$env:GOPROXY='off'; $env:GOTOOLCHAIN='local'
$env:GOCACHE=(Resolve-Path ../computation-core/rust/target).Path + '/go-grant-check'
go build -o ../computation-core/rust/target/grant-check/intelligent-hub.exe ./cmd/intelligent-hub
Pop-Location
Push-Location computation-core/rust
.\tests\live.ps1 -ExplicitLoopback -HealthyPair `
  -Release 'C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4' `
  -Godot 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
Pop-Location
```

回执 `target/live-7a5e6bdc9fba416aa7c68237e5251499/receipt.json` 记录双 SHA。真实 headless Godot `01-01`、单一明确授权：开局提示，线路中断 6 秒后同一会话恢复（rev 1→1，不重发），玩家手动两步，审核前无库、批准后读到 `shared_retry`、删除后为空。无远程动作。未运行旧 Hub 重启或授权拒绝场景。Agent、游戏与线路夹具退出 0；所有客户端退出后才终止脚本自己的源码 Hub，`-1` 是清理退出码，不是重启或优雅关闭验收。

下表保留的是旧二进制的实测结果，不是修复后的联调结论。`grant-check` 要求 Hub 心跳明确返回 `state=active`、`ready=true`、匹配本次授权的 `scope_digest` 和未过期租约；不尝试 `session.resume` 或自动授权。短暂传输失败时 `health.authorized=false`、`session=unverified`，恢复后必须重新核验同一授权；无效证明会清除本地会话，不会删除已同意的记忆。拒绝判定仅由合成状态回归覆盖。

`companion`、`player-hint`、`scene-recall` 的 Cargo 配置均只继承 `dev`；磁盘上的历次构建并非相同字节。以下四条均使用 `target/scene-recall/mot-companiond.exe`，每次启动前校验 SHA-256 `6479D378269A51E7CAA881F940D462E03BA22DAECD983BA1A3E3622A05DC0480`。不复制或覆盖旧包。在本目录分别运行：

```powershell
cargo nextest run --locked --offline --cargo-profile scene-recall
$p = @{ ExplicitLoopback=$true; UnifiedCandidate=$true
    Release='C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4'
    Godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe' }
.\tests\live.ps1 @p -PlayerHint
.\tests\live.ps1 @p -LossRejoin -ReviewedLearning -SceneRecall
.\tests\live.ps1 @p -ResidentRecovery
.\tests\live.ps1 @p -LedgerCrash
```

离线 24/24。实机为专用回环 Hub、headless Godot、合成玩家，无模型。回执均位于下列目录的 `receipt.json`：

| 场景 | 结果与边界 | 目录 |
|---|---|---|
| 玩家提示与常驻静默 | 通过。未拒绝、未静音时等待 16.027 秒，tick 0→3，turn 0、rev 1 不变；整局仅首次发言，零远程动作。 | `target/live-55424e3bee79422c98449a3212b749fe` |
| 审核、撤权与删除 | 通过。授权重启后只读到已批准经历；quiet 不提，取消 quiet 后可询问；删除后立即及再次重启均不提。 | `target/live-42f5219b8b0d471a91d15da0913aaa3c` |
| Core 线路中断 | 通过。同授权恢复；撤权后须新批准。一次明确批准的动作，无动作或消息重放。 | `target/live-08afadb2387b4a5da8dc187e64146662` |
| Hub 进程异常重启 | **未通过**。同一显式 ledger 恢复取消、完成及未决队列；旧会话为 `disconnected_grace`，`observe` 被拒，`memory` 却返回，health 仍报 `authorized`。未尝试旧授权写入，没有重放；本项不是掉电测试。 | `target/live-6a9d8219dd5c44d7ac54b3ffd4a47386` |

**跨局重试询问（独立 `scene-recall` 候选）：** 经鉴权的本地玩家控制请求 `{"op":"ask_retry"}` 返回 `{"reply":"…"}` 或 `{"reply":null}`，不向游戏发聊天或动作。审核卡显示公开关卡编号；只有明确批准，才把编号、来源 epoch 和固定经历类型一起写入既有单条 `milestone`。不同玩家、游戏、关卡，或非后续局均不引用；旧的无场景记录不推断为匹配。安静偏好或局内静音也不引用。`forget` 删除 `milestone` 后下次询问立即生效，不保留回答缓存。

复跑：`cargo nextest run --locked --offline --cargo-profile scene-recall`；真实 Field Trials 使用 `tests/live.ps1 -ExplicitLoopback -LossRejoin -ReviewedLearning -SceneRecall`，传入原 `-Release`、`-Godot`。这是玩家控制端问答，不是 Godot 内新增的聊天按钮。

**玩家建议切片（独立 EXE）：** `cargo nextest run --offline --locked --cargo-profile player-hint`
生成 `target/player-hint/mot-companiond.exe`，不覆盖 `target/companion`。
`tests/live.ps1 -ExplicitLoopback -PlayerHint`（传入原 `-Release`、`-Godot`）运行同一游戏的「山站绳降」。
建议卡解释当前合法选项和不确定性；主动消息复用现有玩家专属通道，显示在 Godot 标签中。
同一会话、同一局第二次拒绝后，接下来两个回合不出卡也不催促；之后可再查看可选建议，局内静音仍禁止主动发言。

**常驻恢复验收：** `tests/live.ps1 -ExplicitLoopback -ResidentRecovery`（仍需传 `-Release`、`-Godot`）。
测试专用 TCP 开关只切断 Agent 到专用 Hub 的 Core 线路，不修改游戏、认证或转发内容。
`health.lifecycle` 区分 `idle`、`active`、`unsupported`、`fault` 和 `grant_lost`；
`session` 表示本次授权检查，`last_tick` 与 `tick_count` 表示后台循环，不是游戏步数。
授权仍有效时，线路恢复后下一个后台周期恢复观察；授权已失效时，后台空闲，只有显式 `open`
并取得 Hub 批准才会恢复。在同一进程撤权后重新加入，首个公开帧仅作为基准，不补发欢迎消息。
`unsupported` 只提供本地诊断，不向 Hub 申请其他游戏的能力。此项不验证 Hub 崩溃、跨进程恢复或自动授权。

在本目录运行 `cargo nextest run --locked --offline --cargo-profile companion`。
独立二进制在 `target/companion/mot-companiond.exe`；不要用 `pack-local.ps1` 替换旧候选。
真实回归在已有 Field Trials 命令上使用 `-ExplicitLoopback -LossRejoin -ReviewedLearning`。
不加 `-ReviewedLearning` 仍测试原 SHA 固定的 debug 版。

以下是经本地控制 token 鉴权的操作，不是新增 Hub 或游戏能力：

- `observe` 对可陪伴的回合游戏返回相对于上次已接受公开帧的 `delta`。`unchanged` 不重播；`public_refresh` 不代表走了一步。历史最多 16 帧，不写盘。`mute_round` 让当前会话在当前 epoch 不再主动说话，不影响建议，也不执行建议。
- 打开显式同意记忆时，亲历 `Playing → Won/Lost` 才产生一张内存卡。`review_learning` 返回 `proposal` 或 `null`；收到卡片后由玩家调用 `decide_learning`，带原 `ticket` 和布尔 `approved`。拒绝不写库；同意只保存白名单 `milestone`。卡片本身不持久化，重复决定无效。`forget` 指定 `key=milestone` 可撤回；不能用旧票恢复。
- `health` 不输出帧、记忆或身份。`authorized` 表示当次心跳成功；`unverified` 不代表有权读缓存；`needs_grant` 需重新 `open`。暂时断线时后台只按既有周期重试心跳，成功后重新拉公开帧。没有自动重新授权、后台批准、动作重放或跨进程队列恢复。Hub 会话撤权不是删除已明确保存的事实。
- `mood::CompanionModel` 只接收公开提示类别并可选返回固定短句的序号。默认没有模型；内置 `Ranker` 只支持回环。进程内自定义实现是受信代码，不是隔离第三方插件的沙箱。
