# G2A 全语言实现审计

审查日期：2026-11-27。标准依据为 `G2A/docs/standard/` 的 **V0.0.1**
双语主规范和伪代码；子模块固定提交为 `a11e4a36bca304db0d23d5cc1ef637920548045f`。
不使用历史 r71/`0.1.0-dev` 代替当前契约；没有升级 wire 版本、commit、push 或公开发布。
已生成并验证本机 Windows 开发预览三件套，产物与验收边界见下文。

## 范围与完成口径

本轮按语言分片读取生产实现、调用点、配置和已有测试，并集中执行回归。
覆盖当前三层实现的 **7 种语言**：

| 层 | 审查目录 | 重点路径 |
| --- | --- | --- |
| Origin / Python | `interaction-origin/python/` | 同步与 asyncio SDK、HTTP/出站执行流、执行/取消、schema、JCS、示例宿主 |
| Origin / TypeScript | `interaction-origin/typescript/` | 实际 npm 导出、同步队列、执行账本、fetch SSE、Web 示例调用 |
| Origin / C# | `interaction-origin/csharp/` | SDK、HTTP/SSE、dispatcher、Unity bridge/token 生命周期 |
| Origin / C++17 | `interaction-origin/cpp/` | header-only SDK、JSON/HTTP、listener 生命周期、CMake、Unreal 适配 |
| Origin / Rust | `interaction-origin/rust/` | 状态锁与回调、同步事务、HTTP/SSE、取消、JCS/SHA256 |
| Origin / GDScript | `interaction-origin/gdscript/` | addon、demo 镜像、HTTP 队列、schema、JCS、游戏动作取消 |
| Hub / Go | `intelligent-hub/` | 授权/限流、队列与审批、状态同步、账本、HTTP/WS、Relay、可信页面 |
| Core / Python | `computation-core/src/g2a_core/` | sync/async SDK、规划器、Memory/SQLite、Relay、MCP、CLI/workbench/playground |
| Core / TypeScript、Go、C# | 对应 `computation-core/` 子目录 | 提交恢复、流重连、记忆披露、LLM/schema、网络边界、JCS |

“全语言审计”指上述语言实现均已审查并留下回归与限制记录，
不等于每个 API 都完全符合完整标准、穷尽所有并发交错或已获第三方互操作认证。
旧 `G2A` 实验实现、MotGUI/MotPlugin 历史装配及发行平台矩阵不属于本轮改造范围。

## 修复汇总

### 执行与同步

- Origin 执行前的 slot/epoch/kind/schema/权限错误与已受理的业务结果分开；
  HTTP 错误回显 `request_id`，效果已发生但同步失败不能伪装成 `not_accepted`。
- 修复动作/聊天重复调用及取消迟到路径；部分语言增加 payload 冲突检测与取消 tombstone。
  回调异常/取消不确定性不允许自动重新执行副作用。
- full/delta 失败不推进已确认 revision、不丢结算；保留发送期间新到的结算。
  TypeScript 串行化同步，Python/C# 使用非阻塞门禁避免网络锁与游戏线程死锁，
  C++/Rust 修复同步重入/并发提交；epoch 首帧必须 full。
- Rust 回调移出状态锁；C++ listener worker 由宿主管理并 shutdown/join；
  Unity 区分 Pending/Running/Cancelled，超时不留下迟到执行，正在运行的效果不能伪造为未执行。
- Godot 保留发送失败队列；只自动重试同步/能力等可恢复操作，
  `origin.player_event` 未决必须交应用对账，不能自动重放玩家副作用。

### Hub 与 Core

- Hub 队列 admission 与 slot 互斥同事务，逐步重验权限/策略；
  `real_money` 不得覆盖 `prohibit`。等待 readiness 的轮询不再每 25ms 重写账本。
- 授权审批提交时复验能力摘要、allowlist 和授权状态；队列审批校验席位、摘要、指纹，
  事务提交后才通知。落盘失败传播，不能假成功或重复推送。
- 空/不可读/非法账本 fail-closed；拒绝 null 记录。sync 拒绝旧 rev 和新 epoch 的 delta。
- HTTP 与 stream 共用执行回执校验：version/request/execution/state/acceptance 必须一致；
  错绑回执保留原 execution 的 `outcome_unknown`，`queue.query` 不伪造失败终态。
- Core resume 失败不打开 replay；暂停最终提交门禁；`stale_context` 返回原队列错误，
  不再将后继队列回执冒充原队列结果；收据核验 `queue_id`。
- 同步 Python Core 不再吞掉 `resource_limit`；桌面 Agent 显示真实 429 和冷却信息，
  不自动重发。Hub 失败事务的 `Clone` 保留 `nil` / 空数组区别，避免拒绝回滚将
  `targets: []` 污染为 `null`；出站投影将无目标能力表示为数组，权限过滤不变。
- Memory 显式 token→player 身份、同游戏来源隔离、空导入选择不扩大成全选；
  SQLite compaction 在失败时回滚。未知 game 来源按 fail-closed，不编造来源映射。
- Python/Go WS 修复分片、控制帧及协议拒绝；Python planner 内部 `TypeError`
  不再触发二次调用；Go/Python LLM 非 2xx/非法 JSON 拒绝。
- Relay 以 `(hub_id, session_id)` 隔离事件，失败不推进 cursor；
  公开 Relay 入口必须配置独立 Core token，Relay token 不能代替 Core 身份。
- 可信页面/MCP/Playground 收紧 Origin、Content-Type 和请求结构；
  workbench 通过实际 Dashboard nonce 发送 CSRF header，不撤销安全策略迁就旧夹具。

### 出站网络与未知结果

- Python Core HTTP/SSE/同步及异步 WS、LLM、Memory 在实际连接时解析一次，
  校验全部 DNS 候选后只拨数字地址；新连接重新校验，TLS 最低 1.3，保留原 hostname/SNI/Host。
- loopback 开发豁免限本地名称或原生/IPv4-mapped loopback literal；
  远端域名解析回环不获豁免，6to4/NAT64/Teredo 不借嵌入地址绕过。
  SSE 不使用环境代理、不跟随重定向。异步拨号/握手超时或取消会关闭未交接 socket。
- Core 仅 `queue.query`/`context.pull`、Memory 仅 GET 可在断连后有界重试；
  非幂等请求发送后响应丢失返回 `outcome_unknown`，不盲重发。
  LLM POST 不重放，保留既有 fallback 契约。
- 新增 28 项网络专项测试（同步 13、异步 7、SSRF 8），含实际 loopback stream；
  DNS 重绑定及 TLS 参数以受控注入验证，不冒充公网 TLS/生产网络验收。

### JCS、结构与交付

- 每个语言的 JCS 实现加入相同的 24 个 RFC 8785 Appendix B 有限 binary64 向量，
  核验精确文本和解析回读；包含次正规、阈值、近整数、UTF-16 排序及非法输入边界。
- 实测发现并修复 Rust 等距舍入选奇数尾数、Godot 十进制解析精度误差；
  使用通用精确算法，不针对某个向量硬编码。
- TypeScript 两包均由源码生成 ESM 与 `.d.ts`；`index.mjs` 只重导出。
  构建/打包前生成，消除 src 与手写 runtime 漂移；只新增固定版本开发依赖，
  未升级全局 CLI、未增加运行时依赖。
- 拆出 Origin 的同步、schema、model、transport 职责，Hub 拆出 queue/chat/回执模块；
  不声称已完成所有历史大文件的架构治理。

## 本地证据

以下为本机自动化证据；未变输入复用已通过结果，修改路径补充定向或全套回归。
Go 计数含子测试，不能与其他框架数量直接相加。

| 实现 | 验证 | 结果 |
| --- | --- | --- |
| Hub Go | `go test -p 3 -json ./...`，11 packages；发行 EXE 构建 | 151 tests PASS；1 项目录 symlink 测试 SKIP，8 个含测试包通过、3 包无测试 |
| Origin Python | `python -m unittest discover -s python/tests -v` | PASS，20 tests |
| Origin TypeScript | `npm run build` + `npm test`，包含真实 loopback SSE 重连 | PASS |
| Origin C# | `dotnet run --project csharp/G2A.InteractionOrigin.SelfTest` | PASS |
| Origin C++17 | `g++ -std=c++17 -O2 -Wall -Wextra -Werror ... -lws2_32` + SelfTest | PASS |
| Origin Rust | `cargo test --lib` | PASS，18 tests |
| Origin GDScript | Godot 4.6 headless `engine_regressions.gd`、`pairing_regressions.gd` | PASS，106 + 43 checks |
| Unity dispatcher | `Tests~/Dispatcher.SelfTest`（.NET 8 纯逻辑） | PASS |
| Core TypeScript | build、SSE 恢复、边界、实际 ESM 三层 E2E | PASS |
| Core C# | SelfTest，含真实 loopback SSE/WS 与三层 E2E | PASS |
| Core Go | `go test ./...`，含三层 E2E | PASS，35 tests |
| Core Python | 全套 `unittest discover`，含网络专项与三层 E2E | PASS，105 tests，142.678s；随后仅修改错误文案并增加回归，桌面定向 19 tests PASS |
| 验证入口 | `python -m unittest discover -s scripts/tests -v` | PASS，9 tests |
| Windows 三件套发行包 | `scripts/verify_desktop_delivery.py` 对 r4 解包实跑 | PASS，11 项流程检查，强制清理 0 |

最终静态门禁：256 个变更/新增文本文件通过 UTF-8 无 BOM 检查，其中 48 个 Python
文件 AST 解析通过；`git diff --check`、Rust `cargo fmt --all --check` 通过。
Godot addon 与 demo 的 `.gd`/`.cfg` 集合及内容一致（保留引擎生成 `.uid`），
两个 TypeScript 包的生成物齐全且不早于源码。

Godot 必须等待 GUI 子系统进程并读 stderr；退出码 0 不能单独作为通过证据。
本次最初 import 有 parser 错、103 项时有一项数字回读失败，修复后 106 项通过。
最终 stderr 的 `ERR_UNCONFIGURED` 是特意对树外 `HTTPRequest` 注入失败的测试，
不是漏报正常路径的脚本编译错误。

Core Python 首轮 58 项出现 10 项失败：实际安全边界改变使旧匿名 Dashboard/NAT
夹具失效，以及 Godot 自动 `.uid` 不应参与源码镜像集合。修改真实 workbench 与夹具，
不回退鉴权；有效但不属本会话的 token 测 403，未知 token 测 401。
补齐网络边界后，86 项全套通过。桌面交付阶段的最终全套日志为
`build/core-r3-tests.log`，105 项通过；此前 `build/core-first-delivery-tests.log`
保留过一次并行编辑导致 Godot 镜像瞬时不一致的失败，不应把该旧日志称为全绿。
这些检查不是长期运行无资源泄漏的证明。

Hub 最终日志为 `build/hub-r4-tests.jsonl`。目录别名锁测试因本机无法创建 directory
symlink 而跳过；不同 runtime 共享同一 ledger 的普通路径锁测试已通过，不能把它
扩大为符号链接路径实测通过。

复跑入口：

```powershell
# 两个 TypeScript 包先各自 npm ci；所有依赖、缓存和临时文件放本机 C:
python scripts/verify_v0_0_1_all.py --godot <本机Godot可执行文件>
# 明确排除 Godot 时，不得称全语言验证：
python scripts/verify_v0_0_1_all.py --skip-godot
```

脚本已增加源码构建与 Godot 日志/成功标记核验；本轮按上表逐项集中执行，
不为一键命令的展示重复重建全矩阵。通用全平台发行矩阵没有构建；
Windows 首版三件套由独立入口生成并实测，未替换常驻服务。

## 首版三件套交付闭环

首批通过自动化交付验收的目录（后续推箱子与 LLM 交付见下文）：

`release-artifacts/desktop-v0.0.1-20261127-r4`

- **Hub**：`Hub/intelligent-hub.exe`；双击进入桌面模式，随机 loopback 端口和独立凭据，
  玩家 Dashboard 审批。Windows 配对文件 DACL 已实际读回；runtime / ledger 生命周期锁、
  SSE 排空及关闭错误传播有回归。
- **Godot 插件与可玩示例**：`godot-plugin-v0.0.1.zip`、`GodotDemo/project.godot`。
  空项目启用插件与示例导入均通过；Ready 必须等 capabilities、full sync、online presence
  三次真实 ACK。同 Hub 重开使用持久化递增 epoch；通信失败时保留本地紧急停止。
- **独立 Agent**：`g2a-agent/g2a-agent.exe`，随包带运行时，无需另装 Python，
  不能丢弃同目录 `_internal`。GUI 与 headless 共用控制器；参考规则和显式 LLM 模式分离，
  LLM 出错不静默回退，Agent 没有自动审批权限。

发行包已从 zip 解压，使用包内 Hub / Agent 二进制和 Godot addon，测试驱动也从同包
`corresponding-source.zip` 取出，未拿工作树程序冒充发行包。实测：

1. 延迟 9 秒批准范围前没有会话执行，批准后成功连接。
2. 生产场景按钮处理链触发移动、开箱，实际金币 `500 → 550`。
3. 拒绝采购得到 `cancelled` 且不扣款；立即重试显示真实 429；等待真实约 60 秒后
   新玩家命令重新审批，采购一次并恢复生产，金币 `550 → 510`、木材 `0`。
4. Agent 收到终态收据，Hub ledger 独立读回三个队列为 `completed/cancelled/completed`。
5. Agent 确认会话关闭，Godot 确认离线；同一 Hub 下重开游戏 epoch 增加并重新上线。
6. 保持 Dashboard SSE 打开时停止 Hub，正常退出、端口关闭、发现文件清理；
   默认发现文件前后不变，`forced_cleanup_pids` 为空。

收据：发行目录中的 `verification-receipt.json`，状态 **passed**。
运行证据目录：`build/desktop-verification/run-b_qah4un`。
`release-manifest.json` 的 SHA256：

`926238ade46fc3ac81eb29de20694919634b3900360bc33e447adb08a6b62e90`

165 个归档源码文件与当前工作树逐项摘要一致；产物摘要已验证。源码、组件许可证及
`使用说明.md` 随包提供。前面的 `first`、`r2`、`r3` 候选包保留失败收据，不是交付版；
没有通过修改冷却、绕过审批或放松 Core 类型校验使验收变绿。

审批是隔离自动化夹具，按钮通过生产场景信号触发，不是原生鼠标点击。早期 GUI 夹具
仅观察到 Agent 首屏；完整点击流程未完成，超时后只清理了夹具自有进程，该 GUI
生命周期收据为 failed，不能当作人工试玩或优雅退出成功。该批未验外部真实 LLM；
后续实测见下文。跨机与生产部署仍未验收；当前是未签名的本机开发预览包。

## 推箱子开发流程闭环（2026-11-27）

新增交付包：`release-artifacts/desktop-v0.0.1-20261127-sokoban`，保留原包不覆盖。
新增 `GodotSokoban/project.godot` 为默认推箱子入口；Hub 与 Agent 仍是独立 EXE。
游戏只实现规则、状态、界面和唯一 `sokoban_move` 持续动作，Agent 根据实际 ASCII
棋盘进行有界 BFS：最多 16×16、50,000 状态、32 步，只提交完整解，不持有关卡答案。
手动与 Agent 操作互斥；无玩家命令不执行，仍须 Hub 范围授权。

使用发行 zip 内的插件、游戏、Hub、Agent 及源码归档内驱动，实测：

| 关卡 | 移动 / 推箱 | 队列 | 真实终态 |
| --- | --- | --- | --- |
| 1 | 6 / 2 | `Q-08f8b73e0650` | `completed`，两个箱子均在目标，`won=true` |
| 2 | 7 / 3 | `Q-0f9f218db466` | `completed`，两个箱子均在目标，`won=true` |

每关从生产指令框和按钮提交一次命令；提交本身不改变棋盘。逐步生产移动记录与队列
一一对应，独立规则重放与游戏终局一致，Hub 投影读回一致。关闭会话后再次核对只有
原队列；两关共用同一 Hub，第二关 epoch 增加。Agent 会话关闭、Godot 离线 ACK、
Hub SSE 排空/端口关闭全部通过，强制清理进程为 0，默认发现文件不变。

证据：发行目录 `sokoban-verification-receipt.json` 与 `verification-receipt.json`
均为 **passed**；后者是对原开箱/采购/拒绝/60 秒冷却/退出流程的重新验收，11 项通过。
运行日志分别为 `build/desktop-verification/sokoban-lf6_5olg` 和
`build/desktop-verification/run-zkfrn5_z`。
本批 Python Core 全量 115 项（含新 planner 9 项）、Godot 推箱子回归 35 项、
交付脚本测试 14 项通过。185 个归档源码文件与当前源码摘要一致，13 个发行插件文件
与游戏内插件逐字节一致，默认入口与所有产物摘要已核对。

本包 `release-manifest.json` SHA256：
`403e93056403a27b5cbf599ad4651757ffa8c98f9ca667a1a42aaa148956b3df`。

这是 **真实 Godot 无界面进程 + 独立 Hub + 独立 Agent 的自动化开发链路验收**，
不是外部 LLM 评测或人工键鼠试玩。审批由隔离测试夹具完成；不确定玩家请求不自动重放，
故障重连和完整 GUI 点击仍不在本次已通过范围。

## 通用 LLM Agent 实测闭环（2026-11-27）

应玩家要求，另验真实 LLM，**不把上述 BFS 成功当成通用模型成功**。
新交付目录：`release-artifacts/desktop-v0.0.1-20261127-sokoban-llm`。
使用发行版独立 Agent 的 `--planner llm`，两关均只发 **“帮我完成推箱子”**；
模型另外接收游戏公开棋盘、可用移动能力和通用 G2A 输出契约。
不提供路线或代码执行工具，不调用 BFS，不直接修改棋盘，也不在模型失败后回退规则。
两次请求的历史记忆、近期动作和活跃目标均为空，无上一关答案提示。

本次请求模型为 `deepseek-v4.1-flash`，上游返回标识为
`deepseek-v4-1-flash-261017`。整个测试恰好两次推理，分别约 8.96 秒和 12.72 秒。

| 关卡 | 移动 / 推箱 | 队列 | Godot 与 Hub 终态 |
| --- | --- | --- | --- |
| 1 | 6 / 2 | `Q-dc226593ac32` | `completed`，`won=true`，两个箱子均到目标 |
| 2 | 10 / 3 | `Q-49352d5bab49` | `completed`，`won=true`，两个箱子均到目标 |

逐项对齐真实模型方向、Hub 唯一队列、Godot 逐步移动、独立规则重放和最终棋盘。
关闭会话后队列未增加或改变；两关共用同一 Hub、epoch 递增，Agent 会话关闭、
游戏离线 ACK、Hub SSE 排空/退出与端口释放均通过；强制清理 0，测试自有残留进程 0。
审批及游戏按钮信号由自动化夹具驱动，Godot 为真实无界面进程，不是人工键鼠试玩。

证据：

- 发行包内 `sokoban-llm-verification-sokoban-jdp8bawt.json`：**passed**。
- `build/desktop-verification/sokoban-jdp8bawt/`：模型请求/最终答复、Agent 事件、
  逐步游戏日志与 Hub ledger；`gateway-model-audits.json` 为独立只读网关对账。
- 两个 response ID 均与网关实际成功上游审计匹配，HTTP 200、`status=completed`，
  provider 为 `custom-api-happycoding`，实际 credential ref 为
  `custom-api-happycoding-account-1`；不是只检查模型目录可见。
- 审计 ID：`gw-audit-bae6b250-54fd-43ba-aeaf-b95e88be60d9`、
  `gw-audit-3b74d5a2-a7f4-48ed-8ba2-6d64ed7b2824`。
- manifest SHA256：
  `9d89a5239e8522fbd6c32391fe690dc13e7a943d5194af34478225e9717e554f`。
  所有发行产物摘要、188 个归档源码与当时工作树、13 个插件文件和默认场景入口均核验。

本轮实际发现并修复两处桌面通用 Agent 问题：普通状态刷新不应在没有玩家目标时
擅自发起推理；固定 15 秒模型等待导致真实响应尚未返回就失败。现仅显式命令或未完成
目标触发 LLM，网络 I/O 等待默认 60 秒、可配置 1–120 秒；线程退出等待覆盖该配置。
这是网络 I/O 超时，不宣称严格墙钟总期限，也未增加自动推理重试。
桌面定向回归 **25 项 PASS**，交付脚本回归 **17 项 PASS**；新增/修改 Python 文件
AST、UTF-8 无 BOM 和 scoped `git diff --check` 通过。本轮不重复未改语言的全量构建。

修复前失败如实保留，均不计通过：`sokoban-uai3k1kf` 的 `gpt-6-astra` 返回 403，
`sokoban-eppiaan8` 的 `gemini-2.5-flash` 返回 404，
`sokoban-e2_ys4ne` 的 `gemini-3.8-flash` 返回 400；
未伪造官方客户端身份或绕地域限制。`sokoban-iuv7mk41` 的 DeepSeek 虽返回 200，
但 Agent 已因 15 秒等待失败，且请求未携带玩家命令，不能算完成玩家任务。
这些工作目录及旧包失败收据均保留，未覆盖为成功。

本次证明的是**通用 LLM 根据目标和游戏能力生成完整计划，三进程执行到真实胜利**，
不是任意模型、任意关卡或多阶段自主纠错的全面验收。该版桌面 Agent 返回 `continue`
后尚未实现仅靠队列终态自动触发下一阶段规划；本次两关均为单次完整计划，不掩盖该限制。
新包原开箱/采购流程未重复实跑，未变参考模式的既有结果归属于上一节包。

## 三阶魔方游戏与真实 LLM 实测（2026-11-27）

**该阶段结果：游戏与三端接入已实现，一转场景复原成功；四转及二十转场景未复原，
不能宣称通用魔方复原已闭环。** 该阶段交付目录为
`release-artifacts/desktop-v0.0.1-20261127-cube-llm-r3`。

### 游戏与协议边界

- `GodotCube/project.godot` 默认进入魔方场景，提供立体示意、六面展开和 18 个手动转面按钮。
  独立 Hub、Agent 与可单独安装的 Godot 插件同时随包提供；槽位为 `slot-cube`。
- 游戏以整数三维位置/法向旋转 54 个贴纸，实现完整三阶规则，只有 `#30 cube_turn`
  单面动作。复原判定来自实际六面贴纸，不是模型文字、队列完成或可远端写入的标志。
- 每次测试只发 **“复原魔方”**。Agent 使用通用 LLM 规划器，无代码工具、魔方求解器、
  BFS 回退、答案/打乱历史、前局记忆或直接写世界状态的能力。
  本地测试重放只验证已执行动作，不参与给模型求解。
- 通用提示补充 `actor=player` 表示被控制的游戏内角色，不代表只能由真人操作；
  请求仍受原 Hub 策略和精确授权集合限制，没有魔方专用算法提示。

### 实际结果

所有请求均为 `deepseek-v4.1-flash`；成功 HTTP 答复返回
`deepseek-v4-1-flash-261017`。各档最终有效证据如下：

| 初始打乱 | 实际结果 | 动作 / 终态 | 证据工作目录 |
| --- | --- | --- | --- |
| 一转 | **solved**，HTTP 200 | 模型自行给出 `R'`；真实执行 1 步，六面复原 | `cube-mgf1ip7d`，r2 |
| 四转非交换 | **legal_unsolved**，HTTP 200 | 模型返回 `blocked`、0 步；未复原 | `cube-cpbqdeku`，r3 |
| 二十转 | **legal_unsolved**，HTTP 200 | 模型返回 `blocked`、0 步；未复原 | `cube-zhpc2g7o`，r2 重测 |

一转成功队列为 `Q-2b6154af9bb7`。真实模型计划、Hub 队列/成功回执、Godot 动作、
逐步独立条带算法重放和最终六面全部一致。四转及二十转的正常答复都明确不提供
复原计划，故不是单纯因网络失败而“没测到结果”，也不是“已证明该模型永远不能复原”。
本次九次真实请求中另有五次上游 HTTP 524；未隐藏这些失败，也未将它们改写为成功。

首轮 `cube-_lwozid0` 第三关因 Windows 临时账本占用打断，不能当作有效业务验收；
`cube-zhpc2g7o` 第二关在上游 524 后，又因控制文件原子替换遇到临时占用，
其收据仍为 `invalid_evidence`。夹具现对账本短暂不可读、控制文件短暂不可替换
分别做最多 20 次、间隔 50ms 的有界重试，耗尽仍抛原异常；坏 JSON 不重试，
控制命令保持同一内容和序号，不重复发送玩家命令。

每次运行均保留独立 `cube-llm-verification-*.json`，总体未标为通过。
工作目录在 `build/desktop-verification/`，包含模型输入/最终答复、Hub 账本、
Agent 事件、Godot 动作及安全字段的 `gateway-model-audits.json`。
HTTP 200 使用精确 response ID 对账；524 使用唯一的请求起始时间窗口、模型和 HTTP 状态匹配，
不把其他会话的同期请求算入本轮。三档有效测试均确认会话关闭、游戏离线 ACK、
Hub 退出/端口释放；所有四次运行强制清理数为 0，最终无测试自有残留进程。

### 验证与包一致性

- 魔方规则 **1281 checks PASS**；100 步 trace 与独立 Python 条带算法 **100/100 一致**。
- 魔方执行/取消 **16 checks PASS**；共享连接提取后推箱子 **35 checks PASS**。
- 真实 OpenGL 画面检查通过：960×600、18 个按钮无裁剪、生产手动按钮实际改变状态。
  `build/cube-visual-nkhko_0d/cube.png` 为离线渲染夹具截图，不冒充在线 LLM 成功画面。
- 交付脚本 **39 项 PASS**；桌面 Agent、通用 actor 语义和注入防火墙定向 **28 项 PASS**。
  r1 包原推箱子 BFS 两关实跑通过；这不是本轮魔方 LLM 或新一轮推箱子 LLM 成功证据。
- 该阶段 r3 的 **210 个归档源码与当时工作树一致**，全部发行产物摘要通过。
  r3 相对 r2 仅修改两个验收脚本/测试文件；Hub、Agent 和三个游戏的全部交付文件
  与 r2 **逐文件字节相同**，因此一转成功和二十转未解证据仍对应当前应用程序。
- r3 manifest SHA256：
  `72cf099d1df2ab48d4e4efeb6419e0232857df3b53d9bb5bbc7e420769e2a805`。
  包内 `cube-verification-summary.json` 汇总全部尝试并引用各原始收据，不覆盖失败记录。

该基线仍缺：通用 Agent 对复杂魔方的有效规划，以及 `continue` 后的桌面多阶段自动续规划。
后续升级见下节；没有通过内置解法、放宽权限、重置世界或让 Agent 写代码来掩盖缺口。

## 桌面持续目标循环升级（2026-11-27）

源码确认旧桌面入口在 SSE 回调中只规划一次，队列终态只展示，不主动驱动下一轮。
本次只升级桌面 LLM 模式，不改协议 wire，也不替换各语言通用 SDK 的行为。

- SSE 仅投递观察、目标和确认；单一 worker 拥有目标、规划与队列。
  默认每目标 12 次模型调用、每批 8 步、总 96 步、600 秒新工作期限；
  在途 HTTP 请求受自身超时限制，不宣称硬墙钟即时退出。
- 短批动作等真实回执结算，再 `context.pull` 获得新观察，携带简短计划摘要与真实结果继续规划。
  模型 `completed` 带动作不代表成功；执行后还需无动作的完成复核。
  `completion_claimed` 与独立游戏复原判定分离。
- 校验会话、slot、epoch、rev、能力摘要、当前授权及 readiness，丢弃迟到/过期计划。
  审批仅在 worker 恢复原 queue ID；未知结果只核原 ID，不新造动作重放。
  新命令先取消/结算旧队列，拒绝、撤权、取消和预算耗尽不自动复活。
- 正常执行失败可读取新状态修正；相同观察下相同失败动作不反复提交。
  坏回执、模型 HTTP 错误和非法动作不伪造空计划成功，不切换规则求解器。
- 魔方/推箱子紧停补齐 idle 时 `ready → staged` 的 quiet 同步；
  游戏紧停立即阻止本地迟到动作。Agent 按钮则先禁止新动作，再等待当前请求并关闭会话，
  不宣称已即时撤销远端在途效果。
- 多轮验收按 goal/round/queue 关联模型原始输入、计划、账本、真实执行和独立重放。
  保留空轮、丢弃轮、失败轮和预算终态；物理已复原但未完成最终观察记为 `solved_unverified`。

本批交付：`release-artifacts/desktop-v0.0.1-20261127-agent-loop`，
manifest SHA256 为 `9c6a71368afb45be942fe094c575b9dd40dd9bc759028200250c8f494e089573`。

实测证据：

- 桌面 Agent 及持续循环 **55 tests PASS**，其中新循环/真实 SDK 恢复钩子 **26 tests**；
  包含无新 push 的自动续轮、执行后误报完成的再观察、真实失败反馈纠错、
  早/晚确认、旧状态/撤权/停止栅栏及坏回执污染隔离。
  这些使用受控模型/传输夹具，**不是外部模型规划成功证据**。
- 验收脚本 **57 tests PASS**；Core 基础 **6 tests PASS**；
  额外 tag-breakout/SSRF 防火墙定向通过。Godot 魔方执行 **23 checks PASS**、
  推箱子 **47 checks PASS**。
- 新发行包三进程推箱子参考算法两关通过，清理确认，记录在
  `sokoban-verification-receipt.json`。此项只证明参考模式及共享接入未回归。
- 真实 `deepseek-v4.1-flash` 三关魔方跑两轮（`cube-ufnwyn8h`、`cube-r6cn0i08`）：
  **6 次首轮请求全部 HTTP 524，0 次动作、0 个成功关卡**。
  每次均正确输出 `goal_finished(error)`，没有规则回退或隐藏自动推理重试。
  两轮均会话关闭、Origin 离线、Hub 退出确认，强制清理 **0**。
- 6 次失败均与只读 Gateway 审计按模型/状态/唯一一秒时间窗独立对应；
  原始模型记录、事件和账本保存在各自 `build/desktop-verification/` 工作目录。
  之后只做一次短“只回复 OK。”连通性探测，也返回 HTTP 500，
  记录为 `build/agent-loop-model-connectivity.jsonl`，不计入魔方验收。
- **215 个归档源码与工作树一致，1131 个发行产物摘要通过**。
  全部尝试保留并汇总于 `agent-loop-verification-summary.json`。

因此该批当时的结论是：**持续循环实现与受控回归通过，真实模型多轮规划/复杂魔方复原仍未验证**。
上游未给出有效第一轮计划，不能拿该结果证明或否定新模型规划能力；
也不能将历史旧包一转成功算作新实现成功。未无界重试、切换模型、重启网关或修改授权配置。

## 跨模型与长推理修复（2026-11-27）

按玩家授权直接使用本机 `http://127.0.0.1:4200/v1` 的 AI 服务。独立 Agent 通过
Chat Completions 请求模型；验收时额外经过只监听 loopback 的原始字节记录器，
不修改提示或答复、不参与规划。正式 Agent 可直接连接 4200，不依赖记录器。
没有重启网关、调整账号/路由、伪装官方客户端或修改其授权限制。

### 实际缺陷与修复

1. **请求参数兼容性**：原 `standard` 请求带 `temperature=0.1` 和 JSON mode。
   同一游戏输入改为只含 model/messages 的 `minimal` 请求后取得合法动作。
   增加显式 CLI/GUI `standard` / `minimal` 选择，默认仍为 `standard`；
   `minimal` 仅省略这两个可选参数，不自动切换或重发，不放松 JSON、权限与动作校验。
   此对照不能证明其中某一个参数是所有上游失败的唯一根因。
2. **迟到响应证据**：Agent 已超时而记录器仍在等待上游时，旧验收会提前保存不完整记录。
   现在等待在途调用结算后深拷贝；单次 Agent 等待可显式设为 120 秒，
   记录器上限 130 秒。迟到的 HTTP 200 不计作成功执行，不增加自动重试。
3. **测试夹具过早退出**：旧 Godot 夹具 360 秒 watchdog 早于产品 600 秒目标期限。
   `cube-kmqy_3kb` 第三关在 59 步后被夹具打断，仍保留 `invalid_evidence`；
   另存部分独立重放诊断，不补造业务通过。夹具调整为 900 秒，覆盖测试等待及清理，
   并增加预算契约回归；**产品仍为 12 轮、96 步、600 秒新工作期限**。
4. **长推理后提交失败**：r3 的 `cube-i_dbpqtt` 第 9 轮模型耗时 107510 ms，
   超过 Hub 的 90 秒 idle timeout，Core 复用旧连接提交后结果未知，安全查询原 queue
   得到 404 并停止。现在发送前回收空闲至少 60 秒的连接；完整读取响应后更新时间，
   旧连接从池内移除。真实 HTTP/FIN 夹具先复现旧问题，再验证修复后只发送一次提交；
   59/60 秒边界有回归。**没有给副作用 POST 增加重试**。

### 交付配置

最终包：`release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4`。
包含独立 Hub、Agent、Godot 插件及两个游戏；魔方使用 `slot-cube`。
本机实测配置为 `gpt-6.2-sol`、`minimal`、`--llm-timeout 120`，
密钥仅通过环境变量 `G2A_LLM_API_KEY` 或 GUI 输入，不写入包或命令行。

```powershell
# 先启动独立 Hub 和 GodotCube；使用本机已授权密钥，不在这里硬编码
.\g2a-agent\g2a-agent.exe --planner llm --slot slot-cube `
  --llm-url http://127.0.0.1:4200/v1 --llm-model gpt-6.2-sol `
  --llm-request-profile minimal --llm-timeout 120
```

命令启动 GUI；在 Hub 批准范围后，只在游戏中输入 **“复原魔方”**。
没有代码工具、内置求解器、答案或打乱历史，也没有模型失败后的规则回退。

### 最终 r4 整包实测

运行 `cube-20u95i73`，三关共用独立 Hub，每关隔离 Agent 会话、记忆和游戏 epoch。
模型为 `gpt-6.2-sol`，配置 `minimal` / 120 秒；没有修改既有目标预算。

| 打乱 | 模型轮数 | 真实动作 | 实际结果 |
| --- | --- | --- | --- |
| 一转 | 2 | 1 | **solved**，六面复原，第二轮新观察后无动作确认 |
| 四转非交换 | 11 | 63 | **solved**，执行、再观察与修正后六面复原，最后无动作确认 |
| 二十转 | 12 | 78 | **llm_failed**，第 12 轮 Agent 等待 120 秒超时，最终六面仍未复原 |

最终整组收据仍为 **failed**，不因前两关通过改绿。第三关记录器等待 130 秒后也超时，
Gateway 对应请求终态为 `cancelled`，未返回有效模型计划；没有重发该轮或更换 ID 补动作。
这既不是已证明模型永远不能复原，也不能被写成复杂魔方成功。

关键长等待修复已实证：第三关第 11 轮模型耗时 **95902 ms**，超过 Hub 的 90 秒
空闲期限，之后成功提交 `Q-7c7c5ce2c299` 并真实执行 **6 步**。
全部关卡逐轮输入均对应前序真实执行后的世界；模型动作、队列、Godot 逐步记录、
独立条带重放及 Hub 最终投影一致。原失败的未知结果路径没有靠 POST 重试掩盖。

共 **25 次真实模型调用**：24 次 HTTP 200，与 Gateway 的精确 response ID、
模型、端点和唯一一秒起始时间窗对应；最后超时按模型/端点/唯一时间窗对应取消记录。
三个 Agent 会话关闭、Godot 离线 ACK、Hub 退出/端口释放均确认；强制清理 **0**，
独立进程盘点未发现这些魔方测试的自有残留进程。

### 其他模型与修复前记录

以下均保留原始失败，**不混入 r4 的通过项**；固定样本、不同请求配置与上游可用性
不能组成公平模型排名或稳定成功率。

| 模型 / 运行 | 观测结果 |
| --- | --- |
| `gpt-6.2-sol`，旧 standard，两次三关 | 每次首关 HTTP 500，后两关超时；0 动作 |
| `gpt-oss-120b`，旧 standard | 三关均超时；0 动作 |
| `gpt-6.2-sol`，minimal / 60 秒 | 一转通过；后两关因单次超时停止，分别已执行 3 / 20 步 |
| `gpt-6.2-sol`，r2 minimal / 120 秒 | 一转通过；四转 **4 轮 / 7 步通过**；二十转被旧夹具截断，非有效业务验收 |
| `gpt-6-astra`，r2 minimal / 120 秒 | 一转通过；后两关 HTTP 403，第三关在失败前执行 5 步；上游要求官方客户端，未绕过 |
| `gpt-6.2-sol`，r3 二十转 | 第 9 轮失效连接导致查询原 queue 返回 404；实际 52 步，未复原；r4 已修复该连接问题 |

同一四转状态在 r2 为 7 步、r4 为 63 步，说明持续闭环已能完成真实多阶段复原，
但规划效率与稳定性仍有明显波动，不能宣称最短解或可靠的复杂魔方求解器。
此前 DeepSeek 的 6 次 HTTP 524 基线也纳入总表，未重新包装成当前模型失败。
另有 **10 次诊断探测**，单独标为非游戏验收：Claude 因余额不足拒绝，
Gemini 出现超时/404；简单 JSON 连通成功不能替代实际游戏。Responses 仅作诊断，
没有在交付 Agent 中实现或暗中切换 Responses 后端。

### 回归、证据与一致性

- Core / 网络 / 协议恢复 / 桌面循环合并定向 **100 tests PASS**；
  脚本回归覆盖 **62 项**（61 项全量通过后，新增 watchdog 及邻近 timeout 定向通过）。
  tag-breakout/SSRF 定向通过，Godot 修订驱动 `--check-only` 通过。
- 实际 Tk 控件构造、请求配置值及 readonly/disabled 切换通过：
  `build/agent-loop-ui-profile-check.json`；这不是原生人工点击。
- r4 的推箱子**参考模式**两关实跑通过：
  `sokoban-verification-receipt.json`，工作目录 `sokoban-xg1f3avh`；
  不冒充本轮通用 LLM 推箱子复测。
- **215 个归档源码与工作树一致、1131 个发行产物摘要通过**；
  本批 14 个修改文件 UTF-8 无 BOM，12 个 Python 文件 AST 解析通过。
  审计文档不在产品源码归档清单内，本次证据更新不重打包或改写既有产物。
- r4 manifest SHA256：
  `623982b5dfd50a2f9af4e08620a82009a8cce6d780fc855fcb8f15ff66ac5f20`。
- 包内 `cube-llm-verification-cube-20u95i73.json` 是最终三关原始收据；
  `agent-loop-model-verification-summary.json` 汇总 **10 次游戏运行 / 77 次调用**
  （包含前述两个 DeepSeek 基线）、10 次独立探测，引用各原始证据及 SHA256。
  最终工作目录 `build/desktop-verification/cube-20u95i73/` 保存逐轮日志、
  `gateway-model-audits.json` 和 `process-cleanup-check.json`。

结论：**真实多轮观察、规划、执行、修正和完成复核已经跑通；二十转复杂魔方尚未通过。**
这是未签名的本机开发预览、真实无界面 Godot 三进程自动化验收，不是任意游戏能力、
人工试玩、跨机或生产验收。

## 尚未闭环 / 使用边界

1. **Unity Editor：BLOCKED。** 现有核心面向 net8.0，与 Unity 2021.3 不兼容；
   UPM 不是可直接安装完成品。纯 dispatcher 测试不能替代目标框架适配。
2. **Unreal UBT、原生 GUI 完整点击、人工试玩、跨机生产：UNVERIFIED。**
   历史真实 LLM 的两关推箱子完整计划链路已通过；最终魔方 r4 一转和四转通过，
   二十转未复原。桌面多阶段循环已有真实多轮通过证据，但规划效率与稳定性仍有限；
   不把历史两次成功扩大为任意模型、任意关卡的验收。
3. TypeScript 通用 fetch/browser WS 不能可靠控制 DNS 固定拨号与最低 TLS；
   仍须受信任宿主出站策略。自定义 transport 同样由宿主承担安全契约。
4. Origin C++/Rust HTTP 仅支持 loopback 子集，非通用远程 TLS/chunked 实现。
   SDK 的默认开发 token 与共享 Origin token 不是按 slot owner 隔离；
   不应将这些入口无保护暴露到不可信网络。
5. schema 校验实现是支持子集，不是完整 JSON Schema 引擎；各语言支持面仍有差异。
   有限向量通过不等于穷尽全部 binary64 或完整标准认证。
6. 内存执行账本有界、跨重启 exactly-once 不成立；宿主已发生的效果不能靠取消回滚。
   presence/替换会话的完整取消链、Core 跨 session 清理和 asyncio `to_thread` 取消仍需专项验收。
7. Relay 慢消费者有限缓冲溢出、账本完整交叉引用验证仍有边界；不宣传无损无限 replay。
