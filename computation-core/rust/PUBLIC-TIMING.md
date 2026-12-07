# 合成取片口：只读时机说明

本地作者约定，不是新的 G2A 标准字段。Godot SDK 的 `_collect_current_view`
允许作者把模块快照放入 `state_brief`；Hub 在更新时替换整份 brief，再向
已授权会话投影。`prerequisite_hint` 描述 grant，`effect_summary` 属于执行回执，
两者都不能证明一个玩家按钮下一拍会亮。此审计限于本地 SDK/Hub 源码，
未初始化规范子模块。

在这个新沙盒中，作者从同一份**玩家可见面板**发布倒计时、按钮列表及开放拍：

```json
{"state_brief":{"trial":{"status":"playing","turn":4,"remaining":3,
  "legal":["等待"],"state":{"取片倒计时":1},
  "mot_public_timing":{"kind":"pickup_window_v1","choice":"取片","for_turn":4,"opens_at_turn":5}}}}
```

在剩余回合足够时，只读 `observe` 可在本地解释为何等一拍；并不保证下一拍
一定开放。再次观察时，必须计数归零且当前合法列表真的出现「取片」，才会
解释现在可取。无需模型，不生成确认票据、不发游戏聊天、不写玩家记忆。
作者可在新 revision 省略整个 `mot_public_timing` 撤回声明；不认识的结构、
当前公开证据冲突或不足时，不返回 `local_note`。无授权不能观察。

从本 crate 目录复跑：

```powershell
cargo nextest run --offline --locked --cargo-profile catalog -E 'test(public_timing)'
cargo nextest run --offline --locked --cargo-profile catalog -E 'test(catalog_batch)'
```

`tests/suites/public_timing.rs` 走真实 Rust `Agent::command` 和合成 Core，
旧输入用省略可选对象的原快照形状验证；不是 Godot、Hub 或旧 SDK 二进制联调。
目录回放保留原零失配断言：当前 84/15/1 时退出非零，应另外比较逐例 JSON，
不能把“不退步”记为“目录全过”。
