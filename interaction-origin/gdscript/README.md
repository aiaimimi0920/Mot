# Godot 源点适配器

`addons/g2a_origin` 是发布源；`demo_project/addons/g2a_origin` 是逐字节镜像。
修改后必须同步两份，再从 `demo_project` 导入和验证。

## 安装与试玩

1. 先运行本次交付的桌面 Hub（`intelligent-hub.exe -desktop`）。它生成
   `%LOCALAPPDATA%/G2A/hub.runtime.json` 和同目录的 `hub.runtime.json.pairing.json`。
   非 Windows 默认使用 `~/.g2a/hub.runtime.json`；也可给 Hub 与游戏设置同一个
   `G2A_HUB_RUNTIME_FILE`，不要把配对文件复制到项目或提交 Git。
2. 用 Godot 4 打开 `demo_project/project.godot` 并运行主场景。只有 **capabilities、
   初始 full sync 与玩家上线 presence 均得到 Hub 的 accepted ACK** 后，界面才会显示“已就绪”并启用普通按钮。
   配对损坏、Hub 不在线或监听失败均不会假报就绪。
3. 连接已交付的 Core，并在 Hub 面板完成会话授权。按“让伙伴打开右侧宝箱”，
   应先移动再开箱，金币从 500 变成 550。按“工坊缺料”，到 Hub 面板确认采购：
   批准后买入 20 木材、花费 40 金币并恢复生产，最终金币 510、木材 0。
   拒绝不得扣钱；拒绝后请等待约 60 秒，再按工坊按钮，通过新的玩家命令申请处理。
   新命令仍须审批，不能绕过 Hub 的拒绝冷却；示例不会自动重试。
4. 关闭窗口或点“退出示例”时，示例先报告玩家离线，最多等待 3.5 秒 ACK，
   再关闭执行监听。超时会如实输出未确认，不宣称离线成功。
   已发布且未关闭的示例始终保留本地紧急停止，即使普通发送失败：立即取消本地动作，
   Hub 通知在 ACK 前仍显示未确认，已有不确定玩家命令不会因此自动重放。

同一 Hub 的固定 `slot-godot-demo` 只允许一个示例实例：第二实例在发布前即拒绝，
不抢占已有游戏。保护使用按 runtime 路径及 slot 派生的 loopback 端口；端口被其他程序
占用也会保守拒绝。runtime 同目录的 `.slot-godot-demo.state.json` 只存版本、slot 和
上次 epoch；每次启动持久化 `max(旧 epoch + 1, 当前毫秒)`，即使系统时钟回拨也不复用。
重开示例无需清空 Hub ledger，初始 full 后明确报告上线；不要删除 epoch 状态文件，
状态文件损坏则停止而不覆盖。

嵌入自己的游戏时，将发布源 `addons/g2a_origin` 目录复制到项目 `addons/`，
在 Godot“项目设置 → 插件”启用 G2A Interaction Origin SDK。按现有
`register_capability`、`bind_state_module` 接入真实业务；桌面配对接入顺序为：

```gdscript
if not sdk.auto_discover_local_hub(true):
    # 显示 sdk.hub_discovery_error；不要继续发布。
    return
listener.origin_sdk = sdk
listener.shared_token = sdk.origin_token
var execute_url := listener.start_listener()
if execute_url.is_empty():
    return
sdk.publish_capabilities_and_baseline(execute_url)
```

SDK 与 listener 必须已经加入场景树。`outbound_accepted(operation, request_id, payload)`
仅在版本、request_id、acceptance 和 error 完整匹配后触发；
`outbound_failed(operation, request_id, payload, http_status, transport_result)` 暴露实际失败。
不要把“请求已入队”当作“Hub 已注册”。

## 边界与恢复

- HTTP 入口只接受指定 `POST` 路由、唯一 `Content-Length`、严格 JSON 和唯一的精确 `Authorization`。可交付示例强制 `shared_token = origin_token`，不会匿名监听。
- 自动发现只接受 literal loopback HTTP 地址（`127.0.0.1` / `[::1]`），配对校验版本、PID、Origin URL 与 token。Origin helper 只返回 `origin_token`，不保留或打印 `core_token`；HTTP 不跟随重定向。
- `auto_discover_local_hub()` 默认仍兼容没有配对 sidecar 的旧 manifest；`true` 参数强制配对。SDK 一旦要求或成功建立配对，该实例后续发现永久要求配对；不能降级为匿名并携带旧 FIFO 发送。只要 sidecar 存在但损坏或不匹配，就阻断发送。配对文件的访问保护由桌面 Hub 负责，不能防范已经具有同一用户文件读取权限的进程。
- 输入版本、slot、kind、epoch、参数结构和支持的 schema 约束在执行效果前校验，HTTP 拒绝返回 `not_accepted`。
- Schema 支持 builder 生成的类型、嵌套对象/数组、required、additionalProperties、enum/const、数值/长度边界、pattern 和 uniqueItems。其他关键字拒绝而不是忽略；**不宣称完整 JSON Schema 实现**。
- 二进制浮点摘要使用最短 round-trip 十进制与 ECMAScript 数字排版；JSON 拒绝重复键、无配对代理项和非有限值，发布导出也不依赖 `assert`。
- 请求失败保留同一请求及其结算回执，按 1/2/3 秒退避；连续三次失败后暂停自动重试，后续显式同步/提交重新开启一轮。`409`/`404` delta 恢复先收集依赖帧回执再发送 full。队列在内存中，进程退出不保证持久化送达。
- `origin.player_event` 回包不确定时不自动重放：发出 `outbound_outcome_unknown` 并阻塞队列，应用对账后调用 `resume_outbound_delivery(retry_uncertain_event)` 决定保留重试或移除已送达事件。
- epoch 切换先取消旧动作，首帧只发 full；延迟业务回调必须先检查 step token，再修改游戏世界。

## 本地回归

先用实际 Godot 4 editor 导入 class cache，再运行：

```powershell
godot --headless --path interaction-origin/gdscript/demo_project --editor --quit
godot --headless --path interaction-origin/gdscript/demo_project --script res://tests/engine_regressions.gd
godot --headless --path interaction-origin/gdscript/demo_project --script res://tests/pairing_regressions.gd
```

该脚本覆盖严格解析、JCS 数值向量、HTTP 头解析、schema、初始/跨 epoch full、
失败队列及取消迟到保护。它不等同于真实 Hub 端到端或人工试玩验收。

`tests/delivery_scenario.gd` 则实际实例化生产 `main.tscn`，只从测试进程读取
`G2A_DELIVERY_CONTROL_FILE` 指定的 JSON 控制文件，不向生产示例加入控制后门：

```powershell
$env:G2A_HUB_RUNTIME_FILE = "C:/path/to/hub.runtime.json"
$env:G2A_DELIVERY_CONTROL_FILE = "C:/path/to/delivery-control.json"
godot --headless --path interaction-origin/gdscript/demo_project --script res://tests/delivery_scenario.gd
```

外部测试驱动依次原子写入 `{"phase":"chest","seq":1}`、
`{"phase":"workshop","seq":2}`、`{"phase":"stop","seq":3}`。
拒绝后重试工坊时，先等待约 60 秒的拒绝冷却，再写入同一 phase、不同 seq；
新命令仍须审批，不自动重试。驱动必须使用真实 Core 会话和 Hub
审批入口；场景只触发生产按钮，不直接执行 Hub 方法或注入最终世界状态。
每条 `G2A_DELIVERY_RECEIPT: ` 后为 JSON，`event` 依次覆盖 `ready`、
`chest_requested`、`chest_completed`、`workshop_requested`、
`workshop_completed`、`stopped`；失败为 `failed`。均含当前 `world`（初始化失败除外），
请求额外含 `seq`，`stopped` 含 `presence_acknowledged`，`failed` 含 `reason`；
场景实例化后的所有收据还含 `epoch`。允许 `ready` 后直接发送 `stop`，用于验证同一
Hub 上退出再启动的递增 epoch 与重新上线；完整玩法验收仍须检查两个 completed 事件。
`G2A_DEMO_WORLD: ` 仅在实际世界状态变化时输出，不按帧刷屏。
