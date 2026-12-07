# G2A C++17 Header-Only & Unreal Engine 5 Interaction Origin SDK (`0.0.1`)

- **Header-Only CMake / pkg-config Library (`G2A::Origin`):** public entrypoints `include/g2a/origin_sdk.hpp` and `http_transport.hpp`; types/schema, target projection, JCS and SHA-256 remain separate headers.
- **Unreal Engine 5 Plugin (`G2AInteractionOrigin`):** `UnrealPlugin/G2AInteractionOrigin/` (`UG2AOriginSubsystem`).

## CMake Integration

```cmake
find_package(G2AOrigin 0.0.1 REQUIRED)
target_link_libraries(my_game PRIVATE G2A::Origin)
```

## 请求与生命周期边界

- `handle_origin_execute` 的前置拒绝抛出 `OriginRequestError`，包含 `code`、`status` 和 `acceptance`；不再伪装为已执行的 `failed`。宿主效果回调未能确认结果时返回 `504 outcome_unknown`，同一 `execution_id` 不会重新执行效果；变更参数重用 ID 返回 `409 conflict`。
- 对未知结果，宿主核实真实效果后可用原 `execution_id` 调用 `complete_step` 收敛结果；不可通过新 ID 盲目重放。进程内去重不是持久化跨重启的 exactly-once 保证。
- `deliver_chat` 必须先通过 `bind_chat_handler` 注册实际展示处理器，并携带 `audience`、`text` 和 `ai_provenance: true`。重复消息只交付一次。
- 效果已结算但后续同步失败时，执行结果仍是 `accepted`；可通过 `last_sync_error()` 观察错误，并调用 `flush_dirty_sync()` 重试。同步成功前不会提交 revision、缓存或丢弃待结算回执。
- `LoopbackExecuteListener` 管理并回收客户端线程，销毁时中断 socket 等待并等待回调完成。SDK 必须比 listener 存活更久；宿主回调须可完成，不得在回调自身销毁 listener。线程派发器可通过第四个构造参数提供；销毁前须解除派发器中的等待。
- 内置 HTTP 客户端限定 `127.0.0.1` / `localhost`，接收端绑定 loopback；生产接入应设置共享 token。它不提供 TLS、远程主机或 chunked 编码。
- Unreal 模块通过 ticker 在 Game Thread 执行效果和聊天回调；关闭时先拒绝并释放排队请求再回收 listener。插件 include 路径基于仓库内 `cpp/UnrealPlugin/` 布局，单独复制插件时须一并提供 SDK include 目录并调整路径。

## 本地回归

```powershell
cmake -S cpp -B cpp/build -DG2A_ORIGIN_BUILD_TESTS=ON
cmake --build cpp/build --config Release
ctest --test-dir cpp/build -C Release --output-on-failure
```

`tests/self_test.cpp` 聚合 `audit_regression.hpp`：覆盖 JCS 数字/Unicode/深度、同步失败回滚、执行拒绝/未知结果/去重、聊天交付、HTTP 接受态和含未完成请求的 listener 销毁。此测试不是 Unreal UBT 构建或真实游戏线程集成验收。
