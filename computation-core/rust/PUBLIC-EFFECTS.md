# 公开动作预览、整拍观察与条件估算

这是 Mot 本地的可选作者约定，不是 G2A 标准字段。原百境试炼只显示题面、仪表和合法动作，没有逐按钮预览。原回放保持不变；下面的两组对照来自独立的 [Godot 示例](tests/replay/effect_panel.gd)，不能计入目录成绩。

## 当前快照

只有游戏已向玩家显示同一组数据时，才在 `state_brief.trial` 内同时提供 `visible_effects`。示例用同一组数值制作可见的 Label、Button 和快照。接收端能核对数值与当拍授权，不能凭一个 JSON 对象证明实际屏幕可见。不得把私有规则、事后回执、未来帧或解法转换成预览。

```json
{
  "turn": 2, "remaining": 4, "status": "playing",
  "legal": ["进水"], "state": {"水": 2}, "objective": "给储罐补水。",
  "visible_effects": {
    "kind": "gauge_caps_v1", "for_turn": 2,
    "checks": [{"gauge":"水","start":2,"max":3,"phase":"end"}],
    "changes": [
      {"choice":"进水","gauge":"水","phase":"action","delta":2},
      {"choice":"进水","gauge":"水","phase":"end","delta":-1}
    ]
  }
}
```

- `checks` 为 1–8 个不同公开仪表，每个仪表一个上限和检查时点。`start` 必须与当拍公开整数读数一致。已由货车、展柜、育苗题面解析出的上限也必须一致。
- `changes` 为 1–128 行，每个动作、仪表、阶段组合最多一行。动作须在当前授权、就绪状态和 schema 过滤后的合法列表内。`delta`（增减）与 `set_to`（设值）二选一。数值为有符号 64 位整数，运算溢出时弃答。
- 固定先算 `action`（操作后），再算 `end`（拍末），不按行序计算。拍末检查必须同时有两阶段的变化，零变化也要显式写出。只核对声明的时点和仪表，不保证整步安全或成功。
- 未提供整个对象时保留原建议及其不确定性；提供了却缺项、互相矛盾、出现额外字段或候选超限时，不发建议卡，也不改选另一个按钮。预览不能让本来应弃答的建议变成可确认动作。缺少调整量、配料剂量或预留证明时，`ask_next.why` 和 `observe.advice_explanation` 可解释原因。
- 每次从当前快照重新投影。预览数据参与票据核对：同一修订中改值、换检查时点或撤回预览也使旧票失效。仅打乱变化行的排列不改变结果。不写入玩家记忆。

## 复跑（本目录）

```powershell
cargo nextest run --locked --offline --test integration --no-tests=fail -E 'test(public_effects)'
$env:MOT_EFFECTS_GODOT = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
cargo nextest run --locked --offline --test integration --run-ignored ignored-only --no-tests=fail -E 'test(public_effects::godot)'
```

第二条测试使用真实 headless Godot 的控件树和输出，先对照文案、按钮和四个完整快照，再由合成 Core 将快照交给真实 Rust Agent。载重 1、上限 3 时，加 2 正好达到上限，加 3 则拦截；水量 2、进 2、拍末消耗 1 时，操作后检查会拦截，拍末检查则为 3。每组均检查问答、观察卡和无提交、无聊天、无数据库写入。不是桌面可读性、真实 Hub 或模型验收。

## 整拍观察

与上面的事前预览不同，这是对**过去**的本地按钮操作做比较。大厅把 `player_step: {"turn": 1, "choice": "进水"}` 与当前仪表同时显示并通过桥传给 Hub；仅在按钮成功推进时设置，重开或远程执行成功后 `choice` 为 `null`，非法动作不改快照。未接入的游戏可以省略整个字段。保留 `world.observe()`、原规则和目录夹具不变，不向回放注入测试玩家按键。

- 只在获准的同一会话、同一 epoch、公开关卡标识和题面相同、回合相邻、修订递增、剩余回合恰好减一时建立样本。关卡标识仅用于隔离。按钮必须属于上一拍过滤后的合法选项。仪表集合须一致，1–32 个公开整数；用于显示的名称仅接受 1–24 个字母或数字（含汉字）。不把缺测当零，不用队列结果或 Agent 建议猜玩家按键。
- 保存一个基准和最近 8 个连续样本，按按钮比较完整的整拍净变化，摘要最多列出两项变化。只由 `observe` 更新；`ask_next` 可对照上一拍立即回答，但不积累样本。断线、撤权、跳拍、无效观察或切局会断开历史。重复轮询不计数。历史不进入记忆库、模型或主动聊天；可选 `observed_change` 只在本地回答和观察中返回。
- 历史不能填补配方、预留要求或事前预览。对于仅按列表取首项的建议，若没有预览、至少两个合法按钮、连续两次按同一项且全部公开仪表与合法菜单都没变，就解释并暂停该建议，不改选别的按钮，不发票。按钮标记也参与确认前的快照核对。

## 目标进度与重规划

只有两种已能从题面解出目标和动作的机制支持改选：**双仓均衡**比较离均分还差几箱；**联动开关**比较几块板与目标不符。错位减少不代表步数减少，比如目标左亮右暗、单联翻左板时，从左暗右亮本可用一次双联达成；玩家先按单联后只剩右板错位，却需要再按两次。

- 只在没有 `visible_effects`、上一按钮仍可选、原建议为 `public_short_plan` 时考虑改选。连续观察中菜单及全部读数保持不变，某个题面能解释的按钮至少两次没有整拍净变化，才暂时排除它。无关按钮如“等待”不参与排除。没有净变化不等于按钮无效，环境也可能抵消动作。
- 从**当前**读数重新做等成本广度优先搜索，最多看剩余回合中的 12 拍、4096 个状态。整条假设路线只用当前获准且题面能解释的动作，不允许后半段依赖被排除的按钮。找到路线只推荐首步（`public_goal_detour`），不缓存后续操作；找不到则解释并暂停。原本弃答不会变成建议，预览否决也不会被绕过。
- 读数或菜单改变后重新判断，不永久禁用某个按钮。确认时重新读取快照并复核当局证据；即使修订相同，证据丢失也拒绝旧票，不擅自替换动作。Mock 测试核对明确确认仅提交一次首步，真实回环不发远程操作。

## 当局效果估算

对**配料订单**和**蓄力平台**，题面给出了目标，但没给按钮用量。玩家问下一步时，伴玩可以回答“如果接下来的整拍变化和刚才一样，会到哪里”。这不是按钮的固有效果，也不是已核实的路线。估算只补充本地 `observed_change`，仍保持 `choice: null`、`suggestion: null`，不发确认票，不发给模型或游戏聊天。

- 沿用最近 8 拍的连续窗口。动作前后都必须是能解读的公开状态，合法菜单不变，且两端都没有预览（包括格式错误的预览）。首次估算要求同一按钮至少两次相同且非零的完整净变化。换菜单、跳帧、额外仪表、未知按钮或出现预览，都不能跨过去拼样本。
- 配料同时跟踪水、色素，不允许超出订单；力度允许正负变化，只考虑向平台范围靠近且不过冲的步骤。仅使用当前获准、已观察到的调整按钮，复用有界搜索，最多 12 拍，另为当前可选的封缸或起跳预留其中 1 拍。凑不齐完整路线就不报下一拍预测，不猜未试过的按钮。
- 实际读数已符合订单或平台要求时，才可按原有授权和预览检查生成收尾建议。初始力度为零、目标更高且唯一准备选项是蓄力时，可以先准备；此后不会仅因为它仍可点就一直推荐。

## 变化后的重新学习

同一按钮的整拍净变化与上次不同时，立即停用旧估计。有可比较的旧估计时，面板同时给出推算值和实际值。差异可能来自动作、局面或环境，不能据此认定原因。**变化这一拍算新一段的第一条记录**。同一段内，参与路线的每个按钮都须重新取得至少 3 次相同、非零的完整净变化。配料中，即使只有底液发生变化，也不能拿变化前的浓浆数据补齐路线。

再有变化就从新的变化点算起，不用多数票、平均数或历史总次数恢复。旧读数滑出最近 8 拍时，变化点本身仍保留标记，直至它也滑出窗口。只有同段证据足够、方向和回合数仍可行时才显示恢复估算。这个标记和样本一样只在当局内存中，不跨会话保存。次数是保守门槛，不是统计置信度。

三组对照都从力度 16 开始，种子 42，同一题面、菜单、玩家按键（连续七次微调）。只改变测试环境事件。原版和新版第 2 拍都推算下一拍为 13，第 3 拍实际为 12，均立即停止。原版三组直到第 7 拍仍没有恢复估算。

| 场景 | 七拍公开力度 | 新版恢复及后续验证 |
|---|---|---|
| `relearn-shift` 持续变化 | 15、14、12、10、8、6、4 | 第 5 拍重新估算为 6，第 6 拍估算为 4，两次均符合下一拍。实测为 4 后才出现起跳建议。 |
| `relearn-spike` 一次偏差 | 15、14、12、11、10、9、8 | 第 6 拍重新估算为 8，第 7 拍实际为 8。最后对下一拍的估计 7 没有后续读数，不计入验证。 |
| `relearn-wave` 交替波动 | 15、14、12、11、9、8、6 | 撤回后没有再给出预测，也没有发起跳建议。 |

这是观察到变化后重新取样的对照，不是提前预知突变。三个场景停在 `Playing`，都未执行起跳。改前 / 改后回执目录（本机 `target/live-<编号>/receipt.json`）：

| 场景 | 改前 Agent `1E0BC302` | 改后 Agent `51FB17B1` |
|---|---|---|
| shift | `5ae548a3109c46cb8d88a677394244cb` | `0ea701456932432b8ae766eaedf585de` |
| spike | `582ef0acc83346ceba44cf5a516d5a4f` | `cab45d15afeb44c2960193fc6d30ebd5` |
| wave | `d0dc3233795a48819c7f226928fda4e5` | `fc14a9e2d9d7455ba2d6614cbe2b9ffa` |

## 条件路线比较

当配料或蓄力有多种可行首步时，面板会说明为什么选这一条。只比较能在 12 拍内且不超过剩余回合走完的路线，包括 1 拍收尾。预览、授权、采样和停用条件不变。没有完整路线就不做预测；只有一个可行首步就不显示对比。

1. **首步偏差**：对下一拍预计力度分别试算 ±1；配料则一次只改水或色素的一项，各 ±1。逐个检查偏差后的读数能否直接达标，或假设其后恢复原有变化，能否用当前有证据且获准的按钮按时达标。优先选择能覆盖更多情况的首步。这里比较的是 2 种或 4 种假设，**不是成功率**，也不表示发生偏差后会沿用旧估计。
2. **留有余量**：完成调整和收尾后，能额外留至少一拍的优先。
3. **整条路线的证据**：看所有调整按钮中观察次数最少的那一个，次数多的优先。按不同次数门槛分别找最短后续路线，避免只看首步，或只保留一条最快但观察较少的路线。
4. 再比调整拍数（少优先）、首步观察次数（多优先）。完全相同才用下文的上拍复核结果打破平局，没有验证过的并列首步则按固定顺序展示，不依赖菜单排列。所有路线每拍重新计算。

### 五组回环对照（2026-12-12）

种子 42。按真实控件结算后，「蓄力」整拍净变化为 −2，「微调」为 −1。第 5 拍全部到达力度 8，旧版都以「蓄力」开头。表中的次数为「蓄力 / 微调」的同段观察次数，调整拍数不含起跳。

| 场景 | 平台 | 剩余拍数 | 次数 | 新版的条件估算 |
|---|---|---:|---|---|
| `route-room` | 3–4 | 6 | 2 / 3 | 微调，4 拍。每种调整都观察了 3 次，仍能留 1 拍余量。 |
| `route-tight` | 3–4 | 5 | 2 / 3 | 蓄力，2 拍。全程微调没有余量；微调开头再混用蓄力虽有余量，但最少也要 3 拍，证据不再占优。 |
| `route-proof` | 3–4 | 6 | 3 / 2 | 蓄力，2 拍。与第一组对调观察次数，首步随之改变。 |
| `route-edge`、`route-cross` | 6–7 | 6 | 3 / 2 | 微调，1 拍。预计到 7，偏 1 后为 6 或 8，两种都能直接或经调整达标；蓄力预计到 6，若变为 5，没有观察过能调回去的按钮。 |

最后两组从开局到第 5 拍的读数和答复完全一致，新版都估计微调后为 7。第 6 拍环境都额外减 1：固定玩家按微调，实测 **6**，这时才有起跳卡；另一组故意改按蓄力，按此前变化应到 6，实测 **5**，当拍撤回蓄力估计。没有按起跳或确认任何卡片。五组均停在 `Playing`，不是自主通关。

两版各核对 27 次按钮操作、32 帧问答；同一个 Hub（`D00BA846`），各组前后按钮、公开状态、回合、修订号和操作卡选择一致，无远程操作、聊天或记忆库写入。下面是本机 `target/live-<编号>/receipt.json`，编号不随仓库分发。当前脚本严格检查新版预期。

| 场景 | 改前 Agent `51FB17B1` | 改后 Agent `2F179ADB` |
|---|---|---|
| `route-room` | `8b3738bba432433fb5e6783e529463f9` | `e6a164dd226f4e5d8dcb5c6cec84bc20` |
| `route-tight` | `20c26721ef404466a98a8811af4a9481` | `28d7b92089eb4287a62ca0150dd3f456` |
| `route-proof` | `5c64340a38614cc5a2f2060a0d3fb489` | `049731725e4a4413854217bec84f412d` |
| `route-edge` | `c5474ad72730481596ac65cc02af5501` | `3d8acc6888ad45aaae40b0690d664a6b` |
| `route-cross` | `067dcca31e6e4a4aa04664420544fec8` | `a11a7abcd4e14f59b358b77262443643` |

同版还复跑了原有配料（`3bc82b2ee27a4f3c86e4f42f96054ea0`）、持续变化（`326812b3481a41ebac76c5c00dea6c4d`）、一次偏差（`d725e402859940128a0ed71d9deeaae6`）和交替波动（`de80dc0d031a4aa49fcf4a968e7d888b`），四组原有断言均通过。

## 动态策略复核

上拍估计的首步是否应当再用一次，与上拍的读数是否吻合，是两个问题。伴玩先核对实际按键和结算，再按当前可用动作、当局样本、剩余回合重新比较。**沿用首步只用于打破完全平局**，不延续一串操作。

- 只有相邻、同一场景、同一目标和菜单的有效观察才能核对。实际操作与上拍估计相同，且全部读数吻合，才有平局优先权。配料要同时核对水和色素。不同按钮即使恰好到达同一读数，也不算上拍估计命中。
- 如果另一条路线更好，解释与继续按原按钮相比的取舍，即使原按钮已排到第三。重复原按钮不可行就说明原因。没有完整路线就暂停；净变化失配仍按前述规则撤回并重新采样，不把玩家主动换键当作原按钮失效。
- 仅在当局内存区分上拍复核依据和本拍条件估计，各自只有首步、下一拍读数及是否比较过多个首步。重复询问不写入，重复观察和仅版本刷新的帧不会推进。跳帧、菜单变化、预览、未知按钮或会话切换不能沿用。复核只改本地说明，不生成票、不发聊天、不写记忆库。

### 连续操作对照（2026-12-12）

种子 42，目标力度恰为 4，初值 24。固定玩家先按三次蓄力、两次微调，整拍变化分别为 −2、−3。第 5 拍五组都到 12。第 6 拍按键不读取伴玩答复。两版各核对 32 次操作、37 帧面板问答，逐组按钮、读数、修订、操作卡和终态一致。

| 场景 | 第 5 拍剩余 | 第 6 拍操作与实测 | 复核结果 |
|---|---:|---|---|
| `review-tie` | 4 | 微调 → 9 | 上拍估计吻合，两条路线并列。旧版改选蓄力，预估到 7；新版仍以微调开头，预估到 6。第 7 拍按微调实测 6，再微调会越过目标，改选蓄力。第 8 拍实测 4 才有起跳卡。 |
| `review-switch` | 5 | 蓄力 → 10 | 读数吻合，但继续蓄力会用完回合，改选仍有余量的微调。 |
| `review-stay` | 6 | 蓄力 → 10 | 与上一组只差一拍预算。两种走法都有余量，蓄力证据更多，继续蓄力。 |
| `review-other` | 4 | 蓄力 → 10 | 上拍推演的是微调到 9。玩家没有按微调，不算该估计失配，从 10 重算。 |
| `review-drift` | 4 | 微调 → 8 | 同一按键，实际比推算的 9 少 1，当拍停止估算，不沿用旧路线。 |

本机回执 `target/live-<编号>/receipt.json`，Hub 均为 `D00BA846`。五组都停在 `Playing`，没人确认或执行起跳；这不是自动通关或真实玩家胜率测试。

| 场景 | 改前 Agent `2F179ADB` | 改后 Agent `456BEF04` |
|---|---|---|
| `review-tie` | `16b6194acf94471396d1b7f2f5d6480b` | `6a2a003b12ec4ed88c3b7a4b90607b3e` |
| `review-switch` | `357661ab6a4a4b32977f8490fd334ca6` | `02ee1f4f3b1d4866b7f868b526d65cc5` |
| `review-stay` | `0a9f914d68754a5e91b0f35774188fbc` | `38ff14ad600148b19d02dc6b7b0561ee` |
| `review-other` | `e7f619f954544f97b98cd1ece693c4eb` | `103756a39a274db0a21395e89e1274f4` |
| `review-drift` | `6cee86f011d446508855c938c18705bb` | `c24bf77541db4d23bb1798c8af6f97ea` |

## 阶段目标与中断恢复

单向闸廊和双线换乘共用一个三阶段判断器。它只看可识别的完整题面、当前公开的凭证、位置、收尾标记、可用按钮和剩余回合。场景编号、测试参考路线、隐藏事件不参与判断。每次只给当前阶段的一个建议，后续动作必须等下一拍重新检查，不缓存操作队列。

| 当前公开状态 | 当前阶段 | 至少需要 |
|---|---|---|
| 在起点，未取得凭证 | 1/3 取牌或验票 | 3 拍，含出发和收尾 |
| 在起点，凭证有效 | 2/3 穿闸或乘支线 | 2 拍，含收尾 |
| 已离开起点，凭证有效，收尾标记为 0 | 3/3 交牌或换干线 | 1 拍 |

离开起点后缺凭证，不猜能否返回。收尾标记已出现但游戏仍在进行时，等待结算，不重复操作或宣布获胜。上表仅适用于完整的三项读数；旧式两项读数仍只支持起点处的原有判断，不能据此签发收尾建议。预览否决、按钮歧义或缺失时不给操作票。

阶段由当前帧决定，中途加入无需重演前几拍。相邻有效观察才解释前后变化；已经从新菜单消失的准备按钮可以解释进度，但不能再按。相同读数和菜单下，同一操作两次没有进展就暂停重复建议，进展恢复后重新判断。询问不积累样本，跳帧、换局、换题或出现预览不跨界描述阶段变化。确认时仍比对完整新快照，模拟 Hub 测试核实只提交选中的一步。

### 六组对照（2026-12-12）

种子 42，同一 Hub `D00BA846`，前后各 20 次固定玩家按键、22 帧问答；按键、可见仪表、回合、修订号和游戏终态逐组相同。前两组直接载入未改动的原关卡；后四组只在测试进程内修改卡片副本。

- `journey-gate` 和 `journey-rail`：旧版在出发后停止建议，新版分别补上交牌、换干线。收尾按钮仍由测试玩家点击。
- `journey-reset` 和 `journey-short`：第二拍整理后铭牌失效。剩 3 拍时回到取牌，重新核实后穿闸、交牌。剩 2 拍时旧版仍建议取牌，新版解释回合不足并暂停。
- `journey-blocked`：乘支线后验票标记丢失。旧版只有通用弃答，新版指出已经离开起点且缺凭证，没有把“查看”当成解决办法。
- `journey-stall`：前两次取牌均无变化。旧版继续提示取牌，新版暂停；固定玩家仍独立按第三次，实测取得铭牌后恢复穿闸、交牌建议。

回合不足与凭证缺失两组停在 `Playing`，另四组由固定玩家操作至 `Won`，不代表自主通关。两版均未远程操作、发送聊天或写入记忆库。本机回执：`target/live-<编号>/receipt.json`。

| 场景 | 改前 Agent `456BEF04` | 改后 Agent `9D45D362` |
|---|---|---|
| `journey-gate` | `af19248de0a64c6b82ae1459f564ede7` | `19e7747d559d4276a2fac4341f7a11c2` |
| `journey-rail` | `b02ab3e9e75740f282084090bd1fe10e` | `44df4702fc9347feaa42fb5e371bd9bd` |
| `journey-reset` | `2f069a25c1244a359565ef6d1c93f102` | `7717bd4038ee4a0481add0d60ccb562f` |
| `journey-short` | `1ec4a55d13874ad68ebb46bfac21dfc0` | `a02844b5b3f94524b50aa4a43e737c7f` |
| `journey-blocked` | `715357b107d94f7a9cba44fdd12732a1` | `dcf989a8054646bf801bee979d8e2dd1` |
| `journey-stall` | `2343095e934249119f75068bff176816` | `b39c2e6f8a324744a3694d973bacc038` |

同版另跑 `goal-replan`、`effect-estimate` 和 `review-tie`，原有断言通过。与上版相比，目录报告 `target/scenario-replay-da8f4867d5ab85af35a1b550563c07b8.json` 仅 `01-05` 和 `01-09` 的首帧说明变化。命中仍为 227/230，96 通过、3 失配、1 未跑，未将六组联调计入目录成绩。全量 Rust 测试 348 通过、1 失败、37 跳过，唯一失败为目录零失配断言。上次 Provider 计数失败本次未复现，未改动 Provider。

## 阶段规划与停滞恢复

[阶段规划器](src/field_hint/transfer/stages.rs)把“到了哪一步”和“这拍能不能建议操作”分开。题面与仪表决定阶段；再核对剩余回合、当前授权菜单中是否有唯一匹配项。出发后缺票时能解释所处阶段，但没有可执行的下一步。可用回合只是完成已知步骤的下限，不预测按一次就能成功。

- **双人绞盘**：闸未压下时，压闸和提升至少要留 2 拍；已压下时才建议提升。闸松开不等于高度上升，要对照相邻两拍的高度。没有公开的目标高度就不判断还需提升几次。
- **返工标签**：只处理题面指定的那件货。尚不能核实批次时不给加工、复检或装箱建议；有返工标记时给复检留出后续装箱的一拍，标记清零后才建议装箱。标记再次出现就回到复检。
- **连续无进展**：[当局历史](src/advice/signal/history.rs)只看最近 8 次相邻整拍，读数和菜单保持不变时才累计。阶段任务只暂停已实际尝试两次的当前建议；双仓与开关仅排除有模型依据的停滞按钮，仍要找到整条替代路线。阶段读数无效、批次尚未核实或有动作预览时，不把该拍当成通用历史，也不跨过它推断进度。历史不会提供授权。

### 两种前置条件的对照（2026-12-12）

同一 Hub `D00BA846`、相同种子 42。两组原关卡直接读取目录中的卡片，两组停滞变体只改测试进程的副本，让前两次压柄或复检的效果被环境抵消。固定玩家不读取建议，仍按第三次。两版各 20 次按键和 20 次面板问答，按键、可见仪表、回合、修订号和游戏终态一致。只有两处推荐动作改变：

- `stage-winch-stall`：第 2 拍结算后不再推荐第三次压柄。第 3 拍实际压下后才建议拉盘；高度上升且闸松开后重新建议压柄。
- `stage-rework-stall`：第 4 拍结算后不再推荐第三次复检。第 5 拍标记确实清零后才建议装箱。两组返工场景在批次未核实前都不给票，新版同时说明原因。

| 场景 | 改前 Agent `9D45D362` | 改后 Agent `BA5EFA8B` |
|---|---|---|
| `stage-winch` | `ecee69d7ae984a3d9fb40972cbada58e` | `6b239eb89f1c41e5a116a337dc072885` |
| `stage-winch-stall` | `69f0b3716f2f47b1af111ec924fd1427` | `eab0c7e3b942462aa8e299396d2b8888` |
| `stage-rework` | `e2a2ce785780456690b402cf8f1d70d2` | `511ecd5ce95947ac93271d2975ddf96a` |
| `stage-rework-stall` | `d301310aaf474ba8bea30893229acfd1` | `f5330d3f38614c5b8cec3d7e6e2798db` |

同版重跑上节六组旅程，22 帧的建议、理由和面板文字完全一致。`goal-replan`、`effect-estimate`、`review-tie` 也通过。共 13 组真实本机回环，均无远程动作、聊天或记忆库写入。固定玩家操作到 `Won` 不是智能体自主通关，不代表真人、桌面画面、实体麦克风或大模型验收。

全量 Rust 测试 354 通过、1 失败、37 跳过。唯一失败仍是 `suites::replay::catalog_batch` 要求零失配。新版 `target/scenario-replay-e9becd7f00e96bb5b561bbe3f20ac09a.json` 与上节 `da8f4867…` 报告逐字节相同：227/230 命中，96 通过、3 失配、1 未跑。新联调不计入目录成绩。

## 双表目标与按键效果

这是可选的玩家可读题面格式，不新增协议字段，不要求通用自然语言理解。沿用 `trial.objective`，例如：

> 双表目标：暖=4，湿=2。按键效果：白键（暖+1，湿+1）；青键（暖+2，湿+1）；灰键（暖+1，湿+0）。读数不得为负。

- [题面解析](src/field_hint/short_plan/pair/declared.rs)要求两个不同的公开整数仪表、两个精确目标、1–8 个不重名的按钮。名称为 1–24 个字母或数字（含汉字）。数值使用十进制整数 0–999，不带前导零；变化量必须显式写符号，零写成 `+0`。按仪表名对应，两个增减项可以交换顺序。缺项、同名、附加条件、额外公开仪表或同时提供本拍预览时，都不从菜单猜测。上限预览本身仍只能否决建议。
- [双表模型](src/field_hint/short_plan/pair.rs)与双仓搬运、开关翻转共用起点、目标、动作、进度与最短路线搜索。按键效果只说明按键本身，不包含随后可能发生的环境事件。仅保留当前获准的已知按钮，整条推演中的读数都要在 0–999 内。搜索最多 12 拍、4096 个状态，不超过当前剩余回合；等长时依题面声明顺序，不依菜单排序。找不到完整路线就暂停，不宣称任务无解。
- 进度说明比较两项仪表与目标的绝对差之和，不拿它当步数。当前帧只建议首步，下一拍以实际读数重算。两次停滞后，替代路线的任何一步都不能依赖该按钮。找不到替代时另有[一次有条件的重试](#双表停滞后只重试一次)。授权或目标变化会使原票失效。读数达标也要等游戏结算。

### 双表验证（2026-12-12）

用 [固定玩家](tests/hint_player.gd)操作 [独立示例](tests/pace_player.gd)，与 [逐拍期望](tests/live_journey.ps1)比较。两版各 17 帧，按键、可见仪表、回合、修订号和游戏终态一致。只看建议按钮或应暂停，命中从 **11/17 到 17/17**（含 1 次应暂停）。不是自主通关率。

- `pair-heat` 与 `pair-renamed` 同时更换仪表和按钮名称。旧版按菜单首项选择，恰好符合预期；新版分别算出以青键、晴空开头的 2 拍路线。
- `pair-swap` 仅交换白键和青键的效果，`pair-target` 仅将目标从 4/2 改为 2/2。两组旧版都仍选青键，新版两拍都选白键。
- `pair-stall` 与 `pair-tight` 前两次青键被环境抵消。剩 4 拍时可以全程不用青键，建议从白键开始；玩家按下后局面改变，按新读数重新选择青键、灰键。只剩 3 拍时不能绕过青键，当时的版本暂停。玩家独立再按一次青键、读数变化后才恢复建议。

同一 Hub `D00BA846`、种子 42，本机回执为 `target/live-<编号>/receipt.json`：

| 场景 | 改前 Agent `BA5EFA8B` | 改后 Agent `3BD311D8` |
|---|---|---|
| `pair-heat` | `03025df14dde4c8aae75d3c71511c128` | `63414ce60dd84e5e837944ba503826ca` |
| `pair-renamed` | `27320915cee04c43b70a015a3b3c3439` | `e253fc87941545ad9c13019572ed46c9` |
| `pair-swap` | `6995cbed4ef14ccaad9ed7e0225f43be` | `281d30b09f6e45819a51932f30814c0e` |
| `pair-target` | `886b65ec372f46f6a7b33f51ad1b219e` | `514a21acbb6248cea783a646d7b955c6` |
| `pair-stall` | `c2b9100b5f0a466a8f3e06334a2c025d` | `580a7d7c60774fe6aa7447207620c9ea` |
| `pair-tight` | `ae9a28e04f00437ea9526c3cfe5cbfd0` | `bab10f92c0fd4d98b737e876188d330f` |

另跑 `goal-replan`、`journey-stall`、`stage-winch-stall`、`effect-estimate` 和 `review-tie`，34 帧观察回执与上版相同。11 组本机回环均无远程动作、聊天或记忆库写入。Rust 测试包含独立穷举对照（7 种可用按钮组合 × 3 个起点 × 25 个目标 × 4 种拍数，共 2100 组）。全量 362 通过、1 失败、37 跳过，唯一失败仍为原目录零失配断言。报告 `target/scenario-replay-66c5543af5eb23ea5565bdc3defaad35.json` 与上版 `e9becd7f…` 逐字节相同，命中仍为 227/230。独立示例不计入原目录。

## 多表目标与拍末限制

继续使用玩家可见的 `trial.objective`。原「双表目标」仍只允许两项等值读数；以下是独立的可选语法，不是对自由文本或游戏脚本的推断。

> 多表目标：产=3至4，温=0至4，电=0至1。按键效果：快制（产+2，温+2，电-1）；稳制（产+1，温+0，电-1）；等候（产+0，温+0，电+0）。拍末限制：第2拍温=0。读数不得为负。

- [题面解析](src/field_hint/short_plan/pair/declared.rs)要求逐一列齐 2–4 项公开读数；1–8 个按钮，每个都要按名称写全增减量，允许乱序，零写作 `+0`。目标和限制可为等值或闭区间，数字 0–999。可省略整句「拍末限制」；列出时最多 8 项，以「；」分隔，拍号 1–999。例如 `第1至3拍电=3；第2拍温=0至2`。同一读数的限制时段不能重叠。缺项、冲突、额外语句或另附本拍预览时不发建议。
- [规划器](src/field_hint/short_plan/pair/model.rs)把当前 `turn` 视为已完成的拍数。对每一步先应用按键增减量，再检查该拍全部限制，最后才判断是否到达目标。中途加入只核当前和未来，不推断历史；已达标后等游戏确认。只在还有未来限制时按拍数区分相同读数，不会凭空补等待。沿用 12 拍、4096 状态、全程合法菜单及剩余拍数上限。
- 进度是各读数到最近目标范围的距离之和，区间内记零，不是剩余拍数。有限制时，明示全零的等候按键不算停滞；非零效果重复落空仍要检查整条绕路。只给首步，下一拍依实际读数重算。确认前重新核对题面、授权和最新观察；限制改动即使没有更新修订号，旧票也不能提交。

### 多表验证（2026-12-12）

同一 Hub `D00BA846`、种子 42，在本机运行 headless Godot 和 Rust Agent。[固定玩家](tests/hint_player.gd)不读取建议，独立按键；[检查脚本](tests/live_journey.ps1)逐拍核对观察卡、票、路线拍数、进度说明和「问队友」的实际回复。6 组两版的 16 次按键、各项读数、17 帧回合和修订号、游戏终态一致。只按按钮或暂停计，**2/17 → 17/17**。旧版全部弃答，仅碰对两次暂停，原因是未识别格式；新版 15 次给出预期首步，2 次说明剩余回合内未找到完整路线。固定玩家 5 组到达 `Won`，短预算组停在 `Playing`，不是智能体自主通关。

本机回执为 `target/live-<编号>/receipt.json`：

| 场景 | 逐拍建议 | 改前 `3BD311D8` | 改后 `A98B7D1F` |
|---|---|---|---|
| `multi-free` | 快制、快制 | `051ce31a1f45454f91600a3e88e8386a` | `7146db59580142599b0315adce90662a` |
| `multi-wide` | 快制、稳制 | `5f30bb1ea68d47d4b6044195476e6984` | `1f1c2418e3324dbf9457b7d4fd6e0de0` |
| `multi-cool` | 稳制、稳制、快制 | `89ca30250d2545b8ae91da6c5c7ca881` | `0ca37a2a4c67424db9f3afb58e688731` |
| `multi-short` | 两次均暂停 | `36b4e4dbdc5847cdb1c3073bb2cc6156` | `0b5de70df47b482fa88f7b9f1f9e35ee` |
| `multi-wait` | 等候三次，再快制两次 | `ea547ab59429431386841ef752b4800d` | `e6de768f9d424daaa2da44e889f1ca01` |
| `multi-four` | 快制、稳制、稳制 | `e7c97e8b60dc47479f58e241f27dade2` | `8259d23da1654b11808f35596913d3dd` |

初始产/温/电为 0/0/3。`multi-free` 无时段限制，`multi-wide` 要求第二拍温度不超过 2，`multi-cool` 则必须为 0。第一拍快制仍合法，但到第二拍已无法降温，所以要从第一拍起换路线。`multi-short` 仅把预算从 3 拍减到 2 拍。`multi-wait` 前三拍必须保留全部电量；`multi-four` 增加第四项目标并打乱效果中的仪表顺序。

[独立穷举](src/field_hint/short_plan/pair/windows_tests.rs)对照 3150 组（7 种可用按钮组合 × 3 个温度上限 × 2 个电量下限 × 5 个起始拍 × 3 个起点 × 5 种预算），可达性、最少拍数和首步均一致。[集成测试](tests/suites/goal_replan/resources.rs)另验同修订号换限制后拒绝旧票、预算不足撤回、停滞绕路、预览冲突和越界输入。

另跑旧版 6 组双表及 `goal-replan`、`journey-stall`、`stage-winch-stall`、`effect-estimate`、`review-tie`，51 帧观察回执不变。新版 17 组联调均无远程动作、聊天或记忆库写入。Rust 全量 371 通过、1 失败、37 跳过；唯一失败仍为原目录零失配断言。报告 `target/scenario-replay-c074971a12bf69a2bbd05fc0d7eb0091.json` 与 `66c5543a…` 逐字节相同，命中 227/230，96 通过、3 失配、1 未跑。新示例不计入原目录。未测真人、实际桌面游戏画面、实体麦克风或真实大模型。

## 按键前提与有序事件

在「多表目标」的按键效果之后、拍末限制之前，可以依次写两句可选的公开规则。例如：

> 多表目标：产=3至4，温=0至2，电=0至1。按键效果：快（产+2，温+2，电-1）；稳（产+1，温+0，电-1）。按键前提：快（温=0，电=1至3）；稳（电=1至3，温=0至4）。按后依次触发：温=3至9，电=0至2时（温-2，产-1，电+0）。拍末限制：第1拍温=0至2。读数不得为负。

- **按键前提**：每个按钮最多声明一次，括号内各项必须同时成立。只在已声明、当前可用且已获准的按钮中选择；前提只能收紧范围，不会假设未开放的按钮一定会解锁。每次推演后续步骤和绕路时都按当时的模拟读数重新检查。
- **按后依次触发**：1–8 条有序事件，每条有至少一个条件，效果必须写全各表增减量。一个条件组中同一表只能出现一次。只允许对应的公开表名、等值或闭区间；不执行表达式，不读取关卡脚本。每拍先应用按键增减量，再按声明顺序各检查一次事件。后项能看到前项的变化，不会回头重复触发。每次应用后读数必须在 0–999；最后依次核对拍末限制和目标。顺序依据 [Godot 结算代码](../../games/field_trials/world.gd#L97)。
- 正常建议说明首步的预计拍末读数，有事件时还会标明预计触发数。预测不是观察证据，不下发后续步骤；下一拍从实际面板重算。按键效果正好被公开事件抵消时，可以依此等待时段结束，不当作按键失灵。题面外的变化不能提前预知。

### 条件触发验证（2026-12-12）

同一 Hub `D00BA846`、Godot 种子 42。固定玩家和实际游戏事件不读取 Agent 回复。[逐拍核对](tests/live_journey.ps1)首步、剩余路线拍数、预测读数、事件数、票和「问队友」的面板文字。8 组两版的 17 次按键和仪表、18 帧回合和修订号、终态均相同。只看建议按钮或应暂停，命中 **1/18 → 18/18**。旧版全部因格式未识别弃答；新版 17 次建议首步，1 次因剩余回合不足暂停。固定玩家 7 组到达 `Won`，短预算组停在 `Playing`，不是自主通关率。

本机回执为 `target/live-<编号>/receipt.json`：

| 场景 | 逐拍建议 | 改前 `A98B7D1F` | 改后 `39987125` |
|---|---|---|---|
| `trigger-high` | 快制、快制 | `0fe7fafb7a0f47e690935fdf1ff51874` | `68db45964e1c405495c495d0137967d5` |
| `trigger-low` | 稳制三次 | `4b97a3968f1442efb501e857f2e489ef` | `53ac45e634d74ee1b8a56e6e3d6a1e16` |
| `trigger-chain` | 快制（触发两项事件） | `6ad1fa2bb90b457dac6dc772d079da80` | `4a02b15974da45488c2fa2d7faf172e0` |
| `trigger-reverse` | 稳制三次 | `134d389d68ed4b718d7b577d734f3a25` | `5878d18cb8d14465a9e2c8124455b3d6` |
| `trigger-gate` | 快制、稳制 | `21be071ac81c41709fd666c31af92676` | `bfe8b2bea0fb46b08488caab0a98f51d` |
| `trigger-lock` | 稳制、快制 | `5bd175f605e44d1c8145cbbf550cbf55` | `9c9e8dbfdd484c208d4d2cdda5f9910f` |
| `trigger-drift` | 快制、散热、稳制 | `b5cb4e1441414a02a9f63e2eed7cbda0` | `b236220374b942c9b14b178303abf6f2` |
| `trigger-short` | 快制、暂停 | `a0efcaa809374d239ea7e1636ffe5e6b` | `33d880e8d4d8452fb400e7606309d780` |

- `high/low` 只改变触发温度下限，`chain/reverse` 只交换两项事件的顺序，`gate/lock` 只收紧稳制的按前温度条件。三组对照的首步均相应改变。
- `gate/drift/short` 的题面和首步相同。按快制后均预测产/温/电为 2/2/2，后两组实际为 2/4/2。剩两拍时先散热再稳制；仅剩一拍时停止建议。不能把两次温度预测偏差当作预测命中，也不把隐藏的升温写回题面。
- [独立模拟](src/field_hint/short_plan/pair/trigger_tests.rs)对照 4032 组（2 种前提 × 3 个触发阈值 × 2 种事件顺序 × 7 种可用按钮组合 × 12 个起点 × 4 种预算），可达性、最少拍数、首步均一致。[集成测试](tests/suites/goal_replan/triggers.rs)另验条件改变使旧票失效、停滞绕路、已知抵消、预览冲突和越界输入。

另跑原 6 组多表、6 组双表、`goal-replan`、`journey-stall`、`stage-winch-stall`、`effect-estimate`、`review-tie`，68 帧观察回执与上版相同。新版共 25 组本机回环，无远程动作、聊天或记忆库写入。未测真人、实际桌面游戏画面、实体麦克风和真实大模型。

Rust 全量 378 通过、2 失败、37 跳过。原目录报告 `target/scenario-replay-15ff5cb32eb44bd8a1bc244210fd0d73.json` 与 `c074971a…` 逐字节相同，227/230 命中，96 通过、3 失配、1 未跑，仍未达零失配。另一次失败是 `provider::session::goal_tests::settled_noop_escalates_and_blocks_resubmitting_the_same_step` 的 `billable_calls` 为 1 而非 2，复用同一测试二进制单独复跑通过；未修改 Provider，原因未定。

## 当局预测偏差

多表题面明确声明按键前提或有序事件时，伴玩已有一项可核对的预测。题面预测仍在原说明中，条件估计只在本地 `observed_change` 补充。修正值不写回公开状态、不替换按键效果、不进入操作票、主动聊天或记忆库。后续的[风险感知重规划](#风险感知重规划)用同一批偏差另做一次路线检查。

1. [上一帧投影](src/field_hint/short_plan/pair/projection.rs)只覆盖当时合法、前提成立、结算可核实的按键。按**玩家实际点击**的按钮，逐表计算「本拍公开实值 − 上拍按题面推算的拍末值」。基准已经包括声明的全部触发事件，绝不减去先前的修正值。
2. [当局比较](src/advice/signal/history/residuals.rs)复用最多 8 拍的连续历史。同一按钮、同一公开事件分支、同一拍末限制时段，全部仪表的偏差向量连续 3 次相同且非全零，才对同条件的下一次首步预测加一次偏差。事件数量相同不等于触发项相同。
3. 偏差变化后立即停用，变化的这一拍可以作为新样本的第一拍。换局、换题、菜单变化、操作证据缺失、预览冲突或观察中断均不拼接旧样本；重复询问、刷新不算新样本。越界的修正值不展示，也不把旧按键的修正估计套到新按键上。

### 偏差修正验证（2026-12-12）

同一 Hub `D00BA846`、Godot 种子 42。每组玩家独立按 8 次「制件」，题面每拍产 +1、电 −1，另有公开事件温 +1。环境额外变化不发给 Agent。两版各 64 次按键，实际仪表、终态、修订、按钮建议和题面预测一致。下面按**按键前的本地回复**对比**下一拍实际仪表**，产、温、电必须全对才计一次命中；有修正就取修正，没有就取题面预测，不事后择优。

| 场景 | 命中（每组 8 次） | 改前 `39987125` | 改后 `33EBA1C4` |
|---|---:|---|---|
| `bias-clean` | 8 → 8 | `412b6892e0a346afbef722725403b48f` | `45beed148b49456ba6cbf93d2010017b` |
| `bias-once` | 7 → 7 | `6455f49994ab4a8c8fd6d1dc9b642e2a` | `0f93c0a954ff4a979d7fbdb57bed7ea5` |
| `bias-steady` | 0 → 5 | `09efd27d37b9467e98066fbaa7da6069` | `16e04b489dc74474bd4b785c38541584` |
| `bias-cool` | 0 → 5 | `2a832ecbd5a44789844f4ed1fe47eedd` | `3eee8124dfe44ea98e6e02bcd208336b` |
| `bias-shift` | 0 → 2 | `b52e13f412b04ac38c65763b38147991` | `c3f66334249a4647b4ee082c4641056b` |
| `bias-stop` | 5 → 4 | `9ed077d4b354479f9fd91d07d8e34f08` | `16f8b05cd077447780df38d913e48926` |
| `bias-switch` | 0 → 2 | `017cacb38800446ba471a16894e3ab80` | `9bfe6b00e6074b01ab35a010cf2dccaf` |
| `bias-wave` | 4 → 4 | `6a2d8f7c004347268b71d0172bd2c81f` | `f6c6ff90907f4200a16e60becba8b84f` |

题面预测仍为 **24/64**；按本地修正口径为 **37/64**。16 次修正命中 14 次。无偏差、单次突变和交替偏差均未触发修正。固定 +1 和 −1 从第 4 拍起修正。`switch` 第 4 拍起换成另一项同效果事件，尽管触发数量相同，仍重新积累三拍，第 7 拍才恢复修正。

两处修正失误都在第 4 拍：前三拍都额外升温 1，预测温度 8；`shift` 改为额外升温 2，实测 9，`stop` 不再额外升温，实测 7。后者比不修正**少命中 1 次**。两组均在看到第 4 拍实值后停用旧修正；只有 `shift` 在第 7 拍起恢复。校准不能提前预测未知突变，不等于选择正确率或自主通关率。

[集成测试](tests/suites/goal_replan/residuals.rs)另验四表偏差、时段边界、刷新去重、缺帧、授权、越界和旧票。重跑上阶段 25 组，86 帧建议、理由和面板文字与改前相同。新版共 33 组本机回环，均无远程动作、聊天或记忆库写入。未测真人、实际桌面游戏画面、实体麦克风和真实大模型。

Rust 全量 385 通过、1 失败、37 跳过。Provider 计数失败本次未复现。唯一失败仍为目录的零失配断言；报告 `target/scenario-replay-ec5e0e64e4ad5d821148982b02ce5516.json` 与 `15ff5cb3…` 逐字节相同，227/230 命中，96 通过、3 失配、1 未跑。

[逐拍评分脚本](tests/score_bias.py)接受同一版的 8 个回执编号（`target/live-<编号>/receipt.json`）。在 `computation-core/rust` 用下列命令复算本机结果；重跑后替换为新一组编号。列依次为题面命中、本地命中、修正次数、修正命中、修正失误拍号。

```powershell
python -B -X utf8 tests/score_bias.py 45beed148b49456ba6cbf93d2010017b 0f93c0a954ff4a979d7fbdb57bed7ea5 16e04b489dc74474bd4b785c38541584 3eee8124dfe44ea98e6e02bcd208336b c3f66334249a4647b4ee082c4641056b 16f8b05cd077447780df38d913e48926 9bfe6b00e6074b01ab35a010cf2dccaf f6c6ff90907f4200a16e60becba8b84f
```

## 风险感知重规划

以前只在本地预测下一拍。现在沿用相同的三次连续样本门槛，**先要求题面本身存在完整路线**，再检查偏差持续时能否走完。偏差只能收窄选择，不能靠额外产量把没有公开依据的操作变成建议。

- [路线搜索](src/field_hint/short_plan/pair/model.rs)让两组读数从当前实值出发，尝试相同的按键顺序。每组分别检查前提、结算按键与有序事件、检查拍末限制、判断目标。第二组只在同一按钮、同一组触发事件和同一组有效窗口下，给整拍结果叠加一次偏差，再检查限制。换分支不再叠加，但之前累积的差异保留。先达标的那组停在终态。
- 搜索按两组读数和还会影响结果的绝对拍号去重。每次最多 12 拍、4096 个状态，只用当前获准且未被停滞规则排除的按键。未找到共同路线时不给票，**不等于判定无解**。共同路线是后续[自适应风险决策](#自适应风险决策)的比较基准。
- 首步或所需拍数改变时，建议卡标记 `public_risk_detour`。卡片只写拍数上界、首步和题面推算的读数；偏差和样本数仅供本地查看。[确认](src/agent/offer.rs)重新拉取完整面板并复核当局证据，即便修订号没有变化，证据丢失也拒绝旧票。只提交已确认的一步，不缓存后续按键。

### 六组回环对照（2026-12-12）

同一个 Hub `D00BA846`、headless Godot、种子 42、[游戏规则](tests/risk_card.gd)和[固定玩家](tests/hint_player.gd)。两版各 **27 次按键、28 次问答**。逐帧对照按钮、仪表、修订和终态，仅下表中 4 组的第 3 拍末答复变化，其他 24 帧完全一致。编号对应 `target/live-<编号>/receipt.json`。

| 场景 | 第 4 拍前建议 | 结果 | 改前 `33EBA1C4` | 改后 `03B7D897` |
|---|---|---|---|---|
| `risk-early` | 快制 → 稳制 | 提前换路：两拍后会超过 8 | `7dd08f626fe24cb090ef574b7bbaf8bf` | `36a14233e670441b8a1dcba5b21bcdcb` |
| `risk-now` | 快制 → 稳制 | 本拍就可能超过 7 | `0bc7e6ba9620461d96b1fd58cf51b644` | `4ed9b084909843f0bbb24aafae5a2728` |
| `risk-none` | 快制 → 无票 | 没有替代按钮，暂停建议 | `2b27dbdfe829496cb080538815fb3bb0` | `a0f079d32eb84ae3884d8c6a54166780` |
| `risk-room` | 快制 → 快制 | 上限 10，刚好能到 | `28d1c21dc0334dbdbebf7fcd6f29e0c1` | `55003e490f8543e0ab065535ae1cd5ec` |
| `risk-once` | 快制 → 快制 | 只有一次偏差，继续观察 | `ab18714a61e043eb9abc2353984ed334` | `7b8f7643863a480c8d3c017d85b38589` |
| `risk-reset` | 快制 → 稳制 | 偏差随后消失，下一拍恢复快制 | `812ac7b671cc40aa8eb10a87a4b939bb` | `b619f6f1d65f46fd8bdac2a6d9c6b9ff` |

`early`：前三次「快制」题面每次升温 1，实际每次升温 2。当前温度 6，题面继续快制会到 7、8；偏差延续会到 8、10。**第 4 拍到 8 尚未越界，但温度超过 6 后已不能选稳制**。提前建议稳制，再按实际结算重算。固定玩家走稳制、快制，实测 6、8。

`reset`：第 4 拍前的公开证据与 `early` 相同，建议也一样。玩家仍按快制，偏差恰好消失，温度到 7，稳制从菜单消失，下一拍恢复快制。这次改选事后看并非必要。[集成测试](tests/suites/goal_replan/risk.rs)另用**菜单不变**的情况核实撤回修正，还覆盖预算、授权、同修订号失去证据和确认只提交一步。五组 `Won` 和一组主动停在 `Playing` 都是固定玩家的结果，不是自主通关率。

[独立枚举](src/field_hint/short_plan/pair/risk_tests.rs)逐条尝试按键序列，比较是否可达、最少拍数和首步。3 种目标 × 2 种上限 × 2 种前提 × 2 种窗口 × 4 种菜单 × 4 种偏差 × 4 种预算，共 **1536** 组一致。Rust 全量 391 通过、1 失败、37 跳过。失败仍是 `suites::replay::catalog_batch` 要求零失配；`target/scenario-replay-46018e72fe38202948d4f8506bfb0137.json` 与上版 `ec5e0e64…` 逐字节相同，96 通过、3 失配、1 未跑。

另复跑 33 组既有场景，共 **150 帧**的建议、理由和面板文字与改前完全相同。八组 `bias-*` 题面预测仍命中 24/64，本地估计命中 37/64，16 次修正命中 14 次。新版共 39 组本机回环，未发生远程操作、聊天投递或记忆库写入。未测真人、实际桌面游戏画面、实体麦克风和真实大模型。

## 自适应风险决策

当场换路未必划算。例如连续三次快制比题面多升温 1，马上换路需要 3 拍；先快制一次，若恢复正常再快制，2 拍完成，若偏差延续则改用两次稳制，仍能在 3 拍内完成。只有按下一次按钮后能从公开读数区分这两种结果，才值得考虑这种走法。

[实现](src/field_hint/short_plan/pair/feedback.rs)先保留原来的题面路线和共同路线要求。两者都存在、原首步就是有偏差的按钮、换路要多花拍数且当前没有停滞排除项时，最多再做两次有界搜索：

1. 首步按题面结算，按新读数、绝对拍号和收窄后的可用菜单核实，原计划的用时仍可达到。
2. 首步偏差延续，必须不越界、不停在原地。检查**不再依赖该按钮**的后续走法。首次连续 3 次时，最坏用时不得超过立即换路；连续 4 次及以上时，两种结果都必须更快。这个阈值是决策规则，不是从样本推算出的成功概率。
3. 任一项核实不了就保留原决定。通过时标记 `public_risk_recheck`，题面拍数不冒充两种情况的用时上界。偏差与取舍只在本地说明。实际结算后重新观察，不执行缓存的后续步骤。即使按钮同名，[确认](src/agent/offer.rs)也要求相同面板、证据和决策类型。无共同路线仍暂停，不能通过再观察绕过。

### 六组自适应对照（2026-12-12）

同一 Hub `D00BA846`、headless Godot、种子 42。两版各 **32 次固定玩家点击、33 帧问答**。四组的第 4 拍前建议发生变化，其余 29 帧完全相同。下表后两列是两版的本机回执号。**最早完成拍号另算**：[独立验证](tests/score_feedback.gd)直接使用游戏的 `world.gd` 和相同的[夹具](tests/risk_card.gd)，前三拍固定快制，第四拍分别指定精制、快制，枚举后续所有合法按键。不是玩家实耗对比，也不是智能体自主通关时间。

| 场景 | 第 4 拍建议 | 最早完成拍号（精制 / 快制） | 改前 `03B7D897` | 改后 `0FF4CA36` |
|---|---|---|---|---|
| `adapt-clear` | 精制 → 快制 | 5 / 5 | `72304f78628147af8f34fc45e4dfbdf2` | `841d11bf43724c849d20dbc637925a35` |
| `adapt-stay` | 精制 → 快制 | 6 / 6 | `22d2deb89be64c2996e6e3aa556a0f16` | `ccd1862bca6243afb8f92ec07e704630` |
| `adapt-known` | 精制 → 快制 | 7 / 7 | `792f3209a76c4f8f88448ca6acaaffa8` | `a927af71962f4fd4959e0c41cbfadc08` |
| `adapt-equal` | 精制 → 精制 | 5 / 5 | `239218b7d7644c2bab4bbddacda23c6d` | `dda6c94d7ecb439692313b4d8fd1cea1` |
| `adapt-tight` | 暂停 → 暂停 | 无 / 无 | `b5202a38484b45608f5ee4aa68250789` | `8b22032732394257a95de152bfc5ecfc` |
| `adapt-gain` | 精制 → 快制 | 7 / 6 | `92f009b1600344689116ee6abca1008c` | `9b1ecd4621be40929db06b26270f6a19` |

- `gain`：第四拍精制只能到产 7、温 8，还要三拍稳制；快制到产 8、温 8，两拍稳制即可。**最早完成从第 7 拍提前到第 6 拍**。
- `clear/stay` 在做选择时公开信息相同。前者第 4 拍起每拍额外降温 1，精制也受益，两种首步都能第 5 拍结束，不能把题面预计节省的一拍算成实际收益。后者额外升温持续，看到温度 8 后改用稳制。两种首步都要 6 拍。
- `known`：连续第四次偏差后，不再为打平的结果推迟换路。`equal`：立即改选不增加用时，仍选精制。`tight`：没有共同路线，仍无票。`risk-early/reset` 也保持此前的保护：再按一次就可能失去补救按钮，不能根据事后才知道的偏差消失提前冒险。

[枚举测试](src/field_hint/short_plan/pair/feedback_tests.rs)对照 384 种题面和 1–4 拍预算下的公开路径；有公开路径时再核对两种证据强度的建议。[集成测试](tests/suites/goal_replan/feedback.rs)覆盖同一面板不同证据、询问去重、失证后同名旧票失效、拒绝及单步确认。原 39 组回环 **178 帧**建议、理由和面板文字完全不变，八组偏差预测仍为 24/64 和 37/64。新版共 45 组本机回环，未发生远程操作、聊天投递或记忆库写入。未测真人、实际桌面游戏画面、实体麦克风和真实大模型。

Rust 全量 396 通过、1 失败、37 跳过。唯一失败仍为 `suites::replay::catalog_batch` 要求零失配。报告 `target/scenario-replay-5ad3d1c40e1a192602a2c973adc11bc3.json` 与上版 `46018e72…` 逐字节相同，96 通过、3 失配、1 未跑。

只复算两种首步的完成代价，在 `computation-core/rust` 执行（输出 0 表示预算内不能完成）：

```powershell
$godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
$script=(Resolve-Path tests/score_feedback.gd).Path
& $godot --headless --path ../../games/field_trials --log-file "C:/Users/Public/nas_home/AI/GameEditor/linshi/mot-feedback-$([guid]::NewGuid().ToString('N')).log" --script $script | Out-Host
if ($LASTEXITCODE -ne 0) {throw "score_feedback failed: $LASTEXITCODE"}
```

## 逐拍跟随建议的闭环对照

2026-12-12，同一 headless Godot `CD6210C5`、本机 Hub `D00BA846`、场景脚本摘要 `4F6E1E65`、种子 42。[20 个场景](tests/follow_cases.json)每版各跑一次，按场景配对，不是随机玩家胜率。三版共 **60 局、255 次问答、239 次实际按钮操作**。清单是本机 `target/follow-b3139f9f70ec48b9af0395b129fe7352.json`，每项包含对应 `target/live-<id>/receipt.json` 的编号与 SHA-256。

[跟随玩家](tests/follow_player.gd)只读取「问队友」答复第一行，按唯一匹配且可用的可见按钮，不从上拍回顾、控制文件或预设路线取按键。[控制脚本](tests/live_follow.ps1)核对观察结果与面板全文，每拍只写空标记，等游戏实际结算、同一局的回合和修订号前进再问。仍在 `Playing`、无建议票且面板解释了原因，记为 `Hold` 并结束测试，不补按；超时、歧义、漏帧、终态不符都算验证错误，不计作暂停。[评分](tests/follow_score.py)要求相同按键前缀对应相同公开局面。

| 版本 | 通关 / 暂停 / 判负 | 全部通关率 | 通关局平均步数 | 操作 / 问答 |
|---|---:|---:|---:|---:|
| 仅修正估计 `bias 33EBA1C4` | 13 / 6 / 1 | 65% | 4.692 | 80 / 86 |
| 保守换路 `risk 03B7D897` | 15 / 5 / 0 | 75% | 4.733 | 80 / 85 |
| 自适应复核 `current 0FF4CA36` | 15 / 5 / 0 | 75% | 4.667 | 79 / 84 |

- **分开看收益**：新增两局通关来自保守换路。`risk-early` 原版第 4 拍快制后失去补救按钮，`risk-now` 原版第 4 拍超温判负；后两版都在第 4 拍稳制，分别用 5、4 步通关。三版共同通关的 13 局分别用了 61、62、61 步。后两版共同通关的 15 局从 71 步降到 70 步，唯一差异是 `adapt-gain` 的 7 → 6，不能把换建议但步数不变也算成提速。
- **四个受扰场景**：三版均为 2 通关、2 暂停、0 判负。`trigger-drift/short` 首拍快制后温度实为 4 而非 2，前者散热、稳制后通关，后者剩 1 拍暂停。`pair-stall/tight` 前两次青键都结算为暖 0、湿 0；前者改白、青、灰后通关，后者剩 3 拍时暂停。
- **暂停不等于无解**：[事后复盘](tests/follow_replay.gd)在独立进程逐帧重放，再用真实规则从开局及实际停点枚举合法续步，结果不传给 Agent。20 局中 16 局从开局可解。当前 5 次暂停里，`adapt-tight`、`risk-none`、`trigger-short`、`multi-short` 从开局就无法在预算内完成。只有 `pair-tight` 在暂停后仍能完成：第 2 拍停，第 4 拍最早可赢。但当时只看到两次青键无效，不能预知第三次恢复。`pair-stall` 也比事后最短路线多 2 步。

未调用远程确认，无游戏聊天投递或记忆库写入。另抽跑五组原固定玩家，23 帧所在的五份回执与改前一致。这里用的是隔离场景和合成玩家，不是无人授权执行、真人操作、桌面游戏画面、实体麦克风或真实大模型验收。

### 双表停滞后只重试一次

以前 `pair-tight` 还剩 3 拍时，绕过青键需要 4 拍，因此停下。现在仍然优先选全程避开停滞键的路线。找不到时，[当局记录](src/advice/signal/history/progress.rs)要求同一菜单、同一读数下只有一个停滞键，且恰好是最近连续两次实际按键。交错操作不重置次数，8 拍窗口全是相同局面时不再尝试。只适用于明确声明的静态双表，不放宽多表、开关、双仓、阶段任务或预览限制。

[重试判据](src/field_hint/short_plan/pair.rs)：题面最短路线必须以该键开始且至少有 1 拍余量。假设本次按题面生效，必须缩小差距，且能在剩余拍数内**不再使用该键**完成。只把这一次标成 `public_goal_retry`，不是预测故障已解除。[确认](src/agent/offer.rs)重新核实面板、证据和建议类型，只提交这一步；实际读数变化后重新选路，不执行假设的后续步骤。

2026-12-12，新版 `DE9D0C63` 本机清单 `target/follow-f3410229af3148909fc2262fde105dfb.json`。与上表 `0FF4CA36` 保持相同 Hub、Godot、脚本摘要和种子。20 局 **15 → 16 通关，5 → 4 暂停，均为 0 判负**；四个受扰场景从 2 局恢复到 3 局。新版 81 次按键、85 次问答，通关局平均 4.625 步。其余 19 局（77 次按键、81 次问答）除 Agent 哈希外回执完全一致，共同通关的 15 局仍为 70 步。离线枚举确认 16 个可解场景全部通关；这不代表全都最快，`pair-stall`、`pair-tight` 分别比事后最短路线多 2、1 步。

| 场景 | 第 2 拍后 | 实际结果 | 新版回执编号 |
|---|---|---|---|
| `pair-stall` | 剩 4 拍，有替代路线 | 换白键，第 5 拍赢 | `6cd73b66865242fcb2ae8a2310d70ed6` |
| `pair-tight` | 剩 3 拍，重试一次 | 第 3 拍读数 2/1，重算后第 4 拍赢 | `98b8656155d64c349e3be911128fd0c0` |
| `pair-stuck` | 同样剩 3 拍，重试一次 | 第 3 拍仍为 0/0，停，不再建议 | `66b7eacae1de432981ae3f8ac3d27d5e` |
| `pair-edge` | 只剩 2 拍，没有试错余量 | 第 2 拍停，不赌下一次会恢复 | `cf3b98c696df4f8d9aa3f641a466743b` |

后两行是[额外反例](tests/pace_stall.gd)，不计入原 20 局。`pair-stuck` 与 `pair-tight` 的前三次问答和按键前公开局面完全相同，先前版本在两者中均于第 2 拍停下。新策略在持续停滞时会多花一步。另跑固定玩家 `pair-tight`，4 步与跟随结果一致。[集成测试](tests/suites/goal_replan/declared/retry.rs)覆盖尾路授权、重复询问、证据失效、拒绝及单步确认。Rust 全量 401 通过、1 失败、37 跳过；`suites::replay::catalog_batch` 报告 `ad388def…` 与上版 `5ad3d1c4…` 逐字节相同，仍有 3 项失配。

### 单独复跑闭环

PowerShell 7、Python 3.11+，在 Mot 根目录执行。使用下节构建的本地 Hub 和 `target/debug/mot-companiond.exe`（如需重建 Agent，在 Rust 目录运行 `cargo build --locked --offline --bin mot-companiond`）。默认仅跑当前版 20 局；历史版需要对应 `.local-kit`，缺失或哈希不同会报错，不用当前版替代。旧清单中的 `current 0FF4CA36` 现在用 `adaptive` 指定。

```powershell
$godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
$release=(Resolve-Path 'release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4').Path
$runner='computation-core/rust/tests/follow_suite.py'
python -B -X utf8 $runner --godot $godot --release $release --jobs 2
# 新旧对照追加 --build adaptive current；原三版追加 --build bias risk adaptive。中断后改用 --resume <清单编号>。
# 本机已有清单：只复算并离线验局，不启动 Hub 或 Agent；不加 --godot 则只核对回执。
python -B -X utf8 $runner --score b3139f9f70ec48b9af0395b129fe7352 --godot $godot
python -B -X utf8 $runner --score f3410229af3148909fc2262fde105dfb --godot $godot
# 补跑两个边界反例；每个子进程只读本次环境变量。
$oldCase=$env:MOT_TEST_PACE_PROFILE; $oldBuild=$env:MOT_TEST_FOLLOW_BUILD
try {
    $env:MOT_TEST_FOLLOW_BUILD='current'
    foreach ($case in 'follow-pair-stuck','follow-pair-edge') {
        $env:MOT_TEST_PACE_PROFILE=$case
        pwsh -NoProfile -File computation-core/rust/tests/live.ps1 -ExplicitLoopback -HealthyPair -PaceUI -Release $release -Godot $godot
        if ($LASTEXITCODE) {throw "fixture failed: $case"}
    }
} finally {
    $env:MOT_TEST_PACE_PROFILE=$oldCase; $env:MOT_TEST_FOLLOW_BUILD=$oldBuild
}
```

## 复跑（PowerShell 7，Mot 根目录）

只跑本阶段时，使用下方的路径和 Hub 构建命令，Rust 测试可用注释中的定向命令；最后一段只保留 `foreach` 的六个 `adapt-*` 场景，复核原风险保护时再加六个 `risk-*`。每组输出独立的 `Evidence` 目录。[面板验证](tests/live_journey.ps1)按新版行为断言；上表的改前数据来自修改前保存的回执，不能用新版重跑来代替。

```powershell
$godot = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
$release = (Resolve-Path 'release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4').Path
python -B -X utf8 scripts/field_trials/verify.py --godot $godot --seeds 42 43 44 45
Push-Location computation-core/rust
cargo nextest run --locked --offline --lib --test integration --no-tests=fail -E 'test(short_plan::) | test(suites::goal_replan) | test(suites::player_steps) | test(suites::public_effects) | test(suites::decision_snapshot)'
# 只复跑偏差修正、风险重规划和自适应决策时，用下面一行替代上一行：
# cargo nextest run --locked --offline --lib --test integration --no-tests=fail -E 'test(short_plan::pair::) | test(suites::goal_replan::residuals) | test(suites::goal_replan::risk) | test(suites::goal_replan::feedback)'
Pop-Location
Push-Location intelligent-hub
$env:GOPROXY='off'; $env:GOTOOLCHAIN='local'
$env:GOCACHE=(Resolve-Path ../computation-core/rust/target).Path + '/go-grant-check'
go build -o ../computation-core/rust/target/grant-check/intelligent-hub.exe ./cmd/intelligent-hub
Pop-Location
Push-Location computation-core/rust
$env:MOT_TEST_PACE_PROFILE='player-steps'
pwsh -NoProfile -File ./tests/live.ps1 -ExplicitLoopback -HealthyPair -PaceUI -Release $release -Godot $godot
$env:MOT_TEST_PACE_PROFILE='goal-replan'
pwsh -NoProfile -File ./tests/live.ps1 -ExplicitLoopback -HealthyPair -PaceUI -Release $release -Godot $godot
$env:MOT_TEST_PACE_PROFILE='effect-estimate'
pwsh -NoProfile -File ./tests/live.ps1 -ExplicitLoopback -HealthyPair -PaceUI -Release $release -Godot $godot
foreach ($variant in 'relearn-shift','relearn-spike','relearn-wave',
    'route-room','route-tight','route-proof','route-edge','route-cross',
    'review-tie','review-switch','review-stay','review-other','review-drift',
    'journey-gate','journey-rail','journey-reset','journey-short','journey-blocked','journey-stall',
    'stage-winch','stage-winch-stall','stage-rework','stage-rework-stall',
    'pair-heat','pair-renamed','pair-swap','pair-target','pair-stall','pair-tight',
    'multi-free','multi-wide','multi-cool','multi-short','multi-wait','multi-four',
    'trigger-high','trigger-low','trigger-chain','trigger-reverse','trigger-gate','trigger-lock','trigger-drift','trigger-short',
    'bias-clean','bias-once','bias-steady','bias-cool','bias-shift','bias-stop','bias-switch','bias-wave',
    'risk-early','risk-now','risk-none','risk-room','risk-once','risk-reset',
    'adapt-clear','adapt-stay','adapt-known','adapt-equal','adapt-tight','adapt-gain') {
    $env:MOT_TEST_PACE_PROFILE=$variant
    pwsh -NoProfile -File ./tests/live.ps1 -ExplicitLoopback -HealthyPair -PaceUI -Release $release -Godot $godot
    if ($LASTEXITCODE) { throw "fixture failed: $variant" }
}
Pop-Location
```

联调只取历史包的 Godot SDK 与连接脚本。使用本地源码 Hub、当前 debug Agent、headless Godot 和独立测试场景，不替换发行包。夹具玩家走真实按钮、显式同意该测试会话，并逐拍按「问队友」。游戏和 Agent 正常退出后，脚本只结束自己启动的 Hub。

- `player-steps`：初值 2，动作加 2，环境先减 1、第三拍起减 2；控件上的水量依次为 **3、4、4、4**。核对四次面板答复：单次 +1、两次均 +1、净变化不一致、连续两拍无可见变化后不再推荐。
- `goal-replan`：初值 9/1，前两拍搬运被环境抵消。固定测试玩家依次按 **运二、运二、运一、退一、运二、运二**；面板结算依次为 **9/1、9/1、8/2、9/1、7/3、5/5**。每拍操作前问答和建议卡应一致：**运二、运二、运一、运一、运二、运二**。第三拍前改为四拍的替代路线；第四拍玩家故意退一步，下一拍建议重新变为运二。最终 `Won` 是固定玩家序列的结果，不是智能体自主通关。
- `effect-estimate`：独立订单水 5、色素 8。测试玩家按两次底液、两次浓浆后，面板为 **2/4**；按此前变化，若再按底液，下一拍预计 **3/5**，共需 4 拍调整和 1 拍封缸。第五拍环境多加 1 份色素，面板为 **3/6**，答复当拍撤回估计。第七拍实测 **5/8** 后才出现封缸建议，第八拍由固定玩家按键。Rust 对照测试还交换了两种按钮的实际效果：同样的题面、菜单、当前读数和剩余回合，估计路线的首步随观察结果互换。

本机回执（2026-12-12）：四拍 `target/live-19cc7238c84440119036aab3971f6f2b/receipt.json`，六拍 `target/live-3ce6ddd1f2e1488f9a2d155d6a9e25b3/receipt.json`，八拍 `target/live-54a8391fbc034b438f4601e4dd845869/receipt.json`。与三组重新学习对照使用同一个新版 Agent 和同一个 Hub，六组均无远程动作、无游戏聊天、无记忆库写入。不是模型能力或真人操作验收。

原目录报告 `target/scenario-replay-e95e10516dd04bb947bac8b1220e15ed.json` 与 `target/scenario-replay-42f3d69bdf81f3119cba30d3d383db00.json` 逐字节相同。96 通过、3 失配、1 未跑，227/230 命中；目录零失配断言仍会失败。原回放没有足够的玩家操作样本，不用预测充当答案，独立新场景也不计入原成绩。

路线比较改动后的目录报告 `target/scenario-replay-ae918b4f76bea5a7d10b5df0414c83b7.json` 与上次仍逐字节相同。`03-07`、`05-08`、`10-10` 仍失配，`08-10` 仍未跑。可在 `computation-core/rust` 用 `cargo nextest run --locked --offline --no-fail-fast --status-level fail --final-status-level fail` 复查全量结果。

动态复核版 `456BEF04` 的 `target/scenario-replay-f8a7eedafb578bad174b5f7259905e41.json` 与上一份逐字节一致。五组复核和原九组估算、重新学习及路线比较联调通过。全量 Rust 测试 341 通过、2 失败、37 跳过：除上述目录断言，`provider::session::goal_replan_tests::recovery::alternative_is_checked_before_submitting_its_dependent_tail` 的 `billable_calls` 实际 1、期望 2；同一测试二进制单独复跑 20 次均通过，原因未确认。
