# 首条非空字幕：分段测量与单变量对照

## 契约

- 固定本机原 worker：`Talk/runtime/0893aebd04fc43e3769007bf4ef725ec8056f20b918a322098d585a9521b7aec/talk-local-asr-sherpa.exe`，
  SHA-256 `f75222734e57fa621ee5d75f8ad7e26a2ebe157d1e141228c4ddf9f93e7f3f7f`。
- 固定 `zipformer-zh-en-punct-int8-480ms` 的 encoder/decoder/joiner/tokens；
  实际文件摘要随每次报告保存，不能只比较模型名称。
- 固定 `tests/fixtures/ptt-first-partial` 全部 18 份 WAV。
- WAV 按 20 ms 注入；80 ms 合批送入 Sherpa；20 ms 检查结果；Mot 尾部补零 360 ms。
  本轮不优化上述节奏，不修改音频、识别参数、终稿处理或游戏代码。
- 验收：首条字幕 P50/P90 提早、非空 wire final 与基线逐文件一致、
  松键到 `ptt_stop()` 回执 P90 不退步。统计中的 P50 为中位数，P90 为最近秩。
  缺失结果或回退不计为 0，不允许靠剔除慢样本通过。

## 时间戳来源

全部首字幕锚点使用 Windows `QueryPerformanceCounter` 原始计数以及
`QueryPerformanceFrequency`，不使用跨进程 `Instant` 起点，也不相减壁钟。

| 锚点 | 采样位置 |
|---|---|
| `feed_ticks` | Mot 探针开始按节奏注入整段 WAV 之前；不含模型启动/预热 |
| `input_ticks` | worker 接收触发首非空结果的那包 PCM，转换成 f32 之前 |
| `decode_started_ticks` | 产生首个非空结果的那次 `recognizer.decode()` 调用前 |
| `decode_finished_ticks` | 同一次 `decode()` 返回后 |
| `result_ticks` | `get_result()` 返回并确认非空后，封装 WebSocket 消息前 |
| `received_ticks` | Mot 非阻塞读取到首条非空 `partial` 后 |
| `event_ticks` | Mot 在事件锁内把首条 `asr_partial` 放入事件历史后 |

三个可相加阶段（必须逐样本相加，不能相加三个 P50/P90）：

1. **输入/模型累积**：`decode_started_ticks - feed_ticks`。包含录音自身的前导静音、
   正常实时累积、此前的空结果解码、传输和调度，不是纯推理时间。
2. **模型首个非空结果**：`result_ticks - decode_started_ticks`。
   同时报告 `decode_total_ms`（首次出字前所有解码的累计计算时间），不把它当作额外可相加阶段。
3. **结果到引擎发字幕**：`event_ticks - result_ticks`。含封装、回环传输和接收检查等待。
   再拆为 `result_to_receive_ms` 与 `receive_to_event_ms`，后者不是游戏显示时间。

探针第一帧在 t=0 注入，每帧带 20 ms 已录音频，因此“已提交音频 1120 ms”
不等于墙上经过了 1120 ms。报告同时保留累计音频样本数、音频消息序号和解码次数。
worker 不新增轮询、逐帧日志或额外 WebSocket 消息，只在首条非空 partial 中附带测量元数据。
引擎只在松键计时结束后输出记录。

松键到回执、到终稿事件仍沿用原探针的本进程 `Instant`；`stop_to_final` 从发送
worker `stop` 到收到真实非空 `final`。这些都不等于实体键盘到画面的延迟。

## 复跑

以下命令使用本机 `C:` 路径。输出目录须为新目录，脚本不会覆盖已有证据。
运行时不要并发编译或运行其他重负载。独立构建任务应先完成，再开始测量。

```powershell
$mot = 'C:/Users/Public/Project/Mot/voice-engine/rust'
$talk = 'C:/Users/Public/nas_home/AI/GameEditor/Neuro/Talk'
$installed = 'C:/Users/vmjcv/AppData/Local/Talk/runtime/0893aebd04fc43e3769007bf4ef725ec8056f20b918a322098d585a9521b7aec'
$model = 'C:/Users/vmjcv/AppData/Local/Talk/models/sherpa-onnx/zipformer-zh-en-punct-int8-480ms'
$out = 'C:/Users/Public/nas_home/AI/GameEditor/linshi/mot-first-' + (Get-Date -Format yyyyMMdd-HHmmss)
New-Item -ItemType Directory -Path "$out/worker" -Force | Out-Null

# 仅构建测量 worker，不覆盖安装目录；生产默认不启用该 feature。
cargo build --locked --release --manifest-path "$talk/Cargo.toml" `
  -p talk-local-asr-sherpa --features latency-probe --bins --tests
if ($LASTEXITCODE) { throw 'worker build failed' }
Copy-Item "$talk/target/release/talk-local-asr-sherpa.exe" "$out/worker/"
Copy-Item "$installed/*.dll" "$out/worker/"

Set-Location $mot
cargo nextest run --offline --release --lib
if ($LASTEXITCODE) { throw 'Mot tests failed' }
# 使用 Cargo 本次输出对应的测试二进制；不要误选历史哈希。
$test = (Get-ChildItem target/release/deps/mot_voice_engine-*.exe |
  Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
python -B tests/test_first_partial_report.py

# 先用相同两线程设置测三段，再做推理线程数这一单变量的 A/B/B/A。
python -B tests/probe_first_partial.py --test-exe $test `
  --worker "$out/worker/talk-local-asr-sherpa.exe" --runtime "$out/worker" `
  --model $model --out "$out/baseline" --order 2,2
python -B tests/probe_first_partial.py --test-exe $test `
  --worker "$out/worker/talk-local-asr-sherpa.exe" --runtime "$out/worker" `
  --model $model --out "$out/trace-abba" --order 2,1,1,2 --baseline 2 --candidate 1

# 使用完全未改的已安装 worker，反向 B/A/A/B 独立验证首字幕、终稿和松键回执。
# 此时没有模型内部时间戳；脚本不会伪造三段数据。
python -B tests/probe_first_partial.py --test-exe $test `
  --worker "$installed/talk-local-asr-sherpa.exe" --runtime $installed `
  --model $model --out "$out/original-baab" --order 1,2,2,1 `
  --baseline 2 --candidate 1 --wire-only
```

测量源码的 Talk worker 已增加默认 300 ms 的内部停止补零，而固定的已安装 worker
没有此功能。分段脚本仅在测试构建中显式传 `--online-tail-padding-ms 0` 还原原契约；
`--wire-only` 则完全不传该参数。两种情况下 Mot 的原 360 ms 补零始终不变。
如果换了安装版或测量源码，应先重新核对参数和逐文件终稿，不能套用这个兼容设置。

`manifest.json` 保存 worker、DLL、模型、WAV 和测试程序的 SHA-256；
`results.json` 保存 P50/P90、验收布尔值及每条原始计数。脚本退出 1 表示验收未全通过。
不要只看首字幕变快就忽略终稿变化或回执退步。

## 测量边界

这是已预热的真实本地 Sherpa、同机 WAV 回放和引擎事件测试；
没有测实体麦克风、键盘、游戏窗口、游戏画面或显示器扫描出画，没有连接真实 Hub，
没有发布、部署或替换已安装运行时。与基线终稿相同不等于转写准确。

## 2026-12-11 结果：保留两线程

正式分段对照按 `2,1,1,2` 运行，每档为 18 份相同 WAV × 2 轮，P50/P90 单位 ms：

| 阶段或验收项 | 两线程基线 | 单线程候选 |
|---|---:|---:|
| 输入/模型累积 | 1100.729 / 1580.682 | 1100.627 / 1580.670 |
| 模型首个非空结果 | 31.350 / 41.343 | 39.494 / 46.324 |
| 结果到引擎字幕入队 | 9.524 / 14.213 | 6.113 / 19.231 |
| 首条字幕总计 | 1140.578 / 1620.479 | 1160.202 / 1620.385 |
| 松键到回执 | 29.145 / 43.990 | 39.845 / 49.220 |

输入/模型累积占单条首字幕延迟的比例中位数为 96.51%。两档均有 30/36 个样本在
提交 1120 ms 音频、完成第二次解码后出字；另 6/36 个在提交 1600 ms、
完成第三次解码后出字。样本量按固定夹具变体计，不是 36 条独立的实体录音。

最大可控段是模型计算，因此只试了推理线程数这一变量。单线程计算反而变慢，
首字幕 P50 推迟约 19.62 ms，松键回执 P90 退步 5.23 ms；
首字幕 P90 的 0.094 ms 小幅波动不能抵消失败项。36/36 个终稿、首条文本、
所需音频和送帧包数相同。**验收失败，候选不采用，生产默认仍为两线程。**
没有用降低送帧间隔、改结果检查节奏、换模型、裁录音或改变尾部补零来换数字。

原安装版再按 `1,2,2,1` 反向复核，每档同样 36 个样本：

| 验收项 | 原 worker 两线程 | 同一原 worker 单线程 |
|---|---:|---:|
| 首条字幕 P50/P90 | 1140.516 / 1620.562 | 1160.410 / 1640.197 |
| 松键回执 P50/P90 | 36.140 / 47.120 | 40.160 / 54.630 |
| 非空 wire final、首条文本、送帧包数 | 基线 | 36/36 一致 |

该复核使用原 EXE 和原 DLL，不需要测量版的模型内部字段，结论同样是不采用单线程。
两轮共有 72 对 A/B 样本，但它们来自相同 18 份夹具，不作为独立语料扩充。
分段值是测量构建的观测，不冒充原 EXE 内部不可见的时间戳。

校准过程中还发现当前 worker 源码的默认停止补零与旧安装版不同；未关闭该新增层
时 18/36 个终稿不同，该轮 `baseline` 作废，不能用于验收。关闭内部补零后
`baseline-compatible` 的 36/36 个终稿与原 worker 一致，但期间发现其他仓库在重型编译；
正式 `threads-abba` 在该进程退出后才开始，不将早先资源竞争下的数字混入统计。

原始完整实验输出位于本机临时目录
`C:/Users/Public/nas_home/AI/GameEditor/linshi/mot-first-partial-20261211`。
用于最终结论的两组原始日志、摘要和逐条 QPC 计数已同时保存在仓库
`tests/evidence/2026-12-11-first-partial/{threads-abba,original-baab}`，
不依赖临时目录长期存在。所有报告保留失败项，不把脚本返回 1 隐藏成成功。

本轮只保留测量、夹具、门禁和文档，不修改默认线程数或生产时序：
Mot 接线为 `cfg(test)`；Talk 测量状态在独立 `latency_probe.rs`，旧主文件净增
30 个物理行用于接线，未借机拆分或扩展其他职责，旧超长文件债务仍存在。

测量时完整工作树的本地校验：Mot release 单测 44 通过（8 个手动测试跳过）；补入 worker 兼容启动参数后，
相关 ASR/capture 9 项通过。Talk 测量构建 29 项、默认构建 28 项通过；
Python 解析/失败门禁/进程清理测试 10 项通过。Mot `cargo fmt --all --check`、
Talk 改动文件 `rustfmt --check`、两仓定向 `git diff --check` 和 UTF-8 无 BOM 校验通过。
Talk 默认构建的 Nextest 因全 workspace 离线 metadata 缺包未启动，
随后使用聚焦 `cargo test --locked --offline --release -p talk-local-asr-sherpa`
完成 28 项，并未为此下载或升级无关依赖。

## 提交范围与独立复跑核验

Mot 的既有 ASR/PTT 基线依赖以 `a1f90d6` 独立提交，分段测量、固定录音与证据另成一笔。
未夹带工作树中的 TTS/播放、HTTP/游戏探针或记忆改动。Talk 的四个测量相关文件为
`e37d183a3c1cd4a3783218c127bacf4807a46276`，位于 `codex/first-partial-latency`；
该分支不包含此前本地未推送的产品改名提交，默认构建仍不启用测量 feature。

提交前从 Git 索引导出精确的 Mot crate 源码，复用原仓库 `target/`，验证 release
Nextest **38 项通过、6 项手动跳过**，Python **10 项通过**，格式与暂存 diff 检查通过。
测试数与上方完整工作树不同，是因为没有提交无关模块改动，不把工作树通过当作提交树通过。
两组正式实验日志重新解析后与已保存统计、验收结果及全部 WAV 摘要一致；
原始日志按字节保留，其行尾空行只在该证据目录内豁免 whitespace 检查。

随后用这份精确提交源码编译出的测试程序、相同测量 worker/DLL/模型和 18 份录音，
按 `--order 2` 补跑一次。**18/18 的终稿、首条文本、上传包数、出字所需音频和解码次数**
均与原两线程对照一致，证明拆分后的提交可独立运行。结果保存在
`tests/evidence/2026-12-11-first-partial/scoped-baseline`。
这次单轮首字幕 P50/P90 为 **1140.657 / 1661.121 ms**，松键回执为
**32.030 / 72.500 ms**；P90 高于先前正式对照，未归因，也不作为“性能不退步”的通过证据。
它不是同轮配对的优化验收，不覆盖或混入前面的 A/B/B/A、B/A/A/B；
单线程候选仍不采用，没有新增生产优化或发布。
