# g2a-origin (`0.0.1`)

Zero-dependency pure-Rust **Interaction Origin SDK** (`#![forbid(unsafe_code)]`) implementing Tier 1 of the **G2A `V0.0.1`** specification for Bevy, Fyrox, Tauri, and custom Rust game servers.

Includes pure-Rust FIPS 180-4 `SHA-256`, strict I-JSON + RFC 8785 (JCS) UTF-16 canonicalization, recursive JSON Schema validation, `Pose3D` 360° yaw-relative deictics, `HttpHubTransportClient`, `LoopbackExecuteListener`, and zero-inbound-port `OutboundExecuteStreamClient` (`"pull://origin.execute"`).

## 错误、并发与宿主责任

- `publish_capabilities_and_baseline`、`flush_full_sync`、`advance_epoch`、媒体/扩展附加与玩家事件上报返回 `Result`；`flush_dirty_sync` 返回 `Result<bool, String>`，`Ok(false)` 只表示无变更或同步暂停，发送失败不是成功。`OriginHostBuilder::start` 在能力发布或基线失败时返回错误并释放传输。
- 同步在成功确认后才推进修订号、摘要与结算出队。并发/回调重入同步返回 `Err("sync_busy")`，调用者应稍后重试。自动完成/取消触发的同步失败保留待结算项，可通过 `last_sync_error()` 检查，并显式调用 `flush_dirty_sync` 重试；不得因此重新执行已完成的游戏效果。
- `handle_origin_execute` 返回 `Result<OriginExecuteReply, OriginExecuteError>`。错误包含 `code` / `http_status` / `message`，HTTP 与 SSE 回复使用 `not_accepted`；只有已开始的业务动作才返回 `failed` 终态。请求必须显式提供合法 `slot_id`、正整数 `epoch`、`kind`、`execution_id` 和对象 `args`。聊天必须提供非空 `audience` / `text` 与 `ai_provenance: true`。
- 同一 `execution_id` 去重覆盖动作与聊天；内容冲突拒绝。宿主回调不持有 SDK 状态锁，可读取状态、完成步骤；仍由宿主负责将业务效果分派到正确游戏线程，并为聊天展示可信 AI 来源标记。
- 内置 HTTP 客户端仅接受回环 IP（及映射到 IPv4 回环的 `localhost`），拒绝控制字符令牌/URL，不是跨网 TLS 客户端。HTTP 普通回复要求明确 `Content-Length`，不支持 `Transfer-Encoding`。SSE 关闭会中断当前读取并等待工作线程退出；回调自身必须及时返回。执行回执发送错误可通过 `OutboundExecuteStreamClient::last_error()` 读取。
- JCS 数值按 IEEE-754 binary64 规范化，包括超出精确整数范围的 `i64`；需要精确保存的更大整数应使用十进制字符串。常见阈值和指数边界有回归测试；尚未宣称已通过所有 ECMAScript 数值舍入边界向量。

本地回归入口：`cargo test --lib`（或项目已安装的 `cargo nextest run`）。这些测试不替代真实 Hub、游戏主线程与跨机联调。
