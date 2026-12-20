# 本机语音验收（Windows）

## 权限、失焦与迟到终稿

在 `voice-engine/rust` 下执行；`$midot` 指向支持该工程的本机编辑器，先导入
`../../games/mot_testbed`。测试不连接现有语音服务，使用独立随机回环端口、随机凭据，
关闭硬件音频，既不加载也不写入个人语音配置。

```powershell
$env:TEMP = $env:TMP = 'C:/Users/Public/nas_home/AI/GameEditor/linshi'
$env:MOT_VOICE_DISABLE_HW_AUDIO = '1'
cargo nextest run --locked --offline
cargo build --locked --offline --release --bin mot-voiced
$platform = Join-Path $env:TEMP ("mot-platform-" + [guid]::NewGuid().ToString('N') + ".exe")
go -C ../../intelligent-hub build -o $platform ./cmd/mot-platform
python -B tests/probe_voice_access.py target/release/mot-voiced.exe --godot $midot --platform $platform
& $midot --headless --path ../../games/mot_testbed --script res://tests/review_boundary_regression.gd
go -C ../../intelligent-hub test ./...
node --test ../../intelligent-hub/internal/platform/platform_voice.test.js
python -B -m unittest discover -s tests -p "test_*.py"
```

探针验证无凭据拒绝启动、非回环拒绝、长连接逐请求鉴权、浏览器来源拒绝、游戏/管理权限隔离、
初始关闭、取消及下一轮恢复。带 `--godot` 时，真实游戏控制器与 `mot-voiced` 通信；
本机 HTTP 夹具卡住第一条识别结果，游戏松键并收到失焦通知、发出取消后才允许其返回。
引擎历史与客户端信号均必须只出现第二条终稿一次。这里模拟识别文本和失焦，不是实体键盘、
麦克风、外部云端、真实 Hub 动作或渲染画面验收。真实 Sherpa 另外用固定 WAV 验证。
带 `--platform` 会另启隔离的 `mot-platform`，仅使用临时账户库，不写发现文件。
验证匿名、普通账户、授权前签发的旧会话都不能管理麦克风；管理账户新登录后也需要在线游戏和
与之匹配的 `controller_epoch` 才可开麦。缺失或过期编号必须拒绝；正确编号开麦后直接从语音服务
读回开/关结果，再验证注销失效。平台 JS 测试使用 Node 和表单夹具，不是浏览器交互或真实购买验收。

本机客户端环境变量与权限边界见[基础语音服务](../../../docs/VOICE_SERVICE.md)。

## 固定运行时、异常退出与语音回环

使用上节已构建的 `$platform`、`$midot` 和 release 服务，在 **Windows x64、Python 3.12**
的 `voice-engine/rust` 下执行。仅使用本机现有且允许使用的资源；输出目录必须是全新的。
下面的命令不修改安装、启动项或真实账户。第一次探针另建可丢弃副本用于破坏性故障注入。

```powershell
$env:TEMP = $env:TMP = 'C:/Users/Public/nas_home/AI/GameEditor/linshi'
$runtime = "$env:LOCALAPPDATA/Talk/runtime/0893aebd04fc43e3769007bf4ef725ec8056f20b918a322098d585a9521b7aec"
$model = "$env:LOCALAPPDATA/Talk/models/sherpa-onnx/zipformer-zh-en-punct-int8-480ms"
$bundle = Join-Path $env:TEMP ("mot-sherpa-" + [guid]::NewGuid().ToString('N'))
$voice = 'target/release/mot-voiced.exe'
$provider = '../../computation-core/rust/target/release/mot-providerd.exe'
cargo build --manifest-path ../../computation-core/rust/Cargo.toml --release --locked --offline --bin mot-providerd
python -B tests/probe_sherpa_bundle.py $voice --runtime $runtime --model $model
python -B stage_sherpa_bundle.py --runtime $runtime --model $model --out $bundle
python -B tests/probe_voice_roundtrip.py --godot $midot --platform $platform --provider $provider --voice $voice --bundle $bundle
python -B tests/probe_voice_roundtrip.py --godot $midot --platform $platform --provider $provider --voice $voice --bundle $bundle --worker-fault boot
python -B tests/probe_voice_roundtrip.py --godot $midot --platform $platform --provider $provider --voice $voice --bundle $bundle --worker-fault idle
python -B tests/probe_voice_consent.py $voice --bundle $bundle
python -B tests/probe_voice_disconnect.py $voice --godot $midot --bundle $bundle
```

- `probe_sherpa_bundle.py` 逐一移走和改动 9 个文件，另测额外 DLL、冲突及失效覆盖。使用私有
  `LOCALAPPDATA` 对照冻结的 18 个 WAV 与双线程终稿，核对实际子进程路径与复用；终止自有 worker
  后要求就绪撤销，目录异常不准重启或提交，恢复后重新识别。两实例同时运行，单杀一个父进程，
  检查其子进程退出且另一个实例复用原 worker。比较的是批量注入终稿，不是实时延迟。
- `probe_voice_roundtrip.py` 使用同一固定运行时，初始关闭麦克风。管理账户只在临时库内创建，
  通过平台切换到自由麦，使用有摘要的 `frames-80.wav` 注入 VAD。真实无窗口游戏验证一次终稿、
  对应字幕标签和一次 Origin 受理；实际 Hub 和 Rust Provider 转发至本地模型夹具，只回复、不下发动作。
  检查一次私聊、一次 Windows 合成与虚拟播放完成、一次试用扣点（每次 3 点，250 tokens 按每千 10 点
  向上取整，合计 6 点），最后关闭收音。没有请求外部模型、真实支付或实体音频输出。

### 识别进程退出后的按键控制

`--worker-fault boot` 在第一次预热及其唯一一次连接重试期间分别终止本探针的
Sherpa 子进程，验证语音宿主保持静音并报告 `worker_exited`；`idle` 在游戏连接且
模型已热后终止空闲 worker。两种模式都在同一游戏连接中发出一次 PTT 开始和取消，
要求 500 ms 内先看到匹配的 `ptt_started`，再看到采集停止，不能产生字幕、终稿或错误。
无需重启语音宿主或游戏，恢复必须重新校验固定包，预热成功后再做上述完整录音回环。
用 `time.perf_counter()` 从发出 HTTP 请求前计到轮询观察到对应状态，含调度和查询耗时。

2026-12-13 本机单次对照，单位 ms，表格每格为“观察到开始 / 观察到取消”（同一起点）。

| 故障 | 语音 `3501d53e6178` | 语音 `463aad3c334a` |
|---|---:|---:|
| 两次预热中退出 | 4731.1 / 4731.8，失败 | 0.6 / 1.2，通过 |
| 空闲退出 | 5703.0 / 5703.7，失败 | 0.8 / 1.4，通过 |

旧路径在采集线程等模型重新加载；新路径让固定本地模型在后台恢复，期间沿用冷启动的
缓存和取消机制。模型未恢复时不能把按键受理视作识别就绪。这是故障恢复控制测试，
不含实体键盘、前台画面、麦克风或扬声器，也不测热态首字幕或松键到终稿的 P50/P90。

同日再次测试 `463aad3c334a`，有一次在两次终止后等预热报告超过 5 秒而失败。
该次没有第三进程的独立观测，不能直接认定原因。另用受控子进程强制首个 worker
在同步启动和异步预热交接之间退出，旧实现确实又创建了 **2** 个替代进程，而非约定的 1 个。
语音 `2ce0a9c51ecd` 将替换同配置、尚未完成连接就已退出的进程计入本次冷启动重试，
不消耗下一次空闲故障恢复的重试。监督器两条回归分别验证只启动 1 个和最多 2 个新进程。
探针现在还会在等待失败报告时拒绝第三个已校验进程；不延长 5 秒观察窗口或 15 秒监听时限。
同一固定包实跑，启动中退出时开始 / 取消为 **0.7 / 1.2 ms**，空闲退出为 **2.5 / 3.1 ms**；
两路均在原游戏连接内恢复，随后各有一条真实识别终稿、一次回环模型请求、一次 Windows 合成、
一次试用扣点。每路一次，不是分位数或热态性能验收。

### 游戏退出、挂起与重新连接

`probe_voice_disconnect.py` 让真实无窗口游戏控制器开启自由麦，保持超过一个 3 秒期限；
将两段相同录音一次注入，在第一句的本机 HTTP 识别请求被挂起后，仅终止本次启动的游戏。
管理端持续读状态，要求在游戏退出后 2 秒内观察到关闭，随后才允许迟到结果返回。
新连接必须从关闭开始，显式重新开启后只能提交一条新指令。另测 TCP 仍连接但不再轮询的情况。

- 服务 `cd790069b2e9`：退出后 2015 ms 仍是 `dual_active`，放行后本机夹具共收到两次识别请求。
  探针按预期失败，未测该旧构建的挂起分支。
- 服务 `b42ea11f7881`：进程退出后第一次查询即已关闭；未出现旧终稿或旧尾段再次上传，
  新录音只提交一次。停发控制器请求但持续查询普通状态，3.015 秒观察到关闭；过期连接不能续期，
  旧管理请求不能为替换后的游戏开麦。第一项不是“零毫秒物理断麦”，第二项含轮询采样误差。
  同构建另过平台权限、模式切换、固定资源及无窗口游戏回环。平台 EXE 摘要 `3f769761163b`。
- Windows 退出检查不能只看父 PID。本轮一次失败将一个 19:50 已启动的其他进程误认为 23:36
  探针的子进程。改为持有父进程句柄，用 `GetProcessTimes` 核对创建时间在父进程生命周期内，
  不按名称排除任何程序，不放宽 8 秒退出上限。以真实子进程校验取消，另覆盖前后不同代的 PID 匹配。
  修正后重跑故障注入、双实例退出均通过；这不能反推更早无 PID 记录的超时也由同一问题导致。

### 撤销自由麦：不能把旧音频送进新一轮

`probe_voice_consent.py` 用两段相同的 `frames-80.wav` 和两秒静音构造一个批次。
实际服务和固定 Sherpa 启动后，将终稿识别指向本机 HTTP 夹具。夹具收到第一句才通知控制端
切换模式，等控制端读回重新开启后才返回。第一句已经发送，不能撤回；除不允许提交它的迟到终稿，
还要求**第二句不得发给识别端**。最后单独注入新录音，验证恢复后只新增一条终稿。

- 旧服务 `d1f57fc25e22`：`dual → ptt → dual` 后多发 1 次，出现 `vad_started`、`asr_final`，
  探针返回非零。遇到失败即停，未把另一条路径算作旧版已测。
- 候选 `cd790069b2e9`：经 `ptt` 和 `off` 两条路径均无额外上传、无迟到事件，新录音各成功一次。
  `probe_voice_access.py` 与 `probe_voice_roundtrip.py` 同构建通过，覆盖失焦后在途 PTT、平台权限、
  真实 Sherpa 自由麦、无窗口游戏、真实平台与 Rust Provider、模型夹具及 Windows 合成。
- **更换识别地址（2026-12-13）**：用 `python -B tests/probe_voice_consent.py $voice --bundle $bundle --route-only`
  单独复跑。第一句进入本机 `/v1/audio/transcriptions` 后挂起，管理端改到 `/next/v1` 并用同一在线游戏
  明确重新授权双模。旧服务 `1bf89eafcd47` 将旧批次的第二句送往新地址，出现
  `asr_final, vad_started, asr_final`，探针失败。服务 `072e345349c1` 仅保留已发出的第一次请求，
  旧批次无迟到事件或终稿；重新注入后新地址只收到一次。全量执行还包含上面的 `ptt`、`off` 两种切换。
  不涉及公网或真实云密钥。
- 同构建与平台 `e9c57b95136a` 实测：仅保存识别目的地变更会关麦，服务撤销旧 PTT、
  返回 `input_revoked=asr_destination_changed`，旧松键回执为空；新授权可恢复。
  Rust 回归还检查更换密钥、模型、接口类型，保持目标不变时不误杀，明确授权后预录清空、复用同名
  PTT 也不能接收旧结果。Node 表单夹具检查管理页不暗中重开麦克风；不等于前台浏览器测试。
- Rust 测试另向实际采集转换器喂 16 kHz 单声道及 44.1/48 kHz 双声道模拟回调，在授权切换前积压非零样本，
  确认授权后的静音帧没有旧样本；另测设备异常、队列溢出、旧设备迟到错误、预录与起声计数。
  `review_boundary_regression.gd` 覆盖满队列关闭、关闭回执丢失、长轮询晚于切换回执及历史事件去重。
  不是实体设备拔插、声学或前台渲染验收。
- 压力风险另记：其他工作负载运行时，中间构建 `ad02320ed300` 并行回归遇到一次
  `voice access timeout: PTT start` 和一次 `daemon left orphan workers`，事后进程检查没有残留 Sherpa。
  后续显式云端路径不再为可选预览等待本地冷启动，并增强退出失败诊断。候选通过不证明已定位退出超时，
  也不能替代相同资源压力下的长稳验收；未增大等待上限。

### 云端传输、切换播报服务与撤销在途识别（2026-12-13）

沿用上面的 `$voice`、`$bundle`。仅本机回环，关闭硬件，使用临时凭据，测试不读写个人配置。
HTTPS 夹具另需 Python 的 `cryptography`（本机 50.0.2）。`$B` 是下面命令在本机输出的
release 单元测试 EXE，不是由文件时间猜测的历史构建。证书与私钥只在临时目录生成，过后清除；
不导入系统证书库，不改生产服务的信任根。

```powershell
cargo test --locked --offline --release --lib --no-run
$B = 'target/release/deps/mot_voice_engine-82c573635903f323.exe'  # 按上一步实际输出设置
python -B tests/probe_voice_https.py $voice --bundle $bundle --test-exe $B
python -B tests/probe_voice_cloud.py $voice --bundle $bundle
python -B tests/probe_voice_consent.py $voice --bundle $bundle --rearm
```

- 旧服务 `5fa66834b028` 的 HTTPS 没有发出 TLS ClientHello，返回 `no TLS backend`。
  `ureq 2.12.1` 仅编入 `native-tls` 还不够，必须显式设置连接器。旧服务另接受了
  HTTP 307 的有效正文和超限响应的合法前缀：两种识别接口各误交付两次，合成也把两种异常视为成功。
  两分句播报卡在首句后切换合成地址，旧第二句被转发，新地址收到两句（含新播报），
  播放状态一直占用到旧请求返回。
- 服务 `06c32e795d7b`（测试 EXE `ec5a1efc68e5`）发起 TLS 并在发送 HTTP 前拒绝未受信任的证书；
  仅独立测试客户端显式加入本次临时 CA，两种策略分别完成一次 HTTPS POST。
  识别和合成均拒绝重定向和超限正文，合成另拒绝截断 WAV，正常识别文本及音频字节完全一致。
  `--case fallback` 另测自动模式收到 307，每路仅一次云请求；真实 Sherpa VAD 只交付
  “你准备好了吗”，真实 Windows 本地合成返回非空音频。
  将识别响应拆成合法 JSON 和每 500 ms 送一个空格的尾部，10.00 秒停止，无重试或终稿。
  这是测试注入接口到本机夹具的时间，不是实体 PTT 或真实云厂商的延迟。
- 分别挂起首句、第二句预取，再换地址：两次均在放行旧请求前 1 秒内观察到播放空闲，
  原地址分别收到 1、2 句，新地址各只收到一条新回复。首句未返回时没有旧播报开始或完成，
  第二句已预取时只观察到旧播报被中断。使用虚拟播放，非实体扬声器。
- `--rearm` 在旧 VAD 识别请求仍挂起时，向服务发送新 PTT 并等到对应 `ptt_started` 事件。
  中间服务 `8fc7ce351235` 换地址后 500.4 ms 仍未开始，失败。服务 `06c32e795d7b`
  分别经 `ptt`、`off`、`route` 观察到 139.5、138.3、137.9 ms（每路一次，不算分位），
  均未重新上传旧尾段或交付旧终稿。另将两次同名 PTT 的请求同时挂起并先后取消，第三次
  返回 `cloud_stt_busy`，无额外 HTTP 请求；释放后只交付一次新终稿。该项 PTT 没有硬件音频，
  只检查命令、在途请求和隔离。不是外部模型或公网吞吐测试。
- 同服务复跑平台权限、游戏退出和挂起、无窗口游戏 → Origin → Hub → Rust Provider →
  本机模型夹具 → 一次私聊、一次 Windows 合成和一次 6 点试用扣点；另过跨预热 PTT、
  空闲停止、固定包故障、18 条批量终稿、worker 重建与双实例退出。收口时仍有其他项目编译，
  未用本次新构建测热态 ABBA 或冷启动分位，不能沿用下面旧构建的成绩。

### 空闲停止后首字回归

同一录音在批量 PTT 与自由麦分段下不一定得到相同文本，两者独立核对，不互换判据。
旧服务 `7dccdd86f5b3` 的首次 VAD 是“你准备好了吗”，空闲 `tts/stop` 后立即再测得到“准备好了吗”。
这时没有输出，却走了 220 ms 回声保护期内较高的打断门槛。只使待播任务失效不再刷新尾音时间；
正在播放或刚结束的保护仍保留。候选 `d1f57fc25e22` 两次均为“你准备好了吗”。
要复跑同一判据，在独立 PowerShell 会话使用上面的 `$runtime`、`$model` 和 `$voice`，
`$baseline` 为保留的旧服务 EXE；旧版预期返回非零。

```powershell
$env:MOT_SHERPA_WORKER_EXE = "$runtime/talk-local-asr-sherpa.exe"
$env:MOT_SHERPA_MODEL_DIR = $model
python -B tests/probe_sherpa_startup.py $baseline tests/fixtures/ptt-first-partial/frames-80.wav --idle-stop --legacy-baseline
$env:MOT_SHERPA_WORKER_EXE = $env:MOT_SHERPA_MODEL_DIR = $null
$env:MOT_SHERPA_BUNDLE_DIR = $bundle
python -B tests/probe_sherpa_startup.py $voice tests/fixtures/ptt-first-partial/frames-80.wav --idle-stop
python -B tests/probe_sherpa_startup.py $voice tests/fixtures/ptt-first-partial/frames-80.wav
$env:MOT_SHERPA_BUNDLE_DIR = $null
```

服务 `b42ea11f7881` 另做 4 次新进程试验，交替等待预热、在预热中请求。各自模式的文本
4/4 稳定，但**不表示冷启动体验或转写质量过关**。两次预热中批量注入 PTT 往返为
4143.4 / 6649.6 ms，热态 107.7–147.1 ms；同一录音 PTT 为“你准备好”，自由麦为
“你准备好了吗”。这是服务的批量注入与自由麦分段，不应把差异归因于本次控制器改动，
也不能当成真实按键延迟。这组数据不能替代下节按发送时间回放的对照。

### 进程冷启动、云优先与取消（2026-12-13）

使用上面的 `$voice`、`$bundle`，`$baseline` 是另存的改前服务，`$B` 是下节构建的候选测试 EXE。
只在机器空闲、无其他编译时串行测量。每个路由每次均新启服务，轮换顺序，不清系统文件缓存。

```powershell
$prefix = Join-Path $env:TEMP ("mot-cold-" + [guid]::NewGuid().ToString('N'))
python -B tests/probe_cold_controller.py $baseline --bundle $bundle --trials 3 --out "$prefix-old.jsonl"
python -B tests/probe_cold_controller.py $voice --bundle $bundle --trials 3 --out "$prefix-new.jsonl" --require-early
$env:MOT_SHERPA_BUNDLE_DIR = $bundle
& $B --exact engine::ptt_probe::cold_ptt_resumes_real_preview_and_matches_warm_recording --ignored --nocapture
$env:MOT_SHERPA_BUNDLE_DIR = $null
```

服务 `b42ea11f7881` → `1bf89eafcd47`。毫秒 P50 / 最近秩 P90；每路仅 3 次，P90 即最大值，
不能作为商用 SLA。使用 Python `perf_counter()`，按相同摘要的 `frames-80.wav` **批量注入 VAD**。
前 3 行从启动服务前计时，后续从各自的注入请求前计时。每约 25 ms 用 `GetTcpTable2` 观察
已核对路径和归属的 Sherpa 子进程回环监听，读服务状态观察 `sherpa_ready`、`vad_started`。
它们是首次观察时间，不是内部打点；状态轮询可能晚于 HTTP 回复。不同分位不能相减来算阶段。

| 阶段 | 改前 | 候选 |
|---|---:|---:|
| 首份 HTTP 状态（9 次） | 533.5 / 538.8 | 543.2 / 598.9 |
| worker 监听（9 次） | 6581.2 / 8771.5 | 6175.4 / 7283.0 |
| 首次观察到推理就绪（9 次） | 6633.7 / 8907.7 | 6504.0 / 7577.1 |
| 观察到开始收音（9 次） | 6073.2 / 8265.0 | 30.2 / 58.1 |
| local 终稿回执 | 6673.7 / 7929.4 | 5954.9 / 6955.5 |
| auto 本机夹具收完录音 | 5007.3 / 8252.5 | 11.0 / 42.3 |
| auto 本机夹具成功回执 | 5008.2 / 8253.3 | 16.3 / 46.0 |
| auto 本机夹具 503 后真实本地回执 | 6192.8 / 6342.1 | 5284.9 / 5915.1 |

候选 3/3 成功回执后仍未监听；本地 0 次上传，两种 auto 每轮各 1 次且 WAV 部分摘要与旧版一致；
local 和 503 回退均为“你准备好了吗”，每次只有一条终稿。未改变模型或降低本地启动时限，
**本地冷终稿仍需数秒**。另外在等待本地识别时关闭再重开，从关麦请求到观察到新 PTT 为
45.6 ms；原进程最终预热成功，没有提交旧字幕。真实 PTT 管线另测中途取消、重按，
以 20 ms 输入半句、暂停至预热完成再继续，收到临时字幕，终稿与完整热态录音同为“你准备好”。
这个跨预热用例不测首字时间，也不是实体按键。

更换识别目的地隔离后，服务 `072e345349c1` 另测 9 次冷启动，同样每路 3 次。
开始收音首次可见 3.2 / 33.2 ms（多数在第一次轮询已观察到，不代表话筒延迟），
auto 夹具收到 WAV 4.4 / 5.0 ms、回执 5.5 / 6.0 ms，3/3 先于监听；
local 终稿 5294.5 / 5529.1 ms、503 后本地终稿 4993.2 / 5148.5 ms。
撤销后新 PTT 65.7 ms 可见，冷转热 PTT 终稿仍与热态相同。两批不合并，不把系统负载波动算作提速。

恢复原热态合批、只补送冷启动积压后，服务 `5fa66834b028` 新测 9 次（每路 3 次）。
同口径 P50 / P90，单位 ms：首次 HTTP 状态 530.7 / 1558.6、worker 监听 7238.8 / 8900.3、
推理就绪 7317.0 / 9134.7；从注入前算，起声可见 **31.5 / 34.5**，
auto 夹具收到 WAV **5.5 / 10.1**、回执 **6.1 / 10.9**，3/3 先于监听；
local 终稿 7313.8 / 7487.1、503 后本地终稿 5550.2 / 8223.9。两种本地终稿均为“你准备好了吗”。
撤销到新 PTT 67.6 ms，旧结果未恢复；跨预热的 PTT 仍与热态终稿一致。
本地预览不再挡住起声或成功的云优先通路；**服务首次响应、模型启动和本地回退均不能宣称提速**。
同服务另过识别地址、仅按键和关闭三种切换，游戏退出后 46 ms、挂起后 3.016 s 观察到关闭；
重跑平台授权、无窗口游戏回环、固定包故障、18 条批量终稿、双实例及空闲停止均通过。

### 跨构建复跑首条字幕与松键门禁

保留原始基线和候选的 **release 单元测试 EXE**（不是服务 EXE），分别指定为 `$A`、`$B`。
用 `cargo test --locked --offline --release --lib --no-run` 生成当前构建；构建前应另存基线，
沿用 Cargo 的 `mot_voice_engine-<hash>.exe` 文件名。保持原始 worker、DLL、模型、18 份录音和
双线程不变。顺序 A1、B1、B2、A2，所有输入的摘要与冻结清单核对，不合并不同环境的成绩。

```powershell
$runtime = "$env:LOCALAPPDATA/Talk/runtime/0893aebd04fc43e3769007bf4ef725ec8056f20b918a322098d585a9521b7aec"
$model = "$env:LOCALAPPDATA/Talk/models/sherpa-onnx/zipformer-zh-en-punct-int8-480ms"
$out = Join-Path $env:TEMP ("mot-ptt-" + [guid]::NewGuid().ToString('N'))
python -B tests/paired_ptt_builds.py --baseline $A --candidate $B --runtime $runtime --model $model --out $out
# 仅重算该批已有日志，不重复推理：
python -B tests/paired_ptt_builds.py --analyze --out $out
```

新跑次在每一腿**开始前和退出后**把 Windows 可用物理内存与 `rustc.exe` / `lld-link.exe`
数量写入 `load.jsonl`，不在实时送帧路径采样。发现并发编译或可用内存低于 6144 MiB，
停止本批，不接着拼下一批；复算同样校验记录完整性与阈值。边界采样不能证明整段没有竞争，
旧记录缺此文件会提示。探针仍拒绝首条缺失、反序时间戳、非完整批次或终稿不一致。

门禁返回 1 意味着未满足性能或一致性要求，不能只看终稿。首条字幕使用 QPC 从注入开始到
引擎发出首条非空事件；松键回执使用客户端单调时钟。原版 worker 没有内部模型时间戳，
`worker_stop_ms` 是发送 stop 到接收 final 的等待，不是纯推理耗时。
`release_outside_worker_ms` 逐条求回执耗时减去该等待，再取分位，不能直接相减两个 P90。
完整计时口径见 [FIRST_PARTIAL_LATENCY.md](FIRST_PARTIAL_LATENCY.md)。

2026-12-12 授权与取消阶段实测（测试 EXE SHA-256 前 12 位 `d5d84c78bd9f` → `725890f7f4a9`，
每侧 36 次，有其他系统负载；不含后续只改 HTTP 拒绝回包的修复）：

| 指标，毫秒 P50 / P90 | A | B |
|---|---:|---:|
| 首条字幕 | 1166.50 / 1644.04 | 1182.79 / 1663.70 |
| 松键回执 | 52.20 / 77.33 | 56.81 / 115.37 |
| worker stop 到 final | 50.96 / 76.25 | 55.53 / 114.33 |
| 回执中上述等待之外的时间 | 1.20 / 6.24 | 0.98 / 1.67 |

终稿、首条文本、引擎和送帧包数 36/36 一致，所有首条字幕可比，完整临时字幕序列 34/36 一致。
**性能门禁失败**，不作为性能优化或商用通过的证据。主要差异位于 worker 等待段；
不能据此认定是模型本身、机器负载或某一处代码导致。未调整采集/送帧节奏。

同日后续两批独立 ABBA，每侧各 36 次，A 均为 `d5d84c78bd9f`，B 仍为测试 EXE 摘要，
不是服务 EXE。下表均为毫秒 P50 / P90；保留失败批次，不合并或择优重算。

| 批次 | 首条字幕 | 接收至事件 | 松键回执 | worker stop 至 final | 回执其余时间 |
|---|---:|---:|---:|---:|---:|
| 固定运行时 A | 1142.950 / 1620.563 | 0.020 / 0.025 | 36.055 / 45.62 | 35.315 / 41.82 | 0.860 / 2.11 |
| B `afc7eb30c5a9` | 1160.558 / 1620.576 | 0.020 / 0.030 | 33.485 / 46.61 | 32.685 / 45.32 | 0.855 / 5.61 |
| 收音隔离 A | 1140.582 / 1621.341 | 0.020 / 0.025 | 35.725 / 43.35 | 34.080 / 41.45 | 0.780 / 2.25 |
| B `a4dfd9b7deb9` | 1140.513 / 1620.454 | 0.019 / 0.022 | 34.560 / 38.87 | 33.580 / 37.87 | 0.790 / 1.34 |

两批的终稿、首条文本、引擎、包数均 36/36 一致。固定运行时批次**性能未通过**；
收音隔离批次**本次通过**，但首条 P50 仅提前 0.069 ms、P90 仅提前 0.886 ms，
不能声称有可感知或稳定的加速。该批对应服务 `cd790069b2e9` 另过九项缺失、九项篡改、
18 条冻结终稿、worker 重建、双实例退出和空闲停止回归。以上不含后续控制器生命周期改动。

控制器生命周期改动后，单独复跑同样的 ABBA（测试 EXE `d5d84c78bd9f` → `bb8b5b7dc89e`，
对应候选服务 `b42ea11f7881`）。每侧 36 次，首条文本、终稿、引擎、包数全部一致，**本批门禁通过**。

| 指标，毫秒 P50 / P90 | A | B |
|---|---:|---:|
| 首条字幕 | 1162.173 / 1622.154 | 1160.662 / 1620.563 |
| 收到非空结果至入队 | 0.020 / 0.034 | 0.021 / 0.047 |
| 松键回执 | 39.620 / 64.670 | 34.435 / 58.080 |
| worker stop 至 final | 38.755 / 59.120 | 33.600 / 57.410 |
| 回执其余时间 | 0.910 / 2.010 | 0.835 / 3.370 |

四腿松键 P90 依次 51.91、42.50、72.43、76.05 ms，波动明显且候选的回执其余时间 P90 上升。
本批只用来检查同输入的引擎回归，不声称稳定提速；未覆盖控制器 HTTP、实体按键或屏幕绘制。

2026-12-13 冷启动改动后的热态 ABBA，测试 EXE `bb8b5b7dc89e` → `ec70ff5146e8`，
各 36 次。首条文本、终稿、引擎、包数 36/36 一致，松键回执 P90 未退步；
首条字幕 P50 和 P90 均未提前，**整体性能门禁失败**。每项为毫秒 P50 / P90。

| 指标 | A | B |
|---|---:|---:|
| 首条字幕 | 1167.549 / 1622.016 | 1171.490 / 1631.859 |
| 收到非空结果至入队 | 0.020 / 0.030 | 0.021 / 0.032 |
| 松键回执 | 42.490 / 80.490 | 43.445 / 63.790 |
| worker stop 至 final | 41.380 / 70.550 | 42.090 / 58.920 |
| 回执其余时间 | 1.025 / 4.220 | 1.265 / 4.160 |

19 对首条提前、11 对慢超过 20 ms、9 对快超过 20 ms。原 worker 无模型内部锚点，
不能把差异归因于纯推理或某一处代码。冷启动接纳和本机夹具路径改善不能抵消此项失败。

同日识别目的地隔离后，另以相同基线对照 `dfc8e9a180b3`，对应服务 `072e345349c1`。
各 36 次，首条文本、终稿、引擎、包数全部一致，首条仅 10 对提前，
首条 P50/P90 及松键 P90 均未达标，**性能门禁失败**。

| 指标，毫秒 P50 / P90 | A | B |
|---|---:|---:|
| 首条字幕 | 1155.787 / 1620.732 | 1167.104 / 1634.379 |
| 收到非空结果至入队 | 0.020 / 0.037 | 0.021 / 0.099 |
| 松键回执 | 36.330 / 47.830 | 39.415 / 63.950 |
| worker stop 至 final | 34.715 / 45.160 | 38.120 / 61.280 |
| 回执其余时间 | 0.910 / 2.880 | 1.325 / 4.830 |

差异主要出现在收到首条之前及等待 worker 终稿期间。没有用历史批次平均掉本次退步。

随后保留原热态合批缓冲，仅在冷转热时按包补齐前缀并把余样交回原路径。测试 EXE `10133a3c26b0`
首次对照在 B1 的 `0-tail0.wav` 失败：`received_ticks` 有值，但 `event_ticks=null`，实时字幕为空。
该条终稿为“向右走三”、松键回执 178.70 ms；**不以终稿代替缺失的临时字幕，不计为零，也不凑足 ABBA**。
原错误为 `invalid engine timestamp order`，细分诊断后对原日志仍拒绝，报
`nonempty partial received but no live subtitle emitted`。开始前可用内存约 9.55 GiB、无编译；
失败后观察到 3 个编译进程、约 294 MiB 可用内存及 CPU 100%，其中两个编译进程启动于探针期间。
记录为负载风险，不能仅据事后采样断定因果。上述负载记录即在本次失败后补入。

同候选后续两次均在第一腿 A1 结束时检测到并发编译，分别从 11264 MiB / 0 个编译进程
变为 7240 MiB / 2 个、从 12202 MiB / 0 个变为 11579 MiB / 1 个。两批均被负载检查拦下，
未执行候选，不能拼接或给出 A/B 结论。`10133a3c26b0` **没有通过热态性能验收**。

2026-12-13 后台恢复候选的新一批完整 ABBA（测试 EXE `bb8b5b7dc89e` →
`a3d7c8db364c`，对应候选服务 `463aad3c334a`）。沿用前述历史基线，并非只切换故障恢复
一个变量。四腿边界采样均无编译，最少可用内存 12477 MiB。每侧 36 次，单位 ms，P50 / P90。

| 指标 | A | B |
|---|---:|---:|
| 首条字幕 | 1143.952 / 1620.889 | 1142.548 / 1620.443 |
| 收到非空结果至入队 | 0.021 / 0.043 | 0.021 / 0.030 |
| 松键回执 | 37.025 / 50.480 | 31.965 / 41.810 |
| worker stop 至 final | 36.155 / 48.430 | 30.795 / 39.870 |
| 回执其余时间 | 0.805 / 3.250 | 0.845 / 1.630 |

本批门禁通过：36/36 首条文本、终稿、引擎及包数相同，首条两项提前，松键回执 P90
未退步。首条差值仅 1.404 / 0.446 ms，不说明稳定或可感知的加速。上述原版 worker
只观测线上的首个非空结果，不能拆出内部模型耗时。另跑一次冷启动每路各一条：
本地回执 9882.7 ms，云优先回环夹具 16.1 ms，503 后本地回退 12002.5 ms；
取消后新 PTT 可见 68.85 ms。冷启动识别等待仍然明显，不计入热态 ABBA。

从 `voice-engine/rust` 复算[本批原始记录](evidence/2026-12-13-worker-recovery/comparison.json)：

```powershell
python -B tests/paired_ptt_builds.py --analyze --out tests/evidence/2026-12-13-worker-recovery
```

## 固定包进程冷启动（Windows）

在仓库根目录运行，`$package` 是 [stage_companion.py](../../../scripts/stage_companion.py)
生成的本机候选。每次用新的日志名；每轮使用全新的语音宿主和 worker，不清文件缓存，
不开麦、不上传 WAV，不为观察端口另建连接。

```powershell
$env:TEMP = $env:TMP = 'C:/Users/Public/nas_home/AI/GameEditor/linshi'
$log = "$env:TEMP/mot-worker-boot-$([guid]::NewGuid().ToString('N')).jsonl"
python -B voice-engine/rust/tests/probe_worker_boot.py "$package/mot-voiced.exe" --bundle "$package/sherpa" --out $log --trials 5
```

按子进程父子关系、创建时间、实际镜像与句柄确认身份。创建时间来自 `GetProcessTimes`，
观察时间来自 `GetSystemTimePreciseAsFileTime`，以 `perf_counter` 检查整轮时钟漂移。
`spawn_ms` 是宿主创建至子进程创建（含加载宿主和固定包校验），不是单次系统调用耗时。
`load_ms` 截止到 `GetTcpTable2` 首次看到该 PID 在 IPv4 回环监听，包含 DLL、模型初始化、
调度和观察误差，不是纯模型时间。`listen_window_ms` 是最后一次未见监听到首次看到之间的
观察窗口。`load_cpu_ms` 是当时 worker 内核态加用户态 CPU 时间，不可与墙钟时间相加。
`inference_observed_ms` 从看到监听到状态报告首轮静音推理成功且当前就绪，还包括 TCP、
握手、状态轮询及调度；不是首条字幕或纯推理延迟。`ready_ms` 从宿主创建计起，与宿主
内部单调时钟的 `warmup_ms` 起点不同。超时记录保留且整批非零退出，不按零耗时填充。

2026-12-13，语音程序 `463aad3c334a`、worker `f75222734e57`、`sherpa-win-x64-v1`，
两个目录中的相同语音程序与九件套，分批各 5/5 就绪。第一批开始各轮时有 4–5 个编译进程、
可用内存 449–1451 MiB；第二批有 2–4 个、7315–9065 MiB。**仅为并发负载观察**，
没有无编译的空载基线，非代码 A/B；第二批数据不能归功于平台或 Provider 修改。
P50 取中位数，P90 用最近秩（5 次中为最大值），各列独立，不能相加。

| 阶段（ms） | 第一批 P50 / P90 | 第二批 P50 / P90 |
|---|---:|---:|
| 宿主创建 → worker 创建 | 1029.2 / 9255.6 | 246.4 / 276.9 |
| worker 创建 → 观察到监听 | 9639.9 / 13323.0 | 6801.3 / 8477.0 |
| 其中 worker 累计 CPU | 7875.0 / 8609.4 | 6625.0 / 7531.3 |
| 监听观察窗口 | 31.1 / 168.6 | 29.4 / 29.6 |
| 监听 → 观察到静音推理就绪 | 105.3 / 181.6 | 78.2 / 133.2 |
| 宿主创建 → 就绪 | 10830.3 / 22221.9 | 7180.8 / 8832.7 |

10 次中耗时最大的都是 worker 创建到监听。15 秒监听时限从宿主完成 spawn 后计起，
并非全程时限；总耗时超过 15 秒不必然超时。两批均没有复现历史失败，不把负载相关性
当作超时根因。未改固定模型、线程数、监听时限、音频节拍或松键尾垫。

修正重试计数后单独测语音 `2ce0a9c51ecd`，worker、DLL、模型不变，5/5 就绪。
每轮开始时可用内存 8556–11074 MiB；前两轮边界未见编译进程，后三轮有并发编译。
本批 P50 / P90（ms）：宿主创建到 worker 创建 **775.0 / 924.8**，worker 创建到监听
**10639.3 / 10697.2**（累计 CPU 7875.0 / 8437.5，监听观察窗口 35.8 / 80.1），
监听到就绪 **109.3 / 142.3**，全程 **11581.5 / 11612.6**。这 5 轮都没有触发故障替换；
未得到冷启动提速证据，仍需在固定负载下单独解决 worker 监听前的等待。

随后用同一个新编译的 Talk 测量 worker 验证了显式指定在线模型类型、避免重复加载编码器的
[冷启动和 PTT 对照](ENCODER_STARTUP.md)。这不是固定包成绩，不改变 v1 的摘要或启动参数。

## 配对声学探针

只有对照不支持 `/voice/v1/controller` 的**历史构建**时，才在 `probe_voice_latency.py`、
`probe_sherpa_startup.py` 或 `probe_voice_consent.py` 中显式添加 `--legacy-baseline`。
双构建探针只对第一份程序应用该参数。当前候选必须通过控制器鉴权，不会自动降级。

在 `voice-engine/rust` 下执行。保留旧版 `mot-voiced.exe` 作为同机基线，`$baseline` 指向该文件。需要本机 Windows TTS 以及已安装的 Sherpa 模型，不需要云服务或 Hub。

```powershell
cargo build --offline --release --bin mot-voiced --example wasapi_output_probe
$candidate = 'target/release/mot-voiced.exe'
$probe = 'target/release/examples/wasapi_output_probe.exe'
python -B tests/probe_voice_latency.py $baseline $candidate
python -B tests/probe_wasapi_playback.py $baseline $candidate $probe
& $probe --mic-frames
```

- `probe_voice_latency.py` 禁用物理音频，分别验证注入式 PTT 批量转写、注入 20 ms 帧后的 VAD 流式终稿、完整 WAV 字节一致性及首段音频就绪时间。注入不是实时麦克风测量。
- 加 `--synthesis-only` 可单测完整 WAV 接口，不要求 Sherpa 就绪。脚本交替请求两个版本，校验 WAV、音色、时长与采样率，并分别报告未缓存的服务端耗时和已缓存的本机 HTTP 往返耗时。
- `probe_wasapi_playback.py` 会实际播放固定测试短句。暂停系统其他声音，保持默认输出设备和音量不变；脚本不打开麦克风，只读取 Windows 输出回环的时间戳和峰值。`WAV ready` 是合成就绪，`WASAPI onset` 是检测到第一段有效输出的时间；两者都不是实体扬声器到人耳的延迟。最长有效音频间隔包含自然语音停顿。测试交替运行旧版和新版，其中重复句也覆盖合成缓存命中。
- 播放探针默认覆盖多分句回复，加 `--single-clause` 对照单句播报。Windows 本地单句和最后一个分句播放时，只删开头多余的全零帧，保留至多 20 ms 的全零起音缓冲、全部非零样本和原始尾音。完整 WAV 接口不执行这一步，因此 `WASAPI onset` 的改善不等于合成本身变快。
- `--mic-frames` 短时打开默认麦克风，检查 Mot 采集链是否收到 50 个 20 ms 的 16 kHz 单声道帧，不保存音频、不运行识别。若 `nonzero frames` 为 0，只能确认采集链收到帧，不能证明麦克风拾到了声音。

### Windows 合成进程分段

```powershell
$worker = 'src/tts/windows_worker.ps1'
python -B tests/probe_windows_tts_worker.py $baselineWorker $worker --trials 36
```

`$baselineWorker` 指向改动前保留的、支持 `-Measure` 的 worker 脚本。也可把同一份脚本传两次，检查本机的测量波动。探针直接向两份常驻进程发送同样的短句和长句，交替请求顺序，校验音色和 WAV 字节；不经过 Mot 缓存、HTTP 或音频设备。`speak` 是 `System.Speech` 生成 WAV 的时间，`framing_ipc` 是扣除 worker 准备、合成与收尾后的剩余时间，包含消息封装、管道传输和调度，不能视作纯管道耗时。`after_header` 只从读到响应头开始计时，不包含已被读取缓冲区预取的字节。

评估完整 WAV 接口仍应运行 `probe_voice_latency.py --synthesis-only`。要比较稳定运行时的耗时，等待两个进程都完成后台预热，避免把 ASR 预热的资源竞争算成 TTS 变化。正常运行不启用 `-Measure`。

## 游戏窗口：松开 V 到最终字幕

使用独立的 `games/mot_testbed` 工程副本，先用本机 MiDot 执行 `--headless --editor --import`，再在 `voice-engine/rust` 下运行：

```powershell
$env:MOT_PTT_UI_GODOT = $midot     # MiDot.exe 完整路径
$env:MOT_PTT_UI_PROJECT = $project # 已导入的测试工程副本
$env:MOT_PTT_UI_SCRATCH = $scratch # 已存在的本机临时目录
$env:MOT_PTT_PROBE_WAV_DIR = $wavs # Sherpa 语音测试 WAV 目录
cargo test --release --lib engine::ptt_ui_probe::rendered_testbed_release_to_subtitle -- --ignored --exact --nocapture
```

保持测试窗口前台，不操作按键。探针在游戏中注入 V 键事件，按 20 ms 节奏将 WAV 帧交给真实 PTT 管线，经随机回环端口接收终稿，并断言 Sherpa 终稿、字幕和唯一一条 Origin 指令一致。Origin 确认由测试夹具返回，不连接真实 Hub，不开启麦克风或 TTS。`timings.json` 将 Godot 的 `samples.json` 与同一 `event_seq` 的 `ptt/stop` HTTP 入口关联，区分松键到请求到达、到达后到终稿、以及字幕接收、更新和绘制。跨进程锚点用同机壁钟（毫秒级），HTTP 处理与 Godot 本地阶段各用单调时钟。绘制完成不等于实体键盘、麦克风或显示器的端到端延迟。

排查松键到 HTTP 入口的长尾时，先看 `inject_to_input_ms`、`input_to_command_ms`、`command_to_send_ms` 和 `queued_commands`，再对照 `stop_reused_connection` 与 `MOT_PTT_UI_HTTP` 的对端端口。Windows 上探针的监听 socket 用非阻塞模式退出接收循环；已接收的 socket 显式切回阻塞模式，才与生产 HTTP 读超时行为一致。录音中失焦会按正常逻辑取消 PTT，不计入延迟样本，应保持窗口前台再复测。

排查终稿到字幕的等待时，`final_to_http_write_ms` 量到服务端完成 socket 写入；如果终稿实际由 `stop_reply` 提交，`http_write_to_reply_ms` 量到客户端的 HTTP 完成回调，`reply_to_signal_ms` 量回调内到终稿信号的时间。跨进程时间差接近零时，时钟粒度和收发线程调度可能产生小幅负值，不代表负延迟。`last_wait_to_reply_ms` 是客户端上一次轮询无进展到收到回执的间隔，用来对照游戏帧节奏，不是网络往返耗时。若状态通道先提交终稿，不使用命令回执数据推算字幕延迟。

对比游戏反馈时，同一个终稿分别看 `final_to_draw_ms`（字幕所在帧绘完）和 `final_to_origin_receipt_ms`（客户端收到本机 Origin 夹具的指令回执）。这两项共用终稿到客户端信号的壁钟差，之后使用客户端单调时钟。两者没有固定先后顺序；回执不是游戏动作执行完毕。对照应使用相同录音及帧率，录音中失焦取消的轮次单列，不纳入延迟统计。

默认保持工程的垂直同步设置。用同一批 WAV 对照时，可设置 `$env:MOT_PTT_UI_MAX_FPS = '120'` 让探针用 `--disable-vsync --max-fps 120` 启动 MiDot；下一轮设为 `$null` 恢复默认。`timings.json` 会记录实际报告的 `reported_fps`、`max_fps` 和 `vsync_mode`，驱动可能覆盖垂直同步设置。也可给手测窗口的启动命令加这两个参数；不建议默认关闭垂直同步，画面可能撕裂，且帧率提高可能增加资源占用。这里比较的仍是引擎绘制完成，不是屏幕扫描出画。

可以用 `MOT_PTT_PROBE_SHERPA_THREADS=4` 对照旧线程上限，然后取消该环境变量测试默认上限 2；这是测试构建开关，正式程序不会读取。只测本地识别时，用同一组 WAV 运行 `engine::ptt_probe::paced_real_sherpa_release_to_final_event`，可排除窗口、键盘和 HTTP 阶段。

### 松键到终稿：尾部静音对照

在上述无窗口探针中设置 `MOT_PTT_PROBE_TAIL_MS`（`0..=1200`，基线显式设为 `360`），仅替换本地实时 PTT 测试会话的尾部补零，不改变预热、VAD、批量回退或正式程序。这里的毫秒是交给识别器的音频长度，不是 `sleep` 时间。固定 `MOT_SHERPA_WORKER_EXE`、模型、线程和同一组 WAV，按 A/B/B/A 顺序运行并分别保存完整 UTF-8 日志（含 `--nocapture`）。在 `voice-engine/rust` 下比较：

```powershell
python -B tests/compare_ptt_tail.py --baseline "$scratch/A1.log" "$scratch/A2.log" --candidate "$scratch/B1.log" "$scratch/B2.log"
```

比较器要求每条回复与实时会话在 WebSocket 上收到的非空 `final` 一致；缺失、回退或文本变化均不会作为质量通过。分别报告 worker `stop` 到 `final`、PTT 松键到回复、松键到终稿事件的 P50/P90（P90 用最近秩）。另用有原文的短句检查末字、数字和标点，保留无尾静音和已有尾静音两种输入；两档终稿相同不等于转写正确。

对比录音期间的送帧节奏时，两端固定 `MOT_PTT_PROBE_TAIL_MS=360`，给比较器加 `--first-partial`。`ptt_feedback` 记录从开始注入 WAV 到引擎发出 `asr_partial` 的同机壁钟毫秒差，不包括游戏绘制。探针在松键计时结束后才读取事件历史，不额外轮询。首条临时文本相同才比较首次反馈时间；全序列文本及顺序相同才逐条比较后续时间。没有临时文本按缺失报告，不当成 0 ms。

`ptt_capture_packets` 是该次实时识别实际提交的音频消息数，包含松键时的剩余录音，不含人工补零和 `stop`。验证合批时，除常规长短句外，可保持同一句语音不变，只在 WAV 尾端追加零，使总长度依次落在连续 8 个 20 ms 帧数上，覆盖 160 ms 周期内的每种松键位置。

首条非空字幕的输入/模型累积、模型计算、结果到引擎事件分段，以及固定 worker/WAV
的复跑和验收门禁，见 `FIRST_PARTIAL_LATENCY.md`。该探针不改送帧或结果检查节奏。
