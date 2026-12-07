# `@g2a/interaction-origin` (`0.0.1`)

Zero-dependency universal ES2022 / TypeScript **Interaction Origin SDK** implementing Tier 1 of the **G2A `V0.0.1`** specification for Browser / WebGL / Three.js / Phaser / Cocos / Tauri / Node 20+ games.

```sh
npm install ./g2a-interaction-origin-0.0.1.tgz
```

开发验证：`npm ci && npm run build && npm run check && npm test`。构建从 `src` 生成 ESM 与声明；`esm/index.mjs` 仅作为兼容导出入口，不再维护独立运行时实现。

同步按单一修订链串行执行，发送前深拷贝完整快照，Hub 成功应答后才提交修订与移除本批结算；新 epoch 或 rev 0 必须先发 full。执行回执按请求内容和 `execution_id` 去重，重用不同内容拒绝；取消回调失败报告 `outcome_unknown`，不会伪造取消成功。

出站 SSE 使用认证 Header（凭据不入 URL）、4 MiB 帧上限与有界回复请求；停止时取消读取并释放 reader。`npm test` 包含真实 loopback SSE 断流/回复失败恢复、执行去重与错误映射，以及同步快照、并发结算和 24 个 RFC 8785 数字向量回归。
