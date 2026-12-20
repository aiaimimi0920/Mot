# 多按钮规划与缺证停手（2026-12-12）

## 为什么原来会停

[开发和留出分组](tests/follow_cases.json)在改搜索前固定，[测试卡](tests/pace_general.gd) SHA-256 为 `6B0D237AAB340D8D9CE1532ED7F7818B805CDFFADF9DA81B0C0A609560457D37`。都是新写的公开多表任务，不从游戏目录挑通过项。开发组 3 张，另留出 6 张，不用留出成绩调整策略。留出与开发共享题面语法、初值与按键数量，改变效果矩阵、目标、区间和回合数，包含多维正负耦合；这是同一规则族内的迁移，不是任意游戏的胜率。

- 旧版在开发组三局都首拍暂停。独立枚举只有 `multi-rack` 可解。四项都从 100 开始，每项各有加 1 和加 8 两键。目标增量 18、17、1、1 分别至少需要 4、3、1、1 拍。9 拍恰好够；`multi-limit` 少一拍不够；`multi-flow` 是耦合的另一张无解卡。
- [回归测试](src/field_hint/short_plan/pair/additive_tests.rs)用相同起点、菜单和转移重现原广搜失败。深度 7 以内八个按键的非负次数向量已有 6435 个，尚未到 9 拍就会超过 4096 状态上限。扩预算并非必要。
- [折半搜索](src/field_hint/short_plan/pair/additive.rs)只在授权和排除过滤后有 5–8 键、7–12 拍、单路无偏差修正、无事件和时间窗、均为无条件加法时考虑。初版还要求即使任一键重复到时限，读数仍在 0–999 内。后续只要求能证明所有到达目标的序列都不会越界，见[读数边界](#读数边界)。不能证明则沿用原搜索。
- 枚举到一半（向上取整），同一组按键只保留按声明顺序的一种排列。最多 6 拍、8 键，共 3003 项（含起点）。若还未到目标，固定后半段长度，在索引中按一个目标区间筛选，再核对全部坐标。前半段仍按步数、声明次序搜索，所以保留最短距离和同长时的首键顺序。只返回首步，下一拍重新读取。没有扩大授权或缓存待执行的后续步骤。

## 闭环验收

headless Godot `CD6210C5`、本机 Hub `D00BA846`、真实 Rust Agent、seed 42，合成玩家逐拍读取「问队友」首行，实际按可见按钮。每拍核对面板、观察卡、票据与结算。详见[原闭环方法](PUBLIC-EFFECTS.md#逐拍跟随建议的闭环对照)。新卡分组在单独的游戏副本加载，脚本摘要 `13842C80`，原 20 局摘要仍为 `4F6E1E65`。

| 组别（分开计） | 旧版 DE9D0C63 通关 / 暂停 / 判负 | 最终 443AD14A 通关 / 暂停 / 判负 | 独立复盘 |
|---|---:|---:|---|
| 原 20 局 | 16 / 4 / 0 | 16 / 4 / 0 | 16/16 可解通关；除 Agent 哈希外回执 20/20 全字段相同 |
| 开发 3 局 | 0 / 3 / 0 | 1 / 2 / 0 | 9 拍最短；其余两局首拍停 |
| 留出 6 局 | 0 / 6 / 0 | 5 / 1 / 0 | 可解 5/5 最短；无解首拍停 |

留出 `multi-lake/forest/dawn/dusk/fog` 分别用 10、9、10、11、12 拍；`multi-rain` 各键只改变偶数，目标含奇数，停手。原 20 局中 `pair-stall/tight` 仍比事后最短多 2、1 拍，不把事后知道扰动何时消失当成当拍知识。[离线复盘](tests/follow_replay.gd)用同版 Godot 逐帧重放。原组枚举操作序列；新静态卡另从实际游戏规则读取按键向量，以无 4096 截断的逐层广搜核对最短结算拍，按四维读数去重，不调用 Rust 搜索，也不向联机进程返回结果。新版静态卡若非最短通关，或无解却未在开局停手，带 `--godot` 评分直接失败。

最终程序 `443AD14A9C61DD84A9A64DB83A6E572543CBB60B144E3A28E65E721ED2A52E59` 共 32 局（上表 29 局和下列 3 个对照），148 次按钮、158 次问答。零远程动作、聊天投递和记忆库写入。不是桌面画面、真人玩家、实体麦克风、真实大模型或跨机验收。

## 巡灯和原回放门禁

- 原巡灯卡直接由游戏加载，不向 Agent 暴露关卡规则。旧版连续三次按首个按钮「观灯」而判负。新版[区分周期和可操作相位](src/advice/phase.rs)：只在已识别的初始未读状态、仍留有回合且获准时取一次读数。读灯为 1 后，说明亮灭图例和判定时点缺失，不重复取样，不猜登梯。未读标记 -1 到 1 不再描述为净增 2。两版前两帧完全相同，结果是 **Lost → Hold，不是通关**。回执 `829e1418131c435491f9539022ad288d` → `509cd7b79d244dd0bb1c59b5cfa29149`。
- 额外持续停滞 `pair-stuck` 仍只额外重试一次，第 3 拍停；无余量 `pair-edge` 第 2 拍停。回执 `e25d4568c5964b6192c77fb9d6baafd7`、`0497a6462d334a24b7055504b24f4c25`。
- [证据边界测试](tests/suites/public_effects/evidence.rs)直接核验原公开帧、菜单逆序、私有字段、失效票据；另写 4 对公开规则，保持读数和菜单一致，仅改变一种效果或判定条件即可要求相反首步。这些新例不计入原目录。原 `03-07` 没有各键力度，`05-08` 没有配料剂量，`10-10` 的堤读数不能证明已预留人员；均仍弃答。`08-10` 仍无独立安全登梯判据。
- 格式检查通过。全量 Rust 406 通过、1 失败、37 跳过。唯一红项 `suites::replay::catalog_batch` 保留零失配断言。固定目录 96 通过、3 失配、1 未跑，227/230 检查点命中。报告 `target/scenario-replay-1088f19d2e36f63b79c686b4bb2aa91b.json` 和此前 `ad388def…` 的 SHA-256 均为 `16C1820707040726CF222E38DD086A34190924AB06E76AD4CBEE30AFA5849AC7`。

## 读数边界

旧版 `443AD14A` 为了允许交换按键顺序，会检查把同一个键按满全局是否越界。这排除了「用完库存后改按别的键」等有效任务。新版 `2892C0C6` 检查的是**越界后还来不来得及回到目标**。例如读数 1，目标 48，单步最多减 1 或加 6。跌到负数至少要 2 拍，从 -1 回到 48 至少要 9 拍。总预算只有 9 拍，因此任何按时达标的组合都不可能途中跌到负数。

对每个仪表的上下边界分别计算。设起点、目标区间最近端点到同一边界的距离为 `s, g`，朝外和朝内的最大单步变化量为 `a, b`。若有一边速度为零，则越界后无法返回；否则最少需要 `floor(s/a) + 1 + floor(g/b) + 1` 拍。这里的 +1 是因为 **0 和 999 本身合法**。任一方向的下界小于或等于预算，都回到逐拍检查的有序搜索。无论哪条分支都保留 4096 状态、12 拍上限和原授权过滤。[单测](src/field_hint/short_plan/pair/additive_tests.rs)覆盖恰好来得及返回的反例，并在上下界、预算、起点和目标区间共 384 组输入上与逐拍搜索对照首键和最少拍数。

新增[八张边界卡](tests/pace_bounds.gd)，与原来六张留出卡分开统计。头六张中有两张单向任务实际需要 12 拍，保留原 9 拍反例，补两张只改预算的 12 拍对照。最终八张一起重跑新旧程序，首帧、Hub、Godot、场景脚本摘要 `1C565497` 一致。旧版清单 `d6afb5713d2a472bbd17796bfd140e03`，新版 `440a0e5f1cbf4440a8896950a9a77060`。

| 场景 | 旧版 → 新版 | 实际结算 |
|---|---|---|
| `multi-return / reverse` | 首拍停 → 均 9 拍通关 | 1 → 0 → 6 … 48 和 997 → 999 → 992 … 943 |
| `multi-drain / fill` | 首拍停 → 均 12 拍通关 | 第 4 拍到 0 或 999，再完成其他三表 |
| `multi-order` | 均 2 拍通关 | 声明的第一键会越界，实际先展后收，0 → 6 → 5 |
| `multi-empty / shortfall / full` | 两版都首拍停 | 9、8、9 拍均不够 |

独立离线广搜先检查游戏判负条件再检查达标。可解通关 **1/5 → 5/5**，全部最短，三局无解均未出手。新版 44 次按键、47 次问答，所有结算读数均在 0–999 内。未放宽原题面、权限或确认边界。

新版另跑原 20 局、开发 3 局和留出 6 局，和 `443AD14A` 相比 29 份回执除 Agent 摘要外全字段一致。合计 37 局，27 通关、10 暂停、0 判负，186 次按钮、196 次问答，无远程动作、聊天投递或记忆写入。仅限本机 headless 回环。

格式检查通过。全量 Rust 首跑 409 项：407 通过、2 失败，另 37 跳过。`catalog_batch` 报告 `648a3481…` 与 `1088f19d…` 的 SHA-256 相同，仍为 3 失配、1 未跑。另一个失败为 `significant_push_rehydrates_evicted_session_after_quiet_background_sync` 的模拟请求等待超时（`os error 10035`），复用同一测试二进制单独复跑通过。未调整超时或修改 Provider，不视为已定位原因或全量通过。

## 复跑

在 `computation-core/rust` 使用 PowerShell 7、Python 3.11+，本机已有[回环 Hub 与 SDK](PUBLIC-EFFECTS.md#单独复跑闭环)。历史 `retry` 和 `halves` 要求本机历史包与清单哈希一致，只有当前构建时省略 `--build` 及其两个参数。清单在 `target/follow-<ID>.json`，逐场回执在 `target/live-<ID>/receipt.json`，均不入库。启动异常不计分，用同一清单 `--resume <ID>` 补缺；旧版开发组曾遇到一次 `no Hub port inventory`，补跑成功才纳入。

```powershell
cargo fmt --all --check
cargo nextest run --locked --offline --build-jobs 3 --no-fail-fast --status-level fail --final-status-level fail
# 上一条会因原目录断言非零退出。单独执行以下联调命令。
$godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
$release=(Resolve-Path '../../release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4').Path
$runner='tests/follow_suite.py'
foreach ($suite in 'dev','holdout') {
    python -B -X utf8 $runner --suite $suite --build retry current --jobs 2 --godot $godot --release $release
    if ($LASTEXITCODE) {throw "failed: $suite"}
}
python -B -X utf8 $runner --suite bounds --build halves current --jobs 2 --godot $godot --release $release
python -B -X utf8 $runner --score 440a0e5f1cbf4440a8896950a9a77060 --godot $godot
python -B -X utf8 $runner --score d6afb5713d2a472bbd17796bfd140e03 --godot $godot
python -B -X utf8 $runner --score 0b5a21e94e64451e81c1fe137017b5b7 --unchanged-from 2e61fa79b8864c5eae714b125c972309 --godot $godot
python -B -X utf8 $runner --score 15a341aadc01482197f074e1894828fc --unchanged-from fc15d09997f44b639d5d04d3a33bd6cd --godot $godot
python -B -X utf8 $runner --score 42a1b195598c470c9a5eebabcb317af6 --unchanged-from 86e7506783974df48d58c19cb54dc86e --godot $godot
python -B -X utf8 $runner --suite base --jobs 2 --godot $godot --release $release
# 已有回执可直接校验；不重启 Hub。依次为旧版开发、最终开发、留出首次配对、最终留出、最终原组。
python -B -X utf8 $runner --score 5db36ced01474369b258a62bd097bb38 --godot $godot
python -B -X utf8 $runner --score fc15d09997f44b639d5d04d3a33bd6cd --unchanged-from 623fc343fa2e4e87a42946699cd28061 --godot $godot
python -B -X utf8 $runner --score d3684a2a47974c7b898b02bd1c90b257 --godot $godot
python -B -X utf8 $runner --score 86e7506783974df48d58c19cb54dc86e --unchanged-from d3684a2a47974c7b898b02bd1c90b257 --godot $godot
python -B -X utf8 $runner --score 2e61fa79b8864c5eae714b125c972309 --unchanged-from f3410229af3148909fc2262fde105dfb --godot $godot
```

首次开发候选 `FB623175`、首次留出候选 `22C1272F` 和最终版在各自复跑集合上除 Agent 摘要外一致。补验三个对照时，按[原脚本](PUBLIC-EFFECTS.md#单独复跑闭环)的环境变量恢复方式，将 `foreach` 的列表设为 `'follow-multi-lamp','follow-pair-stuck','follow-pair-edge'`。
