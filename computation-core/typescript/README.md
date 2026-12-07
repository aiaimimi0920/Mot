# `@g2a/computation-core` (`0.0.1`)

Zero-dependency universal ES2022 / TypeScript **Computation Core SDK** implementing Tier 3 of the **G2A `V0.0.1`** specification (`CoreSDK`, WebSocket + universal `fetch` SSE stream recovery, `validateOutboundUrlAgainstSsrf`, `MemoryService` `g2a.memory.bundle.v1`, and `OpenAICompatibleLLMPlanner` `<UNTRUSTED_GAME_DATA>` firewall).

```sh
npm install ./g2a-computation-core-0.0.1.tgz
```

## 开发与安全边界

`npm ci && npm run build && npm run typecheck && npm test` 从唯一 `src` 生成 `esm/index.js`、声明与兼容 `index.mjs` 入口；不再手工维护两份运行时代码。

暂停期间所有队列提交均拒绝；`stale_context` 更新缓存后保留原错误，由调用方决定是否基于新上下文建立新队列。提交、查询、取消与等待均核对 `queue_id`，不同队列的回执不会混用。

`same_game_companion` 召回要求记录和查询都提供相同的 `game_origin_id`；缺失来源默认不披露。显式 `selectedIds: []` 不导入记录。

通用 `fetch`/浏览器 `WebSocket` 不能控制实际 DNS 解析地址与 TLS 最低版本。当前 URL/IP 检查与禁重定向**不等于**完整的 DNS rebinding/TLS 1.3 拨号防护；部署到远端时必须由受信任出站代理或宿主网络策略完成，不能将本地 URL 单测当作该边界已验收。
