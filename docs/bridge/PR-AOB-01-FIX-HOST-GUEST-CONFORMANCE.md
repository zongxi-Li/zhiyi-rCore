# AOB RPC v1 — PR-AOB-01-FIX 联合一致性补充

本文件补充 `AGENT_OS_BRIDGE_V1.md`，用于 Host Adapter 与 Guest Bridge 联合修复。

## 权威边界

- rCore ABI 决定 Guest 内核操作的参数、权限和结果。
- AOB RPC v1 决定跨端 Envelope 与传输语义。
- 知弈 ToolRuntime 决定 Host 工具的发现、执行、审计和授权包装。
- Host Policy 与 Guest Capability 是两层独立授权，不可互相替代。

## 当前 Guest 实际行为（Host 必须遵守）

### Request

Guest `user/src/bin/oscode_bridge.rs` 要求顶层字段：

- `v=1`
- `kind="request"`
- `id`
- `session_id`
- `method`
- `params`（必须是 object）
- 可选 `idempotency_key`

Host 不能把 `session_id`、`request_id` 或 `idempotency_key` 放进 params 来代替顶层字段。

### Response

Guest 返回 `v=1`、`kind="response"`、匹配的 `id`、`ok`，并按成功/失败返回 `result` 或 `error`。

### Hello

Guest 当前 hello 结果为：

- `protocol: "aob.rpc.v1"`
- `guest_os: "zhiyi-rCore"`
- `boot_id: string`
- `bridge_version: "0.1.0"`
- `abi: {agent:1, domain:1, capability:1}`
- `features: string[]`

### 参数与能力

以 `user/src/bridge/methods.rs` 的 `Method::parse` 和 `parse_capability` 为准。不要将 Host 工具名参数直接透传。

### 幂等与结果对账

Guest 当前具有 8 个结果缓存槽及 boot 生命周期内的有限历史 Bloom Filter；不提供 `system.reconcile` RPC。

Host 应对同一逻辑副作用保持稳定幂等键。超时后，只有在同一 boot/session 下，才允许用相同 method、params 和 idempotency_key 安全重放以请求缓存结果；若缓存已淘汰或 Guest 无法证明结果，Guest 返回 `OUTCOME_UNKNOWN`。Guest 重启后 boot_id 改变，旧状态不可恢复。

## 修复原则

除非发现 Guest 协议本身有 bug，否则优先修改 Host Adapter。若确需修改 Guest 线协议，必须同时更新本仓库 schema、协议文档、测试向量，并同步知弈 Host，禁止单边变更。
