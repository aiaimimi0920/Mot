# G2A 第一版三件套（Windows x64）

这是一套本机开发预览，不是公开互联网部署包。协议版本保持 `0.0.1`。
三者独立运行：游戏拥有世界状态；Hub 管理权限和队列；Agent 规划行动。

## 交付物与启动顺序

1. **独立智能枢纽**：双击 `Hub/intelligent-hub.exe`。
   桌面模式只监听随机本机回环端口，并打开玩家审批页面。
   保持此窗口运行；不要把开发参数中的自动批准选项用于实际试玩。
2. **Godot 插件**：将 `godot-plugin-v0.0.1.zip` 解压到你的项目根，
   得到 `addons/g2a_origin`，在项目设置的插件页启用。
   首次体验可直接用 **Godot 4.6** 导入 `GodotDemo/project.godot`，运行主场景。
   插件只提供协议接入；你的游戏仍须声明能力、状态和执行回调，不能自动控制任意游戏。
3. **独立智能体**：双击 `g2a-agent/g2a-agent.exe`。
   不需要安装 Python；必须保留同目录 `_internal`，不能只拷贝 exe。
   默认槽位为 `slot-godot-demo`。选择参考规则模式并连接，再到 Hub 玩家审批页批准本次范围。
   未批准不会执行。智能体本身没有自动审批权限。

默认发现文件位于 `%LOCALAPPDATA%\G2A\hub.runtime.json`，
私有配对文件为同一路径加 `.pairing.json`，包含本次本机随机凭据。
不要分享配对文件、数据库或运行目录。它不是不同 Windows 账户/恶意本机进程之间的沙箱。
桌面模式将本机进程视为受信方：Dashboard 的跨源防护不阻止其他本机程序操作审批页。
所有运行数据必须位于本机 C:；可用各进程的 `G2A_HUB_RUNTIME_FILE` 指向独占路径隔离测试，
不可把这些热文件放到 NAS 或网络盘。

## 可观察试玩

- 游戏显示连接成功后，在智能体连接并获批的状态下点击“打开右侧宝箱”：
  伙伴先靠近，再开箱，金币 **500 → 550**，宝箱变为已打开。
- 触发工坊缺木材事件：查看 Hub 的整队审批，批准后采购 20 木材并恢复生产；
  金币 **550 → 510**，木材用于生产后为 **0**。拒绝时不得产生采购。
  拒绝后同目标有约 **60 秒冷却**；期间新玩家命令也不会绕过它，Agent 显示剩余等待时间。
  等待冷却结束后再次点击工坊按钮，才会产生新的审批；不会自动重发采购。
- 查看 Agent 日志的会话、计划及队列回执，对照游戏实际状态，不以“请求已发送”当完成。
- 关闭顺序：**Agent 停止并确认关闭会话 → 游戏退出并报告离线 → Hub `Ctrl+C`**。
  未确认关闭、超时或强制终止会明确报错，不能当作优雅退出。

## 智能体模式

- **参考规则**：确定性的演示规划器，仅覆盖配套示例动作；不是大模型。
- **LLM**：填写兼容 `/chat/completions` 的地址、模型和 API Key。
  远程地址要求 HTTPS / TLS 1.3，本机模型服务可用 loopback HTTP。
  请求会发送当前获准上下文与能力说明，可能产生供应商费用；
  只有你主动选择并连接此模式才调用模型。密钥不写入日志或发行包。
  模型失败或输出不合契约时必须报告错误，不以静默规则回退冒充模型成功。
  桌面 LLM 模式仅在收到玩家目标或已有未完成目标时调用模型，普通状态刷新不自行规划。
  一条目标启动“短批规划 → 实际执行结算 → 重新观察 → 修正”的持续循环；
  跨轮携带简短计划摘要和真实动作结果，不会将摘要当成已发生事实。
  默认每个目标最多 12 次规划、每批 8 步、总计 96 步，600 秒后禁止新规划/提交。
  正在等待的网络请求仍受自身有限超时约束，因此退出时间可能晚于目标期限。
  模型说 `completed` 后仍会读取执行后的状态，再做一次无动作验证；
  日志 `completion_claimed` 仅是模型判断，真正成功以游戏状态和独立验收为准。
  玩家拒绝、取消、撤权和预算耗尽不会自行重新启动目标；新目标必须由玩家发出。
  模型网络 I/O 等待默认 60 秒，命令行可用 `--llm-timeout` 设置 1–120 秒；
  不是整个任务的墙钟期限，超时不自动重试推理。
- 本机验收不代表已验证你的供应商账号、付费模型或生产网络。

## 推箱子开发流程示例

1. 启动独立 Hub，用 Godot 4.6 导入并运行 `GodotSokoban/project.godot`。
2. 启动独立 Agent，槽位改为 **`slot-sokoban`**，选择参考规则并连接；
   到 Hub 页面批准范围。
3. 在游戏指令框输入“请把所有箱子推到目标点，完成推箱子关卡”，请求 Agent 执行。
   Agent 从公开棋盘进行有界 BFS 搜索，不读取关卡答案；只通过 Hub 调用移动一格，
   游戏独立校验墙壁、箱子碰撞及胜利条件。
4. 等待所有箱子进入目标点，并核对 Agent 的 `completed` 回执。
   求解中禁用手动移动，紧急停止优先取消本地待执行动作；未确认的请求不要重发。
5. 默认第一关；启动游戏进程时设置 `G2A_SOKOBAN_LEVEL=2` 可体验第二关。
   换关请先按正常顺序关闭 Agent 和游戏，再重开；无需重启 Hub。

参考模式验证的是游戏开发接入流程及独立 Agent 的实际算法规划，不是自然语言大模型评测。
`scripts/verify_sokoban_delivery.py` 使用发行包跑两关，按真实队列方向独立重放规则，
比较游戏、Hub、Agent 三端证据，并输出 `sokoban-verification-receipt.json`。
真实通用 LLM 验收可添加 `--llm-url http://127.0.0.1:<网关端口>/v1 --llm-model <已授权模型ID>`，
密钥仅通过环境变量 `G2A_LLM_API_KEY` 传入，不放命令行。验收只发送“帮我完成推箱子”、
当前棋盘和通用能力契约，没有代码工具、答案提示或 BFS 回退。
测试记录器原样转发模型请求/响应并独立核对实际动作，输出另一个
`sokoban-llm-verification-*.json`，不会覆盖参考规则验收收据。

## 三阶魔方游戏

1. 启动独立 Hub，用 Godot 4.6 导入并运行 `GodotCube/project.godot`。
2. Agent 槽位设为 **`slot-cube`**，选择 **LLM**，填写模型地址、模型 ID 和密钥；
   连接后到 Hub 页面批准范围。参考规则模式没有魔方求解器。
   请求配置默认 `standard`（带 `temperature` 与 JSON mode）；若模型/网关不兼容，
   可显式选择 `minimal`，仅省略这两个可选参数。JSON 解析、动作权限和预算校验不变，
   不会在失败后自动切换配置、重发推理或回退解法。CLI 对应 `--llm-request-profile minimal`。
   CLI 可用 `--llm-timeout 120` 调整单次等待（默认 60 秒，上限 120 秒）；
   不增加每目标 12 轮、96 步或 600 秒的新工作预算。
3. 游戏中输入 **“复原魔方”**，点击交给 Agent。模型只获取六面贴纸、单步转面能力和
   通用协议，不获取打乱历史或答案；游戏没有远端 `solve`、重置或直接写状态能力。
4. 每次动作只旋转一个面；`U/R/F/D/L/B` 分别代表上/右/前/下/左/后。
   无后缀为面对该面的顺时针 90 度，`'` 为逆时针，`2` 为 180 度。
   画面同时显示立体示意和完整六面展开图，可在 Agent 未接管时手动转动。
5. 默认关卡 1 是一转校验；启动游戏前设 `G2A_CUBE_LEVEL=2` 为四转非交换打乱，
   `G2A_CUBE_LEVEL=3` 为二十转打乱。这些是完整三阶规则下的不同难度，不是不同阶数。
   启动时的打乱次数不计入 Agent 执行步数。换关先关闭 Agent 与游戏，再重开。

以游戏实际 **六面复原** 为成功，不能把模型自称完成或队列 `completed` 当成复原。
桌面 Agent 已支持多阶段自动续规划和执行后复核，复杂打乱仍可能超出模型能力，
不会偷偷回退求解算法。游戏中的紧急停止立即取消本地动作；
Agent 窗口的停止先禁止新动作，等待当前请求结束，再确认 Hub 会话关闭。
二者不同，不能把 Agent 按钮理解为已即时取消远端在途动作。

`scripts/verify_cube_delivery.py --release <目录> --godot <Godot.exe>
--llm-url http://127.0.0.1:<端口>/v1 --llm-model <模型ID>` 使用真实三进程逐关实测，
密钥通过 `G2A_LLM_API_KEY` 传入。每局成功或失败均写入独立
`cube-llm-verification-*.json`，保留实际动作和最终状态，不覆盖或过滤失败关卡。
独立测试重放仅用于核验旋转，不用于给 Agent 求解；审批仍是隔离自动化夹具。
多轮验收按目标、规划轮次和队列身份逐项关联真实模型调用及执行后的新状态，
不会在第一条队列 `completed` 时提前结束，也不会隐藏零动作、失败或耗尽预算的轮次。

只验源码中的魔方规则，不启动 Hub、Agent 或模型时，从 Mot 根目录运行：

```powershell
python scripts/tests/verify_cube_rule_trace.py --godot <本机Godot.exe>
python -m unittest discover -s scripts/tests -p "test_cube*.py"
```

第一条命令运行 Godot 的 `cube_regressions.gd`，再从固定中心色的复原盘面出发，用独立条带算法按夹具实际输出的转动逐步核对 100 个六面快照。中途不一致即报步号，即使终盘相同也不通过。它验证游戏规则，不是发行包或模型复原验收。

要验**包里的规则**而不是工作树源码，从 Mot 根目录运行：

```powershell
python scripts/tests/verify_cube_rule_trace.py --release release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4 --godot <本机Godot.exe>
```

需要该目录中的 `release-manifest.json`、`godot-cube-v0.0.1.zip` 和 `corresponding-source.zip`。脚本核对两个 zip 的 SHA256，在新的 `build/cube-rules-*/` 里解出游戏，仅从同版源码包补入规则夹具，不依赖已有导入缓存，也不修改发行目录。运行的是真实 headless Godot 进程；转动由固定种子夹具给出，没有模拟或真实规划器，也不验证 Hub、Agent、审批或主场景联机。

## 构建与回归

```powershell
python -m venv .venv-release
.\.venv-release\Scripts\python.exe -m pip install -r scripts/requirements-release.txt
python scripts/build_desktop_release.py
python scripts/verify_desktop_delivery.py --release <新生成的目录> --godot <本机Godot.exe>
python scripts/verify_sokoban_delivery.py --release <新生成的目录> --godot <本机Godot.exe>
```

构建只生成当前 Windows 三件套，不重复编译全部语言/平台。
验收使用发行包内真实 Hub/Agent 和从包中取出的 Godot 插件，独占动态端口、凭据和数据目录。
测试驱动中的审批属于自动化夹具，不能冒充玩家人工试玩。
`release-manifest.json` 记录源码与产物 SHA256；`verification-receipt.json` 记录通过项或失败项。

源码及组件许可证随包提供。当前二进制未做代码签名，Windows 可能显示来源提示；
只运行你信任并核对过摘要的本地构建。Unity、Unreal 和跨机部署不是本次三件套验收范围。
