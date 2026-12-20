# 百境试炼：100 个可玩的短场景

从 Mot 根目录启动。`$godot` 指向本地 Godot 4 可执行文件（本机实测 4.6）。第一条启动真实窗口，不需要 Hub、模型、配对或联网：

```powershell
$godot = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
& $godot --path games/field_trials
& $godot --path games/field_trials -- --trial=08-09
```

在顶部选择关卡，设置 Seed，点「按种子重新开始」。读目标与当前仪表，只能点击当回合的合法动作；每次有效动作推进一个节拍。限时是**游戏回合**而非键鼠反应速度。「合作」是单玩家调度多个角色，并非网络多人模式。

成功点击后，步数旁显示「刚才按了…」。在线桥与界面共用 `hall.snapshot_world()`，其中 `player_step` 只记录本拍的本地按钮，不把远程执行算作点击。重开或其他来源成功推进后清除按钮名。仪表仍只显示整拍结算值，不披露动作与环境之间的中间值。见[伴玩如何比较前后读数](../../computation-core/rust/PUBLIC-EFFECTS.md#整拍观察)。

| 关卡（每组 01–10） | 游戏中的决策 | 例子 |
|---|---|---|
| 01 探索导航 | 路径、通行条件与返程成本 | 断桥峡谷、潮滩归港 |
| 02 机关解谜 | 操作耦合与状态变换 | 联动水轮、磁极翻板 |
| 03 限时移动 | 选择出发、等待或停靠的节拍 | 移动与环境按回合结算 |
| 04 战术回合 | 抽象棋子占位、换人和控场 | 轮换占点、牵引石像 |
| 05 资源制作 | 资源转换、配方与工具成本 | 在有限材料和回合内完成工序 |
| 06 物流库存 | 容量、装卸顺序与交付 | 有限库存与运输 |
| 07 合作护送 | 同步位置、分工和保护 | 牵绳过谷、双人绞盘 |
| 08 观察记忆 | 取样、校准、记忆消失的读数 | 雾港听笛、山站绳降 |
| 09 事件恢复 | 事件后的恢复顺序 | 故障处理与复工 |
| 10 多目标调度 | 同时满足资源下限、时限及产出 | 生态水库、轮班保温 |

这是以常见游戏决策为选题依据的**回合制桌面推演**，不是 100 款独立引擎，也不是经人群常模验证的智力测验。`levels/01.txt` 至 `10.txt` 定义每关的初态、动作前置条件、效果、环境结算及终局。共用的 `world.gd` 先执行动作，再结算环境；显式失败优先于成功，超时或无合法动作亦失败。失败零分，成功为 100 加剩余回合。种子用于重现操作排列或记忆类场景的隐藏初值；大部分关卡的规则和初始谜题固定。UI 与在线入口均调用 `hall.act → world.play`；对外仅显示目标、公开状态、合法动作与进度，不发布规则卡、测试路线或私有读数。没有防止本机用户自行查阅项目源码的机制。

## 离线验收（Mot 根目录）

```powershell
$py = './.venv-release/Scripts/python.exe'
$env:PYTHONUTF8 = '1'
& $py -B scripts/field_trials/verify.py --godot $godot --seeds 42 43 44 45
$hub = 'release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4/Hub/intelligent-hub.exe'
& $py -B scripts/field_trials/live.py --godot $godot --hub $hub
```

- `verify.py` 每种子运行真实 Godot，用游戏目录**之外**的 100 对路线检查合法推进、成功关键状态与失败零分。缺失 ID、重复路线条目、非预期终态会报错。选择器另以 headless 实例化真实主场景，依次选择、触发动作按钮信号、重开并核对状态。`report.json` 给出每种子的计数与失败 ID。规则结构筛查忽略题面、动作名及常数，比较前置条件、变量引用、变更和有序事件；这是重复筛查，不是玩法语义等价证明。
- `live.py` 在新建的 `build/field-trials/<run>/game` 中复用仓库 canonical addon 与原有连接/生命周期脚本，不更新发行包。启动真实桌面 Hub、独立 Python CoreSDK Agent、真实 headless Godot；玩家测试夹具对本次专用 Hub 授权。Agent 只根据 `01-01` 的公开观察行动。检查两笔队列、Godot 两次执行、双方终局相符、干净退出，并写入 `receipt.json`。仅本机 loopback、临时配对；Agent 决策是合成策略，不是大模型。
- 两个命令都会打印本次证据目录。Windows 已记录的 `Failed to read the root certificate store.` 不是业务成功证据；本套件不更改 TLS，也不替代原发行 clean-import 门。按钮测试不是人工点击、窗口渲染或可读性验收。

## 自选练习：公开配方

在原大厅体验一个额外的配方练习，不改动原有 100 关，也不接入 Hub：

```powershell
& $godot --path games/field_trials -- --recipe-practice
& $godot --path games/field_trials -- --recipe-practice --recipe-swapped
& $godot --path games/field_trials -- --jump-practice
& $godot --path games/field_trials -- --jump-practice --jump-heavy
& $godot --path games/field_trials -- --lamp-practice
& $godot --path games/field_trials -- --lamp-practice --lamp-inverted
& $godot --path games/field_trials -- --salt-practice
```

两次配方练习的初始读数和目标一致，但底液、浓浆的剂量对调。配方在玩家界面明示，动作规则和目标说明由同一处定义生成；观察只传公开目标、读数和可用动作，不传规则卡。练习的封缸按钮只在达到指定比例后出现。题面明确声明「满足前提后开放：封缸」，伴玩可以预演后续解锁；它建议的第一步仍只能来自实时可用按钮。只有按键前提、没有这条公开声明时，不推测按钮会开放。自动检查会按真实大厅的按钮跑通配方、封缸、重开，并把大厅快照交给只读的 Rust 伴玩逻辑核对建议（不测试在线模型）。

`--jump-practice`（及 `--jump-heavy` 过冲回拉变体）在同一大厅加载可选的「跨沟公开力度练习」（保留原 `03-07` 对照不改），从同一份规则生成力度增减、解锁前提与起跳赋值声明。`--lamp-practice`（及 `--lamp-inverted` 极性反转变体）加载可选的「巡灯公开图例练习」（保留原 `08-10` 对照不改），同步生成二拍周期结算、界面亮灭图例与 `visible_phase` 公开快照。`--salt-practice` 加载可选的「盐田汛期公开规则练习」（保留原 `10-10` 对照不改），从同一份规则定义同时生成结算检查、界面储备状态行（指标、达标值、当前状态、截止时点）和 `visible_reserve` 公开快照，均不导出隐藏目标、状态转移表或通关路线。
