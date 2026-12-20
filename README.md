# Mot

Mot 面向游戏与 AI 伙伴之间的交互，目标是形成开放、可独立实现的协议标准，并提供配套 SDK。它首先定义交互契约，而不是指定某个桌面宠物、模型供应商或中心服务。

在自有 AI 伴玩产品中，**Mot 是上层集成与编排主项目，Talk 是正式的基础语音服务子项目**，
不再仅作为本机碰巧安装的外部识别工具使用。Talk 源码直接归入本仓库的 `Talk/`，
保留独立 Cargo 工作区和桌面入口；开发、提交、评审和 CI 统一在 Mot 中进行。
当前接入状态及后续整合见
[基础语音服务](docs/VOICE_SERVICE.md)。这一产品依赖不成为第三方实现 G2A 协议的前置条件。
Windows x64 本机联调可使用[伴玩启动器与隔离验收](docs/COMPANION_DESKTOP.md)，一次启动游戏、
Hub 平台、Rust Provider 与语音服务；这是开发候选，不是已签名的商业发行包。

协议关注四类问题：游戏需要向伙伴提供什么信息、允许伙伴获知什么信息、伙伴可以请求什么行动，以及哪些信息或行动必须受到限制。游戏拥有世界事实、信息开放和动作执行权；玩家授权与伙伴偏好不能突破游戏权限或其他参与者的隐私边界。协议约束可观察的数据与行动，不声称能够消除模型已有知识或保证恶意端点绝不剧透。

**当前范围只限游戏交互。** 不以扩展为通用应用自动化协议为当前目标。协议与 SDK 仍处于实验和开发阶段，尚不是已发布的稳定标准。

## 仓库与分层

本仓库提供标准方向、跨项目边界和固定版本入口。当前协议设计、机器契约、参考实现及符合性验证保存在 G2A 子仓库中；保留既有 `G2A` 名称、包名、路径和 wire 版本，不以定位调整冒充协议升级。

| 目录 / 子仓库 | 在 Mot 中的角色 | 当前状态 |
| --- | --- | --- |
| [G2A/docs/standard](G2A/docs/standard/README.md) | **G2A `V0.0.1` 正式协议规范与双语伪代码实现规范** | `V0.0.1` 基线锁定（含中英主规范与中英伪代码 API 蓝图） |
| [interaction-origin](interaction-origin/README.md) | **第一层：交互源点多引擎 SDK 套件**（Python / C# / Godot 4 GDScript / C++17 / Rust / TypeScript；含 Unity、Unreal 适配原型） | `V0.0.1` 独立源码目录（支持信号快照、空间脏差分、无入站端口出站流、多人阵营隔离与五大品类示例；引擎兼容边界见审计记录） |
| [intelligent-hub](intelligent-hub/README.md) | **第二层：智能枢纽独立守护进程**（Go 零依赖单文件 + 玩家安全审批 Web 中心 + NAT 出站隧道） | `V0.0.1` 独立源码目录（含持久化去重账本、整队单次确认门禁、SSE/WebSocket 双模推送、浏览器 CORS 兼容、多人阵营保密隔离与临时 ECDSA TLS 1.3） |
| [computation-core](computation-core/README.md) | **第三层：演算中枢 SDK 与独立运行体**（Python / TypeScript / Go / C#；含 Ollama/OpenAI 规划器、SQLite/HTTP 记忆服与云端中继服） | `V0.0.1` 独立源码目录（含 14 项标准错误码在线符合性套件、TLS 1.3 `wss://` 流、`g2a-core demo` 与 `g2a-core playground` 三端可视化联调工作台） |
| [G2A](G2A/README.md) | 协议演进仓库、机器契约与早期实验验证归档 | 承载 `docs/standard/` `V0.0.1` 标准文档及早期研究历史 |
| [MotGUI](MotGUI/README.md) | 可选伙伴应用的桌面呈现与用户入口 | 保留旧 Godot 客户端；拆仓后的运行路径仍待适配 |
| [MotCore](MotCore/README.md) | 可选伙伴应用的智能运行时设计归档 | 设计文档归档；不作为协议必需依赖 |
| [MotPlugin](MotPlugin/README.md) | 可选伙伴应用的功能插件及服务适配 | 保留旧插件源码，尚未恢复完整装配 |
| [Talk](Talk/README.md) | **Mot AI 伴玩的基础语音服务模块**；语音识别及后续统一语音合成能力的归属 | 主仓库直接管理源码，不是子模块；ASR worker 已接入，TTS 服务整合及自包含交付待完成 |
| [voice-engine/rust](voice-engine/rust/Cargo.toml) | Mot 侧语音宿主与伴玩适配：采集/PTT、会话生命周期、字幕及打断协调 | 已调用 Talk ASR worker；当前仍保留 Windows/云端 TTS 实现，不将目标分工冒充迁移完成 |

编译并验证 Go / C++17 / C# / Python / Rust / TypeScript SDK 与跨进程联调，以及 Godot GDScript headless 回归。先在两个 TypeScript 包目录执行 `npm ci`；验证不会替代 Unity Editor / Unreal UBT 和人工游戏验收。审计覆盖及限制见 [实现审计记录](docs/G2A_IMPLEMENTATION_REVIEW.md)。

```sh
python scripts/verify_v0_0_1_all.py --godot <本机Godot可执行文件>
# 仅SDK矩阵（明确不包含Godot）：
python scripts/verify_v0_0_1_all.py --skip-godot
# 单独构建发行压缩包与独立子仓库导出，不属于上述验证：
python scripts/build_releases.py
python scripts/split_standalone_repos.py --output-dir ../g2a-standalone-repos
```

游戏及第三方伙伴可以独立实现协议，无需安装 MotGUI、MotCore 或 MotPlugin，也不依赖 Mot 账号、服务器、模型或记忆存储。桌面形象、窗口、资源传输和跨设备恢复属于可选能力，不能成为所有游戏的隐含接入门槛。

## 第一版 Windows 三件套

独立 Hub、Godot 插件/可玩示例、无需安装 Python 的独立 Agent，使用同一 `0.0.1`
协议。启动顺序、权限边界、规则/LLM 模式和关闭流程见 [首版交付说明](docs/FIRST_DELIVERY.md)。
打包入口是 `scripts/build_desktop_release.py`，发行包真实进程验收入口是
`scripts/verify_desktop_delivery.py`；只有对应 `verification-receipt.json` 为 `passed`
的包可称已通过自动化交付验收。该验收不代替真人试玩或真实外部模型账号验证。

2026-11-27 本机已通过的交付目录为
`release-artifacts/desktop-v0.0.1-20261127-r4`；其中提供两个独立 EXE、
Godot 插件 zip、可玩项目、对应源码及摘要。先启动 Hub，再运行 Godot 示例，
最后连接 Agent 并在 Hub 审批。其他候选目录的失败收据不代表本次交付通过。

## 从哪里开始

- [架构、职责与迁移历史](docs/ARCHITECTURE.md)
- [Talk 基础语音服务：归属、接入状态与开发顺序](docs/VOICE_SERVICE.md)
- [伴玩主动反应：触发、权限边界与验证](docs/COMPANION_REACTION.md)
- [G2A 实验规范](G2A/docs/SPECIFICATION.md)：现有 `0.1.0-dev` 契约。
- [下一版协议设计](G2A/docs/protocol/README.md)：工作草案及设计模型，不是旧 SDK 可直接使用的新 wire 版本。
- [SDK、示例与验证入口](G2A/README.md)：按对应版本和实际依赖运行，不将本地模型检查称为生产或第三方互通认证。
- [子仓库操作说明](docs/SUBMODULES.md)

## 检出

```sh
git clone --recurse-submodules https://github.com/aiaimimi0920/Mot.git
```

G2A、MotGUI、MotCore、MotPlugin 仍通过 Git submodule 固定提交。
Talk 是本仓库普通源码目录，随 Mot 一起检出，不需要额外 clone 或更新子模块。
已有检出先保护主仓库与子仓库的本地修改，再按子仓库操作说明更新；不要强制重置正在进行的工作。

## 交付边界

已存在的协议实验代码、设计文档和场景验证不是空白基础，但也不代表完整新 SDK、真实游戏生产适配或稳定标准已经交付。后续工作需分别说明规范版本、SDK 支持范围、测试环境和未验证事项。

旧伙伴应用的拆仓迁移没有恢复完整可运行性。`MotGUI/project.godot` 仍是旧客户端入口，其历史 `res://plugin/...` 等路径不能因本仓库包含 MotPlugin 就自动恢复；修复该应用不是游戏协议的前置条件。

保留各项目原有许可证与第三方声明。本次定位调整不改变许可，也不表示已完成标准治理、独立厂商采纳、公开发布或正式符合性认证。
