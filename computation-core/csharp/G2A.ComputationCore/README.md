# G2A.ComputationCore (`0.0.1`)

Zero-dependency **.NET 8 C# Computation Core SDK** implementing Tier 3 of the **G2A `V0.0.1`** specification (`CoreSdk`, `ClientWebSocket` + SSE event streams with `Last-Event-ID` cursor replay, `SsrfGuard`, `JcsDigest`, `MemoryService` `g2a.memory.bundle.v1` portability, and `OpenAICompatibleLlmPlanner` `<UNTRUSTED_GAME_DATA>` structural firewall).

## 恢复与出站边界

SSE/WebSocket 断流后暂停动作，只有 `session.resume` 成功才能重开 replay；恢复结果同步 `latest_context`。队列提交、查询、取消和等待核对原 `queue_id`；`stale_context` 更新上下文后原样抛出，不返回新规划队列的回执。

默认 HTTP、SSE、WebSocket 与 LLM 连接共用受控 `SocketsHttpHandler`：禁代理与自动重定向，仅允许 TLS 1.3，DNS 解析后的所有地址先校验，再固定到具体 IP 拨号。`CustomPostTransport` 属于宿主注入的信任边界，宿主自行承担该传输的地址、TLS 与认证约束。

`same_game_companion` 要求记录与查询的 `GameOriginId` 均非空且一致；显式空 `selectedIds` 不导入记录。独立边界与真实 loopback SSE/WS 恢复回归入口：

```sh
dotnet run --project computation-core/csharp/G2A.ComputationCore.SelfTest -- --boundary-only
```
