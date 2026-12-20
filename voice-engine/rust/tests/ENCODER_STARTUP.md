# Sherpa 在线编码器启动对照（Windows x64，2026-12-13）

## 结论与适用范围

固定的 `sherpa-win-x64-v1` 仍使用 `f75222734e57`，**不支持**新参数。没有替换正在运行的
服务、放开摘要校验或修改模型。这里 A、B 都是从 Mot/Talk 编译出的同一个测量 worker
`91e57c512e3a`，不是 v1。A 不指定类型，B 只多传 `--online-model-type zipformer2`。
仅在线 transducer 接受此值，其他模式拒绝；未指定时继续让 Sherpa 识别。
类型是由调用方独立验证过的模型属性，而不是文件名推断或安全校验。Mot 只有测试构建可传该参数。

四个 DLL、三个 ONNX、词表和录音对照冻结清单，模型为 `zipformer-zh-en-punct-int8-480ms`。
固定 2 个推理线程、16 kHz、关闭自动端点、每 20 ms 送入一帧、80 ms 合批、Mot 补零 360 ms。
新源码的 worker 内部补零默认是 300 ms；两个实验组均显式传 0，才与原版一致。
未采用模型转换、调节音频节拍、放宽监听时限或跳过预热的办法。

## 定位

使用原版 `onnxruntime.dll` 1.27.0（SHA-256 前缀 `daa77083a45b`），每次启动单独进程，
每轮轮换三个文件的顺序，单个模型 5 次，未主动清文件缓存。QPC 仅包围 `OrtApi::CreateSession`，
CPU 来自 `GetProcessTimes` 差值。双线程、图优化 `ORT_ENABLE_ALL`，**不是** worker 全过程，
也不是精确复刻每个内部会话。单位均为 ms；P50 中位数，P90 最近秩，小样本下即最大值。

| [单独建会话](evidence/2026-12-13-encoder-dispatch/sessions.json) | P50 | P90 |
|---|---:|---:|
| encoder.int8.onnx | 3781.253 | 5090.769 |
| decoder.onnx | 27.405 | 40.412 |
| joiner.int8.onnx | 16.420 | 20.068 |

编码器 5 次的 `model_type` 均为 `zipformer2`。查看
[Sherpa v1.13.4 的 OnlineTransducerModel::Create](https://github.com/k2-fsa/sherpa-onnx/blob/v1.13.4/sherpa-onnx/csrc/online-transducer-model.cc)：
未传类型时，`GetModelType` 用单线程另建编码器会话读元数据，再按类型创建实际模型；
已传合法类型则直接创建同一模型。单独用 1 线程核对该编码器建会话为 4142.585 ms（仅 1 次）。
这不是把两次独立测量相减得到的 worker 内部耗时。

## 进程冷启动与首个按键

两项实验各按 A1 B1 B2 A2 连做 3 轮，各 6 次/侧；两批负载不同，不跨批做差。

| 项目（P50 / P90，ms） | A 自动识别 | B 显式类型 |
|---|---:|---:|
| [worker 创建到首次观察到监听](evidence/2026-12-13-encoder-dispatch/worker.jsonl) | 8881.5 / 13510.9 | 4142.7 / 5259.4 |
| 其中 worker 累计 CPU | 6984.4 / 7437.5 | 3695.3 / 3953.1 |
| 监听观察窗口 | 48.9 / 134.1 | 37.4 / 55.8 |
| [冷态按键到观察到 ptt_started](evidence/2026-12-13-encoder-dispatch/press.jsonl) | 10.6 / 65.7 | 2.4 / 8.6 |
| 引擎启动 ASR 到预热报告 | 8397 / 9343 | 4887 / 6448 |
| 冷态松键到 stop_capture 返回 | 6737.0 / 7867.6 | 3490.3 / 4985.2 |

第一批直接启动 worker，按 PID 用 `GetTcpTable2` 观察回环监听，创建和 CPU 时间来自
`GetProcessTimes`，观察时刻为 `GetSystemTimePreciseAsFileTime`，用 `perf_counter` 检查时钟漂移。
不连接、不推理。12 次全部观察到监听；边界均有 2 个编译进程，可用内存 551–1723 MiB。
最初探针传了端口 0，worker 按约定拒绝，整批作废；改用与宿主一致的临时端口分配。

第二批使用 Mot release 测试程序 `6d801cf26d15`，在实际 ASR 启动后马上开始 PTT，
连续向引擎注入 `frames-80.wav` 的 80 帧，不暂停等模型。按键、松键及预热均用进程内
`Instant`，不是实体键盘。12 次松键时都在加载，**没有临时字幕**；各自产生一条终稿，
事件序号与回执一致，回执、事件、非空 WebSocket final 均与冻结终稿「你准备好」一致，不证明听写完整。
边界有 0–2 个编译进程，可用内存 6028–12756 MiB。这些只是并发负载观察，不是 SLA。
最初一轮已收到真实终稿，但测试立即读取异步预热报告时尚未发布而失败。修正探针后先结束
松键计时，另限 5 秒等报告并要求成功；不延长实际按键、识别或启动时限。

## 热态验收与发布边界

另一次只运行 B 的功能检查使用测试程序 `479f50e3881b`，真实 18 份录音终稿与冻结结果全部一致。
之后启用带冷态按键测试的 `6d801cf26d15` 做热态 ABBA。前三次在 A1 开始前、A1 开始前和 B1 结束后
分别检测到 1、1、5 个编译进程；第四次 A1 前检测到 1 个。全部中止，不合并或计算性能分位。
第三次中完成的两腿各 18 个终稿与历史逐字相同，首条文本、包数和首条所需音频量两腿一致。

第五次[未完成批次](evidence/2026-12-13-encoder-dispatch/incomplete/load.jsonl)在 B1 结束时
检测到 1 个编译进程，可用 3735 MiB。另查 A1，虽然该腿两端均未发现编译进程且
18 个终稿与冻结结果一致，但 `1-tail300.wav`、`frames-81.wav` **缺少临时字幕**。
两个样本均无首个非空 partial 的接收或入队时间，不能用最终文本、0 或其他样本替代；
不能仅凭这些日志归因给 CPU、模型或传输。B1 的 18 个首字幕和终稿齐全；由于条件不合格，
不计算速度差异。探针现会在每腿结束后立即校验，而不是等到最后一腿才发现缺失。

Talk 独立无凭据产品包在一次性目录按 CI 组装并通过 `Test-TalkProductRelease.ps1`，
嵌入载荷 `f4a6f45eea1a`，该构建的非测量 worker `89f608ff78ba` 与上述探针不同。
独立读回嵌入归档，确认 worker 和四个 DLL 与[另一次冷按键实验](evidence/2026-12-13-encoder-dispatch/press-default.jsonl)
逐件同摘要。这次只改实验 worker，不与之前的分位混算。仍为 3 轮 ABBA，12 次终稿一致，
均在松键时仍在加载且无临时字幕；A → B 预热 P50 / P90 为 6492.0 / 10596.0 → 3108.5 / 5634.0 ms，
冷态松键回执为 4939.3 / 8951.2 → 1442.5 / 4117.7 ms。边界均有 1 个编译进程，
可用内存 2067–4440 MiB。此实验使用测试宿主，非测量 worker 不提供内部 QPC 时间戳。

**未通过热态性能验收，不启用正式路径。** 未切换 Mot 交付包或完成真实产品桌面运行。未测实体按键、
麦克风、扬声器、前台游戏绘制或干净 Windows 机器。任何新的交付候选仍需独立固定摘要、
复跑语音及游戏验收和验证再分发许可。

## 复跑

从 Mot 根目录，使用本机已有的合法固定模型与 DLL。实验目录全新且独立，不能复用个人
安装目录作为输出。先构建，待所有编译结束再测。热态实验及复算均要求每一腿前后
没有 rustc/lld-link，且至少 6144 MiB 可用内存。冷态观察不计为热态通过。

```powershell
$env:TEMP = $env:TMP = 'C:/Users/Public/nas_home/AI/GameEditor/linshi'
$out = "$env:TEMP/mot-encoder-$([guid]::NewGuid().ToString('N'))"
$runtime = "$out/worker"
$model = "$env:LOCALAPPDATA/Talk/models/sherpa-onnx/zipformer-zh-en-punct-int8-480ms"
$v = 'voice-engine/rust'
New-Item -ItemType Directory -Path $runtime -ErrorAction Stop | Out-Null
cargo build --locked --offline --release --manifest-path Talk/Cargo.toml -p talk-local-asr-sherpa --features latency-probe
if ($LASTEXITCODE) { throw 'worker build failed' }
Copy-Item Talk/target/release/talk-local-asr-sherpa.exe,Talk/target/release/*.dll $runtime
$build = cargo test --locked --offline --release --manifest-path "$v/Cargo.toml" --lib --no-run --message-format=json
if ($LASTEXITCODE) { throw 'test build failed' }
$exe = @($build | ConvertFrom-Json | Where-Object { $_.executable -and $_.target.name -eq 'mot_voice_engine' } | ForEach-Object executable)
if ($exe.Count -ne 1) { throw 'expected one current Mot test binary' }
python -B "$v/tests/paired_encoder_boot.py" --runtime $runtime --model $model --out "$out/worker.jsonl"
if ($LASTEXITCODE) { throw 'cold boot failed' }
python -B "$v/tests/paired_encoder_ptt.py" --test-exe $exe[0] --runtime $runtime --model $model --out "$out/press" --cold-press
if ($LASTEXITCODE) { throw 'cold press failed' }
python -B "$v/tests/paired_encoder_ptt.py" --test-exe $exe[0] --runtime $runtime --model $model --out "$out/hot"
if ($LASTEXITCODE) { throw 'hot PTT gate not passed' }
# 仅在已有完整四腿记录时复算：
python -B "$v/tests/paired_encoder_ptt.py" --out "$out/hot" --analyze
```

可选归因：把 [ORT 1.27.0 C 头文件](https://github.com/microsoft/onnxruntime/tree/v1.27.0/include/onnxruntime/core/session)
中的 `onnxruntime_c_api.h`、`onnxruntime_ep_c_api.h` 放入独立的 `$out`，SHA-256 前缀应为
`c4ed26d7bbc7`、`f65ac849718c`。先通过上述固定模型和 DLL 检查，再运行只读的单会话工具：

```powershell
gcc -O2 -Wall -Werror -municode -isystem $out "$v/tests/ort_session_probe.c" -o "$out/probe.exe"
if ($LASTEXITCODE) { throw 'probe build failed' }
$files = 'encoder.int8.onnx','decoder.onnx','joiner.int8.onnx'
foreach ($i in 0..4) { foreach ($j in 0..2) {
    $name = $files[($i + $j) % 3]
    $name
    & "$out/probe.exe" "$runtime/onnxruntime.dll" "$model/$name" 2
    if ($LASTEXITCODE) { throw 'CreateSession probe failed' }
} }
```
