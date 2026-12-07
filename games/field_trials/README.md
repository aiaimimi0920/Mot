# 百境试炼：100 个可玩的短场景

从 Mot 根目录启动。`$godot` 指向本地 Godot 4 可执行文件（本机实测 4.6）。第一条启动真实窗口，不需要 Hub、模型、配对或联网：

```powershell
$godot = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
& $godot --path games/field_trials
& $godot --path games/field_trials -- --trial=08-09
```

在顶部选择关卡，设置 Seed，点「按种子重新开始」。读目标与当前仪表，只能点击当回合的合法动作；每次有效动作推进一个节拍。限时是**游戏回合**而非键鼠反应速度。「合作」是单玩家调度多个角色，并非网络多人模式。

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
