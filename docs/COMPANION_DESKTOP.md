# Windows x64 伴玩启动器（本机候选）

入口是 `intelligent-hub/cmd/mot-companion`。一套程序包含 MiDot 游戏主场景、
`mot-platform`（内置 Hub）、Rust `mot-providerd`、`mot-voiced` 和 Talk 的固定 Sherpa
运行时。无需另起 Talk 桌面。Windows TTS 仍由语音宿主调用。这条链路不是旧 Python
Agent 桌面三件套，不改变通用 G2A 客户端的部署要求。

## 构建与复跑

在 Mot 根目录的 PowerShell 中，使用 Python 3.12、Go、Rust 和本机已核准的 MiDot 4.6。
先导入 `games/mot_testbed` 生成匹配的全局类索引。只从可信的本地构建目录收集程序；
准备好与 [Sherpa 清单](../voice-engine/rust/sherpa-win-x64-v1.sha256) 一致的九件套，见
[语音验证](../voice-engine/rust/tests/README.md)。资源不从个人安装目录回退或自动下载。

```powershell
$env:TEMP = $env:TMP = 'C:/Users/Public/nas_home/AI/GameEditor/linshi'
$midot = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
$bundle = 'C:/Users/Public/nas_home/AI/GameEditor/linshi/mot-roundtrip-88365ddd494f431393728c61d1238b0e'
# 上一行是本机已验证的临时目录；清理后替换为重新准备的九件套路径。
go -C intelligent-hub test ./...
# 本机 Go 的 -race 需要可用的 C 编译器。
go -C intelligent-hub test -race ./internal/providerbridge -run 'Test.*Tunnel' -count=3
node --test intelligent-hub/internal/platform/platform_voice.test.js
cargo nextest run --manifest-path computation-core/rust/Cargo.toml --locked --offline --lib
cargo build --manifest-path computation-core/rust/Cargo.toml --locked --offline --release --bin mot-providerd
cargo build --manifest-path voice-engine/rust/Cargo.toml --locked --offline --release --bin mot-voiced
python -B scripts/stage_companion.py --midot $midot --sherpa $bundle
# 复制最后一行 CANDIDATE 后面的绝对目录；不要把数据目录建在包内。
$package = Read-Host 'CANDIDATE'
python -B scripts/verify_companion.py --package $package
# 同一账户在一局内主动解绑并重新绑定。每次都要取得新的 Provider 与 G2A 会话。
python -B scripts/verify_companion.py --package $package --rebinds 50
# 故障注入：账户文件写入失败、强退、换账户、补扣后确认失败、账本不一致。
python -B scripts/verify_settlement.py --package $package --fail-ack
# 真实打包推箱子：前两次移动已生效，分别中断和正常完成第三轮。
python -B scripts/verify_round_settlement.py --package $package --fail-ack
python -B scripts/verify_round_settlement.py --package $package --finish
# 单独的录音注入回归：使用相同程序，但走测试装配、源码工程与测试专用语音授权。
python -B voice-engine/rust/tests/probe_voice_roundtrip.py --godot $midot --platform "$package/mot-platform.exe" --provider "$package/mot-providerd.exe" --voice "$package/mot-voiced.exe" --bundle "$package/sherpa"
# 额外的语音故障注入对照：在上一条命令末尾分别追加 --worker-fault boot 或 --worker-fault idle。
python -B voice-engine/rust/tests/probe_sherpa_bundle.py "$package/mot-voiced.exe" --runtime "$package/sherpa" --model "$package/sherpa"
```

每次构建都在 `linshi` 新建目录，输出每个载荷与启动器的 SHA-256。脚本编译两个 Go 入口，
复用指定的 Rust release 和 MiDot，打包 `main.tscn` 及其项目资源，不打包顶层测试脚本。
启动器内嵌五个载荷摘要，启动时校验并持有只读共享句柄；未带摘要的裸构建不能启动。
Sherpa 九件套由组包脚本和语音宿主各自校验。摘要能检查候选生成后的误换包，
**不证明构建来源可信**，也不能防止同时替换启动器、加载目录遭同权限进程篡改或读取进程内存。

## 使用自己的本地试用账户

在当前用户私有、真实本机 C: 的位置选择新的专用目录。父目录必须已存在。
不要使用共享目录、链接、既有通用平台库或正在运行的其他实例的数据目录。

```powershell
$app = Join-Path $package 'mot-companion.exe'
$data = Join-Path $env:LOCALAPPDATA 'MotCompanionCandidate'
& $app --data $data --setup
# 打开 MOT_COMPANION_UI 后的本机网址，注册或登录，复制账户 ID，然后 Ctrl+C 关闭设置。
$owner = Read-Host '账户 ID'
& $app --data $data --operator $owner
```

1. 设置模式只提供本机账户注册、登录和身份查询，不启动游戏、语音、Provider，
   也不根据首登顺序赋权。运行模式必须指定此库的已有账户 ID；使用新输出的网址重新登录。
2. 只有重新登录的指定账户可操作当前设备与游戏。选择后置模型并手动绑定槽位；
   默认不主动调用。可选 `--use-env-ai` 只向 Provider 传入明确的 `MOT_AI_BASE_URL`、
   `MOT_AI_API_KEY`、`MOT_AI_MODEL`、`MOT_AI_STYLE`、`MOT_AI_PROFILE`，不继承其他模型地址。
   不在参数或日志中放密钥。切换后置模型地址时禁止沿用旧密钥，必须明确提交新的凭据。
   试用积分不是收款系统。
3. 启动器输出 UI 地址时已观察到游戏接入语音控制器且收音关闭；
   **不代表**模型已热、游戏槽位已注册或云服务可用。语音设置仅在本次运行有效，
   默认不开麦，游戏内不允许把本次凭据切向其他平台端口。
   `voice/status` 中的 `sherpa_warmup` 仅描述进程启动时的预热：进行中为 null；
   完成后 `elapsed_ms` 从校验运行时前到静音推理结束，使用 Rust 单调时钟，
   `failure` 为 null 或脱敏故障类别。当前可用性以活进程的 `sherpa_ready` 为准，
   历史预热成功不证明重启后的 worker 可用，也不是首字幕耗时。
   启动器只对读取语音状态时的响应前超时重试一次；每次仍限 5 秒，共用启动总限时。
   子进程退出或到达总限时会取消正在等待的请求。鉴权失败、错误响应、收音未关闭、
   状态不完整或控制器尚未接入均不能通过启动检查。
4. 结束前先关闭收音、解绑并确认账单。退出网页账户只结束网页登录，不等于结束游戏。
   关闭游戏或启动器结束本次进程树；服务异常退出也会收回同一 Job 内其余进程。
   账户和试用账单进入 `accounts.json`，Provider 使用 `provider.sqlite`，这些是私有数据。
   本次 Provider 接入凭据、平台登录会话和绑定不写入账户库，不在重启后复用。

桌面启动器强制传入 `mot-providerd --ai-settings session`：模型端点、密钥和协议协商缓存只在
当前进程中使用，不会加载、覆盖或清除原有磁盘配置。**单独运行** `mot-providerd` 仍默认
使用兼容的 `persistent` 模式，可能明文保存模型密钥；不要把通用平台数据或原有密钥用于本候选。
重启不再加载旧密钥不代表历史文件已被擦除。

## 试用账单与异常退出

仅本机候选启用。Provider 在发布最终活动前，把本次账户、服务商、槽位、原会话、
活动序号、汇总用量与当时费率写入 `provider.sqlite` 的 `desktop_usage_v1`。
结算表不保存对话、指令或密钥；不代表整个账户库和记忆库无隐私内容。
已有调用量的被替换任务按原规则计量，未使用模型的取消不扣点。写失败则暂停会话、
不返回已确认活动。正常计费与重启恢复均以原会话和活动序号去重，核对归属和用量；
按整轮费率计算、对 token 向上取整一次，扣点不超过余额。

对于尚未结束的多轮指令，只有主执行器接纳了完整模型结果、核实了该轮所有已提交动作
的成功回执，并在会话锁内再次核对目标代次与场景后，才把该动作轮用量累计进
`desktop_actions_v1`。每个原会话、目标代次只留一份快照，不提前扣点，不占用在线活动序号。
正常结束时，删除对应快照和写入最终活动回执共用一个事务；任一步失败都保留旧快照。
若之后的推理报错且无法继续，已有动作快照的指令返回一条 `failed` 回执，仅按快照计量，
不把旧回复当作成功结果，也不再追加一次主动规划失败费用。

异常退出后，启动器持有该数据目录的独占锁。Provider 在创建新会话前，仅将原账户残留的
动作快照按会话与代次顺序转入待确认表，保留原费率。恢复序号为 `2^52 + 目标代次`，
与小于 `2^52` 的在线活动序号互斥，且小于 `2^53`。它是去重标识，不是在线活动游标。

平台在发出游戏和 UI 地址前核对账户余额、累计收支、账目、去重索引，再按当前指定账户
每页最多 64 条恢复。平台写入成功后才向 Provider 确认对应的完整记录。遇到已入账而
未确认的记录只核对，不重新扣点；恢复冲突或确认失败则拒绝启动。其他账户的待结算
记录留待原账户启动，不恢复登录、绑定、原指令或模型调用。请保全整套数据目录，
不要通过单删数据库、临时文件或历史账目来处理启动失败。

恢复边界是**已提交的动作快照或最终活动**。模型仅返回部分流、未被采纳的预规划、
纯查询或文字回复、只有部分动作得到回执、游戏动作已生效但快照尚未提交等，
均不能据此从租户累计用量猜测并补扣。正常完成的指令仍按最终活动汇总用量计价。
此方案不保证断电、硬盘损坏、数据目录被篡改或部分回滚后的财务一致性；
早期版本没有费率的账目只能核对余额链，不能追溯重算。不是服务端支付或防篡改机制。

## 验收边界

`verify_companion.py` 在全新临时目录创建两名测试用户，实际运行候选的设置与运行入口。
它使用 `--headless`（禁用硬件音频）、真实打包主场景、回环模型夹具、真实 Windows 合成和
虚拟输出。启动器不传递 WAV 注入开关，不靠游戏测试脚本发回成功标识。

- 校验匿名、旧会话和非管理账户拒绝，Origin 拒绝匿名请求；核实游戏在线、无隐式绑定、
  语音控制器接入、麦克风关闭和固定 Sherpa 完成推理预热。
- 主动绑定后发一条文字指令，检查一次模型请求、游戏回调一次播报、一次 250 token 试用账单
  （50 → 46）和同一回执。强退启动器后，用事先打开的后代进程句柄及端口检查回收。
- 同库重启检查已入账余额、旧登录失效、绑定不恢复、未显式授权的模型环境不生效；
  检查同库重复启动、硬链接数据文件、载荷摘要不匹配被拒绝。
- 回收检查按 Windows 进程创建时间、父子关系和实际镜像路径核对；重启后仅对这次创建、
  已核实的 Provider 句柄注入异常退出，要求启动器报错并收回剩余进程。
- 分别使用随机的启动密钥和平台更新密钥，检查跨地址沿用被拒绝，SQLite 及其 WAL、
  共享内存文件不包含任一测试密钥、端点配置项或协商缓存项。

单独的录音回归使用固定 `frames-80.wav`，验证真实 Sherpa 终稿、无窗口字幕、Origin 受理、
私聊和 Windows 合成。该测试明确配置每次 3 点、每千 token 10 点，250 token 扣 6 点，
与启动器默认费率不同。它不通过启动器注入音频，也不证明实体收音或热态首字幕延迟。

### 2026-12-13 本机结果

- 早期启动器 `42feb1e4a4bd` 配 Provider `a702fae8ed65` 的测试在核查 SQLite 文件时失败：
  启动时传入的随机模型测试密钥可从文件中读出。该组合不应使用个人凭据。
- 改为显式会话配置后，启动器 `dd273aa52913`、Provider `c35581cf369b`、平台
  `034b04870c86`、语音 `06c32e795d7b`、MiDot `cd6210c58b2e`、游戏包
  `99b98e56491e`（均为 SHA-256 前缀）通过上述桌面检查和独立录音回归。
  重启是在收到结算回执后进行，不覆盖结算中途的异常退出。
- 增加恢复后，启动器 `ed5b8ac59219` 的一次故障注入在补扣并重新确认后观察到余额 46，
  但等待重启 ASR 就绪超过 35 秒，**该轮失败**。当时没有独立的预热诊断，原因未确定。
- 启动器 `97b8dcdbf4fb`、平台 `84cc6610e0f7`、Provider `e5e0bcd866e9`、语音
  `463aad3c334a`、MiDot `cd6210c58b2e`、游戏包 `99b98e56491e` 通过正常桌面流程和
  `verify_settlement.py --fail-ack`。阻断账户文件写入并强退时，已收到 250 token 的执行
  回执与一次游戏播报，余额 50，`billing_pending=true`。换账户启动仍为 50；原账户补扣后，
  SQLite 触发器拒绝删除待确认记录，启动器未输出 UI。余额与流水不符的副本同样被拒，
  保留待确认记录。原库解除故障后两次启动余额均为 46、同一账目 ID，待确认表清空；
  整段模型只请求一次。此处没有修改任何生产账户。
- 同一语音程序通过 18 份冻结录音批量终稿对照、固定包故障与进程回收、
  普通录音回环及两种 [识别进程退出后的按键控制](../voice-engine/rust/tests/README.md#识别进程退出后的按键控制)。

### 动作已生效、后续模型尚未回复

在同一打包主场景下，回环模型每次只发一个 `#20`，先右移再左移。
脚本读取三次模型请求里的实际盘面，严格要求坐标 `[4,4] → [5,4] → [4,4]`、
移动次数 0 → 1 → 2、推箱次数为 0。第三次请求抵达时服务器尚未发出任何响应，
此时既不能先扣余额，也不能将第三次请求计入已完成用量。默认在此强退；
`--fail-ack` 还在原账户恢复并写入账本后阻断确认；`--finish` 则正常返回第三轮，作为对照。
未绑定时确认盘面不可见；第二次原账户重启且账单核对完毕后，脚本才显式重新绑定并检查初始盘面。

- 原 Provider `e5e0bcd866e9` 在上述强退后租户统计为两次调用、500 token，但待确认表
  和原账户重启后的扣点流水均为空，余额仍为 50。另一次正常对照在重启时出现
  `private voice service unavailable`，旧日志无法确定具体传输原因。
- 新候选启动器 `d2d790878134`、Provider `0ee3e1dcb0ed`，其余四个载荷与
  `97b8dcdbf4fb` 组相同。并行重编期间的整包尝试出现过 `games/bind: HTTP 502`
  和两次 Sherpa `listen_timeout`（16041 / 15647 ms）；这些尝试均为失败。
  用其中已完成两步的隔离测试库副本验证过补扣后拒绝确认：余额 43，快照清空，
  待确认表只保留原条目。该副本检查不替代全流程验收。
- 同一新候选随后完整通过 `verify_round_settlement.py --fail-ack` 和 `--finish`。
  强退时已完成 420 输入 / 80 输出 token，只有一条动作快照。切换账户未动快照或余额；
  原账户补扣后强制确认失败，启动器没有给出 UI。解除故障后两次启动均为 43 点、
  同一条流水（2 × 2 + ceil(500 × 5 / 1000) = 7）。正常完成时三次响应共 750 token，
  在线活动序号为 1，两次重启均为 40 点、同一条流水。两组各仅 3 次请求，未自动绑定；
  重新授权查看初始盘面时移动次数为 0。两张结算表最终都为空，SQLite `quick_check` 通过。
- 该候选通过 `verify_companion.py` 和独立的固定 WAV 语音回环。单轮
  `verify_settlement.py --fail-ack` 另外两次在恢复余额 46 后因 Sherpa `listen_timeout`
  （16057 / 15948 ms）未通过整包检查。探针现会报告启动前和预热结束时可用内存 MiB
  及编译进程数，只作负载背景，不以资源紧张为由跳过检查或延长模型监听时限。
  增加观测后同包复跑完整通过：两个账户分别为 50 和 46 → 46，原流水未变；
  4 次预热为 11725、12124、11078、13174 ms，启动前可用内存 1348–2084 MiB，
  预热结束时有 2–4 个编译进程。可用内存偏低时也有成功样本，尚不能断定超时根因。

### 绑定与断线重连

历史的 `games/bind: HTTP 502` 没有保留响应原因，不能确定当时触发了哪个分支。
本次回归单独复现了以下三个缺陷：

- Provider 先写 SSE 200 再注册接收通道。将 `session.authorize` 精确插入首次写响应时，
  原实现返回 `hub_not_connected_to_relay`。现改为先注册，写响应失败或处理结束只注销自身；
  同一个 Hub 重连时优先向新连接投递，不重发已入队的请求。
- Hub 只在第一次连通时标记就绪，断线后仍允许新绑定直接开会话。现在从发现 EOF 或读失败起，
  必须重新收到 200 和正确的 SSE 媒体类型；新建和复用仍分别最多等待 4 秒和 3 秒。
  这不能保证刚确认可用的网络下一刻不断开，不重试不确定是否生效的开会话请求。
- 初次连接收到 401/403 后，旧凭据占据缓存，改正后仍连接超时。现立即结束该次失败，
  允许显式重试。正在开会话或已绑定的其他槽位不会被不同凭据抢占；
  最后一个槽位解绑、没有开会话操作后，Hub 取消该连接和事件订阅。

回环验证脚本对绑定失败只显示已知阶段标签，不回显上游正文、URL、Hub ID 或凭据。
2026-12-13 本机候选启动器 `8d2a24ed8d9e`、平台 `8b50f739d72b`、Provider `0f81ad7303f1`，
语音、MiDot、游戏包与 `d2d790878134` 组相同。分别通过 12 次和 50 次主动解绑重绑；
后一次取得 51 对不同的会话 ID，绑定完毕时 Provider 报告 1 个活跃会话、1 个 Hub
（按 Hub ID 去重，不等于底层连接数）。绑定不触发模型或扣点，随后的一条指令只请求一次
回环模型、一次 Windows 合成、扣 4 点，重启后余额 46。另通过固定录音回环、两步执行后
强退和补扣确认失败回归，换账户为 50，原账户两次启动均为 43。三轮正常结束对照的两次
重启均为 40；单轮写盘失败、补扣后拒绝确认与账本不一致回归也通过，原账户 50 → 46 → 46，
同一条流水，未重复请求模型。
冷启动阶段及误差范围见[单独测量](../voice-engine/rust/tests/README.md#固定包进程冷启动windows)。

上述候选另外一次语音启动故障注入未在 5 秒内观察到失败报告。修正冷启动交接时的重试计数后，
新候选启动器 `a315441af7e2`、语音 `2ce0a9c51ecd`，其余四个载荷不变。重新通过 50 次解绑重绑
和完整桌面检查（两次预热 9095、9486 ms），固定包 9 个缺件及 9 个损坏件均被拒绝，
18 个冻结录音的批量终稿与引擎一致，启动中和空闲时退出的两种语音故障回环均通过。
详见[识别进程退出后的按键控制](../voice-engine/rust/tests/README.md#识别进程退出后的按键控制)。
结算故障注入结果属于前一候选，不与新包混算；新包未重跑热态字幕与松键 ABBA。

尚不能据此商用：动作快照或最终活动提交前的中断仍有上述限制，未验证实体按键/麦克风/扬声器、前台画面、
真实模型和支付、干净机及长稳；签名、安装目录权限、再分发许可、更新与回滚仍需单独验收。
固定 WAV 的字幕与松键延迟另有[同源测试构建的配对数据](../voice-engine/rust/tests/README.md#跨构建复跑首条字幕与松键门禁)，
不由桌面检查替代；本批通过不代表解决了模型冷启动等待。
