# Talk 源码并入 Mot

## 当前迁移状态

2026-12-12 在本地工作区完成 Git 归属切换。`Talk/` 是 Mot 直接跟踪的源码目录，
不再有内层 Git 入口、gitlink 或子模块登记。原指针已完整保存在本机
`.git/modules/Talk/mot-import.gitfile`，供恢复时核对；新检出不需要该文件。

已做的本地验证：

- 原 180 个受控文件全部有对应路径；173 个 Git blob 未变，包括全部 44 个 Rust 源码/测试文件；
  其余为 6 个集成相关调整和 1 份历史文档的尾部空行清理。
- Cargo 元数据仍为 10 个成员，`cargo fmt` 通过，锁文件未变。
- `cargo nextest run --manifest-path Talk/Cargo.toml --workspace --locked`：
  912 个测试通过、0 跳过；Nextest 报告 1 个 `leaky`，本轮未定位其用例。
  结束后未发现本目录 `target` 下仍运行的进程，不将其表述为零异常运行验收。
- 工作流与归属契约的复跑命令见下文，检查实际 Git 根、普通源码、打包路径、来源与忽略规则。
- 首次离线构建因缺失 `crossbeam-queue v0.3.13` 缓存而停止；
  随后仅按现有锁文件补齐依赖并完成测试，没有升级依赖。

## 开发归属

2026-12-11 的迁移目标是将 Talk 从子模块改为 Mot 主仓库的普通源码目录。
**后续直接在 Mot 中修改、测试、评审和提交 `Talk/`，不再单独提交 Talk 或更新 gitlink。**
`Talk/Cargo.toml` 仍是独立 Cargo 工作区，缓存固定在 `Talk/target`；
这避免将无关 Rust 包强行并成单一构建单元，不代表仍然跨 Git 仓库开发。

## 来源和保全

- 来源仓库：`https://github.com/aiaimimi0920/Talk.git`。
- 来源提交：`e37d183a3c1cd4a3783218c127bacf4807a46276`；
  导入前为 `codex/first-partial-latency` 已推送版本，共 180 个受控文件。
- 继承全部源码、Cargo 锁文件、测试、契约、脚本、历史文档与 `LICENSE`。
  不改变 Rust 业务代码、依赖版本、模型参数、送帧或推理节奏。
- 构建工作流迁到 Mot `.github/workflows/build-talk.yml`；
  旧标签发布工作流保存在 `docs/legacy-ci/release-talk-tag.yml.disabled`，
  不对 Mot 标签启用自动发布。原 Git 对象仍在本机 `.git/modules/Talk` 留存恢复，
  不作为运行或检出的依赖；不重写 Mot 历史。
- 原 Neuro/Talk checkout 及其 `AGENTS.md`、备份文件、`graphify-out/`
  等未提交内容保持原样，未自动导入。旧仓库仅作历史来源和已有工作核对，
  不是 Mot 功能的另一个开发入口；后续需要的修改应显式迁入 Mot。
- 不复制 `target`、模型、DLL、安装目录或凭据。合仓不是运行时升级或正式发布。

这里保留来源 SHA，不要求新克隆拥有旧 Talk Git 对象。今后的完整代码版本由 Mot 提交标识。
若需撤回尚未提交的迁移，应先另存当前文件与差异，再按来源恢复独立 checkout；
不得强制重置或覆盖其间新增的 Mot/Talk 工作。

## 本地验证

从 Mot 根目录执行：

```powershell
git -C Talk rev-parse --show-toplevel
git ls-files --stage -- Talk
cargo metadata --manifest-path Talk/Cargo.toml --no-deps --locked --offline
cargo fmt --manifest-path Talk/Cargo.toml --all -- --check
cargo nextest run --manifest-path Talk/Cargo.toml --workspace --locked
powershell -NoProfile -NonInteractive -Command "Import-Module Pester -RequiredVersion 3.4.0; Invoke-Pester -Script @('./Talk/scripts/tests/GitHub-Actions.Tests.ps1', './Talk/scripts/tests/Mot-Integration.Tests.ps1') -EnableExit"
```

Git 根应是 Mot；`Talk/` 应逐文件以 `100644` 等普通文件模式登记，不存在 `160000` gitlink。
Cargo 应解析到 `Mot/Talk` 工作区、10 个成员与 `Mot/Talk/target`。
CI 以 Mot 仓库身份运行同一模块的测试和凭据为空的工程包验证，只上传 Actions artifact，
不创建 GitHub Release。本地检查不代表远端 Actions 已实跑。

ASR/TTS 现状与后续开发顺序见 [Mot 基础语音服务](../../docs/VOICE_SERVICE.md)。
真实 Sherpa 同组录音的复跑命令仍在
[首字幕分段测量](../../voice-engine/rust/tests/FIRST_PARTIAL_LATENCY.md)，其中源码路径改为本仓库 `Talk/`。
合仓验证不能替代实体麦克风、游戏画面或 Mot 自包含交付验收；未做的场景不能宣称通过。
